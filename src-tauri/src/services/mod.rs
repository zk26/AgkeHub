//! 应用核心服务层

pub mod http;
pub mod logger;
pub mod task_manager;

use crate::credential::CredentialStore;
use crate::db::Db;
use std::sync::Mutex;
use tauri::Emitter;

pub use task_manager::TaskManager;

// ============ 运行时设置键 ============
pub const SET_MAX_CONCURRENCY: &str = "app.max_concurrency";
pub const SET_TIMEOUT_SECONDS: &str = "app.timeout_seconds";
pub const SET_RETRY_MAX_ATTEMPTS: &str = "app.retry_max_attempts";
pub const SET_KEEP_HISTORY: &str = "app.keep_history_on_delete";
pub const SET_TE_BASE_URL: &str = "trae_enterprise.base_url";
pub const SET_TE_APP_ID: &str = "trae_enterprise.app_id";
// 悬浮窗自定义
pub const SET_WIDGET_THEME: &str = "widget.theme";
pub const SET_WIDGET_OPACITY: &str = "widget.opacity";
pub const SET_WIDGET_TEXT_COLOR: &str = "widget.text_color";
pub const SET_WIDGET_BG_IMAGE: &str = "widget.bg_image";
pub const SET_WIDGET_TOPMOST: &str = "widget.topmost";
pub const SET_TRAY_SUMMARY: &str = "app.tray_summary";

/// 允许通过 settings_set 修改的非敏感配置键
pub const SETTING_KEYS_ALLOWED: &[&str] = &[
    SET_MAX_CONCURRENCY,
    SET_TIMEOUT_SECONDS,
    SET_RETRY_MAX_ATTEMPTS,
    SET_KEEP_HISTORY,
    SET_TE_BASE_URL,
    SET_TE_APP_ID,
    SET_WIDGET_THEME,
    SET_WIDGET_OPACITY,
    SET_WIDGET_TEXT_COLOR,
    SET_WIDGET_BG_IMAGE,
    SET_WIDGET_TOPMOST,
    SET_TRAY_SUMMARY,
];

pub fn default_setting(key: &str) -> Option<&'static str> {
    match key {
        SET_MAX_CONCURRENCY => Some("3"),
        SET_TIMEOUT_SECONDS => Some("30"),
        SET_RETRY_MAX_ATTEMPTS => Some("3"),
        SET_KEEP_HISTORY => Some("true"),
        _ => None,
    }
}

/// 核心服务容器
pub struct Services {
    pub db: Db,
    pub creds: CredentialStore,
    pub http: reqwest::Client,
    pub tasks: TaskManager,
    pub app: Mutex<Option<tauri::AppHandle>>,
}

impl Services {
    pub fn setting(&self, key: &str) -> Option<String> {
        self.db
            .get_setting(key)
            .or_else(|| default_setting(key).map(|s| s.to_string()))
    }

    pub fn emit(&self, event: &str, payload: &serde_json::Value) {
        if let Some(app) = self.app.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            let _ = app.emit(event, payload);
        }
    }
}
