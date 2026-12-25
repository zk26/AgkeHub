//! 定时任务（任务中心）：定时签到 / 定时积分刷新 / 定时校验

use crate::adapters::Registry;
use crate::error::{AgError, AgResult};
use crate::models::*;
use crate::services::Services;
use crate::state::AppState;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

/// 调度扫描间隔
const SCAN_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ScheduledTaskList {
    pub items: Vec<ScheduledTask>,
}

/// 校验并补全 next_run_at
fn normalize(t: &mut ScheduledTask) -> AgResult<()> {
    match t.schedule_kind.as_str() {
        "daily" => {
            let time = t
                .schedule_time
                .clone()
                .unwrap_or_else(|| "09:00".to_string());
            let parts: Vec<&str> = time.split(':').collect();
            if parts.len() != 2
                || parts[0].parse::<u32>().map(|h| h > 23).unwrap_or(true)
                || parts[1].parse::<u32>().map(|m| m > 59).unwrap_or(true)
            {
                return Err(AgError::validation("每天执行时间格式应为 HH:MM"));
            }
            t.schedule_time = Some(time);
            t.interval_minutes = None;
        }
        "interval" => {
            let mins = t.interval_minutes.unwrap_or(60).max(5);
            t.interval_minutes = Some(mins);
            t.schedule_time = None;
        }
        other => {
            return Err(AgError::validation(format!(
                "不支持的调度类型：{other}（daily / interval）"
            )));
        }
    }
    if !matches!(
        t.task_type.as_str(),
        "checkin" | "credit_refresh" | "validate_accounts"
    ) {
        return Err(AgError::validation(format!(
            "不支持的定时任务类型：{}",
            t.task_type
        )));
    }
    t.next_run_at = Some(next_run_at(t));
    Ok(())
}

/// 计算下次执行时间（RFC3339 本地）
fn next_run_at(t: &ScheduledTask) -> String {
    let now = chrono::Local::now();
    match t.schedule_kind.as_str() {
        "interval" => {
            let mins = t.interval_minutes.unwrap_or(60).max(5);
            (now + chrono::Duration::minutes(mins)).to_rfc3339()
        }
        _ => {
            let time = t.schedule_time.as_deref().unwrap_or("09:00");
            let (h, m) = time
                .split_once(':')
                .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
                .unwrap_or((9, 0));
            let today = now.date_naive();
            let mut next = today
                .and_hms_opt(h, m, 0)
                .and_then(|naive| naive.and_local_timezone(chrono::Local).single())
                .unwrap_or(now);
            if next <= now {
                next = next + chrono::Duration::days(1);
            }
            next.to_rfc3339()
        }
    }
}

/// 是否到点
fn is_due(t: &ScheduledTask) -> bool {
    if !t.enabled {
        return false;
    }
    match &t.next_run_at {
        Some(s) => chrono::DateTime::parse_from_rfc3339(s)
            .map(|dt| dt.with_timezone(&chrono::Local) <= chrono::Local::now())
            .unwrap_or(true),
        None => true,
    }
}

#[tauri::command]
pub fn scheduled_task_list(state: State<'_, AppState>) -> AgResult<ApiResponse<ScheduledTaskList>> {
    Ok(ApiResponse::ok(ScheduledTaskList {
        items: state.services.db.list_scheduled_tasks()?,
    }))
}

#[tauri::command]
pub fn scheduled_task_save(
    state: State<'_, AppState>,
    id: Option<String>,
    name: String,
    task_type: String,
    schedule_kind: String,
    schedule_time: Option<String>,
    interval_minutes: Option<i64>,
    account_ids: Option<Vec<String>>,
    platform_ids: Option<Vec<String>>,
    enabled: Option<bool>,
) -> AgResult<ApiResponse<ScheduledTask>> {
    if name.trim().is_empty() {
        return Err(AgError::validation("任务名称不能为空"));
    }
    let now = now_rfc3339();
    let mut t = ScheduledTask {
        id: id.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        name: name.trim().to_string(),
        task_type,
        schedule_kind,
        schedule_time,
        interval_minutes,
        account_ids: account_ids.filter(|v| !v.is_empty()).map(|v| {
            serde_json::to_string(&v).unwrap_or_else(|_| "[]".into())
        }),
        platform_ids: platform_ids.filter(|v| !v.is_empty()).map(|v| {
            serde_json::to_string(&v).unwrap_or_else(|_| "[]".into())
        }),
        enabled: enabled.unwrap_or(true),
        last_run_at: None,
        next_run_at: None,
        last_result: None,
        created_at: now.clone(),
        updated_at: now,
    };
    if let Some(id) = &id {
        if let Some(old) = state.services.db.scheduled_task_by_id(id)? {
            t.created_at = old.created_at;
            t.last_run_at = old.last_run_at;
            t.last_result = old.last_result;
        }
    }
    normalize(&mut t)?;
    state.services.db.upsert_scheduled_task(&t)?;
    Ok(ApiResponse::ok(t))
}

#[tauri::command]
pub fn scheduled_task_delete(
    state: State<'_, AppState>,
    id: String,
) -> AgResult<ApiResponse<String>> {
    state.services.db.delete_scheduled_task(&id)?;
    Ok(ApiResponse::ok("已删除".to_string()))
}

#[tauri::command]
pub fn scheduled_task_toggle(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> AgResult<ApiResponse<ScheduledTask>> {
    let mut t = state
        .services
        .db
        .scheduled_task_by_id(&id)?
        .ok_or_else(|| AgError::not_found("定时任务不存在"))?;
    t.enabled = enabled;
    t.updated_at = now_rfc3339();
    if enabled {
        t.next_run_at = Some(next_run_at(&t));
    }
    state.services.db.upsert_scheduled_task(&t)?;
    Ok(ApiResponse::ok(t))
}

/// 立即执行一次（不改变下次调度）
#[tauri::command]
pub async fn scheduled_task_run_now(
    state: State<'_, AppState>,
    id: String,
) -> AgResult<ApiResponse<String>> {
    let t = state
        .services
        .db
        .scheduled_task_by_id(&id)?
        .ok_or_else(|| AgError::not_found("定时任务不存在"))?;
    spawn_scheduled_run(&state.services, &state.registry, &t).await;
    Ok(ApiResponse::ok("已触发执行".to_string()))
}

/// 执行一个定时任务（按类型走现有批量链路）
async fn spawn_scheduled_run(services: &Arc<Services>, registry: &Registry, t: &ScheduledTask) {
    let mut filter = AccountFilter::default();
    filter.enabled = Some(true);
    let Ok(mut accounts) = services.db.list_accounts(&filter) else {
        return;
    };
    if let Some(raw) = &t.account_ids {
        if let Ok(ids) = serde_json::from_str::<Vec<String>>(raw) {
            if !ids.is_empty() {
                accounts.retain(|a| ids.contains(&a.id));
            }
        }
    }
    if let Some(raw) = &t.platform_ids {
        if let Ok(pids) = serde_json::from_str::<Vec<String>>(raw) {
            if !pids.is_empty() {
                accounts.retain(|a| pids.contains(&a.platform_id));
            }
        }
    }
    let summary = match t.task_type.as_str() {
        "checkin" => {
            let mut ok = 0;
            let mut fail = 0;
            for account in &accounts {
                let Ok(adapter) = registry.get(&account.platform_id) else {
                    fail += 1;
                    continue;
                };
                if !adapter.capabilities().checkin_automation {
                    continue;
                }
                match adapter.execute_checkin(&account.id).await {
                    Ok(record) => {
                        let _ = services.db.upsert_checkin_record(&record);
                        ok += 1;
                    }
                    Err(_) => fail += 1,
                }
            }
            format!("定时签到完成：成功 {ok}，失败 {fail}")
        }
        "credit_refresh" => {
            let result =
                crate::commands::credit::run_batch_refresh(services, registry, accounts, None)
                    .await;
            match result {
                Ok(resp) => {
                    let ok = resp.data.iter().filter(|i| i.ok).count();
                    format!("定时积分刷新完成：成功 {ok}/{}", resp.data.len())
                }
                Err(e) => format!("定时积分刷新失败：{}", e.message),
            }
        }
        "validate_accounts" => {
            let mut ok = 0;
            let mut fail = 0;
            for account in &accounts {
                let Ok(adapter) = registry.get(&account.platform_id) else {
                    fail += 1;
                    continue;
                };
                // validate_auth 内部会写回 auth_status
                match adapter.validate_auth(&account.id).await {
                    Ok(_) => ok += 1,
                    Err(_) => fail += 1,
                }
            }
            format!("定时校验完成：成功 {ok}，失败 {fail}")
        }
        other => format!("未知任务类型：{other}"),
    };
    // 回写执行结果与下次调度
    if let Ok(Some(mut row)) = services.db.scheduled_task_by_id(&t.id) {
        row.last_run_at = Some(now_rfc3339());
        row.last_result = Some(summary.clone());
        row.next_run_at = Some(next_run_at(&row));
        row.updated_at = now_rfc3339();
        let _ = services.db.upsert_scheduled_task(&row);
    }
    services.emit(
        "scheduled_task_ran",
        &serde_json::json!({ "id": t.id, "result": summary }),
    );
}

/// 启动定时任务调度循环（应用启动时调用一次）
pub fn spawn_scheduler_loop(services: Arc<Services>, registry: Arc<Registry>) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(SCAN_INTERVAL).await;
            let Ok(tasks) = services.db.list_scheduled_tasks() else {
                continue;
            };
            for t in tasks {
                if is_due(&t) {
                    spawn_scheduled_run(&services, registry.as_ref(), &t).await;
                }
            }
        }
    });
}
