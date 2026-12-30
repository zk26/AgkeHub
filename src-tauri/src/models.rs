//! 统一内部数据模型（对应规范第七章）

use serde::{Deserialize, Serialize};

/// 账号授权状态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthStatus {
    #[serde(rename = "pending")]
    Pending,
    #[serde(rename = "authorized")]
    Authorized,
    #[serde(rename = "expired")]
    Expired,
    #[serde(rename = "revoked")]
    Revoked,
    #[serde(rename = "error")]
    Error,
}

impl AuthStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            AuthStatus::Pending => "pending",
            AuthStatus::Authorized => "authorized",
            AuthStatus::Expired => "expired",
            AuthStatus::Revoked => "revoked",
            AuthStatus::Error => "error",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "authorized" => AuthStatus::Authorized,
            "expired" => AuthStatus::Expired,
            "revoked" => AuthStatus::Revoked,
            "error" => AuthStatus::Error,
            _ => AuthStatus::Pending,
        }
    }
}

/// 统一账号模型
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Account {
    pub id: String,
    pub platform_id: String,
    pub platform_account_id: Option<String>,
    pub account_name: String,
    pub nickname: Option<String>,
    pub avatar_url: Option<String>,
    pub account_type: String,
    pub group_id: Option<String>,
    pub note: Option<String>,
    pub auth_status: AuthStatus,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
    pub last_verified_at: Option<String>,
    /// 手动排序号（拖拽排序持久化；新账号 = MAX+1）
    #[serde(default)]
    pub sort_order: i64,
    /// 是否在桌面小组件中展示（积分中心卡片上的复选框控制）
    #[serde(default = "default_true")]
    pub widget_visible: bool,
}

fn default_true() -> bool {
    true
}

/// 账号列表过滤条件
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct AccountFilter {
    pub platform_id: Option<String>,
    pub group_id: Option<String>,
    pub auth_status: Option<String>,
    pub enabled: Option<bool>,
    pub keyword: Option<String>,
}

/// 账号创建参数
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct AccountNew {
    pub platform_id: String,
    pub account_name: String,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub platform_account_id: Option<String>,
    #[serde(default = "default_account_type")]
    pub account_type: String,
    #[serde(default)]
    pub note: Option<String>,
}

fn default_account_type() -> String {
    "personal".to_string()
}

/// 平台能力声明（对应规范 3.2）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Capabilities {
    pub account_profile: bool,
    pub credit_balance: bool,
    pub usage_statistics: bool,
    pub checkin_status: bool,
    pub checkin_automation: bool,
    pub manual_checkin: bool,
    pub token_refresh: bool,
}

/// 平台信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PlatformInfo {
    pub platform_id: String,
    pub platform_name: String,
    pub description: String,
    pub homepage_url: String,
    /// 经过验证的官方签到入口（None 表示未验证，禁止打开）
    pub official_checkin_url: Option<String>,
    /// 该平台是否需要用户先在设置中配置凭证/组织参数
    pub requires_config: bool,
}

/// 平台汇总（platform_list 返回项）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct PlatformSummary {
    pub platform_id: String,
    pub platform_name: String,
    pub status: String,
    pub account_count: i64,
    pub capabilities: Capabilities,
    /// 支持的登录方式：desktop_import / token_paste / qr
    pub login_methods: Vec<String>,
}

/// 积分模型
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CreditInfo {
    pub account_id: String,
    pub platform_id: String,
    pub account_scope: String,
    pub total_credits: Option<f64>,
    pub available_credits: Option<f64>,
    pub used_credits: Option<f64>,
    pub unit: String,
    /// ok / unsupported / error
    pub data_status: String,
    pub data_source: Option<String>,
    pub updated_at: Option<String>,
}

/// 积分历史快照
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CreditSnapshot {
    pub id: String,
    pub account_id: String,
    pub platform_id: String,
    pub total_credits: Option<f64>,
    pub available_credits: Option<f64>,
    pub used_credits: Option<f64>,
    pub unit: String,
    pub recorded_at: String,
}

/// 组织资源包（配额，非个人积分余额）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct QuotaPackage {
    pub id: String,
    pub account_id: String,
    pub platform_id: String,
    pub name: Option<String>,
    pub source: Option<String>,
    pub status: Option<String>,
    pub limit_value: Option<f64>,
    pub used_value: Option<f64>,
    pub remaining_value: Option<f64>,
    pub unit: Option<String>,
    pub activated_at: Option<String>,
    pub expires_at: Option<String>,
    pub updated_at: Option<String>,
}

/// 签到操作类型
pub const CHECKIN_OP_API: &str = "api";
pub const CHECKIN_OP_MANUAL: &str = "manual_confirmation";

/// 签到记录
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CheckinRecord {
    pub id: String,
    pub account_id: String,
    pub platform_id: String,
    pub checkin_date: String,
    /// success / failed / skipped
    pub status: String,
    pub reward: Option<String>,
    /// api / manual_confirmation
    pub operation_type: String,
    pub verified: bool,
    /// platform_api / user_confirmation
    pub source: String,
    pub created_at: String,
}

/// 签到状态
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CheckinStatusInfo {
    pub account_id: String,
    pub platform_id: String,
    pub checkin_date: String,
    /// checked_in / not_checked_in / manual_required / unknown
    pub status: String,
}

/// 批量签到准备结果项
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CheckinPrepareItem {
    pub account_id: String,
    pub platform_id: String,
    pub account_name: String,
    /// supported / manual_required / unsupported / unauthorized
    pub mode: String,
    pub reason: Option<String>,
}

/// 批量签到准备结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CheckinPrepareResult {
    pub supported: usize,
    pub manual_required: usize,
    pub unsupported: usize,
    pub unauthorized: usize,
    pub items: Vec<CheckinPrepareItem>,
}

/// 任务记录
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TaskRecord {
    pub id: String,
    pub task_type: String,
    pub platform_id: Option<String>,
    pub account_id: Option<String>,
    /// pending / running / succeeded / failed / cancelled
    pub status: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub progress_total: i64,
    pub progress_done: i64,
    pub payload: Option<serde_json::Value>,
    pub result: Option<serde_json::Value>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

/// 定时任务（任务中心：定时签到 / 定时积分刷新 / 定时校验）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ScheduledTask {
    pub id: String,
    pub name: String,
    /// checkin / credit_refresh / validate_accounts
    pub task_type: String,
    /// daily（每天 HH:MM）/ interval（每隔 N 分钟）
    pub schedule_kind: String,
    /// daily 用："HH:MM"
    pub schedule_time: Option<String>,
    /// interval 用：分钟
    pub interval_minutes: Option<i64>,
    /// 限定账号 id JSON 数组；空 = 全部
    pub account_ids: Option<String>,
    /// 限定平台 id JSON 数组；空 = 全部
    pub platform_ids: Option<String>,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub last_result: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 任务日志
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TaskLogEntry {
    pub id: i64,
    pub task_id: String,
    pub level: String,
    pub message: String,
    pub created_at: String,
}

/// 应用日志
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct LogEntry {
    pub id: i64,
    pub level: String,
    pub category: String,
    pub message: String,
    pub platform_id: Option<String>,
    pub account_id: Option<String>,
    pub created_at: String,
}

/// Token 凭证束（仅存于系统安全凭证库，不落库）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenBundle {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default = "default_token_type")]
    pub token_type: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub open_id: Option<String>,
    /// 平台扩展字段（device_id / region / pat 等），随凭证一起加密保存
    #[serde(default)]
    pub extra: std::collections::BTreeMap<String, serde_json::Value>,
}

fn default_token_type() -> String {
    "Bearer".to_string()
}

impl TokenBundle {
    pub fn new(access_token: impl Into<String>) -> Self {
        Self {
            access_token: access_token.into(),
            refresh_token: None,
            expires_at: None,
            token_type: default_token_type(),
            scope: None,
            open_id: None,
            extra: Default::default(),
        }
    }

    pub fn with_refresh(mut self, token: impl Into<String>) -> Self {
        self.refresh_token = Some(token.into());
        self
    }

    pub fn extra_str(&self, key: &str) -> Option<String> {
        self.extra.get(key).and_then(|v| v.as_str().map(String::from))
    }

    pub fn set_extra(&mut self, key: &str, value: impl Into<serde_json::Value>) {
        self.extra.insert(key.to_string(), value.into());
    }
}

impl TokenBundle {
    /// Token 是否即将过期（提前 5 分钟）
    pub fn is_expiring(&self) -> bool {
        match &self.expires_at {
            Some(t) => match chrono::DateTime::parse_from_rfc3339(t) {
                Ok(dt) => dt
                    .signed_duration_since(chrono::Utc::now())
                    .num_minutes()
                    < 5,
                Err(_) => true,
            },
            None => true,
        }
    }
}

/// 授权启动信息
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct AuthStart {
    pub auth_url: String,
    pub redirect_uri: String,
    pub state: String,
    pub expires_in_seconds: i64,
}

/// 授权完成结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct AuthOutcome {
    pub account_id: String,
    pub platform_id: String,
    pub platform_account_id: Option<String>,
    pub nickname: Option<String>,
    pub auth_status: AuthStatus,
}

/// 账号资料补丁
#[derive(Debug, Clone, Default)]
pub struct ProfilePatch {
    pub nickname: Option<String>,
    pub avatar_url: Option<String>,
    pub platform_account_id: Option<String>,
}

/// 用量事件
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct UsageEvent {
    pub event_id: Option<String>,
    pub timestamp: Option<String>,
    pub source: Option<String>,
    pub operation: Option<String>,
    pub model_tier: Option<String>,
    pub credits: Option<f64>,
    pub cost: Option<f64>,
}

/// 用量统计结果（企业维度，非个人余额）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct UsageData {
    pub account_id: String,
    pub platform_id: String,
    pub start: Option<String>,
    pub end: Option<String>,
    pub events: Vec<UsageEvent>,
    pub total_credits_used: f64,
    pub unit: String,
    pub note: Option<String>,
}

/// 积分统计（credit_statistics）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CreditStatistics {
    /// 当前可信积分总量（同单位聚合，仅 data_status = ok）
    pub total_available_credits: Option<f64>,
    /// 已使用积分合计（同上口径：total - available 的已消耗部分）
    pub total_used_credits: Option<f64>,
    pub unit: Option<String>,
    pub accounts_with_data: usize,
    pub today_gained: Option<f64>,
    pub last_7_days_delta: Option<f64>,
    pub last_30_days_delta: Option<f64>,
    pub platform_distribution: Vec<PlatformCreditDistribution>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct PlatformCreditDistribution {
    pub platform_id: String,
    pub total_credits: Option<f64>,
    pub available_credits: Option<f64>,
    pub unit: String,
    pub account_count: usize,
}

/// 统一响应包装
#[derive(Debug, Serialize)]
pub struct ApiResponse<T: Serialize> {
    pub success: bool,
    pub data: T,
}

impl<T: Serialize> ApiResponse<T> {
    pub fn ok(data: T) -> Self {
        Self { success: true, data }
    }
}

/// 今日日期字符串（本地时区）
pub fn today_date() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// 当前 UTC 时间（RFC 3339）
pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

// ============ 其他 AI 工具余额（external） ============

/// 其他 AI 工具条目：kind = "api"（内置平台 API Key 自动查询）/"manual"（手动记账）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ExternalEntry {
    pub id: String,
    pub name: String,
    /// 内置平台 ID（deepseek / moonshot / siliconflow / openai），手动条目为 None
    pub provider_id: Option<String>,
    pub kind: String,
    pub currency: String,
    pub note: Option<String>,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
    /// 头像（base64 data URL，可空；列表/悬浮组件展示，空则回退首字母色块）
    #[serde(default)]
    pub avatar: Option<String>,
}

/// 条目创建参数
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ExternalEntryNew {
    pub name: String,
    pub provider_id: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    /// 自定义平台的 OpenAI 兼容接口地址（存凭据库，不进 DB）
    #[serde(default)]
    pub base_url: Option<String>,
    /// 头像（base64 data URL，可空）
    #[serde(default)]
    pub avatar: Option<String>,
}

/// 余额快照记录：source = api_query / manual_edit / transaction
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ExternalBalanceRecord {
    pub id: String,
    pub entry_id: String,
    pub balance: Option<f64>,
    pub currency: String,
    pub source: String,
    pub remark: Option<String>,
    pub recorded_at: String,
}

/// 手动记账流水：tx_type = recharge（充值）/ consume（消耗）/ adjust（调整）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ExternalTransaction {
    pub id: String,
    pub entry_id: String,
    pub tx_type: String,
    pub amount: f64,
    pub currency: String,
    pub balance_after: Option<f64>,
    pub remark: Option<String>,
    pub created_at: String,
}

/// 余额查询结果（命令与 HTTP API 统一返回结构）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ExternalBalanceInfo {
    pub entry_id: String,
    pub name: String,
    pub provider_id: Option<String>,
    pub kind: String,
    pub currency: String,
    pub balance: Option<f64>,
    /// ok / error / no_data
    pub data_status: String,
    pub message: Option<String>,
    pub updated_at: Option<String>,
}
