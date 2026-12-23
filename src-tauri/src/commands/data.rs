//! 数据目录管理：路径查询与打开（持久化 / 迁移说明见设置页）

use crate::error::{AgResult, AgError};
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

/// 数据目录：Roaming\AgkeHub（与 lib.rs 启动逻辑保持一致）
pub fn data_dir(app: &AppHandle) -> AgResult<std::path::PathBuf> {
    let old = app
        .path()
        .app_data_dir()
        .map_err(|e| AgError::internal(format!("获取应用数据目录失败：{e}")))?;
    let dir = old
        .parent()
        .map(|p| p.join("AgkeHub"))
        .unwrap_or_else(|| old.clone());
    Ok(dir)
}

#[tauri::command]
pub fn data_dir_path(app: AppHandle) -> AgResult<crate::models::ApiResponse<String>> {
    Ok(crate::models::ApiResponse::ok(
        data_dir(&app)?.display().to_string(),
    ))
}

/// 在系统文件管理器中打开数据目录
#[tauri::command]
pub fn data_dir_open(app: AppHandle) -> AgResult<crate::models::ApiResponse<String>> {
    let dir = data_dir(&app)?;
    std::fs::create_dir_all(&dir)?;
    app.opener()
        .open_path(dir.display().to_string(), None::<&str>)
        .map_err(|e| AgError::internal(format!("打开数据目录失败：{e}")))?;
    Ok(crate::models::ApiResponse::ok(dir.display().to_string()))
}
