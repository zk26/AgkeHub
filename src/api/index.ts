/// Tauri Command 调用封装（前端 API 层）
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  Account,
  ApiResponse,
  AuthOutcome,
  AuthStart,
  CheckinPrepareResult,
  CheckinRecord,
  CheckinStatusInfo,
  CreditInfo,
  CreditRefreshItem,
  CreditSnapshot,
  CreditStatistics,
  CreditTrend,
  DesktopImportResult,
  ExternalBalanceRecord,
  ExternalBalanceInfo,
  ExternalEntry,
  ExternalEntryView,
  ExternalPage,
  ExternalProvider,
  ExternalTransaction,
  ApiServerStatus,
  LogEntry,
  PlatformSummary,
  SettingsOverview,
  TaskLogEntry,
  TaskRecord,
  ScheduledTask,
} from "./types";

export type { ApiResponse };

/**
 * 统一调用：后端返回 { success, data }，错误为 AgError 结构。
 * Tauri 的失败值可能是对象、JSON 文本或纯字符串，这里统一还原成带 message 的 Error，
 * 避免界面只显示兜底文案而丢失真实原因。
 */
function toCallError(err: unknown): Error {
  if (err instanceof Error) return err;
  if (typeof err === "string") {
    const text = err.trim();
    if (text.startsWith("{")) {
      try {
        const parsed = JSON.parse(text) as { message?: unknown };
        if (typeof parsed.message === "string" && parsed.message) {
          return new Error(parsed.message);
        }
      } catch {
        /* 非 JSON，按原文处理 */
      }
    }
    return new Error(text || "调用失败");
  }
  if (err && typeof err === "object") {
    const obj = err as { message?: unknown; error?: unknown };
    if (typeof obj.message === "string" && obj.message) return new Error(obj.message);
    if (typeof obj.error === "string" && obj.error) return toCallError(obj.error);
    try {
      return new Error(JSON.stringify(err));
    } catch {
      /* ignore */
    }
  }
  return new Error(String(err ?? "调用失败"));
}

/** 顶层参数键转 camelCase（Tauri 2 命令默认按 camelCase 匹配参数） */
function toCamelKey(key: string): string {
  return key.includes("_")
    ? key.replace(/_([a-zA-Z0-9])/g, (_, c: string) => c.toUpperCase())
    : key;
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  // 只转换顶层键；嵌套对象（如 filter）保持原样交给 serde 按结构体字段反序列化
  const converted = args
    ? Object.fromEntries(Object.entries(args).map(([k, v]) => [toCamelKey(k), v]))
    : undefined;
  try {
    const res = await invoke<ApiResponse<T>>(cmd, converted);
    return res.data;
  } catch (err) {
    throw toCallError(err);
  }
}

// ============ 平台 ============
export const platformList = () => call<PlatformSummary[]>("platform_list");
export const platformGetCapabilities = (platformId: string) =>
  call<PlatformSummary["capabilities"]>("platform_get_capabilities", { platform_id: platformId });
export const platformRegister = (platformId: string) =>
  call<PlatformSummary>("platform_register", { platform_id: platformId });
export const platformAdapterAction = (
  platformId: string,
  action: string,
  accountId?: string,
  params?: unknown,
) =>
  call<unknown>("platform_adapter_action", {
    platform_id: platformId,
    action,
    account_id: accountId ?? null,
    params: params ?? null,
  });

// ============ 账号 ============
export interface AccountFilterInput {
  platform_id?: string | null;
  group_id?: string | null;
  auth_status?: string | null;
  enabled?: boolean | null;
  keyword?: string | null;
}

export const accountAdd = (input: {
  platform_id: string;
  account_name: string;
  group_id?: string | null;
  platform_account_id?: string | null;
  account_type?: string | null;
  note?: string | null;
}) => call<Account>("account_add", input);

export const accountList = (filter?: AccountFilterInput) =>
  call<Account[]>("account_list", { filter: filter ?? null });

export const accountGet = (accountId: string) =>
  call<Account>("account_get", { account_id: accountId });

export const accountUpdate = (input: {
  account_id: string;
  account_name?: string | null;
  group_id?: string | null;
  note?: string | null;
  enabled?: boolean | null;
  platform_account_id?: string | null;
}) => call<Account>("account_update", input);

export const accountDelete = (accountId: string, keepHistory?: boolean) =>
  call<string>("account_delete", { account_id: accountId, keep_history: keepHistory ?? null });

export const accountReorder = (accountIds: string[]) =>
  call<string>("account_reorder", { account_ids: accountIds });

export const accountSetWidgetVisible = (accountId: string, visible: boolean) =>
  call<string>("account_set_widget_visible", { account_id: accountId, visible });

export const accountValidate = (accountId: string) =>
  call<string>("account_validate", { account_id: accountId });

export const accountDisconnect = (accountId: string) =>
  call<string>("account_disconnect", { account_id: accountId });

export const groupList = () => call<[string, string][]>("group_list");
export const groupCreate = (name: string) => call<string>("group_create", { name });

// ============ 凭据导入 ============
export const accountImportDesktop = (platformId: string, groupId?: string | null) =>
  call<DesktopImportResult>("account_import_desktop", {
    platform_id: platformId,
    group_id: groupId ?? null,
  });

export const accountApplyToken = (accountId: string, credentials: Record<string, unknown>) =>
  call<AuthOutcome>("account_apply_token", { account_id: accountId, credentials });

// ============ 授权 ============
export const accountAuthorize = (accountId: string) =>
  call<AuthStart>("account_authorize", { account_id: accountId });

export const accountAuthorizationCallback = (input: {
  account_id: string;
  code?: string | null;
  oauth_state?: string | null;
  callback_url?: string | null;
}) => call<AuthOutcome>("account_authorization_callback", input);

export const accountRefreshToken = (accountId: string) =>
  call<string>("account_refresh_token", { account_id: accountId });

export const accountRevokeToken = (accountId: string) =>
  call<string>("account_revoke_token", { account_id: accountId });

// ============ 积分 ============
export const creditGet = (accountId: string, forceRefresh?: boolean) =>
  call<CreditInfo>("credit_get", { account_id: accountId, force_refresh: forceRefresh ?? null });

export const creditRefreshAll = (input?: {
  platform_ids?: string[] | null;
  account_ids?: string[] | null;
  max_concurrency?: number | null;
}) =>
  call<CreditRefreshItem[]>("credit_refresh_all", {
    platform_ids: input?.platform_ids ?? null,
    account_ids: input?.account_ids ?? null,
    max_concurrency: input?.max_concurrency ?? null,
  });

export interface CreditHistoryPage {
  items: CreditSnapshot[];
  total: number;
}
export const creditHistory = (input: {
  account_id: string;
  start_date?: string | null;
  end_date?: string | null;
  page?: number | null;
  page_size?: number | null;
}) => call<CreditHistoryPage>("credit_history", input);

export const creditStatistics = () => call<CreditStatistics>("credit_statistics");

export const creditTrend = (days?: number) =>
  call<CreditTrend>("credit_trend", { days: days ?? 14 });

// 账号级查询频率（优先级高于全局刷新）
export interface CreditQueryConfig {
  mode: "global" | "never" | "monthly";
  reset_day: number | null;
  force: boolean;
}

export const creditQueryConfigGet = (accountId: string) =>
  call<CreditQueryConfig>("credit_query_config_get", { account_id: accountId });

export const creditQueryConfigSet = (accountId: string, cfg: CreditQueryConfig) =>
  call<string>("credit_query_config_set", { account_id: accountId, cfg });

// ============ 签到 ============
export const checkinGetStatus = (accountId: string) =>
  call<CheckinStatusInfo>("checkin_get_status", { account_id: accountId });

export const checkinGetAllStatus = () => call<CheckinStatusInfo[]>("checkin_get_all_status");

export const checkinPrepareBatch = (input?: {
  account_ids?: string[] | null;
  platform_ids?: string[] | null;
}) =>
  call<CheckinPrepareResult>("checkin_prepare_batch", {
    account_ids: input?.account_ids ?? null,
    platform_ids: input?.platform_ids ?? null,
  });

export const checkinExecute = (accountId: string) =>
  call<{ task_id: string }>("checkin_execute", { account_id: accountId });

export const checkinConfirmManual = (input: {
  account_id: string;
  checkin_date: string;
  status: "success" | "failed" | "skipped";
  reward?: string | null;
}) => call<CheckinRecord>("checkin_confirm_manual", input);

export interface CheckinHistoryPage {
  items: CheckinRecord[];
  total: number;
}
export const checkinHistory = (input?: {
  account_id?: string | null;
  platform_id?: string | null;
  start_date?: string | null;
  end_date?: string | null;
  page?: number | null;
  page_size?: number | null;
}) =>
  call<CheckinHistoryPage>("checkin_history", {
    account_id: input?.account_id ?? null,
    platform_id: input?.platform_id ?? null,
    start_date: input?.start_date ?? null,
    end_date: input?.end_date ?? null,
    page: input?.page ?? null,
    page_size: input?.page_size ?? null,
  });

export const checkinOpenOfficial = (accountId: string) =>
  call<string>("checkin_open_official", { account_id: accountId });

// ============ 任务 ============
export const taskCreate = (input: {
  task_type: string;
  account_ids?: string[] | null;
  platform_ids?: string[] | null;
}) => call<{ task_ids: string[] }>("task_create", input);

export const taskGet = (taskId: string) => call<TaskRecord>("task_get", { task_id: taskId });

export interface TaskPage {
  items: TaskRecord[];
  total: number;
}
export const taskList = (input?: {
  status?: string | null;
  task_type?: string | null;
  page?: number | null;
  page_size?: number | null;
}) =>
  call<TaskPage>("task_list", {
    status: input?.status ?? null,
    task_type: input?.task_type ?? null,
    page: input?.page ?? null,
    page_size: input?.page_size ?? null,
  });

export const taskCancel = (taskId: string) => call<string>("task_cancel", { task_id: taskId });

export const taskRetry = (taskId: string) =>
  call<{ task_ids: string[] }>("task_retry", { task_id: taskId });

export const taskGetProgress = (taskId: string) =>
  call<{ task_id: string; status: string; progress_done: number; progress_total: number }>(
    "task_get_progress",
    { task_id: taskId },
  );

export const taskGetLogs = (taskId: string) =>
  call<TaskLogEntry[]>("task_get_logs", { task_id: taskId });

// ============ 定时任务 ============
export const scheduledTaskList = () =>
  call<{ items: ScheduledTask[] }>("scheduled_task_list");

export const scheduledTaskSave = (input: {
  id?: string | null;
  name: string;
  task_type: string;
  schedule_kind: string;
  schedule_time?: string | null;
  interval_minutes?: number | null;
  account_ids?: string[] | null;
  platform_ids?: string[] | null;
  enabled?: boolean | null;
}) => call<ScheduledTask>("scheduled_task_save", input);

export const scheduledTaskDelete = (id: string) =>
  call<string>("scheduled_task_delete", { id });

export const scheduledTaskToggle = (id: string, enabled: boolean) =>
  call<ScheduledTask>("scheduled_task_toggle", { id, enabled });

export const scheduledTaskRunNow = (id: string) =>
  call<string>("scheduled_task_run_now", { id });

// ============ 日志 ============
export interface LogPage {
  items: LogEntry[];
  total: number;
}
export const logList = (input?: {
  level?: string | null;
  category?: string | null;
  keyword?: string | null;
  page?: number | null;
  page_size?: number | null;
}) =>
  call<LogPage>("log_list", {
    level: input?.level ?? null,
    category: input?.category ?? null,
    keyword: input?.keyword ?? null,
    page: input?.page ?? null,
    page_size: input?.page_size ?? null,
  });

export const logGet = (logId: number) => call<LogEntry>("log_get", { log_id: logId });

export const logClear = () => call<number>("log_clear");

export const logExport = (destPath: string) =>
  call<number>("log_export", { dest_path: destPath });

// ============ 设置 ============
export const settingsGetAll = () => call<SettingsOverview>("settings_get_all");

export const settingsSet = (key: string, value: string) =>
  call<string>("settings_set", { key, value });

export const platformCredentialSet = (platformId: string, name: string, value: string) =>
  call<string>("platform_credential_set", { platform_id: platformId, name, value });

export const platformCredentialDelete = (platformId: string, name: string) =>
  call<string>("platform_credential_delete", { platform_id: platformId, name });

export const databaseBackup = (destPath: string) =>
  call<string>("database_backup", { dest_path: destPath });

// ============ 配额资源包（已随组织 API 版适配器下线） ============

// ============ OAuth / 扫码登录完成事件 ============
export function onOauthCallback(
  handler: (payload: { account_id: string; code: string; state: string }) => void,
): Promise<UnlistenFn> {
  return listen("oauth://callback", (event) => {
    handler(event.payload as { account_id: string; code: string; state: string });
  });
}

export function onAuthCompleted(
  handler: (payload: { account_id: string; platform_id: string; ok: boolean; nickname?: string | null }) => void,
): Promise<UnlistenFn> {
  return listen("auth://completed", (event) => {
    handler(event.payload as { account_id: string; platform_id: string; ok: boolean; nickname?: string | null });
  });
}

/** 签到数据变更（任务完成 / 自动签到轮 / 人工确认），驱动仪表盘与签到页刷新 */
export function onCheckinUpdated(handler: () => void): Promise<UnlistenFn> {
  return listen("checkin://updated", () => handler());
}

/** 软件内更新下载进度（percent 0-100） */
export function onUpdateProgress(
  handler: (p: { downloaded: number; total: number; percent: number }) => void,
): Promise<UnlistenFn> {
  return listen("update://progress", (event) =>
    handler(event.payload as { downloaded: number; total: number; percent: number }),
  );
}

export const updateDownloadAndInstall = () =>
  call<string>("update_download_and_install");

// ============ 其他 AI 工具余额 ============
export const externalProviders = () => call<ExternalProvider[]>("external_providers");

export const externalEntryList = () => call<ExternalEntryView[]>("external_entry_list");

export const externalEntryAdd = (input: {
  name: string;
  provider_id?: string | null;
  currency?: string | null;
  note?: string | null;
  api_key?: string | null;
  base_url?: string | null;
}) => call<ExternalEntryView>("external_entry_add", { input });

export const externalEntryUpdate = (input: {
  entry_id: string;
  name?: string | null;
  note?: string | null;
  enabled?: boolean | null;
  currency?: string | null;
  avatar?: string | null;
}) => call<ExternalEntry>("external_entry_update", input);

export const externalEntryDelete = (entryId: string) =>
  call<string>("external_entry_delete", { entry_id: entryId });

export const externalManualSet = (entryId: string, balance: number, remark?: string | null) =>
  call<ExternalBalanceRecord>("external_manual_set", {
    entry_id: entryId,
    balance,
    remark: remark ?? null,
  });

export const externalKeySet = (entryId: string, apiKey: string) =>
  call<string>("external_key_set", { entry_id: entryId, api_key: apiKey });

export const externalQuery = (entryId: string) =>
  call<ExternalBalanceInfo>("external_query", { entry_id: entryId });

export const externalQueryAll = () =>
  call<ExternalBalanceInfo[]>("external_query_all");

export const externalTransactionAdd = (input: {
  entry_id: string;
  tx_type: "recharge" | "consume" | "adjust";
  amount: number;
  remark?: string | null;
}) => call<ExternalTransaction>("external_transaction_add", input);

export const externalTransactionList = (entryId: string, page?: number, pageSize?: number) =>
  call<ExternalPage<ExternalTransaction>>("external_transaction_list", {
    entry_id: entryId,
    page: page ?? null,
    page_size: pageSize ?? null,
  });

export const externalRecordList = (entryId: string, page?: number, pageSize?: number) =>
  call<ExternalPage<ExternalBalanceRecord>>("external_record_list", {
    entry_id: entryId,
    page: page ?? null,
    page_size: pageSize ?? null,
  });

export const apiServerStart = () =>
  call<ApiServerStatus>("api_server_start");

export const apiServerStop = () => call<string>("api_server_stop");

export const apiServerStatus = () => call<ApiServerStatus>("api_server_status");

export const apiServerSetPort = (port: number) =>
  call<string>("api_server_set_port", { port });

export const externalPlatformBalances = () =>
  call<
    { account_id: string; account_name: string; platform_id: string; available_credits: number | null; unit: string; updated_at: string | null }[]
  >("external_platform_balances");

// ============ 桌面小组件（原生 Win32 窗口，切换走 widget_toggle） ============
export const widgetResetSize = () => call<string>("widget_reset_size");

// 背景图编辑器预览数据：悬浮窗/气泡面板当前真实渲染内容（与原生窗口同源）
export interface PanelPreviewRow {
  name: string;
  value: string;
  platform_id: string;
}
export interface PanelPreviewData {
  widget_rows: PanelPreviewRow[];
  widget_external: PanelPreviewRow[];
  widget_updated: string;
  /** 小插件窗口逻辑尺寸（96dpi），mock 按此建模 */
  widget_w: number;
  widget_h: number;
  bubble_rows: PanelPreviewRow[];
  bubble_active_name: string;
  bubble_active_pct: number;
  bubble_available: string;
  bubble_used: string;
  bubble_used_pct: number;
  bubble_checked_text: string;
  bubble_checked_pct: number;
  bubble_updated: string;
  bubble_theme_follow: boolean;
  theme_id: string;
  /** 面板排序模式：custom / asc / desc */
  panel_sort: string;
  /** 小插件是否置顶（按钮显示“取消置顶”/“置顶”） */
  widget_topmost: boolean;
}
export const panelPreviewData = () => call<PanelPreviewData>("panel_preview_data");

// ============ 数据目录 ============
export const dataDirPath = () => call<string>("data_dir_path");
export const dataDirOpen = () => call<string>("data_dir_open");
