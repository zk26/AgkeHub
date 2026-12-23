//! 授权接口（对应规范 2.3）

use crate::commands::get_account;
use crate::error::{AgError, AgResult};
use crate::models::{ApiResponse, AuthOutcome, AuthStart};
use crate::services::logger;
use crate::state::AppState;
use tauri::State;

#[tauri::command]
pub async fn account_authorize(
    state: State<'_, AppState>,
    account_id: String,
) -> AgResult<ApiResponse<AuthStart>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;
    let adapter = state.registry.get(&account.platform_id)?;
    let start = adapter.authorize(&account_id).await?;
    Ok(ApiResponse::ok(start))
}

/// 接收 OAuth 回调。
/// 参数：account_id + (code + oauth_state) 或完整 callback_url。
#[tauri::command]
pub async fn account_authorization_callback(
    state: State<'_, AppState>,
    account_id: String,
    code: Option<String>,
    oauth_state: Option<String>,
    callback_url: Option<String>,
) -> AgResult<ApiResponse<AuthOutcome>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;

    // 支持用户直接粘贴回调 URL
    let (code, oauth_state) = if let Some(url) = &callback_url {
        let parsed = parse_callback_url(url)?;
        (parsed.0, parsed.1)
    } else {
        (
            code.ok_or_else(|| AgError::validation("缺少 code 参数"))?,
            oauth_state.ok_or_else(|| AgError::validation("缺少 oauth_state 参数"))?,
        )
    };
    if code.is_empty() || oauth_state.is_empty() {
        return Err(AgError::validation("code / state 不能为空"));
    }

    let adapter = state.registry.get(&account.platform_id)?;
    let outcome = adapter
        .complete_authorization(&account_id, &code, &oauth_state)
        .await?;
    logger::log_event(
        &svc,
        "info",
        "oauth",
        &format!("账号 {} 授权完成", account.account_name),
        Some(&account.platform_id),
        Some(&account_id),
    );
    Ok(ApiResponse::ok(outcome))
}

#[tauri::command]
pub async fn account_refresh_token(
    state: State<'_, AppState>,
    account_id: String,
) -> AgResult<ApiResponse<String>> {
    let svc = state.services.clone();
    let account = get_account(&svc, &account_id)?;
    let adapter = state.registry.get(&account.platform_id)?;
    adapter.refresh_auth(&account_id).await?;
    logger::log_event(
        &svc,
        "info",
        "oauth",
        &format!("账号 {} Token 已刷新", account.account_name),
        Some(&account.platform_id),
        Some(&account_id),
    );
    Ok(ApiResponse::ok("Token 已刷新".to_string()))
}

#[tauri::command]
pub async fn account_revoke_token(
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
        "oauth",
        &format!("账号 {} 凭证已撤销/清除", account.account_name),
        Some(&account.platform_id),
        Some(&account_id),
    );
    Ok(ApiResponse::ok(message))
}

/// 从回调 URL 中解析 code 与 state
fn parse_callback_url(url: &str) -> AgResult<(String, String)> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(AgError::validation("回调 URL 格式无效"));
    }
    let query = url.split('?').nth(1).unwrap_or("");
    let mut code = String::new();
    let mut state = String::new();
    for pair in query.split('&') {
        let mut it = pair.splitn(2, '=');
        match it.next().unwrap_or("") {
            "code" => code = it.next().unwrap_or("").to_string(),
            "state" => state = it.next().unwrap_or("").to_string(),
            _ => {}
        }
    }
    if code.is_empty() {
        return Err(AgError::validation("回调 URL 中未找到 code 参数"));
    }
    Ok((code, state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_callback_url() {
        let (code, state) =
            parse_callback_url("http://127.0.0.1:5000/callback?code=XYZ&state=abc").unwrap();
        assert_eq!(code, "XYZ");
        assert_eq!(state, "abc");
        assert!(parse_callback_url("http://127.0.0.1:1/callback?state=1").is_err());
        assert!(parse_callback_url("not-a-url").is_err());
    }
}
