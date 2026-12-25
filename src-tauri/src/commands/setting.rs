//! 设置接口

use crate::error::{AgError, AgResult};
use crate::models::ApiResponse;
use crate::services::{logger, SETTING_KEYS_ALLOWED};
use crate::state::AppState;
use serde::Serialize;
use tauri::State;

/// 各平台凭证配置就绪状态（不暴露机密值）
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct PlatformConfigStatus {
    pub platform_id: String,
    pub ready: bool,
    pub message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct SettingsOverview {
    pub settings: Vec<(String, String)>,
    pub platform_configs: Vec<PlatformConfigStatus>,
    pub widget_has_bg: bool,
    pub bubble_has_bg: bool,
}

/// 读取全部设置与平台配置状态。
/// 必须 async + spawn_blocking：config_ready() 会读 Windows 凭据管理器，
/// 同步命令在主线程执行会卡住整个 UI（设置页"加载中"卡死的根因）。
/// 平台配置状态另有 400ms 预算 + 内存缓存：凭据管理器再慢也拖不死设置页。
#[tauri::command]
pub async fn settings_get_all(
    state: State<'_, AppState>,
) -> AgResult<ApiResponse<SettingsOverview>> {
    let services = state.services.clone();
    let registry = state.registry.clone();
    tauri::async_runtime::spawn_blocking(move || -> AgResult<ApiResponse<SettingsOverview>> {
        let mut settings = services.db.all_settings()?;
        // 背景图可能有数百KB，设置页只需要"是否已设置"，不回传大块base64拖慢IPC
        let widget_has_bg = settings
            .iter()
            .find(|(k, _)| k == crate::services::SET_WIDGET_BG_IMAGE)
            .map(|(_, v)| !v.is_empty())
            .unwrap_or(false);
        let bubble_has_bg = settings
            .iter()
            .find(|(k, _)| k == crate::services::SET_BUBBLE_BG_IMAGE)
            .map(|(_, v)| !v.is_empty())
            .unwrap_or(false);
        for (k, v) in settings.iter_mut() {
            if k == crate::services::SET_WIDGET_BG_IMAGE || k == crate::services::SET_BUBBLE_BG_IMAGE {
                v.clear();
            }
        }
        let mut platform_configs = Vec::new();
        for adapter in registry.list() {
            platform_configs.push(config_status_bounded(adapter));
        }
        Ok(ApiResponse::ok(SettingsOverview {
            settings,
            platform_configs,
            widget_has_bg,
            bubble_has_bg,
        }))
    })
    .await
    .map_err(|e| AgError::internal(format!("读取设置失败：{e}")))?
}

// ============ 平台配置状态缓存（设置页 100 倍加速的关键） ============
// config_ready 可能读 Windows 凭据管理器，个别环境（杀软/管控/漫游配置）
// 极慢甚至永久挂起。策略：内存缓存 30s + 后台线程补算 + 400ms 等待预算，
// 设置页读到的永远是缓存或"检测中"，绝不被 keyring 拖死。

struct ConfigCacheEntry {
    /// None = 后台仍在检测
    ready: Option<(bool, String)>,
    at: std::time::Instant,
}

fn config_cache(
) -> &'static std::sync::RwLock<std::collections::HashMap<String, ConfigCacheEntry>> {
    use std::sync::{OnceLock, RwLock};
    static C: OnceLock<RwLock<std::collections::HashMap<String, ConfigCacheEntry>>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(std::collections::HashMap::new()))
}

/// 凭据/相关设置变化后调用，下次读取重测
pub fn invalidate_config_cache() {
    config_cache()
        .write()
        .unwrap_or_else(|p| p.into_inner())
        .clear();
}

fn config_status_bounded(
    adapter: std::sync::Arc<dyn crate::adapters::PlatformAdapter>,
) -> PlatformConfigStatus {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let pid = adapter.info().platform_id;
    {
        let cache = config_cache().read().unwrap_or_else(|p| p.into_inner());
        if let Some(e) = cache.get(&pid) {
            match &e.ready {
                // 30 秒内已出结果：直接用缓存（微秒级）
                Some((ready, message)) if e.at.elapsed() < Duration::from_secs(30) => {
                    return PlatformConfigStatus {
                        platform_id: pid,
                        ready: *ready,
                        message: message.clone(),
                    };
                }
                // 后台仍在检测：不再叠加线程
                None if e.at.elapsed() < Duration::from_secs(60) => {
                    return PlatformConfigStatus {
                        platform_id: pid,
                        ready: false,
                        message: "配置检测仍在后台进行，稍后重进本页自动更新".to_string(),
                    };
                }
                _ => {}
            }
        }
    }

    let pid2 = pid.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let ready = adapter.config_ready();
        let message = if ready {
            String::new()
        } else {
            adapter.config_missing_message()
        };
        {
            let mut cache = config_cache().write().unwrap_or_else(|p| p.into_inner());
            cache.insert(
                pid2.clone(),
                ConfigCacheEntry {
                    ready: Some((ready, message.clone())),
                    at: Instant::now(),
                },
            );
        }
        let _ = tx.send((ready, message));
    });
    // 标记"检测中"，防止重复起线程
    {
        let mut cache = config_cache().write().unwrap_or_else(|p| p.into_inner());
        cache.entry(pid.clone()).or_insert(ConfigCacheEntry {
            ready: None,
            at: Instant::now(),
        });
    }
    match rx.recv_timeout(Duration::from_millis(400)) {
        Ok((ready, message)) => PlatformConfigStatus {
            platform_id: pid,
            ready,
            message,
        },
        Err(_) => PlatformConfigStatus {
            platform_id: pid,
            ready: false,
            message: "配置检测较慢仍在后台进行，稍后重进本页自动更新".to_string(),
        },
    }
}

/// 修改非敏感设置（机密一律走 platform_credential_set）
#[tauri::command]
pub fn settings_set(
    state: State<'_, AppState>,
    key: String,
    value: String,
) -> AgResult<ApiResponse<String>> {
    if !SETTING_KEYS_ALLOWED.contains(&key.as_str()) {
        return Err(AgError::validation(format!(
            "不允许修改配置项：{key}（敏感凭证请使用 platform_credential_set）"
        )));
    }
    // 基础校验
    match key.as_str() {
        crate::services::SET_MAX_CONCURRENCY => {
            let n: usize = value
                .parse()
                .map_err(|_| AgError::validation("并发数必须为正整数"))?;
            if n == 0 || n > 64 {
                return Err(AgError::validation("并发数范围为 1-64"));
            }
        }
        crate::services::SET_TIMEOUT_SECONDS => {
            let n: u64 = value
                .parse()
                .map_err(|_| AgError::validation("超时时间必须为正整数（秒）"))?;
            if n == 0 || n > 300 {
                return Err(AgError::validation("超时时间范围为 1-300 秒"));
            }
        }
        // 悬浮窗自定义项校验
        crate::services::SET_WIDGET_OPACITY => {
            let n: u16 = value
                .parse()
                .map_err(|_| AgError::validation("透明度必须为数字（60-255）"))?;
            if !(60..=255).contains(&n) {
                return Err(AgError::validation("透明度范围为 60-255（255 不透明）"));
            }
        }
        crate::services::SET_WIDGET_TEXT_COLOR => {
            if !value.is_empty() && !value.starts_with('#') {
                return Err(AgError::validation("字体颜色需为 #RRGGBB 格式"));
            }
        }
        crate::services::SET_WIDGET_BG_IMAGE => {
            if value.len() > 2_000_000 {
                return Err(AgError::validation("背景图过大，请选择较小的图片"));
            }
        }
        crate::services::SET_BUBBLE_OPACITY => {
            let n: u16 = value
                .parse()
                .map_err(|_| AgError::validation("透明度必须为数字（60-255）"))?;
            if !(60..=255).contains(&n) {
                return Err(AgError::validation("透明度范围为 60-255（255 不透明）"));
            }
        }
        crate::services::SET_BUBBLE_BG_IMAGE => {
            if value.len() > 2_000_000 {
                return Err(AgError::validation("背景图过大，请选择较小的图片"));
            }
        }
        crate::services::SET_BUBBLE_POSITION => {
            if !value.is_empty() {
                let valid = value.split_once(',').and_then(|(x, y)| {
                    Some((
                        x.trim().parse::<i32>().ok()?,
                        y.trim().parse::<i32>().ok()?,
                    ))
                }).is_some();
                if !valid {
                    return Err(AgError::validation("位置格式应为 x,y"));
                }
            }
        }
        // 悬浮胶囊尺寸 / 显示内容 / 置顶
        crate::services::SET_BUBBLE_WIDTH => {
            let n: i32 = value
                .parse()
                .map_err(|_| AgError::validation("宽度必须为数字（像素）"))?;
            if !(100..=400).contains(&n) {
                return Err(AgError::validation("宽度范围为 100-400 像素"));
            }
        }
        crate::services::SET_BUBBLE_HEIGHT => {
            let n: i32 = value
                .parse()
                .map_err(|_| AgError::validation("高度必须为数字（像素）"))?;
            if !(28..=120).contains(&n) {
                return Err(AgError::validation("高度范围为 28-120 像素"));
            }
        }
        crate::services::SET_BUBBLE_CONTENT => {
            const OPTS: &[&str] = &["balance_pct", "balance", "balance_name", "name_balance_pct"];
            if !OPTS.contains(&value.as_str()) {
                return Err(AgError::validation("显示内容取值无效"));
            }
        }
        crate::services::SET_BUBBLE_TOPMOST => {
            if value != "0" && value != "1" {
                return Err(AgError::validation("置顶开关取值应为 0 或 1"));
            }
        }
        _ => {}
    }
    state.services.db.set_setting(&key, &value)?;
    // 并发数立即生效
    if key == crate::services::SET_MAX_CONCURRENCY {
        if let Ok(n) = value.parse::<usize>() {
            state.services.tasks.set_concurrency(n);
        }
    }
    // 悬浮窗设置立即生效（通知原生窗口刷新）
    if key.starts_with("widget.") {
        crate::widget_native::notify_widget_reload();
    }
    // 余额气泡外观/位置立即生效
    if key.starts_with("bubble.") {
        crate::tray_badge::notify_badge_appearance();
    }
    // 平台配置相关设置变化：配置状态缓存失效，下次读取重测
    if key.starts_with("trae_enterprise.") {
        invalidate_config_cache();
    }
    // 余额气泡开关立即生效（value 为 "1"/"0"）
    if key == crate::services::SET_TRAY_BADGE {
        let want_on = value == "1";
        let is_on = crate::tray_badge::badge_enabled();
        if want_on != is_on {
            let app = state
                .services
                .app
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(app) = app {
                let _ = crate::tray_badge::toggle_badge_impl(&app);
            }
        }
    }
    // 活跃账号切换（面板点击）立即重绘徽章
    if key == "tray_badge.active_account" {
        crate::tray_badge::notify_badge_reload();
    }
    // 桌面小插件开关立即生效（value 为 "1"/"0"）
    if key == crate::services::SET_AUTO_WIDGET {
        let want_on = value == "1";
        let is_on = crate::widget_native::widget_visible();
        if want_on != is_on {
            let app = state
                .services
                .app
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(app) = app {
                let _ = crate::widget_native::toggle_widget_impl(&app);
            }
        }
    }
    logger::log_event(
        &state.services,
        "info",
        "settings",
        &format!("设置已更新：{key}"),
        None,
        None,
    );
    Ok(ApiResponse::ok(value))
}

/// 平台机密凭证写入系统安全凭证库（client_secret / app_secret / api_key）
#[tauri::command]
pub fn platform_credential_set(
    state: State<'_, AppState>,
    platform_id: String,
    name: String,
    value: String,
) -> AgResult<ApiResponse<String>> {
    let allowed: &[(&str, &str)] = &[("trae_enterprise", "app_secret")];
    if !allowed
        .iter()
        .any(|(p, n)| *p == platform_id && *n == name)
    {
        return Err(AgError::validation(format!(
            "平台 {platform_id} 不存在凭证项 {name}"
        )));
    }
    if value.trim().is_empty() {
        return Err(AgError::validation("凭证值不能为空"));
    }
    state
        .services
        .creds
        .save_platform_secret(&platform_id, &name, value.trim())?;
    logger::log_event(
        &state.services,
        "info",
        "security",
        &format!("平台 {platform_id} 凭证 {name} 已写入系统安全凭证库"),
        Some(&platform_id),
        None,
    );
    Ok(ApiResponse::ok("凭证已保存".to_string()))
}

#[tauri::command]
pub fn platform_credential_delete(
    state: State<'_, AppState>,
    platform_id: String,
    name: String,
) -> AgResult<ApiResponse<String>> {
    state
        .services
        .creds
        .delete_platform_secret(&platform_id, &name)?;
    logger::log_event(
        &state.services,
        "warn",
        "security",
        &format!("平台 {platform_id} 凭证 {name} 已删除"),
        Some(&platform_id),
        None,
    );
    Ok(ApiResponse::ok("凭证已删除".to_string()))
}

// ============ 开机自启动（HKCU Run 注册表 API） ============

fn exe_path() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

// —— 开机自启动：直接调注册表 API，绝不启动 reg.exe 子进程 ——
// 进程创建在杀软/管控环境可达秒级甚至永久挂起（设置页"加载不出来"元凶），
// Reg* API 直读直写是微秒级，且不占用命令线程。
const RUN_SUBKEY_W: windows::core::PCWSTR =
    windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE_W: windows::core::PCWSTR = windows::core::w!("Agkehub");

fn autostart_registry_enabled() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut size: u32 = 0;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY_W,
            RUN_VALUE_W,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
        .is_ok()
    }
}

fn autostart_registry_set(exe: &str) -> Result<(), String> {
    use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let mut data: Vec<u16> = exe.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = data.as_mut_slice();
    let byte_len = (bytes.len() * 2) as u32;
    let r = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY_W,
            RUN_VALUE_W,
            REG_SZ.0,
            Some(bytes.as_ptr() as *const core::ffi::c_void),
            byte_len,
        )
    };
    if r.is_ok() {
        Ok(())
    } else {
        Err(format!("写注册表失败：{r:?}（可能被安全软件拦截）"))
    }
}

fn autostart_registry_delete() -> Result<(), String> {
    use windows::Win32::System::Registry::{RegDeleteKeyValueW, HKEY_CURRENT_USER};
    let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_SUBKEY_W, RUN_VALUE_W) };
    // 值本不存在也视为成功
    if r.is_ok() || r.0 == 2 {
        Ok(())
    } else {
        Err(format!("删除注册表项失败：{r:?}"))
    }
}

/// 读取开机自启动状态
#[tauri::command]
pub fn autostart_get() -> AgResult<crate::models::ApiResponse<bool>> {
    Ok(crate::models::ApiResponse::ok(autostart_registry_enabled()))
}

/// 设置开机自启动（写/删 HKCU Run 注册表项）
#[tauri::command]
pub fn autostart_set(state: State<'_, AppState>, enabled: bool) -> AgResult<crate::models::ApiResponse<String>> {
    let exe = exe_path();
    if enabled {
        autostart_registry_set(&exe).map_err(AgError::internal)?;
    } else {
        autostart_registry_delete().map_err(AgError::internal)?;
    }
    logger::log_event(
        &state.services,
        "info",
        "settings",
        &format!("开机自启动已{}（exe：{}）", if enabled { "开启" } else { "关闭" }, exe),
        None,
        None,
    );
    Ok(crate::models::ApiResponse::ok(if enabled { "已开启开机自启动" } else { "已关闭开机自启动" }.to_string()))
}

/// 本地数据库备份
#[tauri::command]
pub fn database_backup(
    state: State<'_, AppState>,
    dest_path: String,
) -> AgResult<ApiResponse<String>> {
    if !dest_path.ends_with(".db") {
        return Err(AgError::validation("备份文件必须以 .db 结尾"));
    }
    state.services.db.backup_to(std::path::Path::new(&dest_path))?;
    logger::log_event(
        &state.services,
        "info",
        "security",
        &format!("数据库已备份至 {dest_path}"),
        None,
        None,
    );
    Ok(ApiResponse::ok(dest_path))
}
