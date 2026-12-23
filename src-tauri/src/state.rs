//! 应用状态

use crate::adapters::Registry;
use crate::api_server::ApiServerState;
use crate::services::Services;
use std::sync::Arc;

pub struct AppState {
    pub services: Arc<Services>,
    pub registry: Arc<Registry>,
    pub api_server: ApiServerState,
}
