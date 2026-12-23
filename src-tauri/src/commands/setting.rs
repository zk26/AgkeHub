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
}

#[tauri::command]
pub fn settings_get_all(state: State<'_, AppState>) -> AgResult<ApiResponse<SettingsOverview>> {
    let settings = state.services.db.all_settings()?;
    let mut platform_configs = Vec::new();
    for adapter in state.registry.list() {
        let info = adapter.info();
        platform_configs.push(PlatformConfigStatus {
            platform_id: info.platform_id,
            ready: adapter.config_ready(),
            message: if adapter.config_ready() {
                String::new()
            } else {
                adapter.config_missing_message()
            },
        });
    }
    Ok(ApiResponse::ok(SettingsOverview {
        settings,
        platform_configs,
    }))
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
    // 托盘悬浮提示开关立即生效
    if key == crate::services::SET_TRAY_SUMMARY {
        crate::commands::widget::update_tray_summary(&state.services);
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
