//! 其他 AI 工具余额管理接口

use crate::error::{AgError, AgResult};
use crate::external_provider;
use crate::models::*;
use crate::services::{logger, Services};
use crate::state::AppState;
use serde::Serialize;
use std::sync::Arc;
use tauri::State;

const KEY_PREFIX: &str = "external-key";
/// 自定义平台兼容接口地址的凭据库键前缀
const BASE_URL_PREFIX: &str = "external-base";

fn keyring_key(entry_id: &str) -> String {
    format!("{KEY_PREFIX}:{entry_id}")
}

/// 条目 + 最新余额的统一返回结构
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ExternalEntryView {
    #[serde(flatten)]
    pub entry: ExternalEntry,
    pub balance: Option<f64>,
    pub balance_source: Option<String>,
    pub updated_at: Option<String>,
}

fn views(svc: &Services) -> AgResult<Vec<ExternalEntryView>> {
    let mut out = Vec::new();
    for e in svc.db.list_external_entries()? {
        let latest = svc.db.latest_external_record(&e.id)?;
        out.push(ExternalEntryView {
            balance: latest.as_ref().and_then(|r| r.balance),
            balance_source: latest.as_ref().map(|r| r.source.clone()),
            updated_at: latest.as_ref().map(|r| r.recorded_at.clone()),
            entry: e,
        });
    }
    Ok(out)
}

async fn do_query(svc: &Arc<Services>, entry: &ExternalEntry) -> AgResult<ExternalBalanceInfo> {
    let provider_id = entry.provider_id.clone().ok_or_else(|| {
        AgError::validation("手动条目没有内置平台，请使用手动记账功能")
    })?;
    let api_key = svc
        .creds
        .load(&keyring_key(&entry.id))?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            AgError::user_action("尚未配置该条目的 API Key")
                .with_platform(&provider_id)
        })?;
    match external_provider::query_balance(
        svc,
        &provider_id,
        api_key.trim(),
        svc.creds.load(&format!("{BASE_URL_PREFIX}:{}", entry.id))?.as_deref(),
    )
    .await
    {
        Ok((balance, currency)) => {
            svc.db.append_external_record(&ExternalBalanceRecord {
                id: uuid::Uuid::new_v4().to_string(),
                entry_id: entry.id.clone(),
                balance: Some(balance),
                currency: currency.clone(),
                source: "api_query".to_string(),
                remark: None,
                recorded_at: now_rfc3339(),
            })?;
            Ok(ExternalBalanceInfo {
                entry_id: entry.id.clone(),
                name: entry.name.clone(),
                provider_id: Some(provider_id),
                kind: entry.kind.clone(),
                currency,
                balance: Some(balance),
                data_status: "ok".to_string(),
                message: None,
                updated_at: Some(now_rfc3339()),
            })
        }
        Err(e) => {
            logger::log_event(
                svc,
                "warn",
                "external",
                &format!("查询 {} 余额失败：{}", entry.name, e.message),
                Some(&provider_id),
                Some(&entry.id),
            );
            Err(e.with_account(&entry.id))
        }
    }
}

#[tauri::command]
pub fn external_providers() -> AgResult<ApiResponse<Vec<external_provider::ProviderInfo>>> {
    Ok(ApiResponse::ok(external_provider::PROVIDERS.to_vec()))
}

#[tauri::command]
pub fn external_entry_list(state: State<'_, AppState>) -> AgResult<ApiResponse<Vec<ExternalEntryView>>> {
    Ok(ApiResponse::ok(views(&state.services)?))
}

#[tauri::command]
pub async fn external_entry_add(
    state: State<'_, AppState>,
    input: ExternalEntryNew,
) -> AgResult<ApiResponse<ExternalEntryView>> {
    let svc = state.services.clone();
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(AgError::validation("名称不能为空"));
    }
    let kind;
    let provider_id;
    let currency;
    if let Some(pid) = &input.provider_id {
        let p = external_provider::provider_by_id(pid)
            .ok_or_else(|| AgError::validation(format!("未知的内置平台：{pid}")))?;
        // 无公开余额查询接口的平台按项目铁律不猜测 API，创建为手动记账
        if !p.api_query {
            kind = "manual".to_string();
            provider_id = Some(p.id.to_string());
            currency = input
                .currency
                .clone()
                .filter(|c| !c.trim().is_empty())
                .unwrap_or_else(|| p.currency.to_string());
            let now = now_rfc3339();
            let entry = ExternalEntry {
                id: uuid::Uuid::new_v4().to_string(),
                name,
                provider_id,
                kind: kind.clone(),
                currency: currency.clone(),
                note: input.note.clone(),
                enabled: true,
                created_at: now.clone(),
                updated_at: now,
                avatar: input.avatar.clone(),
            };
            svc.db.insert_external_entry(&entry)?;
            logger::log_event(
                &svc,
                "info",
                "external",
                &format!("条目 {} 创建为手动记账（{} 暂无公开余额接口）", entry.name, p.name),
                Some(pid),
                Some(&entry.id),
            );
            return Ok(ApiResponse::ok(ExternalEntryView {
                entry,
                balance: None,
                balance_source: None,
                updated_at: None,
            }));
        }
        let key = input
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AgError::validation("请填写 API Key"))?;
        kind = "api".to_string();
        provider_id = Some(p.id.to_string());
        currency = input
            .currency
            .clone()
            .filter(|c| !c.trim().is_empty())
            .unwrap_or_else(|| p.currency.to_string());
        let now = now_rfc3339();
        let entry = ExternalEntry {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            provider_id: provider_id.clone(),
            kind: kind.clone(),
            currency: currency.clone(),
            note: input.note.clone(),
            enabled: true,
            created_at: now.clone(),
            updated_at: now,
            avatar: input.avatar.clone(),
        };
        svc.creds.save(&keyring_key(&entry.id), key)?;
        // 自定义平台：兼容接口地址同样存凭据库（不进 DB 明文）
        if p.id == "custom" {
            let base = input
                .base_url
                .as_deref()
                .map(|s| s.trim().trim_end_matches('/'))
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                .ok_or_else(|| AgError::validation("自定义平台请填写兼容接口地址（http/https 开头）"))?;
            svc.creds
                .save(&format!("{BASE_URL_PREFIX}:{}", entry.id), base)?;
        }
        svc.db.insert_external_entry(&entry)?;
        // 立即查询验证
        let view = match do_query(&svc, &entry).await {
            Ok(_) => {
                logger::log_event(
                    &svc,
                    "info",
                    "external",
                    &format!("AI 工具条目 {} 已添加（API Key 校验通过）", entry.name),
                    Some(pid),
                    Some(&entry.id),
                );
                views(&svc)?.into_iter().find(|v| v.entry.id == entry.id)
            }
            Err(e) => {
                // 校验失败：回滚，避免残留无效条目
                svc.db.delete_external_entry(&entry.id)?;
                let _ = svc.creds.delete(&keyring_key(&entry.id));
                let _ = svc.creds.delete(&format!("{BASE_URL_PREFIX}:{}", entry.id));
                return Err(e);
            }
        };
        let view = view.ok_or_else(|| AgError::internal("条目创建后未找到"))?;
        return Ok(ApiResponse::ok(view));
    }

    // 手动条目
    kind = "manual".to_string();
    provider_id = None;
    currency = input
        .currency
        .clone()
        .filter(|c| !c.trim().is_empty())
        .unwrap_or_else(|| "CNY".to_string());
    let now = now_rfc3339();
    let entry = ExternalEntry {
        id: uuid::Uuid::new_v4().to_string(),
        name,
        provider_id: provider_id.clone(),
        kind: kind.clone(),
        currency: currency.clone(),
        note: input.note.clone(),
        enabled: true,
        created_at: now.clone(),
        updated_at: now,
        avatar: input.avatar.clone(),
    };
    svc.db.insert_external_entry(&entry)?;
    Ok(ApiResponse::ok(ExternalEntryView {
        entry,
        balance: None,
        balance_source: None,
        updated_at: None,
    }))
}

/// 手动条目设置初始/当前余额
#[tauri::command]
pub async fn external_manual_set(
    state: State<'_, AppState>,
    entry_id: String,
    balance: f64,
    remark: Option<String>,
) -> AgResult<ApiResponse<ExternalBalanceRecord>> {
    let svc = state.services.clone();
    let entry = svc
        .db
        .external_entry_by_id(&entry_id)?
        .ok_or_else(|| AgError::not_found("条目不存在"))?;
    let record = ExternalBalanceRecord {
        id: uuid::Uuid::new_v4().to_string(),
        entry_id: entry.id.clone(),
        balance: Some(balance),
        currency: entry.currency.clone(),
        source: "manual_edit".to_string(),
        remark,
        recorded_at: now_rfc3339(),
    };
    svc.db.append_external_record(&record)?;
    Ok(ApiResponse::ok(record))
}

#[tauri::command]
pub async fn external_entry_update(
    state: State<'_, AppState>,
    entry_id: String,
    name: Option<String>,
    note: Option<String>,
    enabled: Option<bool>,
    currency: Option<String>,
    avatar: Option<String>,
) -> AgResult<ApiResponse<ExternalEntry>> {
    let svc = state.services.clone();
    let mut entry = svc
        .db
        .external_entry_by_id(&entry_id)?
        .ok_or_else(|| AgError::not_found("条目不存在"))?;
    if let Some(n) = name {
        let n = n.trim().to_string();
        if n.is_empty() {
            return Err(AgError::validation("名称不能为空"));
        }
        entry.name = n;
    }
    if let Some(n) = note {
        entry.note = if n.is_empty() { None } else { Some(n) };
    }
    if let Some(e) = enabled {
        entry.enabled = e;
    }
    if let Some(c) = currency {
        if !c.trim().is_empty() && entry.kind == "manual" {
            entry.currency = c.trim().to_string();
        }
    }
    if let Some(a) = avatar {
        // 头像为 data URL，前端已压缩到 128px；超长直接拒绝防止 DB 膨胀
        if a.is_empty() {
            entry.avatar = None;
        } else if a.starts_with("data:image/") && a.len() <= 400_000 {
            entry.avatar = Some(a);
        } else {
            return Err(AgError::validation("头像格式或大小不符（需 data:image/ 且不超过约 300KB）"));
        }
    }
    entry.updated_at = now_rfc3339();
    svc.db.update_external_entry(&entry)?;
    Ok(ApiResponse::ok(entry))
}

#[tauri::command]
pub async fn external_entry_delete(
    state: State<'_, AppState>,
    entry_id: String,
) -> AgResult<ApiResponse<String>> {
    let svc = state.services.clone();
    let entry = svc
        .db
        .external_entry_by_id(&entry_id)?
        .ok_or_else(|| AgError::not_found("条目不存在"))?;
    svc.db.delete_external_entry(&entry.id)?;
    svc.creds.delete(&keyring_key(&entry.id))?;
    logger::log_event(
        &svc,
        "warn",
        "external",
        &format!("AI 工具条目 {} 已删除", entry.name),
        entry.provider_id.as_deref(),
        Some(&entry.id),
    );
    Ok(ApiResponse::ok("条目已删除".to_string()))
}

#[tauri::command]
pub fn external_key_set(
    state: State<'_, AppState>,
    entry_id: String,
    api_key: String,
) -> AgResult<ApiResponse<String>> {
    let svc = &state.services;
    let mut entry = svc
        .db
        .external_entry_by_id(&entry_id)?
        .ok_or_else(|| AgError::not_found("条目不存在"))?;
    let provider_supports_api = entry
        .provider_id
        .as_deref()
        .and_then(external_provider::provider_by_id)
        .map(|p| p.api_query)
        .unwrap_or(false);
    if entry.kind != "api" && !provider_supports_api {
        return Err(AgError::validation("该条目不是 API 查询类型"));
    }
    let key = api_key.trim().to_string();
    if key.is_empty() {
        return Err(AgError::validation("API Key 不能为空"));
    }
    svc.creds.save(&keyring_key(&entry_id), &key)?;
    // 手动记账条目设置密钥后升级为自动查询（平台现已支持官方余额接口时）
    if entry.kind != "api" && provider_supports_api {
        entry.kind = "api".to_string();
        entry.updated_at = now_rfc3339();
        svc.db.update_external_entry(&entry)?;
        return Ok(ApiResponse::ok("API Key 已保存，条目已转为自动查询".to_string()));
    }
    Ok(ApiResponse::ok("API Key 已保存".to_string()))
}

#[tauri::command]
pub async fn external_query(
    state: State<'_, AppState>,
    entry_id: String,
) -> AgResult<ApiResponse<ExternalBalanceInfo>> {
    let svc = state.services.clone();
    let entry = svc
        .db
        .external_entry_by_id(&entry_id)?
        .ok_or_else(|| AgError::not_found("条目不存在"))?;
    Ok(ApiResponse::ok(do_query(&svc, &entry).await?))
}

#[tauri::command]
pub async fn external_query_all(
    state: State<'_, AppState>,
) -> AgResult<ApiResponse<Vec<ExternalBalanceInfo>>> {
    let svc = state.services.clone();
    let entries: Vec<ExternalEntry> = svc
        .db
        .list_external_entries()?
        .into_iter()
        .filter(|e| e.enabled && e.kind == "api")
        .collect();
    let mut out = Vec::new();
    for entry in entries {
        out.push(do_query(&svc, &entry).await.unwrap_or(ExternalBalanceInfo {
            entry_id: entry.id.clone(),
            name: entry.name.clone(),
            provider_id: entry.provider_id.clone(),
            kind: entry.kind.clone(),
            currency: entry.currency.clone(),
            balance: None,
            data_status: "error".to_string(),
            message: None,
            updated_at: None,
        }));
    }
    Ok(ApiResponse::ok(out))
}

#[tauri::command]
pub async fn external_transaction_add(
    state: State<'_, AppState>,
    entry_id: String,
    tx_type: String,
    amount: f64,
    remark: Option<String>,
) -> AgResult<ApiResponse<ExternalTransaction>> {
    let svc = state.services.clone();
    if !matches!(tx_type.as_str(), "recharge" | "consume" | "adjust") {
        return Err(AgError::validation("tx_type 仅允许 recharge / consume / adjust"));
    }
    if !amount.is_finite() || amount == 0.0 {
        return Err(AgError::validation("金额必须为非零数字"));
    }
    let entry = svc
        .db
        .external_entry_by_id(&entry_id)?
        .ok_or_else(|| AgError::not_found("条目不存在"))?;
    let signed = if tx_type == "consume" { -amount.abs() } else { amount.abs() };
    let latest = svc.db.latest_external_balance(&entry.id)?;
    let balance_after = Some(latest.map(|b| b + signed).unwrap_or(signed));
    let now = now_rfc3339();
    let tx = ExternalTransaction {
        id: uuid::Uuid::new_v4().to_string(),
        entry_id: entry.id.clone(),
        tx_type: tx_type.clone(),
        amount: signed,
        currency: entry.currency.clone(),
        balance_after,
        remark,
        created_at: now.clone(),
    };
    svc.db.insert_external_transaction(&tx)?;
    svc.db.append_external_record(&ExternalBalanceRecord {
        id: uuid::Uuid::new_v4().to_string(),
        entry_id: entry.id.clone(),
        balance: balance_after,
        currency: entry.currency.clone(),
        source: "transaction".to_string(),
        remark: tx.remark.clone(),
        recorded_at: now,
    })?;
    logger::log_event(
        &svc,
        "info",
        "external",
        &format!("条目 {} 记账：{} {}", entry.name, tx_type, signed),
        entry.provider_id.as_deref(),
        Some(&entry.id),
    );
    Ok(ApiResponse::ok(tx))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ExternalPage<T: Serialize> {
    pub items: Vec<T>,
    pub total: i64,
}

#[tauri::command]
pub fn external_transaction_list(
    state: State<'_, AppState>,
    entry_id: String,
    page: Option<i64>,
    page_size: Option<i64>,
) -> AgResult<ApiResponse<ExternalPage<ExternalTransaction>>> {
    let (items, total) = state.services.db.external_transactions(
        &entry_id,
        page.unwrap_or(1).max(1),
        page_size.unwrap_or(50).clamp(1, 200),
    )?;
    Ok(ApiResponse::ok(ExternalPage { items, total }))
}

#[tauri::command]
pub fn external_record_list(
    state: State<'_, AppState>,
    entry_id: String,
    page: Option<i64>,
    page_size: Option<i64>,
) -> AgResult<ApiResponse<ExternalPage<ExternalBalanceRecord>>> {
    let (items, total) = state.services.db.external_records(
        &entry_id,
        page.unwrap_or(1).max(1),
        page_size.unwrap_or(50).clamp(1, 200),
    )?;
    Ok(ApiResponse::ok(ExternalPage { items, total }))
}

// ============ 本地 HTTP API 服务 ============

fn ensure_token(svc: &Services) -> AgResult<String> {
    if let Some(t) = svc.db.get_setting("api_server.token") {
        if !t.is_empty() {
            return Ok(t);
        }
    }
    let token = uuid::Uuid::new_v4().to_string().replace('-', "");
    svc.db.set_setting("api_server.token", &token)?;
    Ok(token)
}

#[tauri::command]
pub async fn api_server_start(state: State<'_, AppState>) -> AgResult<ApiResponse<serde_json::Value>> {
    let svc = state.services.clone();
    let token = ensure_token(&svc)?;
    let port = state.api_server.start(&svc)?;
    Ok(ApiResponse::ok(serde_json::json!({
        "running": true,
        "port": port,
        "token": token,
        "base_url": format!("http://127.0.0.1:{port}/api/v1"),
    })))
}

#[tauri::command]
pub async fn api_server_stop(state: State<'_, AppState>) -> AgResult<ApiResponse<String>> {
    let svc = state.services.clone();
    state.api_server.stop(&svc)?;
    Ok(ApiResponse::ok("已停止".to_string()))
}

#[tauri::command]
pub async fn api_server_status(
    state: State<'_, AppState>,
) -> AgResult<ApiResponse<serde_json::Value>> {
    let svc = &state.services;
    let port = state.api_server.status();
    let token = svc.db.get_setting("api_server.token");
    Ok(ApiResponse::ok(serde_json::json!({
        "running": port.is_some(),
        "port": port,
        "token": token,
        "base_url": port.map(|p| format!("http://127.0.0.1:{p}/api/v1")),
    })))
}

/// 设置端口（重启后生效）
#[tauri::command]
pub async fn api_server_set_port(
    state: State<'_, AppState>,
    port: u16,
) -> AgResult<ApiResponse<String>> {
    let svc = &state.services;
    // 先停掉旧实例
    state.api_server.stop(svc)?;
    svc.db.set_setting(crate::api_server::SET_API_PORT, &port.to_string())?;
    Ok(ApiResponse::ok("端口已保存，重新启动后生效".to_string()))
}

/// 获取指定账号当前积分（供前端在汇总页引用平台余额）
#[tauri::command]
pub async fn external_platform_balances(
    state: State<'_, AppState>,
) -> AgResult<ApiResponse<Vec<serde_json::Value>>> {
    let svc = &state.services;
    let mut out = Vec::new();
    let accounts = svc.db.list_accounts(&AccountFilter::default())?;
    for a in accounts {
        if let Some(credit) = svc.db.credit_by_account(&a.id)? {
            if credit.data_status == "ok" {
                out.push(serde_json::json!({
                    "account_id": a.id,
                    "account_name": a.account_name,
                    "platform_id": a.platform_id,
                    "available_credits": credit.available_credits,
                    "unit": credit.unit,
                    "updated_at": credit.updated_at,
                }));
            }
        }
    }
    Ok(ApiResponse::ok(out))
}
