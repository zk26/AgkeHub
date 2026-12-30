/// 统一类型定义（与后端 models.rs 对应，snake_case）

export interface Capabilities {
  account_profile: boolean;
  credit_balance: boolean;
  usage_statistics: boolean;
  checkin_status: boolean;
  checkin_automation: boolean;
  manual_checkin: boolean;
  token_refresh: boolean;
}

export interface PlatformInfo {
  platform_id: string;
  platform_name: string;
  description: string;
  homepage_url: string;
  official_checkin_url: string | null;
  requires_config: boolean;
}

export interface PlatformSummary {
  platform_id: string;
  platform_name: string;
  status: string;
  account_count: number;
  capabilities: Capabilities;
  /** 支持的登录方式：desktop_import / token_paste / qr */
  login_methods: string[];
}

export type AuthStatus = "pending" | "authorized" | "expired" | "revoked" | "error";

export interface Account {
  id: string;
  platform_id: string;
  platform_account_id: string | null;
  account_name: string;
  nickname: string | null;
  avatar_url: string | null;
  account_type: string;
  group_id: string | null;
  note: string | null;
  auth_status: AuthStatus;
  enabled: boolean;
  created_at: string;
  updated_at: string;
  last_verified_at: string | null;
  /** 是否在桌面小组件中展示（默认 true） */
  widget_visible?: boolean;
}

export interface CreditInfo {
  account_id: string;
  platform_id: string;
  account_scope: string;
  total_credits: number | null;
  available_credits: number | null;
  used_credits: number | null;
  unit: string;
  data_status: "ok" | "unsupported" | "error";
  data_source: string | null;
  updated_at: string | null;
}

export interface CreditSnapshot {
  id: string;
  account_id: string;
  platform_id: string;
  total_credits: number | null;
  available_credits: number | null;
  used_credits: number | null;
  unit: string;
  recorded_at: string;
}

export interface QuotaPackage {
  id: string;
  account_id: string;
  platform_id: string;
  name: string | null;
  source: string | null;
  status: string | null;
  limit_value: number | null;
  used_value: number | null;
  remaining_value: number | null;
  unit: string | null;
  activated_at: string | null;
  expires_at: string | null;
  updated_at: string | null;
}

export interface CheckinRecord {
  id: string;
  account_id: string;
  platform_id: string;
  checkin_date: string;
  status: "success" | "failed" | "skipped";
  reward: string | null;
  operation_type: string;
  verified: boolean;
  source: string;
  created_at: string;
}

export interface CheckinStatusInfo {
  account_id: string;
  platform_id: string;
  checkin_date: string;
  status: "checked_in" | "not_checked_in" | "manual_required" | "unknown" | "failed" | "skipped";
}

export interface CheckinPrepareItem {
  account_id: string;
  platform_id: string;
  account_name: string;
  mode: "supported" | "manual_required" | "unsupported" | "unauthorized";
  reason: string | null;
}

export interface CheckinPrepareResult {
  supported: number;
  manual_required: number;
  unsupported: number;
  unauthorized: number;
  items: CheckinPrepareItem[];
}

export interface TaskRecord {
  id: string;
  task_type: string;
  platform_id: string | null;
  account_id: string | null;
  status: "pending" | "running" | "succeeded" | "failed" | "cancelled";
  error_code: string | null;
  error_message: string | null;
  progress_total: number;
  progress_done: number;
  payload: unknown;
  result: unknown;
  created_at: string;
  started_at: string | null;
  finished_at: string | null;
}

export interface ScheduledTask {
  id: string;
  name: string;
  task_type: string;
  schedule_kind: "daily" | "interval";
  schedule_time: string | null;
  interval_minutes: number | null;
  account_ids: string | null;
  platform_ids: string | null;
  enabled: boolean;
  last_run_at: string | null;
  next_run_at: string | null;
  last_result: string | null;
  created_at: string;
  updated_at: string;
}

export interface TaskLogEntry {
  id: number;
  task_id: string;
  level: string;
  message: string;
  created_at: string;
}

export interface LogEntry {
  id: number;
  level: string;
  category: string;
  message: string;
  platform_id: string | null;
  account_id: string | null;
  created_at: string;
}

export interface AuthStart {
  auth_url: string;
  redirect_uri: string;
  state: string;
  expires_in_seconds: number;
}

export interface AuthOutcome {
  account_id: string;
  platform_id: string;
  platform_account_id: string | null;
  nickname: string | null;
  auth_status: AuthStatus;
}

export interface DesktopImportFailure {
  label: string;
  message: string;
}

export interface DesktopImportResult {
  imported: Account[];
  failed: DesktopImportFailure[];
}

// ============ 其他 AI 工具余额 ============

export interface ExternalProvider {
  id: string;
  name: string;
  key_hint: string;
  currency: string;
  /** 是否支持 API Key 自动查询余额；false 时创建为手动记账 */
  api_query: boolean;
}

export interface ExternalEntry {
  id: string;
  name: string;
  provider_id: string | null;
  kind: "api" | "manual";
  currency: string;
  note: string | null;
  enabled: boolean;
  created_at: string;
  updated_at: string;
  /** 头像（base64 data URL，可空） */
  avatar?: string | null;
}

/** 条目 + 最新余额（扁平结构，对应 Rust #[serde(flatten)]） */
export interface ExternalEntryView {
  id: string;
  name: string;
  provider_id: string | null;
  kind: "api" | "manual";
  currency: string;
  note: string | null;
  enabled: boolean;
  created_at: string;
  /** 最新余额记录时间（可能为 null） */
  updated_at: string | null;
  balance: number | null;
  balance_source: string | null;
  /** 头像（base64 data URL，可空） */
  avatar?: string | null;
}

export interface ExternalBalanceRecord {
  id: string;
  entry_id: string;
  balance: number | null;
  currency: string;
  source: string;
  remark: string | null;
  recorded_at: string;
}

export interface ExternalTransaction {
  id: string;
  entry_id: string;
  tx_type: "recharge" | "consume" | "adjust";
  amount: number;
  currency: string;
  balance_after: number | null;
  remark: string | null;
  created_at: string;
}

export interface ExternalBalanceInfo {
  entry_id: string;
  name: string;
  provider_id: string | null;
  kind: string;
  currency: string;
  balance: number | null;
  data_status: "ok" | "error" | "no_data";
  message: string | null;
  updated_at: string | null;
}

export interface ExternalPage<T> {
  items: T[];
  total: number;
}

export interface ApiServerStatus {
  running: boolean;
  port: number | null;
  token: string | null;
  base_url: string | null;
}

export interface CreditRefreshItem {
  account_id: string;
  task_id: string | null;
  ok: boolean;
  credit: CreditInfo | null;
  error_code: string | null;
  error_message: string | null;
}

export interface CreditStatistics {
  total_available_credits: number | null;
  total_used_credits: number | null;
  unit: string | null;
  accounts_with_data: number;
  today_gained: number | null;
  last_7_days_delta: number | null;
  last_30_days_delta: number | null;
  platform_distribution: PlatformCreditDistribution[];
}

export interface PlatformCreditDistribution {
  platform_id: string;
  total_credits: number | null;
  available_credits: number | null;
  unit: string;
  account_count: number;
}

export interface CreditTrendSeries {
  account_id: string;
  platform_id: string;
  values: (number | null)[];
}

export interface CreditTrend {
  days: string[];
  total: (number | null)[];
  series: CreditTrendSeries[];
}

export interface PlatformConfigStatus {
  platform_id: string;
  ready: boolean;
  message: string;
}

export interface SettingsOverview {
  settings: [string, string][];
  platform_configs: PlatformConfigStatus[];
  widget_has_bg: boolean;
  bubble_has_bg: boolean;
}

/** 统一错误结构 */
export interface AgError {
  code: string;
  message: string;
  platform_id: string | null;
  account_id: string | null;
  retryable: boolean;
  request_id: string | null;
}

/** 后端统一响应 { success, data } */
export type ApiResponse<T> = { success: boolean; data: T };
