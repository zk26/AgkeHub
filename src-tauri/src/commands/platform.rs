//! 平台管理接口

use crate::adapters::{qoder::QoderAdapter, trae::TraeAdapter, trae_enterprise::TraeEnterpriseAdapter, workbuddy::WorkBuddyAdapter, PlatformAdapter};
use crate::commands::{require_adapter};
use crate::error::{AgError, AgResult};
use crate::models::{ApiResponse, Capabilities, PlatformSummary};
use crate::state::AppState;
use std::sync::Arc;
use tauri::State;

#[tauri::command]
pub fn platform_list(state: State<'_, AppState>) -> AgResult<ApiResponse<Vec<PlatformSummary>>> {
    let mut out = Vec::new();
    for adapter in state.registry.list() {
        let info = adapter.info();
        let account_count = state.services.db.count_accounts_by_platform(&info.platform_id)?;
        out.push(PlatformSummary {
            platform_id: info.platform_id,
            platform_name: info.platform_name,
            status: "available".to_string(),
            account_count,
            capabilities: adapter.capabilities(),
            login_methods: adapter.login_methods(),
        });
    }
    Ok(ApiResponse::ok(out))
}

#[tauri::command]
pub fn platform_get_capabilities(
    state: State<'_, AppState>,
    platform_id: String,
) -> AgResult<ApiResponse<Capabilities>> {
    let adapter = require_adapter(&state, &platform_id)?;
    Ok(ApiResponse::ok(adapter.capabilities()))
}

/// 注册内置平台适配器（幂等：已注册时直接返回现状）
#[tauri::command]
pub fn platform_register(
    state: State<'_, AppState>,
    platform_id: String,
) -> AgResult<ApiResponse<PlatformSummary>> {
    if state.registry.contains(&platform_id) {
        let adapter = state.registry.get(&platform_id)?;
        let info = adapter.info();
        let account_count = state.services.db.count_accounts_by_platform(&info.platform_id)?;
        return Ok(ApiResponse::ok(PlatformSummary {
            platform_id: info.platform_id,
            platform_name: info.platform_name,
            status: "available".to_string(),
            account_count,
            capabilities: adapter.capabilities(),
            login_methods: adapter.login_methods(),
        }));
    }
    let adapter: Arc<dyn PlatformAdapter> = match platform_id.as_str() {
        "workbuddy" => Arc::new(WorkBuddyAdapter::new(state.services.clone())),
        "trae" => Arc::new(TraeAdapter::new(state.services.clone())),
        "trae_enterprise" => Arc::new(TraeEnterpriseAdapter::new(state.services.clone())),
        "qoder" => Arc::new(QoderAdapter::new(state.services.clone())),
        _ => {
            return Err(AgError::validation(format!(
                "未知的内置平台：{platform_id}"
            )))
        }
    };
    // 初始化检查：适配器必须能返回信息与能力声明
    let _ = adapter.info();
    let _ = adapter.capabilities();
    state.registry.register(adapter.clone())?;
    let info = adapter.info();
    let account_count = state.services.db.count_accounts_by_platform(&info.platform_id)?;
    Ok(ApiResponse::ok(PlatformSummary {
        platform_id: info.platform_id,
        platform_name: info.platform_name,
        status: "available".to_string(),
        account_count,
        capabilities: adapter.capabilities(),
        login_methods: adapter.login_methods(),
    }))
}

/// 平台特定扩展操作（不进入核心统一模型）
#[tauri::command]
pub async fn platform_adapter_action(
    state: State<'_, AppState>,
    platform_id: String,
    action: String,
    account_id: Option<String>,
    params: Option<serde_json::Value>,
) -> AgResult<ApiResponse<serde_json::Value>> {
    let adapter = require_adapter(&state, &platform_id)?;
    let result = adapter
        .adapter_action(account_id.as_deref(), &action, &params.unwrap_or_default())
        .await?;
    crate::services::logger::log_event(
        &state.services,
        "info",
        "adapter",
        &format!("执行 {platform_id} 扩展操作 {action} 成功"),
        Some(&platform_id),
        account_id.as_deref(),
    );
    Ok(ApiResponse::ok(result))
}
