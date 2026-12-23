//! 任务接口（对应规范 2.6）

use crate::commands::get_account;
use crate::error::{AgError, AgResult};
use crate::models::*;
use crate::state::AppState;
use serde::Serialize;
use tauri::State;

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct TaskPage {
    pub items: Vec<TaskRecord>,
    pub total: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct TaskCreated {
    pub task_ids: Vec<String>,
}

/// 创建批量任务。支持类型：
/// - credit_refresh：批量刷新积分
/// - checkin_batch：批量签到（supported 自动执行，manual_required 跳过等待人工确认）
/// - validate_accounts：批量校验授权状态
#[tauri::command]
pub fn task_create(
    state: State<'_, AppState>,
    task_type: String,
    account_ids: Option<Vec<String>>,
    platform_ids: Option<Vec<String>>,
) -> AgResult<ApiResponse<TaskCreated>> {
    let svc = &state.services;
    let mut filter = AccountFilter::default();
    filter.enabled = Some(true);
    let mut accounts = svc.db.list_accounts(&filter)?;
    if let Some(ids) = &account_ids {
        accounts.retain(|a| ids.contains(&a.id));
    }
    if let Some(pids) = &platform_ids {
        accounts.retain(|a| pids.contains(&a.platform_id));
    }

    let mut task_ids = Vec::new();
    match task_type.as_str() {
        "validate_accounts" => {
            for account in accounts {
                let adapter = state.registry.get(&account.platform_id)?;
                let acc = account.clone();
                let ad = adapter.clone();
                let fut = async move {
                    let status = ad.validate_auth(&acc.id).await?;
                    Ok(serde_json::json!({ "account_id": acc.id, "auth_status": status }))
                };
                let tid = svc.tasks.spawn(
                    &state.services,
                    "account_validate",
                    Some(account.platform_id.clone()),
                    Some(account.id.clone()),
                    serde_json::json!({ "account_id": account.id }),
                    fut,
                )?;
                task_ids.push(tid);
            }
        }
        "checkin_batch" => {
            for account in accounts {
                let adapter = state.registry.get(&account.platform_id)?;
                let caps = adapter.capabilities();
                if account.auth_status != AuthStatus::Authorized
                    || !caps.checkin_automation
                {
                    continue; // 由 checkin_prepare_batch 提示人工流程
                }
                let services = state.services.clone();
                let acc = account.clone();
                let ad = adapter.clone();
                let fut = async move {
                    let record = ad.execute_checkin(&acc.id).await?;
                    services.db.upsert_checkin_record(&record)?;
                    Ok(serde_json::to_value(&record)?)
                };
                let tid = svc.tasks.spawn(
                    &state.services,
                    "checkin",
                    Some(account.platform_id.clone()),
                    Some(account.id.clone()),
                    serde_json::json!({ "account_id": account.id }),
                    fut,
                )?;
                task_ids.push(tid);
            }
        }
        other => {
            return Err(AgError::validation(format!(
                "不支持的任务类型：{other}（credit_refresh 请使用 credit_refresh_all 接口）"
            )));
        }
    }
    Ok(ApiResponse::ok(TaskCreated { task_ids }))
}

#[tauri::command]
pub fn task_get(state: State<'_, AppState>, task_id: String) -> AgResult<ApiResponse<TaskRecord>> {
    let task = state
        .services
        .db
        .task_by_id(&task_id)?
        .ok_or_else(|| AgError::not_found("任务不存在"))?;
    Ok(ApiResponse::ok(task))
}

#[tauri::command]
pub fn task_list(
    state: State<'_, AppState>,
    status: Option<String>,
    task_type: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
) -> AgResult<ApiResponse<TaskPage>> {
    let (items, total) = state.services.db.list_tasks(
        status.as_deref(),
        task_type.as_deref(),
        page.unwrap_or(1).max(1),
        page_size.unwrap_or(30).clamp(1, 200),
    )?;
    Ok(ApiResponse::ok(TaskPage { items, total }))
}

#[tauri::command]
pub fn task_cancel(state: State<'_, AppState>, task_id: String) -> AgResult<ApiResponse<String>> {
    state.services.tasks.cancel(&state.services, &task_id)?;
    Ok(ApiResponse::ok("任务已取消".to_string()))
}

#[tauri::command]
pub fn task_retry(
    state: State<'_, AppState>,
    task_id: String,
) -> AgResult<ApiResponse<TaskCreated>> {
    let svc = &state.services;
    let task = svc
        .db
        .task_by_id(&task_id)?
        .ok_or_else(|| AgError::not_found("任务不存在"))?;
    if task.status != "failed" && task.status != "cancelled" {
        return Err(AgError::validation("仅失败或已取消的任务可以重试"));
    }
    let account_id = task
        .account_id
        .clone()
        .ok_or_else(|| AgError::validation("该任务没有关联账号，无法重试"))?;
    let account = get_account(svc, &account_id)?;
    let adapter = state.registry.get(&account.platform_id)?;

    let mut task_ids = Vec::new();
    match task.task_type.as_str() {
        "credit_refresh" => {
            let services = state.services.clone();
            let acc = account.clone();
            let ad = adapter.clone();
            let fut = async move {
                // 重新走完整刷新（含快照落库）
                let info = crate::commands::credit::refresh_one(&services, &acc, &ad).await?;
                Ok(serde_json::to_value(&info)?)
            };
            let tid = svc.tasks.spawn(
                &state.services,
                "credit_refresh",
                Some(account.platform_id.clone()),
                Some(account.id.clone()),
                serde_json::json!({ "account_id": account.id, "retried_from": task_id }),
                fut,
            )?;
            task_ids.push(tid);
        }
        "checkin" => {
            let caps = adapter.capabilities();
            if !caps.checkin_automation {
                return Err(AgError::unsupported(
                    &account.platform_id,
                    "自动签到",
                ));
            }
            let services = state.services.clone();
            let acc = account.clone();
            let ad = adapter.clone();
            let fut = async move {
                let record = ad.execute_checkin(&acc.id).await?;
                services.db.upsert_checkin_record(&record)?;
                Ok(serde_json::to_value(&record)?)
            };
            let tid = svc.tasks.spawn(
                &state.services,
                "checkin",
                Some(account.platform_id.clone()),
                Some(account.id.clone()),
                serde_json::json!({ "account_id": account.id, "retried_from": task_id }),
                fut,
            )?;
            task_ids.push(tid);
        }
        "account_validate" => {
            let services = state.services.clone();
            let acc = account.clone();
            let ad = adapter.clone();
            let fut = async move {
                let status = ad.validate_auth(&acc.id).await?;
                Ok(serde_json::json!({ "account_id": acc.id, "auth_status": status }))
            };
            let tid = svc.tasks.spawn(
                &state.services,
                "account_validate",
                Some(account.platform_id.clone()),
                Some(account.id.clone()),
                serde_json::json!({ "account_id": account.id, "retried_from": task_id }),
                fut,
            )?;
            task_ids.push(tid);
        }
        other => {
            return Err(AgError::validation(format!(
                "不支持重试的任务类型：{other}"
            )));
        }
    }
    Ok(ApiResponse::ok(TaskCreated { task_ids }))
}

#[tauri::command]
pub fn task_get_progress(
    state: State<'_, AppState>,
    task_id: String,
) -> AgResult<ApiResponse<serde_json::Value>> {
    let task = state
        .services
        .db
        .task_by_id(&task_id)?
        .ok_or_else(|| AgError::not_found("任务不存在"))?;
    Ok(ApiResponse::ok(serde_json::json!({
        "task_id": task.id,
        "status": task.status,
        "progress_done": task.progress_done,
        "progress_total": task.progress_total,
    })))
}

#[tauri::command]
pub fn task_get_logs(
    state: State<'_, AppState>,
    task_id: String,
) -> AgResult<ApiResponse<Vec<TaskLogEntry>>> {
    Ok(ApiResponse::ok(state.services.db.task_logs(&task_id)?))
}
