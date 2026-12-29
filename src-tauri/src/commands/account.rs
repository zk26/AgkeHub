//! 账号管理接口

use crate::commands::{get_account, require_adapter};
use crate::error::{AgError, AgResult};
use crate::models::*;
use crate::services::{logger, Services, SET_KEEP_HISTORY};
use crate::state::AppState;
use serde::Serialize;
use tauri::State;

#[tauri::command]
pub fn account_add(
    state: State<'_, AppState>,
    platform_id: String,
    account_name: String,
    group_id: Option<String>,
    platform_account_id: Option<String>,
    account_type: Option<String>,
    note: Option<String>,
) -> AgResult<ApiResponse<Account>> {
    if account_name.trim().is_empty() {
        return Err(AgError::validation("账号名称不能为空"));
    }
    let adapter = require_adapter(&state, &platform_id)?;
    if !adapter.config_ready() {
        return Err(AgError::user_action(adapter.config_missing_message()));
    }
    let now = now_rfc3339();
    let account = Account {
        id: uuid::Uuid::new_v4().to_string(),
        platform_id: platform_id.clone(),
        platform_account_id,
        account_name: account_name.trim().to_string(),
        nickname: None,
        avatar_url: None,
        account_type: account_type.unwrap_or_else(|| "personal".to_string()),
        group_id,
        note,
        auth_status: AuthStatus::Pending,
        enabled: true,
        created_at: now.clone(),
        updated_at: now,
        last_verified_at: None,
        sort_order: 0,
        widget_visible: true,
    };
    state.services.db.insert_account(&account)?;
    logger::log_event(
        &state.services,
        "info",
        "account",
        &format!("账号 {platform_id}:{} 已添加（待授权）", account.account_name),
        Some(&platform_id),
        Some(&account.id),
    );
    Ok(ApiResponse::ok(account))
}

#[tauri::command]
pub fn account_list(
    state: State<'_, AppState>,
    filter: Option<AccountFilter>,
) -> AgResult<ApiResponse<Vec<Account>>> {
    let accounts = state
        .services
        .db
        .list_accounts(&filter.unwrap_or_default())?;
    Ok(ApiResponse::ok(accounts))
}

/// 拖拽排序持久化：按前端给定的顺序写 sort_order
#[tauri::command]
pub fn account_reorder(
    state: State<'_, AppState>,
    account_ids: Vec<String>,
) -> AgResult<ApiResponse<String>> {
    state.services.db.set_account_orders(&account_ids)?;
    Ok(ApiResponse::ok("排序已保存".to_string()))
}

/// 切换账号是否在桌面小组件中展示（积分中心卡片复选框）
#[tauri::command]
pub fn account_set_widget_visible(
    state: State<'_, AppState>,
    account_id: String,
    visible: bool,
) -> AgResult<ApiResponse<String>> {
    state
        .services
        .db
        .set_account_widget_visible(&account_id, visible)?;
    Ok(ApiResponse::ok("已更新小组件可见性".to_string()))
}

#[tauri::command]
pub fn account_get(state: State<'_, AppState>, account_id: String) -> AgResult<ApiResponse<Account>> {
    Ok(ApiResponse::ok(get_account(&state.services, &account_id)?))
}

#[tauri::command]
pub fn account_update(
    state: State<'_, AppState>,
    account_id: String,
    account_name: Option<String>,
    group_id: Option<String>,
    note: Option<String>,
    enabled: Option<bool>,
    platform_account_id: Option<String>,
) -> AgResult<ApiResponse<Account>> {
    let svc = &state.services;
    let mut account = get_account(svc, &account_id)?;
    if let Some(name) = account_name {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(AgError::validation("账号名称不能为空"));
        }
        account.account_name = name;
    }
    if let Some(g) = group_id {
        account.group_id = if g.is_empty() { None } else { Some(g) };
    }
    if let Some(n) = note {
        account.note = if n.is_empty() { None } else { Some(n) };
    }
    if let Some(e) = enabled {
        account.enabled = e;
    }
    // 编辑平台账号 ID（Qoder member_id 等）
    if let Some(p) = platform_account_id {
        account.platform_account_id = if p.is_empty() { None } else { Some(p) };
    }
    account.updated_at = now_rfc3339();
    svc.db.update_account(&account)?;
    logger::log_event(
        svc,
        "info",
        "account",
        &format!("账号 {} 已更新", account.account_name),
        Some(&account.platform_id),
        Some(&account.id),
    );
    Ok(ApiResponse::ok(account))
}

#[tauri::command]
pub async fn account_delete(
    state: State<'_, AppState>,
    account_id: String,
    keep_history: Option<bool>,
) -> AgResult<ApiResponse<String>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;
    let keep = keep_history
        .unwrap_or_else(|| svc.setting(SET_KEEP_HISTORY).as_deref() != Some("false"));
    // 删除凭证引用
    svc.creds.delete_token(&account_id)?;
    // 删除业务数据
    svc.db.delete_account(&account_id)?;
    if !keep {
        svc.db.delete_account_history(&account_id)?;
    }
    logger::log_event(
        &svc,
        "warn",
        "account",
        &format!("账号 {} 已删除（历史记录保留：{keep}）", account.account_name),
        Some(&account.platform_id),
        Some(&account_id),
    );
    Ok(ApiResponse::ok(format!(
        "账号已删除{}",
        if keep { "，历史记录已保留" } else { "，历史记录已清除" }
    )))
}

#[tauri::command]
pub async fn account_validate(
    state: State<'_, AppState>,
    account_id: String,
) -> AgResult<ApiResponse<String>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;
    let adapter = state.registry.get(&account.platform_id)?;
    let status = adapter.validate_auth(&account_id).await?;
    logger::log_event(
        &svc,
        "info",
        "account",
        &format!("账号 {} 授权校验结果：{}", account.account_name, status.as_str()),
        Some(&account.platform_id),
        Some(&account_id),
    );
    Ok(ApiResponse::ok(status.as_str().to_string()))
}

#[tauri::command]
pub async fn account_disconnect(
    state: State<'_, AppState>,
    account_id: String,
) -> AgResult<ApiResponse<String>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;
    let adapter = state.registry.get(&account.platform_id)?;
    let message = adapter.disconnect(&account_id).await?;
    logger::log_event(
        &svc,
        "warn",
        "account",
        &format!("账号 {} 已断开连接", account.account_name),
        Some(&account.platform_id),
        Some(&account_id),
    );
    Ok(ApiResponse::ok(message))
}

// ============ 凭据导入 ============

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct DesktopImportResult {
    pub imported: Vec<Account>,
    pub failed: Vec<DesktopImportFailure>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct DesktopImportFailure {
    pub label: String,
    pub message: String,
}

/// 扫描本机桌面端客户端登录数据，批量导入账号并完成登录配置
#[tauri::command]
pub async fn account_import_desktop(
    state: State<'_, AppState>,
    platform_id: String,
    group_id: Option<String>,
) -> AgResult<ApiResponse<DesktopImportResult>> {
    use crate::desktop_credential;

    let adapter = require_adapter(&state, &platform_id)?;
    if !adapter.login_methods().iter().any(|m| m == "desktop_import") {
        return Err(AgError::unsupported(&platform_id, "桌面端凭据导入"));
    }
    let found = desktop_credential::scan_platform(&platform_id)?;
    let mut imported = Vec::new();
    let mut failed = Vec::new();
    for cred in found {
        let now = now_rfc3339();
        let mut account = Account {
            id: uuid::Uuid::new_v4().to_string(),
            platform_id: platform_id.clone(),
            platform_account_id: None,
            account_name: cred.label.clone(),
            nickname: None,
            avatar_url: None,
            account_type: "personal".to_string(),
            group_id: group_id.clone(),
            note: Some("桌面端导入".to_string()),
            auth_status: AuthStatus::Pending,
            enabled: true,
            created_at: now.clone(),
            updated_at: now,
            last_verified_at: None,
            sort_order: 0,
            widget_visible: true,
        };
        // 先入库占位（Pending），否则 apply_credentials 内部的状态更新会因账号不存在而失败
        if let Err(e) = state.services.db.insert_account(&account) {
            failed.push(DesktopImportFailure {
                label: cred.label,
                message: e.message,
            });
            continue;
        }
        match adapter.apply_credentials(&account.id, &cred.credentials).await {
            Ok(outcome) => {
                // 二次导入覆盖：若存在同 platform_account_id 的失效旧账号，迁移到旧账号保持积分历史连续
                let mut target = account.clone();
                let mut placeholder_id: Option<String> = None;
                if let Some(paid) = &outcome.platform_account_id {
                    let filter = AccountFilter {
                        platform_id: Some(platform_id.clone()),
                        group_id: None,
                        auth_status: None,
                        enabled: None,
                        keyword: None,
                    };
                    if let Ok(existing) = state.services.db.list_accounts(&filter) {
                        for old in existing {
                            if old.id != account.id
                                && old.platform_account_id.as_deref() == Some(paid.as_str())
                                && old.auth_status != AuthStatus::Authorized
                            {
                                if let Ok(Some(bundle)) =
                                    state.services.creds.load_token(&account.id)
                                {
                                    let _ = state.services.creds.save_token(&old.id, &bundle);
                                }
                                target = old;
                                target.account_name = account.account_name.clone();
                                target.group_id = account.group_id.clone();
                                target.note = account.note.clone();
                                placeholder_id = Some(account.id.clone());
                                break;
                            }
                        }
                    }
                }
                target.auth_status = outcome.auth_status;
                target.platform_account_id = outcome.platform_account_id;
                if let Some(n) = outcome.nickname {
                    target.nickname = Some(n);
                }
                target.updated_at = now_rfc3339();
                state.services.db.update_account(&target)?;
                if let Some(pid) = placeholder_id {
                    let _ = state.services.db.delete_account(&pid);
                    let _ = state.services.creds.delete_token(&pid);
                }
                logger::log_event(
                    &state.services,
                    "info",
                    "account",
                    &format!("账号 {} 已从桌面端凭据导入", target.account_name),
                    Some(&platform_id),
                    Some(&target.id),
                );
                imported.push(target);
            }
            Err(e) => {
                // 导入失败：回滚占位账号与凭据，避免留下空壳记录
                let _ = state.services.db.delete_account(&account.id);
                let _ = state.services.creds.delete_token(&account.id);
                failed.push(DesktopImportFailure {
                    label: cred.label,
                    message: e.message,
                });
            }
        }
    }
    if imported.is_empty() && failed.is_empty() {
        return Err(AgError::user_action(
            "未在本机检测到可导入的桌面端登录数据，请先在官方客户端登录",
        ));
    }
    Ok(ApiResponse::ok(DesktopImportResult { imported, failed }))
}

/// 对已有账号应用手动粘贴的凭据（平台特定 JSON）
#[tauri::command]
pub async fn account_apply_token(
    state: State<'_, AppState>,
    account_id: String,
    credentials: serde_json::Value,
) -> AgResult<ApiResponse<AuthOutcome>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;
    let adapter = state.registry.get(&account.platform_id)?;
    if !adapter.login_methods().iter().any(|m| m == "token_paste") && account.platform_id != "workbuddy" {
        return Err(AgError::unsupported(&account.platform_id, "手动粘贴凭据"));
    }
    let outcome = adapter.apply_credentials(&account_id, &credentials).await?;
    // 二次导入覆盖：若存在同 platform_account_id 的失效旧账号，迁移到旧账号（保留积分历史）并删除新建占位号
    let mut final_outcome = outcome;
    if let Some(paid) = &final_outcome.platform_account_id {
        let filter = AccountFilter {
            platform_id: Some(account.platform_id.clone()),
            group_id: None,
            auth_status: None,
            enabled: None,
            keyword: None,
        };
        if let Ok(existing) = svc.db.list_accounts(&filter) {
            for old in existing {
                if old.id != account_id
                    && old.platform_account_id.as_deref() == Some(paid.as_str())
                    && old.auth_status != AuthStatus::Authorized
                {
                    // 将新凭据迁移到旧账号
                    if let Ok(Some(bundle)) = svc.creds.load_token(&account_id) {
                        let _ = svc.creds.save_token(&old.id, &bundle);
                    }
                    let mut target = old;
                    target.auth_status = final_outcome.auth_status.clone();
                    target.platform_account_id = final_outcome.platform_account_id.clone();
                    if let Some(n) = &final_outcome.nickname {
                        target.nickname = Some(n.clone());
                    }
                    target.last_verified_at = Some(now_rfc3339());
                    target.updated_at = now_rfc3339();
                    let _ = svc.db.update_account(&target);
                    // 删除新建的占位账号
                    let _ = svc.creds.delete_token(&account_id);
                    let _ = svc.db.delete_account(&account_id);
                    logger::log_event(
                        &svc,
                        "info",
                        "account",
                        &format!("二次导入覆盖：已更新旧账号 {}", target.account_name),
                        Some(&account.platform_id),
                        Some(&target.id),
                    );
                    final_outcome.account_id = target.id;
                    break;
                }
            }
        }
    }
    logger::log_event(
        &svc,
        "info",
        "auth",
        &format!("账号 {} 已应用粘贴凭据", account.account_name),
        Some(&account.platform_id),
        Some(&final_outcome.account_id),
    );
    Ok(ApiResponse::ok(final_outcome))
}

// ============ 分组 ============

#[tauri::command]
pub fn group_list(state: State<'_, AppState>) -> AgResult<ApiResponse<Vec<(String, String)>>> {
    Ok(ApiResponse::ok(state.services.db.list_groups()?))
}

#[tauri::command]
pub fn group_create(
    state: State<'_, AppState>,
    name: String,
) -> AgResult<ApiResponse<String>> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(AgError::validation("分组名称不能为空"));
    }
    let id = uuid::Uuid::new_v4().to_string();
    state.services.db.create_group(&id, &name)?;
    Ok(ApiResponse::ok(id))
}
