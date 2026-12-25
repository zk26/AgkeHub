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

/// 显示并聚焦主窗口（托盘共用）
pub fn show_main(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
}
