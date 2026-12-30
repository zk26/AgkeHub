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
/// 悬浮窗卡片颜色（#RRGGBB，空 = 主题面板色）与不透明度（0-255，255 不透明）
pub const SET_WIDGET_CARD_COLOR: &str = "widget.card_color";
pub const SET_WIDGET_CARD_ALPHA: &str = "widget.card_alpha";
/// 余额气泡外观与位置
pub const SET_BUBBLE_BG_IMAGE: &str = "bubble.bg_image";
pub const SET_BUBBLE_OPACITY: &str = "bubble.opacity";
pub const SET_BUBBLE_POSITION: &str = "bubble.position";
/// 余额气泡/详情面板字体色与卡片颜色、卡片不透明度
pub const SET_BUBBLE_TEXT_COLOR: &str = "bubble.text_color";
pub const SET_BUBBLE_CARD_COLOR: &str = "bubble.card_color";
pub const SET_BUBBLE_CARD_ALPHA: &str = "bubble.card_alpha";
/// 余额气泡尺寸（像素）：默认高 42（旧值 34 的 1.25 倍）、宽 148
pub const SET_BUBBLE_WIDTH: &str = "bubble.width";
pub const SET_BUBBLE_HEIGHT: &str = "bubble.height";
/// 余额气泡显示内容：balance_pct（余额·百分比，默认）/ balance / balance_name / name_balance_pct
pub const SET_BUBBLE_CONTENT: &str = "bubble.content";
/// 余额气泡是否置顶（"1" 开，默认）
pub const SET_BUBBLE_TOPMOST: &str = "bubble.topmost";
/// 余额气泡开关（"1" 开 / "0" 关）
pub const SET_TRAY_BADGE: &str = "tray_badge.enabled";
/// 余额气泡配色跟随应用主题（"1" 跟随 / "0" 独立）
pub const SET_BUBBLE_THEME_FOLLOW: &str = "bubble.theme_follow";
/// 面板账户行排序：custom（账户管理顺序，默认）/ balance_desc / balance_asc
pub const SET_PANEL_SORT: &str = "panel.sort";
/// 主页自动刷新间隔（秒，0 = 关闭）
pub const SET_HOME_REFRESH_SECS: &str = "app.home_refresh_secs";
/// 余额气泡积分刷新间隔（秒，60-3600，默认 300）
pub const SET_BADGE_REFRESH_SECS: &str = "badge.refresh_secs";
/// 桌面小组件积分自动刷新间隔（秒，0 = 关闭，默认 300）
pub const SET_WIDGET_REFRESH_SECS: &str = "widget.refresh_secs";
/// 打开主程序自动加载桌面小插件（"1" 开）
pub const SET_AUTO_WIDGET: &str = "app.auto_widget";
/// 桌面小组件自定义尺寸（"宽,高" 逻辑像素；空 = 默认尺寸）
pub const SET_WIDGET_SIZE: &str = "widget.size";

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
    SET_WIDGET_CARD_COLOR,
    SET_WIDGET_CARD_ALPHA,
    SET_BUBBLE_BG_IMAGE,
    SET_BUBBLE_OPACITY,
    SET_BUBBLE_POSITION,
    SET_BUBBLE_TEXT_COLOR,
    SET_BUBBLE_CARD_COLOR,
    SET_BUBBLE_CARD_ALPHA,
    SET_BUBBLE_WIDTH,
    SET_BUBBLE_HEIGHT,
    SET_BUBBLE_CONTENT,
    SET_BUBBLE_TOPMOST,
    SET_BUBBLE_THEME_FOLLOW,
    SET_TRAY_BADGE,
    SET_HOME_REFRESH_SECS,
    SET_BADGE_REFRESH_SECS,
    SET_WIDGET_REFRESH_SECS,
    SET_AUTO_WIDGET,
    SET_WIDGET_SIZE,
    SET_PANEL_SORT,
];

pub fn default_setting(key: &str) -> Option<&'static str> {
    match key {
        SET_MAX_CONCURRENCY => Some("3"),
        SET_TIMEOUT_SECONDS => Some("30"),
        SET_RETRY_MAX_ATTEMPTS => Some("3"),
        SET_KEEP_HISTORY => Some("true"),
        SET_HOME_REFRESH_SECS => Some("0"),
        SET_BADGE_REFRESH_SECS => Some("300"),
        SET_WIDGET_REFRESH_SECS => Some("300"),
        SET_BUBBLE_WIDTH => Some("148"),
        SET_BUBBLE_HEIGHT => Some("42"),
        SET_BUBBLE_CONTENT => Some("balance_pct"),
        SET_BUBBLE_TOPMOST => Some("1"),
        SET_PANEL_SORT => Some("custom"),
        _ => None,
    }
}

/// 面板行排序（panel.sort）：custom=账户管理顺序（默认）/ asc=余额升序 / desc=余额降序。
/// 稳定排序：余额相同（或缺失按 0）时保持原相对顺序。
pub fn sort_by_value<T, F: Fn(&T) -> f64>(rows: &mut [T], mode: &str, key: F) {
    match mode {
        "asc" => rows.sort_by(|a, b| {
            key(a)
                .partial_cmp(&key(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        }),
        "desc" => rows.sort_by(|a, b| {
            key(b)
                .partial_cmp(&key(a))
                .unwrap_or(std::cmp::Ordering::Equal)
        }),
        _ => {}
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
