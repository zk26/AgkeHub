//! 签到接口（对应规范 2.5）

use crate::adapters::{PlatformAdapter, Registry};
use crate::commands::get_account;
use crate::error::{AgError, AgResult};
use crate::models::*;
use crate::services::{logger, Services};
use crate::state::AppState;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CheckinTaskStart {
    pub task_id: String,
}

// ============ 每日自动签到 ============

/// 自动签到开关设置键（"0" = 关闭，缺省开启）
const SET_AUTO_CHECKIN: &str = "checkin.auto_enabled";
/// 首轮延迟（启动补签）
const FIRST_ROUND_DELAY: Duration = Duration::from_secs(20);
/// 两轮之间的间隔
const ROUND_INTERVAL: Duration = Duration::from_secs(1800);

/// 启动自动签到后台循环：启动补签 + 每 30 分钟检查一轮
pub fn spawn_auto_checkin_loop(services: Arc<Services>, registry: Arc<Registry>) {
    tauri::async_runtime::spawn(async move {
        let mut first = true;
        loop {
            let wait = if first {
                first = false;
                FIRST_ROUND_DELAY
            } else {
                ROUND_INTERVAL
            };
            tokio::time::sleep(wait).await;
            run_auto_checkin_round(&services, &registry).await;
        }
    });
}

/// 执行一轮自动签到：对所有已授权且支持自动签到的账号，当天无成功记录则执行签到
async fn run_auto_checkin_round(services: &Services, registry: &Registry) {
    // 设置开关：checkin.auto_enabled = "0" 时关闭
    if services
        .db
        .get_setting(SET_AUTO_CHECKIN)
        .map(|s| s == "0")
        .unwrap_or(false)
    {
        return;
    }
    let mut filter = AccountFilter::default();
    filter.enabled = Some(true);
    let Ok(accounts) = services.db.list_accounts(&filter) else {
        return;
    };
    let today = today_date();
    let mut changed = false;
    for account in accounts {
        // 无凭证的未授权账号跳过；已绑定 Token 的账号即使未标记授权也参与自动签到
        if account.auth_status != AuthStatus::Authorized
            && services.creds.load_token(&account.id).ok().flatten().is_none()
        {
            continue;
        }
        let Ok(adapter) = registry.get(&account.platform_id) else {
            continue;
        };
        if !adapter.capabilities().checkin_automation {
            continue;
        }
        // 当天已有结论性记录（成功/跳过/人工确认）则不再签
        match services.db.checkin_record(&account.id, &today) {
            Ok(Some(r)) if r.status == "success" || r.status == "skipped" => continue,
            _ => {}
        }
        // 失败的账号不重试已失败的那天（避免风控反复触发），仅记日志
        match services.db.checkin_record(&account.id, &today) {
            Ok(Some(r)) if r.status == "failed" => continue,
            _ => {}
        }
        match crate::adapters::call_with_refresh(adapter.as_ref(), &account.id, || {
            adapter.execute_checkin(&account.id)
        })
        .await
        {
            Ok(record) => {
                let msg = match &record.reward {
                    Some(rw) => format!("奖励：{rw}"),
                    None => "无奖励数据".to_string(),
                };
                // skipped（无可领活动/账号不适用等）是正常态，不当作签到成功
                let (level, label) = if record.status == "skipped" {
                    ("info", "自动签到跳过")
                } else {
                    ("info", "自动签到成功")
                };
                logger::log_event(
                    services,
                    level,
                    "checkin",
                    &format!("{label}（{}）：{}", account.account_name, msg),
                    Some(&account.platform_id),
                    Some(&account.id),
                );
                if let Err(e) = services.db.upsert_checkin_record(&record) {
                    logger::log_event(
                        services,
                        "warn",
                        "checkin",
                        &format!("自动签到记录写入失败：{}", e.message),
                        Some(&account.platform_id),
                        Some(&account.id),
                    );
                }
                changed = true;
            }
            Err(e) => {
                logger::log_event(
                    services,
                    "warn",
                    "checkin",
                    &format!("自动签到失败（{}）：{}", account.account_name, e.message),
                    Some(&account.platform_id),
                    Some(&account.id),
                );
                // 写入失败记录，当天不再重试
                let record = CheckinRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    account_id: account.id.clone(),
                    platform_id: account.platform_id.clone(),
                    checkin_date: today.clone(),
                    status: "failed".to_string(),
                    reward: None,
                    operation_type: CHECKIN_OP_API.to_string(),
                    verified: false,
                    source: "auto_scheduler".to_string(),
                    created_at: now_rfc3339(),
                };
                let _ = services.db.upsert_checkin_record(&record);
                changed = true;
            }
        }
    }
    // 有记录变化时通知前端刷新（仪表盘"今日已签到"、签到页徽章）
    if changed {
        services.emit("checkin://updated", &serde_json::Value::Null);
    }
}

/// 组装签到状态：优先查询平台真实状态，失败时回退本地记录
async fn status_of(
    svc: &Services,
    adapter: &dyn PlatformAdapter,
    account: &Account,
) -> AgResult<CheckinStatusInfo> {
    let today = today_date();
    // 平台声明了 checkin_status 能力 → 查询真实签到状态（未标记授权但已绑 Token 的账号同样可查）
    if adapter.capabilities().checkin_status
        && (account.auth_status == AuthStatus::Authorized
            || svc.creds.load_token(&account.id).ok().flatten().is_some())
    {
        let status = crate::adapters::call_with_refresh(adapter, &account.id, || {
            adapter.get_checkin_status(&account.id)
        })
        .await;
        if let Ok(info) = status {
            return Ok(info);
        }
    }
    let record = svc.db.checkin_record(&account.id, &today)?;
    let status = match &record {
        Some(r) if r.status == "success" => "checked_in".to_string(),
        Some(r) if r.status == "failed" => "failed".to_string(),
        Some(r) if r.status == "skipped" => "skipped".to_string(),
        _ => {
            if adapter.capabilities().checkin_automation {
                "not_checked_in".to_string()
            } else if adapter.capabilities().manual_checkin {
                "manual_required".to_string()
            } else {
                "unknown".to_string()
            }
        }
    };
    Ok(CheckinStatusInfo {
        account_id: account.id.clone(),
        platform_id: account.platform_id.clone(),
        checkin_date: today,
        status,
    })
}

#[tauri::command]
pub async fn checkin_get_status(
    state: State<'_, AppState>,
    account_id: String,
) -> AgResult<ApiResponse<CheckinStatusInfo>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;
    let adapter = state.registry.get(&account.platform_id)?;
    Ok(ApiResponse::ok(status_of(&svc, adapter.as_ref(), &account).await?))
}

#[tauri::command]
pub async fn checkin_get_all_status(
    state: State<'_, AppState>,
) -> AgResult<ApiResponse<Vec<CheckinStatusInfo>>> {
    let svc = state.services.clone();
    let mut filter = AccountFilter::default();
    filter.enabled = Some(true);
    let accounts = svc.db.list_accounts(&filter)?;

    // 全部账号并发查询（此前为逐个串行 await，账号越多越慢）；
    // 单账号查询失败只回退本地记录，不影响整体加载。
    let mut handles = Vec::with_capacity(accounts.len());
    for account in accounts {
        let svc = svc.clone();
        let registry = &state.registry;
        let adapter = registry.get(&account.platform_id).ok();
        handles.push(tokio::spawn(async move {
            let account = account;
            let adapter = match adapter {
                Some(a) => a,
                None => {
                    return Ok(CheckinStatusInfo {
                        account_id: account.id.clone(),
                        platform_id: account.platform_id.clone(),
                        checkin_date: today_date(),
                        status: "unknown".to_string(),
                    });
                }
            };
            status_of(&svc, adapter.as_ref(), &account).await
        }));
    }
    let mut out = Vec::new();
    for handle in handles {
        match handle.await {
            Ok(Ok(info)) => out.push(info),
            // JoinError 或业务错误：跳过该账号，不让整页加载失败
            _ => continue,
        }
    }
    Ok(ApiResponse::ok(out))
}

/// 准备批量签到任务：分类 supported / manual_required / unsupported / unauthorized
#[tauri::command]
pub fn checkin_prepare_batch(
    state: State<'_, AppState>,
    account_ids: Option<Vec<String>>,
    platform_ids: Option<Vec<String>>,
) -> AgResult<ApiResponse<CheckinPrepareResult>> {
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

    let mut items = Vec::new();
    for account in accounts {
        let mode = if account.auth_status != AuthStatus::Authorized {
            "unauthorized"
        } else {
            let adapter = state.registry.get(&account.platform_id)?;
            let caps = adapter.capabilities();
            if caps.checkin_automation {
                "supported"
            } else if caps.manual_checkin {
                "manual_required"
            } else {
                "unsupported"
            }
        };
        items.push(CheckinPrepareItem {
            account_id: account.id.clone(),
            platform_id: account.platform_id.clone(),
            account_name: account.account_name.clone(),
            mode: mode.to_string(),
            reason: match mode {
                "unauthorized" => Some("账号尚未完成授权".to_string()),
                "manual_required" => Some("平台无签到 API，请在官方客户端手动签到后回来确认".to_string()),
                "unsupported" => Some("平台未声明签到能力".to_string()),
                _ => None,
            },
        });
    }

    let result = CheckinPrepareResult {
        supported: items.iter().filter(|i| i.mode == "supported").count(),
        manual_required: items.iter().filter(|i| i.mode == "manual_required").count(),
        unsupported: items.iter().filter(|i| i.mode == "unsupported").count(),
        unauthorized: items.iter().filter(|i| i.mode == "unauthorized").count(),
        items,
    };
    Ok(ApiResponse::ok(result))
}

/// 执行自动签到（后端再次校验 checkin_automation 能力声明）
#[tauri::command]
pub async fn checkin_execute(
    state: State<'_, AppState>,
    account_id: String,
) -> AgResult<ApiResponse<CheckinTaskStart>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;
    let adapter = state.registry.get(&account.platform_id)?;
    let caps = adapter.capabilities();
    // 未标记授权但本机已绑定凭证（桌面导入/粘贴 Token）的账号同样放行直签：
    // 签到不依赖"最近在本机登录过"，过期凭证由 call_with_refresh 自动续期。
    if account.auth_status != AuthStatus::Authorized
        && svc.creds.load_token(&account_id)?.is_none()
    {
        return Err(AgError::auth_required(&account_id));
    }
    if !caps.checkin_automation {
        return Err(AgError::unsupported(
            &account.platform_id,
            "自动签到（平台未声明 checkinAutomationAllowed）",
        )
        .with_account(&account_id));
    }

    let services = Arc::clone(&svc);
    let acc = account.clone();
    let ad = Arc::clone(&adapter);
    let fut = async move {
        let record = crate::adapters::call_with_refresh(ad.as_ref(), &acc.id, || {
            ad.execute_checkin(&acc.id)
        })
        .await?;
        services.db.upsert_checkin_record(&record)?;
        // 任务落库后通知前端刷新（仪表盘"今日已签到"、签到页徽章）
        services.emit("checkin://updated", &serde_json::Value::Null);
        Ok(serde_json::to_value(&record)?)
    };
    let task_id = svc.tasks.spawn(
        &svc,
        "checkin",
        Some(account.platform_id.clone()),
        Some(account.id.clone()),
        serde_json::json!({ "account_id": account.id }),
        fut,
    )?;
    Ok(ApiResponse::ok(CheckinTaskStart { task_id }))
}

/// 用户人工签到后确认结果（标记 manual_confirmation，不伪装平台验证数据）
#[tauri::command]
pub fn checkin_confirm_manual(
    state: State<'_, AppState>,
    account_id: String,
    checkin_date: String,
    status: String,
    reward: Option<String>,
) -> AgResult<ApiResponse<CheckinRecord>> {
    if !matches!(status.as_str(), "success" | "failed" | "skipped") {
        return Err(AgError::validation(
            "status 仅允许 success / failed / skipped",
        ));
    }
    if chrono::NaiveDate::parse_from_str(&checkin_date, "%Y-%m-%d").is_err() {
        return Err(AgError::validation("签到日期格式必须为 YYYY-MM-DD"));
    }
    let svc = &state.services;
    let account = get_account(svc, &account_id)?;
    let record = CheckinRecord {
        id: uuid::Uuid::new_v4().to_string(),
        account_id: account.id.clone(),
        platform_id: account.platform_id.clone(),
        checkin_date,
        status,
        reward,
        operation_type: CHECKIN_OP_MANUAL.to_string(),
        verified: false,
        source: "user_confirmation".to_string(),
        created_at: now_rfc3339(),
    };
    svc.db.upsert_checkin_record(&record)?;
    svc.emit("checkin://updated", &serde_json::Value::Null);
    logger::log_event(
        svc,
        "info",
        "checkin",
        &format!(
            "账号 {} 已人工确认签到结果：{}",
            account.account_name, record.status
        ),
        Some(&account.platform_id),
        Some(&account.id),
    );
    Ok(ApiResponse::ok(record))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CheckinHistoryPage {
    pub items: Vec<CheckinRecord>,
    pub total: i64,
}

#[tauri::command]
pub fn checkin_history(
    state: State<'_, AppState>,
    account_id: Option<String>,
    platform_id: Option<String>,
    start_date: Option<String>,
    end_date: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
) -> AgResult<ApiResponse<CheckinHistoryPage>> {
    let (items, total) = state.services.db.list_checkin_history(
        account_id.as_deref(),
        platform_id.as_deref(),
        start_date.as_deref(),
        end_date.as_deref(),
        page.unwrap_or(1).max(1),
        page_size.unwrap_or(30).clamp(1, 200),
    )?;
    Ok(ApiResponse::ok(CheckinHistoryPage { items, total }))
}

/// 打开平台官方签到入口（仅允许经过验证的官方地址）
#[tauri::command]
pub async fn checkin_open_official(
    state: State<'_, AppState>,
    account_id: String,
) -> AgResult<ApiResponse<String>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;
    let adapter = state.registry.get(&account.platform_id)?;
    let url = adapter.official_checkin_url().ok_or_else(|| {
        AgError::unsupported(
            &account.platform_id,
            "官方签到入口（未验证官方地址，禁止打开）",
        )
    })?;
    // 白名单校验：仅接受适配器声明的 https 官方地址
    if !url.starts_with("https://") {
        return Err(AgError::validation("官方签到入口必须为 https 地址"));
    }
    tauri_plugin_opener::open_url(&url, None::<&str>)
        .map_err(|e| AgError::internal(format!("打开系统浏览器失败：{e}")))?;
    Ok(ApiResponse::ok(url))
}
