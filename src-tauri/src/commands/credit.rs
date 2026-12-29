//! 积分接口（对应规范 2.4）

use crate::adapters::PlatformAdapter;
use crate::commands::get_account;
use crate::error::{AgError, AgResult};use crate::models::*;
use crate::services::logger;
use crate::state::AppState;
use serde::Serialize;
use std::sync::Arc;
use tauri::State;

/// 缓存有效期（秒）
const CACHE_TTL_SECS: i64 = 600;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CreditRefreshItem {
    pub account_id: String,
    pub task_id: Option<String>,
    pub ok: bool,
    pub credit: Option<CreditInfo>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

fn unsupported_credit(account: &Account) -> CreditInfo {
    CreditInfo {
        account_id: account.id.clone(),
        platform_id: account.platform_id.clone(),
        account_scope: account.account_type.clone(),
        total_credits: None,
        available_credits: None,
        used_credits: None,
        unit: "credits".to_string(),
        data_status: "unsupported".to_string(),
        data_source: None,
        updated_at: None,
    }
}

/// 单账号积分刷新（落库 + 快照），供 credit_get / credit_refresh_all / task_retry 复用
pub(crate) async fn refresh_one(
    services: &Arc<crate::services::Services>,
    account: &Account,
    adapter: &Arc<dyn PlatformAdapter>,
) -> AgResult<CreditInfo> {
    if !adapter.capabilities().credit_balance {
        // 明确返回不支持，不得伪造 0 或空数据冒充真实余额
        return Err(AgError::unsupported(
            &account.platform_id,
            "积分余额查询（get_credit_balance）",
        )
        .with_account(&account.id));
    }
    let info = crate::adapters::call_with_refresh(adapter.as_ref(), &account.id, || {
        adapter.get_credit_balance(&account.id)
    })
    .await?;
    services.db.upsert_credit(&info)?;
    // 仅对可信数据写入历史快照
    if info.data_status == "ok" {
        services.db.append_credit_snapshot(&CreditSnapshot {
            id: uuid::Uuid::new_v4().to_string(),
            account_id: info.account_id.clone(),
            platform_id: info.platform_id.clone(),
            total_credits: info.total_credits,
            available_credits: info.available_credits,
            used_credits: info.used_credits,
            unit: info.unit.clone(),
            recorded_at: now_rfc3339(),
        })?;
    }
    Ok(info)
}

#[tauri::command]
pub async fn credit_get(
    state: State<'_, AppState>,
    account_id: String,
    force_refresh: Option<bool>,
) -> AgResult<ApiResponse<CreditInfo>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;
    let adapter = state.registry.get(&account.platform_id)?;

    // 无该能力的平台直接返回 unsupported
    if !adapter.capabilities().credit_balance {
        let info = svc
            .db
            .credit_by_account(&account_id)?
            .unwrap_or_else(|| unsupported_credit(&account));
        return Ok(ApiResponse::ok(info));
    }

    // 缓存命中检查
    if !force_refresh.unwrap_or(false) {
        if let Some(cached) = svc.db.credit_by_account(&account_id)? {
            if let Some(updated) = &cached.updated_at {
                if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(updated) {
                    if (chrono::Utc::now().signed_duration_since(dt)).num_seconds()
                        < CACHE_TTL_SECS
                    {
                        return Ok(ApiResponse::ok(cached));
                    }
                }
            }
        }
    }

    let info = refresh_one(&svc, &account, &adapter).await?;
    Ok(ApiResponse::ok(info))
}

/// 批量刷新所有已启用账号的积分；单个账号失败不影响其他账号
#[tauri::command]
pub async fn credit_refresh_all(
    state: State<'_, AppState>,
    platform_ids: Option<Vec<String>>,
    account_ids: Option<Vec<String>>,
    max_concurrency: Option<u32>,
) -> AgResult<ApiResponse<Vec<CreditRefreshItem>>> {
    let svc = state.services.clone();
    let filter = AccountFilter {
        enabled: Some(true),
        ..Default::default()
    };
    if let Some(ids) = &account_ids {
        // 指定账号时只刷新这些账号
        let mut out = Vec::new();
        for id in ids {
            if let Ok(Some(a)) = svc.db.account_by_id(id) {
                if a.enabled {
                    out.push(a);
                }
            }
        }
        return run_batch_refresh(&svc, &state.registry, out, max_concurrency).await;
    }
    if let Some(pids) = &platform_ids {
        // 逐平台过滤
        let mut accounts = Vec::new();
        for pid in pids {
            let mut f = AccountFilter::default();
            f.platform_id = Some(pid.clone());
            f.enabled = Some(true);
            accounts.extend(svc.db.list_accounts(&f)?);
        }
        return run_batch_refresh(&svc, &state.registry, accounts, max_concurrency).await;
    }
    let accounts = svc.db.list_accounts(&filter)?;
    run_batch_refresh(&svc, &state.registry, accounts, max_concurrency).await
}

pub(crate) async fn run_batch_refresh(
    svc: &Arc<crate::services::Services>,
    registry: &crate::adapters::Registry,
    accounts: Vec<Account>,
    max_concurrency: Option<u32>,
) -> AgResult<ApiResponse<Vec<CreditRefreshItem>>> {
    // 按调用要求动态调整本轮批量任务的并发上限
    if let Some(n) = max_concurrency {
        svc.tasks.set_concurrency((n as usize).max(1));
    }
    let mut items: Vec<CreditRefreshItem> = Vec::new();
    let mut receivers = Vec::new();
    let today_day = chrono::Datelike::day(&chrono::Local::now()) as i64;

    for account in &accounts {
        // 账号级查询频率配置（优先级高于全局）：
        // never → 跳过；monthly + 余量已用尽 + 未强制 → 重置日前跳过，避免无效反复查询
        if let Some(cfg) = query_config_of(svc, &account.id) {
            if cfg.mode == "never" {
                items.push(CreditRefreshItem {
                    account_id: account.id.clone(),
                    task_id: None,
                    ok: false,
                    credit: None,
                    error_code: Some("QUERY_DISABLED".to_string()),
                    error_message: Some("该账号已设置为不查询".to_string()),
                });
                continue;
            }
            if cfg.mode == "monthly" && !cfg.force {
                let exhausted = svc
                    .db
                    .credit_by_account(&account.id)
                    .ok()
                    .flatten()
                    .and_then(|c| c.available_credits)
                    .map(|a| a <= 0.0)
                    .unwrap_or(false);
                let reset_day = cfg.reset_day.unwrap_or(1).clamp(1, 31);
                if exhausted && today_day >= reset_day {
                    items.push(CreditRefreshItem {
                        account_id: account.id.clone(),
                        task_id: None,
                        ok: false,
                        credit: None,
                        error_code: Some("MONTHLY_EXHAUSTED".to_string()),
                        error_message: Some(format!(
                            "本月额度已用尽，等 {} 日重置后自动恢复查询",
                            reset_day
                        )),
                    });
                    continue;
                }
            }
        }
        let adapter = registry.get(&account.platform_id)?;
        if !adapter.capabilities().credit_balance {
            // 不支持的平台不产生任务，直接记录独立失败结果
            items.push(CreditRefreshItem {
                account_id: account.id.clone(),
                task_id: None,
                ok: false,
                credit: None,
                error_code: Some("UNSUPPORTED_CAPABILITY".to_string()),
                error_message: Some(format!(
                    "平台 {} 未提供公开积分查询接口",
                    account.platform_id
                )),
            });
            continue;
        }
        // 未标记授权但已绑定凭证（导入/粘贴 Token）的账号同样放行：
        // 积分查询不依赖"最近在本机登录过"，过期凭证由 call_with_refresh 自动续期
        if account.auth_status != AuthStatus::Authorized
            && svc.creds.load_token(&account.id).ok().flatten().is_none()
        {
            items.push(CreditRefreshItem {
                account_id: account.id.clone(),
                task_id: None,
                ok: false,
                credit: None,
                error_code: Some("AUTH_REQUIRED".to_string()),
                error_message: Some("账号尚未完成授权，且未绑定 Token".to_string()),
            });
            continue;
        }
        let (tx, rx) = tokio::sync::oneshot::channel::<AgResult<CreditInfo>>();
        let services = Arc::clone(svc);
        let acc = account.clone();
        let ad = Arc::clone(&adapter);
        let fut = async move {
            let res = refresh_one(&services, &acc, &ad).await;
            let _ = tx.send(res.clone());
            res.map(|info| serde_json::to_value(&info).unwrap_or_default())
        };
        let task_id = svc.tasks.spawn(
            svc,
            "credit_refresh",
            Some(account.platform_id.clone()),
            Some(account.id.clone()),
            serde_json::json!({ "account_id": account.id }),
            fut,
        )?;
        receivers.push((account.id.clone(), task_id, rx));
    }

    for (account_id, task_id, rx) in receivers {
        match rx.await {
            Ok(Ok(info)) => items.push(CreditRefreshItem {
                account_id,
                task_id: Some(task_id),
                ok: true,
                credit: Some(info),
                error_code: None,
                error_message: None,
            }),
            Ok(Err(e)) => items.push(CreditRefreshItem {
                account_id,
                task_id: Some(task_id),
                ok: false,
                credit: None,
                error_code: Some(e.code.as_str().to_string()),
                error_message: Some(e.message),
            }),
            Err(_) => items.push(CreditRefreshItem {
                account_id,
                task_id: Some(task_id),
                ok: false,
                credit: None,
                error_code: Some("INTERNAL_ERROR".to_string()),
                error_message: Some("任务通道中断".to_string()),
            }),
        }
    }

    logger::log_event(
        svc,
        "info",
        "credit",
        &format!(
            "批量积分刷新完成：{} 个账号，成功 {}",
            items.len(),
            items.iter().filter(|i| i.ok).count()
        ),
        None,
        None,
    );
    Ok(ApiResponse::ok(items))
}

#[tauri::command]
pub fn credit_history(
    state: State<'_, AppState>,
    account_id: String,
    start_date: Option<String>,
    end_date: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
) -> AgResult<ApiResponse<CreditHistoryPage>> {
    let (snapshots, total) = state.services.db.list_credit_history(
        &account_id,
        start_date.as_deref(),
        end_date.as_deref(),
        page.unwrap_or(1).max(1),
        page_size.unwrap_or(30).clamp(1, 200),
    )?;
    Ok(ApiResponse::ok(CreditHistoryPage { items: snapshots, total }))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CreditHistoryPage {
    pub items: Vec<CreditSnapshot>,
    pub total: i64,
}

/// 积分趋势（折线图数据）：近 N 天总可用余额 + 每账号可用余额（均为 available_credits）
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CreditTrendSeries {
    pub account_id: String,
    pub platform_id: String,
    /// 每账号可用额度（available_credits）；与 days 等长，当天无记录为 null
    pub values: Vec<Option<f64>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CreditTrend {
    pub days: Vec<String>,
    /// 全部账号剩余可用之和；当天有任一记录即有值
    pub total: Vec<Option<f64>>,
    pub series: Vec<CreditTrendSeries>,
}

#[tauri::command]
pub fn credit_trend(
    state: State<'_, AppState>,
    days: Option<i64>,
) -> AgResult<ApiResponse<CreditTrend>> {
    let days = days.unwrap_or(14).clamp(2, 60);
    let rows = state.services.db.list_credit_trend(days)?;

    // 连续日期序列（今天为终点）
    let today = chrono::Local::now().date_naive();
    let mut day_list: Vec<String> = Vec::new();
    for i in (0..days).rev() {
        day_list.push((today - chrono::Duration::days(i)).format("%Y-%m-%d").to_string());
    }

    // 聚合 rows：day -> account_id -> (available, used)（SQL 已保证每天每账号一条）
    use std::collections::HashMap;
    let mut by_day: HashMap<&str, Vec<(&str, &str, Option<f64>, Option<f64>)>> = HashMap::new();
    let mut account_platform: HashMap<&str, &str> = HashMap::new();
    for (day, aid, pid, avail, used) in &rows {
        by_day
            .entry(day.as_str())
            .or_default()
            .push((aid.as_str(), pid.as_str(), *avail, *used));
        account_platform.insert(aid.as_str(), pid.as_str());
    }

    let mut series_map: HashMap<&str, Vec<Option<f64>>> = HashMap::new();
    let mut total: Vec<Option<f64>> = Vec::with_capacity(day_list.len());
    for day in &day_list {
        let entries = by_day.get(day.as_str());
        let mut sum = 0.0f64;
        let mut has = false;
        if let Some(entries) = entries {
            // day 即循环变量，position 理论上必命中；防御化避免任何日期错位时 panic 跨命令
            if let Some(pos) = day_list.iter().position(|d| d == day) {
                for (aid, _, avail, _used) in entries {
                    // 各账号线 = 当天可用额度（available_credits）
                    if let Some(v) = avail {
                        let s = series_map
                            .entry(aid)
                            .or_insert_with(|| vec![None; day_list.len()]);
                        s[pos] = Some(*v);
                    }
                    // 总量线 = 当天各账号剩余可用之和（余额被消耗，递减）
                    if let Some(v) = avail {
                        sum += v;
                        has = true;
                    }
                }
            }
        }
        total.push(if has { Some(sum) } else { None });
    }

    let mut series: Vec<CreditTrendSeries> = series_map
        .into_iter()
        .map(|(aid, values)| CreditTrendSeries {
            account_id: aid.to_string(),
            platform_id: account_platform.get(aid).map(|s| s.to_string()).unwrap_or_default(),
            values,
        })
        .collect();
    series.sort_by(|a, b| a.account_id.cmp(&b.account_id));

    Ok(ApiResponse::ok(CreditTrend { days: day_list, total, series }))
}

/// 积分统计：仅统计同一单位、相同统计口径且来源可靠（data_status=ok）的数据
#[tauri::command]
pub fn credit_statistics(state: State<'_, AppState>) -> AgResult<ApiResponse<CreditStatistics>> {
    let svc = &state.services;
    let mut filter = AccountFilter::default();
    filter.enabled = Some(true);
    let accounts = svc.db.list_accounts(&filter)?;

    let mut unit_counter: std::collections::HashMap<String, usize> = Default::default();
    let mut trusted: Vec<(&Account, CreditInfo)> = Vec::new();
    for a in &accounts {
        if let Some(c) = svc.db.credit_by_account(&a.id)? {
            if c.data_status == "ok" && c.available_credits.is_some() {
                *unit_counter.entry(c.unit.clone()).or_default() += 1;
                trusted.push((a, c));
            }
        }
    }
    // 只聚合占多数的单位
    let dominant_unit = unit_counter
        .iter()
        .max_by_key(|(_, n)| **n)
        .map(|(u, _)| u.clone());

    let mut total_available = 0.0f64;
    let mut total_used = 0.0f64;
    let mut accounts_with_data = 0usize;
    let mut distribution: std::collections::HashMap<(String, String), (f64, Option<f64>, usize)> =
        Default::default();
    for (a, c) in &trusted {
        if Some(&c.unit) != dominant_unit.as_ref() {
            continue;
        }
        accounts_with_data += 1;
        if let Some(av) = c.available_credits {
            total_available += av;
        }
        if let Some(u) = c.used_credits {
            total_used += u;
        }
        let entry = distribution
            .entry((a.platform_id.clone(), c.unit.clone()))
            .or_insert((0.0, None, 0));
        entry.2 += 1;
        if let Some(av) = c.available_credits {
            entry.0 += av;
        }
        if let Some(t) = c.total_credits {
            let cur = entry.1.get_or_insert(0.0);
            *cur += t;
        }
    }

    // 今日/7天/30天 变化：基于历史快照
    let now = chrono::Utc::now();
    let today_gained = window_delta(svc, &trusted, &dominant_unit, {
        let local = chrono::Local::now();
        Some(
            chrono::DateTime::parse_from_str(
                &format!("{} 00:00:00 +00:00", local.format("%Y-%m-%d")),
                "%Y-%m-%d %H:%M:%S %z",
            )
            .map(|d| d.with_timezone(&chrono::Utc))
            .unwrap_or(now),
        )
    });
    let last_7 = window_delta(svc, &trusted, &dominant_unit, Some(now - chrono::Duration::days(7)));
    let last_30 = window_delta(svc, &trusted, &dominant_unit, Some(now - chrono::Duration::days(30)));

    let distribution = distribution
        .into_iter()
        .map(|((platform_id, unit), (available, total, count))| PlatformCreditDistribution {
            platform_id,
            total_credits: total,
            available_credits: Some(available),
            unit,
            account_count: count,
        })
        .collect();

    Ok(ApiResponse::ok(CreditStatistics {
        total_available_credits: if accounts_with_data > 0 {
            Some(total_available)
        } else {
            None
        },
        total_used_credits: if accounts_with_data > 0 {
            Some(total_used)
        } else {
            None
        },
        unit: dominant_unit,
        accounts_with_data,
        today_gained,
        last_7_days_delta: last_7,
        last_30_days_delta: last_30,
        platform_distribution: distribution,
    }))
}

/// 计算 window_start 之后（最早快照 → 最新快照）的可用积分变化
fn window_delta(
    svc: &crate::services::Services,
    trusted: &[(&Account, CreditInfo)],
    unit: &Option<String>,
    window_start: Option<chrono::DateTime<chrono::Utc>>,
) -> Option<f64> {
    let mut delta = 0.0f64;
    let mut counted = 0usize;
    for (a, c) in trusted {
        if Some(&c.unit) != unit.as_ref() {
            continue;
        }
        let (snapshots, _) = svc
            .db
            .list_credit_history(&a.id, None, None, 1, 500)
            .ok()?;
        if snapshots.is_empty() {
            continue;
        }
        // 最新快照
        let latest = snapshots.iter().max_by_key(|s| s.recorded_at.clone())?;
        let base = match window_start {
            Some(ws) => snapshots
                .iter()
                .filter(|s| {
                    chrono::DateTime::parse_from_rfc3339(&s.recorded_at)
                        .map(|dt| dt.with_timezone(&chrono::Utc) >= ws)
                        .unwrap_or(false)
                })
                .min_by_key(|s| s.recorded_at.clone())
                .map(|s| s.available_credits)
                .flatten(),
            None => None,
        };
        if let (Some(latest_v), Some(base_v)) = (latest.available_credits, base) {
            delta += latest_v - base_v;
            counted += 1;
        }
    }
    if counted > 0 {
        Some(delta)
    } else {
        None
    }
}

// ============ 账号级查询频率配置（优先级高于全局刷新） ============

/// 单账号查询配置：跟随全局 / 不查询 / 每月额度模式（重置日后自动恢复）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct QueryConfig {
    /// global | never | monthly
    pub mode: String,
    /// monthly 模式的每月重置日（1-31）
    pub reset_day: Option<i64>,
    /// 余量已用尽时仍强制查询（用户外部获得额度时开启）
    pub force: bool,
}

impl Default for QueryConfig {
    fn default() -> Self {
        Self { mode: "global".to_string(), reset_day: None, force: false }
    }
}

fn config_key(account_id: &str) -> String {
    format!("credit.query:{account_id}")
}

fn query_config_of(svc: &Arc<crate::services::Services>, account_id: &str) -> Option<QueryConfig> {
    let raw = svc.db.get_setting(&config_key(account_id))?;
    serde_json::from_str(&raw).ok()
}

/// 读取账号查询频率配置（无配置返回默认值）
#[tauri::command]
pub fn credit_query_config_get(
    state: State<'_, crate::state::AppState>,
    account_id: String,
) -> AgResult<crate::models::ApiResponse<QueryConfig>> {
    let cfg = query_config_of(&state.services, &account_id).unwrap_or_default();
    Ok(crate::models::ApiResponse::ok(cfg))
}

/// 保存账号查询频率配置（mode=global 时清空该键，回到跟随全局）
#[tauri::command]
pub fn credit_query_config_set(
    state: State<'_, crate::state::AppState>,
    account_id: String,
    cfg: QueryConfig,
) -> AgResult<crate::models::ApiResponse<String>> {
    if !matches!(cfg.mode.as_str(), "global" | "never" | "monthly") {
        return Err(AgError::validation("mode 仅允许 global / never / monthly"));
    }
    if cfg.mode == "monthly" {
        let d = cfg.reset_day.unwrap_or(1);
        if !(1..=31).contains(&d) {
            return Err(AgError::validation("重置日范围为 1-31"));
        }
    }
    if cfg.mode == "global" {
        state.services.db.delete_setting(&config_key(&account_id))?;
    } else {
        state
            .services
            .db
            .set_setting(&config_key(&account_id), &serde_json::to_string(&cfg)?)?;
    }
    crate::services::logger::log_event(
        &state.services,
        "info",
        "settings",
        &format!("账号 {account_id} 查询频率已更新：{}", cfg.mode),
        None,
        Some(&account_id),
    );
    Ok(crate::models::ApiResponse::ok("查询频率已保存".to_string()))
}
