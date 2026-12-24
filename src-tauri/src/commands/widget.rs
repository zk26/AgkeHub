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

/// 切换任务栏余额徽章（设置页开关）
#[tauri::command]
pub fn tray_badge_toggle(app: AppHandle) -> AgResult<String> {
    crate::tray_badge::toggle_badge_impl(&app)
}

/// 徽章当前是否开启
#[tauri::command]
pub fn tray_badge_status() -> AgResult<crate::models::ApiResponse<bool>> {
    Ok(crate::models::ApiResponse::ok(crate::tray_badge::badge_enabled()))
}

/// 显示并聚焦主窗口（托盘共用）
pub fn show_main(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
}

/// 托盘悬浮提示：各账号余额概览（开关 app.tray_summary，默认开）
pub fn update_tray_summary(svc: &std::sync::Arc<crate::services::Services>) {
    use crate::models::AccountFilter;
    let app = match svc.app.lock().unwrap_or_else(|p| p.into_inner()).clone() {
        Some(a) => a,
        None => return,
    };
    let enabled = svc
        .db
        .get_setting("app.tray_summary")
        .map(|s| s != "0")
        .unwrap_or(true);
    let tip = if enabled {
        let mut f = AccountFilter::default();
        f.enabled = Some(true);
        let mut parts: Vec<String> = Vec::new();
        if let Ok(accounts) = svc.db.list_accounts(&f) {
            for a in accounts {
                if let Ok(Some(c)) = svc.db.credit_by_account(&a.id) {
                    if let Some(avail) = c.available_credits {
                        parts.push(format!(
                            "{} {}",
                            a.account_name,
                            crate::widget_native::format_num(avail, &c.unit)
                        ));
                    }
                }
            }
        }
        if parts.is_empty() {
            "Agkehub — 暂无余额数据，刷新积分后显示概览".to_string()
        } else {
            // Windows 托盘提示上限 128 字符，超长截断
            let mut s = format!("AgkeHub：{}", parts.join(" | "));
            if s.chars().count() > 118 {
                s = s.chars().take(116).collect::<String>() + "…";
            }
            s
        }
    } else {
        "Agkehub — 多平台 AI 账号管理中心".to_string()
    };
    if let Some(tray) = app.tray_by_id("main-tray") {
        let _ = tray.set_tooltip(Some(tip));
    }
}
