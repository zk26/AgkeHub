//! Tauri Commands（前端调用接口层，对应规范第二章）

pub mod account;
pub mod auth;
pub mod checkin;
pub mod credit;
pub mod data;
pub mod external;
pub mod image;
pub mod logs;
pub mod platform;
pub mod schedule;
pub mod setting;
pub mod task;
pub mod update;
pub mod widget;

use crate::error::{AgError, AgResult};
use crate::models::Account;
use crate::services::Services;
use crate::state::AppState;
use std::sync::Arc;
use tauri::State;

pub fn get_account(svc: &Services, account_id: &str) -> AgResult<Account> {
    svc.db
        .account_by_id(account_id)?
        .ok_or_else(|| AgError::not_found("账号不存在"))
}

pub fn require_adapter(
    state: &AppState,
    platform_id: &str,
) -> AgResult<Arc<dyn crate::adapters::PlatformAdapter>> {
    state.registry.get(platform_id)
}
