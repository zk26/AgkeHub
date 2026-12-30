//! 桌面余额小组件（原生 Win32 窗口，见 widget_native.rs）

use crate::error::AgResult;
use tauri::{AppHandle, Manager};

/// 切换小组件（命令与托盘菜单共用）
pub fn toggle_widget_impl(app: &AppHandle) -> AgResult<String> {
    crate::widget_native::toggle_widget_impl(app)
}

/// 切换小组件：不存在则创建，存在则销毁
#[tauri::command]
pub fn widget_toggle(app: AppHandle) -> AgResult<String> {
    toggle_widget_impl(&app)
}

#[tauri::command]
pub fn widget_status() -> AgResult<crate::models::ApiResponse<bool>> {
    Ok(crate::models::ApiResponse::ok(
        crate::widget_native::widget_visible(),
    ))
}

/// 从小组件打开主窗口
#[tauri::command]
pub fn widget_open_main(app: AppHandle) -> AgResult<String> {
    show_main(&app);
    Ok("已打开主窗口".to_string())
}

/// 切换余额气泡（设置页开关）
#[tauri::command]
pub fn tray_badge_toggle(app: AppHandle) -> AgResult<String> {
    crate::tray_badge::toggle_badge_impl(&app)
}

/// 徽章当前是否开启
#[tauri::command]
pub fn tray_badge_status() -> AgResult<crate::models::ApiResponse<bool>> {
    Ok(crate::models::ApiResponse::ok(crate::tray_badge::badge_enabled()))
}

/// 还原小组件默认大小（清除自定义尺寸并立即生效）
#[tauri::command]
pub fn widget_reset_size(state: tauri::State<'_, crate::state::AppState>) -> AgResult<String> {
    let _ = state
        .services
        .db
        .set_setting(crate::services::SET_WIDGET_SIZE, "");
    crate::widget_native::reset_size_impl();
    Ok("已还原默认大小".to_string())
}

// ============ 背景图编辑器预览数据（所见即所得） ============

/// 面板行数据（悬浮窗/气泡共用结构）
#[derive(Debug, serde::Serialize)]
pub struct PreviewRow {
    pub name: String,
    pub value: String,
    pub platform_id: String,
}

/// 悬浮窗 + 气泡面板当前真实渲染内容（与原生窗口同一数据源，预览 1:1）
#[derive(Debug, serde::Serialize)]
pub struct PanelPreviewData {
    pub widget_rows: Vec<PreviewRow>,
    pub widget_external: Vec<PreviewRow>,
    pub widget_updated: String,
    /// 小插件窗口逻辑尺寸（96dpi）：mock 按此宽高建模，缩放到预览框即一模一样
    pub widget_w: i32,
    pub widget_h: i32,
    pub bubble_rows: Vec<PreviewRow>,
    pub bubble_active_name: String,
    pub bubble_active_pct: i64,
    pub bubble_available: String,
    pub bubble_used: String,
    pub bubble_used_pct: i64,
    pub bubble_checked_text: String,
    pub bubble_checked_pct: i64,
    pub bubble_updated: String,
    /// 气泡配色是否跟随应用主题（bubble.theme_follow）
    pub bubble_theme_follow: bool,
    /// 当前主题 id（跟随模式下预览取该调色板）
    pub theme_id: String,
    /// 面板排序模式（panel.sort）：custom / asc / desc（排序图标三态）
    pub panel_sort: String,
    /// 小插件是否置顶（决定底部按钮显示“取消置顶”/“置顶”）
    pub widget_topmost: bool,
}

/// 悬浮窗行组装（对齐 widget_native::reload，避免窗口线程额外查询）
fn collect_widget_rows(
    svc: &crate::services::Services,
) -> (Vec<PreviewRow>, Vec<PreviewRow>) {
    let sort_mode = svc
        .db
        .get_setting(crate::services::SET_PANEL_SORT)
        .unwrap_or_default();
    let mut rows: Vec<(f64, PreviewRow)> = Vec::new();
    let mut filter = crate::models::AccountFilter::default();
    filter.enabled = Some(true);
    if let Ok(accounts) = svc.db.list_accounts(&filter) {
        for a in accounts {
            if !a.widget_visible {
                continue;
            }
            let (num, val) = match svc.db.credit_by_account(&a.id) {
                Ok(Some(c)) => {
                    let avail = c.available_credits.unwrap_or(0.0);
                    (avail, crate::widget_native::format_num(avail, &c.unit))
                }
                _ => (0.0, "0".to_string()),
            };
            rows.push((
                num,
                PreviewRow {
                    name: a.account_name,
                    value: val,
                    platform_id: a.platform_id,
                },
            ));
        }
    }
    let mut external: Vec<(f64, PreviewRow)> = Vec::new();
    if let Ok(entries) = svc.db.external_entries_with_balance() {
        for (e, bal, _at) in entries {
            if e.enabled {
                let b = bal.unwrap_or(0.0);
                external.push((
                    b,
                    PreviewRow {
                        name: e.name,
                        value: crate::widget_native::format_num(b, &e.currency),
                        platform_id: String::new(),
                    },
                ));
            }
        }
    }
    // 与 widget_native::reload 同一排序规则（panel.sort 三态）
    crate::services::sort_by_value(&mut rows, &sort_mode, |t| t.0);
    crate::services::sort_by_value(&mut external, &sort_mode, |t| t.0);
    (
        rows.into_iter().map(|(_, r)| r).collect(),
        external.into_iter().map(|(_, r)| r).collect(),
    )
}

/// 余额气泡行组装（对齐 tray_badge::reload / balance_text / paint_panel 卡片）
#[allow(clippy::too_many_lines)]
fn collect_bubble_data(
    svc: &crate::services::Services,
) -> (
    Vec<PreviewRow>,
    String,
    i64,
    String,
    String,
    i64,
    String,
    i64,
    String,
) {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mut accounts = svc.db.badge_accounts(&today).unwrap_or_default();
    // 与 tray_badge::reload 同一排序规则（panel.sort 三态）
    let sort_mode = svc
        .db
        .get_setting(crate::services::SET_PANEL_SORT)
        .unwrap_or_default();
    crate::services::sort_by_value(&mut accounts, &sort_mode, |a| a.available.unwrap_or(0.0));
    // 活跃账号选取：变化最大者优先（>0.01 时写入 ACTIVE_KEY），否则读设置，兜底第一行
    let mut deltas: Vec<(String, f64)> = Vec::new();
    for a in &accounts {
        if let (Some(n), Some(p)) = (a.latest, a.previous) {
            deltas.push((a.id.clone(), (n - p).abs()));
        }
    }
    deltas.sort_by(|x, y| y.1.total_cmp(&x.1));
    let active_id = deltas
        .first()
        .filter(|(_, d)| *d > 0.01)
        .map(|(id, _)| id.clone())
        .or_else(|| svc.db.get_setting("tray_badge.active_account"))
        .filter(|id| accounts.iter().any(|a| &a.id == id))
        .or_else(|| accounts.first().map(|a| a.id.clone()))
        .unwrap_or_default();
    let rows: Vec<PreviewRow> = accounts
        .iter()
        .map(|a| {
            let v = a.available.unwrap_or(0.0);
            let s = if v.abs() >= 10000.0 {
                format!("{:.1}k", v / 1000.0)
            } else if v.fract() == 0.0 {
                format!("{}", v as i64)
            } else {
                format!("{:.2}", v)
            };
            let value = match a.unit.as_str() {
                "CNY" => format!("¥{s}"),
                "USD" => format!("${s}"),
                _ => s,
            };
            PreviewRow {
                name: a.name.clone(),
                value,
                platform_id: a.platform_id.clone(),
            }
        })
        .collect();
    let active = accounts.iter().find(|a| a.id == active_id);
    let pct = match active.and_then(|r| r.available.zip(r.total)) {
        Some((a, t)) if t > 0.0 => ((a / t).clamp(0.0, 1.0) * 100.0).round() as i64,
        _ => 0,
    };
    let available = active
        .map(|r| {
            r.available
                .map(|v| crate::widget_native::format_num(v, &r.unit))
                .unwrap_or_else(|| "-".into())
        })
        .unwrap_or_else(|| "-".into());
    let used = active.and_then(|r| r.total.zip(r.available)).map(|(t, a)| (t - a).max(0.0));
    let used_text = used
        .map(|v| {
            crate::widget_native::format_num(v, active.map(|r| r.unit.as_str()).unwrap_or("credits"))
        })
        .unwrap_or_else(|| "-".into());
    let used_pct = used
        .and_then(|_| active.and_then(|r| r.total).filter(|t| *t > 0.0))
        .map(|t| ((used.unwrap_or(0.0) / t).clamp(0.0, 1.0) * 100.0) as i64)
        .unwrap_or(0);
    let (checked_text, checked_pct) = match active.map(|r| r.checked) {
        Some(Some(true)) => ("✓ 已签".to_string(), 100),
        Some(Some(false)) => ("未签".to_string(), 0),
        Some(None) => ("不支持".to_string(), 0),
        None => ("-".to_string(), 0),
    };
    let updated = svc
        .db
        .get_setting("tray_badge.last_refresh")
        .unwrap_or_else(|| "--:--".to_string());
    let name = active
        .map(|r| r.name.clone())
        .unwrap_or_else(|| "暂无账号".to_string());
    (
        rows,
        name,
        pct,
        available,
        used_text,
        used_pct,
        checked_text,
        checked_pct,
        updated,
    )
}

/// 背景图编辑器预览数据：悬浮窗/气泡面板的真实数据源（预览与实际一模一样）
#[tauri::command]
pub fn panel_preview_data(
    state: tauri::State<'_, crate::state::AppState>,
) -> AgResult<crate::models::ApiResponse<PanelPreviewData>> {
    let svc = &state.services;
    let (widget_rows, widget_external) = collect_widget_rows(svc);
    let (
        bubble_rows,
        bubble_active_name,
        bubble_active_pct,
        bubble_available,
        bubble_used,
        bubble_used_pct,
        bubble_checked_text,
        bubble_checked_pct,
        bubble_updated,
    ) = collect_bubble_data(svc);
    let bubble_theme_follow = svc
        .db
        .get_setting(crate::services::SET_BUBBLE_THEME_FOLLOW)
        .map(|v| v == "1")
        .unwrap_or(false);
    let theme_id = svc
        .db
        .get_setting("widget.theme")
        .unwrap_or_else(|| "deep".to_string());
    // 更新时间读 widget_native 持久化的同一键，预览与实际完全一致
    let widget_updated = svc
        .db
        .get_setting("widget.last_refresh")
        .unwrap_or_else(|| "--:--:--".to_string());
    let size = svc
        .db
        .get_setting(crate::services::SET_WIDGET_SIZE)
        .unwrap_or_default();
    let (widget_w, widget_h) =
        crate::widget_native::logical_size_from(widget_rows.len(), widget_external.len(), &size);
    let panel_sort = svc
        .db
        .get_setting(crate::services::SET_PANEL_SORT)
        .unwrap_or_else(|| "custom".to_string());
    // 与 widget_native 同一读法：widget.topmost "0" = 不置顶，缺省置顶
    let widget_topmost = svc
        .db
        .get_setting("widget.topmost")
        .map(|s| s != "0")
        .unwrap_or(true);
    Ok(crate::models::ApiResponse::ok(PanelPreviewData {
        widget_rows,
        widget_external,
        widget_updated,
        widget_w,
        widget_h,
        bubble_rows,
        bubble_active_name,
        bubble_active_pct,
        bubble_available,
        bubble_used,
        bubble_used_pct,
        bubble_checked_text,
        bubble_checked_pct,
        bubble_updated,
        bubble_theme_follow,
        theme_id,
        panel_sort,
        widget_topmost,
    }))
}

/// 显示并聚焦主窗口（托盘共用）
pub fn show_main(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
}
