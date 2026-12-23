//! 日志接口（对应规范 2.7）

use crate::error::{AgError, AgResult};
use crate::models::{ApiResponse, LogEntry};
use crate::state::AppState;
use serde::Serialize;
use tauri::State;

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct LogPage {
    pub items: Vec<LogEntry>,
    pub total: i64,
}

#[tauri::command]
pub fn log_list(
    state: State<'_, AppState>,
    level: Option<String>,
    category: Option<String>,
    keyword: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
) -> AgResult<ApiResponse<LogPage>> {
    let (items, total) = state.services.db.list_logs(
        level.as_deref(),
        category.as_deref(),
        keyword.as_deref(),
        page.unwrap_or(1).max(1),
        page_size.unwrap_or(50).clamp(1, 500),
    )?;
    Ok(ApiResponse::ok(LogPage { items, total }))
}

#[tauri::command]
pub fn log_get(state: State<'_, AppState>, log_id: i64) -> AgResult<ApiResponse<LogEntry>> {
    // 简化实现：在首页范围内查找（日志量有限）
    let (items, _) = state.services.db.list_logs(None, None, None, 1, 500)?;
    let entry = items
        .into_iter()
        .find(|l| l.id == log_id)
        .ok_or_else(|| AgError::not_found("日志条目不存在"))?;
    Ok(ApiResponse::ok(entry))
}

#[tauri::command]
pub fn log_clear(state: State<'_, AppState>) -> AgResult<ApiResponse<usize>> {
    let n = state.services.db.clear_logs()?;
    Ok(ApiResponse::ok(n))
}

/// 导出日志到本地文件（路径由前端文件对话框提供）
#[tauri::command]
pub fn log_export(
    state: State<'_, AppState>,
    dest_path: String,
) -> AgResult<ApiResponse<usize>> {
    let (items, _) = state.services.db.list_logs(None, None, None, 1, 100_000)?;
    let json = serde_json::to_string_pretty(&items)?;
    std::fs::write(&dest_path, json)?;
    crate::services::logger::log_event(
        &state.services,
        "info",
        "log",
        &format!("日志已导出至 {dest_path}（{n} 条）", n = items.len()),
        None,
        None,
    );
    Ok(ApiResponse::ok(items.len()))
}
