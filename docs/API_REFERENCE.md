# Agkehub API_REFERENCE

> Agkehub 内部接口参考（Tauri Commands）。所有 Command 使用 snake_case 命名。
>
> 响应统一包装为 `{ "success": true, "data": ... }`；失败时返回统一错误结构
> `{ "code", "message", "platform_id", "account_id", "retryable", "request_id" }`，
> 详见 [ERROR_CODES.md](./ERROR_CODES.md)。

前端调用方式（Vue）：

```ts
import { invoke } from "@tauri-apps/api/core";
const res = await invoke<{ success: boolean; data: T }>("platform_list");
```

或使用 `src/api/index.ts` 封装好的类型安全函数。

---

## 1. 平台管理

### platform_list

获取所有已注册平台。

- 参数：无
- 返回：`PlatformSummary[]`

```json
[
  {
    "platform_id": "workbuddy",
    "platform_name": "WorkBuddy / CodeBuddy",
    "status": "available",
    "account_count": 3,
    "capabilities": {
      "account_profile": true,
      "credit_balance": true,
      "usage_statistics": false,
      "checkin_status": true,
      "checkin_automation": true,
      "manual_checkin": true,
      "token_refresh": true
    },
    "login_methods": ["desktop_import", "qr", "token_paste"]
  }
]
```

- `login_methods` 取值：`desktop_import`（读取本机桌面端登录数据）、`qr`（扫码授权）、`token_paste`（手动粘贴凭据）。

### platform_get_capabilities

- 参数：`{ "platform_id": "workbuddy" }`
- 返回：`Capabilities`

### platform_register

注册内置平台适配器（幂等：已注册时返回现状；重复注册报 `ALREADY_EXISTS`）。

- 参数：`{ "platform_id": "workbuddy" | "trae" | "trae_enterprise" | "qoder" }`
- 返回：`PlatformSummary`
- 适配器必须通过初始化检查（info / capabilities 可用）。

### platform_adapter_action

平台特定扩展操作（不进入核心统一模型，当前仅 TRAE 企业版成员列表）。

- 参数：`{ "platform_id": "trae_enterprise", "action": "list_users", "account_id": "uuid", "params": null }`
- 返回：`Value`（结构由具体操作定义）

---

## 2. 账号管理

### account_add

- 参数：

```json
{
  "platform_id": "workbuddy",
  "account_name": "WorkBuddy 主账号",
  "group_id": null,
  "platform_account_id": null,
  "account_type": "personal",
  "note": null
}
```

- 返回：`Account`（`auth_status = "pending"`）
- 添加账号不代表已授权；后续通过 `account_import_desktop` / `account_apply_token` / `account_authorize` 完成登录。

### account_import_desktop

扫描本机官方桌面客户端的登录数据，批量导入账号并完成登录配置。

- 参数：`{ "platform_id": "workbuddy" | "trae" | "qoder", "group_id": null }`
- 返回：

```json
{
  "imported": [ { "id": "uuid", "account_name": "...", "auth_status": "authorized" } ],
  "failed": [ { "label": "账号名", "message": "失败原因" } ]
}
```

- 数据来源：
  - WorkBuddy / CodeBuddy：`%LOCALAPPDATA%\CodeBuddyExtension\Data\Public\auth\workbuddy-desktop.info`（明文 JSON）
  - TRAE：`%APPDATA%\Trae CN\User\globalStorage\storage.json`（键 `iCubeAuthInfo://trae-cn`，解密候选链 + JSON 校验）
  - Qoder：`%APPDATA%\com.qodercn.app.stable\auth.v1.dat`（Chromium 风格加密候选链）
- 解密失败时返回 `USER_ACTION_REQUIRED` 并提示改用粘贴 Token。
- Token 只写入系统凭证库，明文不落库、不入日志。

### account_apply_token

对已有账号应用手动粘贴的凭据（平台特定 JSON），先校验后保存。

- 参数：

```json
{
  "account_id": "uuid",
  "credentials": { "access_token": "...", "refresh_token": "...", "uid": "...", "region": "cn" }
}
```

- 各平台 credentials 字段：
  - TRAE：`{ token*, refresh_token, user_id, device_id }`
  - WorkBuddy：`{ access_token*, refresh_token, uid, enterprise_id, region }`
  - Qoder：`{ pat*, region }` 或 `{ access_token*, region }`（PAT 自动交换为 jobToken）
- 校验不通过返回 `AUTH_EXPIRED` 并清除已保存的 Token。

### account_list

- 参数：`{ "filter": { "platform_id": null, "group_id": null, "auth_status": null, "enabled": true, "keyword": null } }`
- 返回：`Account[]`

### account_get / account_update / account_delete

- `account_get`：参数 `{ "account_id": "uuid" }`
- `account_update`：可更新 `account_name`、`group_id`、`note`、`enabled`、`platform_account_id`
- `account_delete`：参数 `{ "account_id": "uuid", "keep_history": true }`
  - 删除凭证引用与账号数据；`keep_history` 决定是否保留积分历史 / 签到记录 / 用量数据。

### account_validate

检查账号授权状态（触发平台探测，必要时自动刷新 Token）。

- 参数：`{ "account_id": "uuid" }`
- 返回：`"authorized" | "pending" | "expired" | "revoked" | "error"`

### account_disconnect

撤销账号连接。

- 参数：`{ "account_id": "uuid" }`
- 返回：说明字符串。若平台无官方撤销授权接口，则清除本地凭证并明确说明无法代替平台撤销第三方授权。

### 分组

- `group_list`：返回 `[id, name][]`
- `group_create`：参数 `{ "name": "工作账号" }`

---

## 3. 授权

### account_authorize

启动指定平台的登录流程。

- 参数：`{ "account_id": "uuid" }`
- 返回：`AuthStart`

```json
{
  "auth_url": "https://copilot.tencent.com/...扫码页",
  "redirect_uri": "",
  "state": "state",
  "expires_in_seconds": 300
}
```

- WorkBuddy / CodeBuddy：官方扫码登录（`/v2/plugin/auth/state` 发起 → 后台任务轮询 `/v2/plugin/auth/token`，约 5 分钟超时）。成功后保存 Token、更新账号状态并发出 `auth://completed` 事件。
- TRAE 个人版 / Qoder：无网页授权流程，返回 `USER_ACTION_REQUIRED`，引导使用桌面端导入或粘贴 Token。
- TRAE 企业版为服务端鉴权，authorize 直接完成 Token 获取（`auth_url` 为空字符串即已完成）。

### account_authorization_callback

保留兼容接口（当前平台均为扫码轮询 / 凭据导入，无需手动回调）。

### account_refresh_token

- 参数：`{ "account_id": "uuid" }`

### account_revoke_token

- 参数：`{ "account_id": "uuid" }`（等同 disconnect，清除本地凭证）

---

## 4. 积分

### credit_get

- 参数：`{ "account_id": "uuid", "force_refresh": false }`
- 缓存 10 分钟；`force_refresh = true` 强制刷新。
- 平台无公开积分接口时返回 `data_status = "unsupported"`，**不猜测接口、不伪造数据**。
- 返回：`CreditInfo`

```json
{
  "account_id": "uuid",
  "platform_id": "workbuddy",
  "account_scope": "personal",
  "total_credits": null,
  "available_credits": null,
  "used_credits": null,
  "unit": "credits",
  "data_status": "unsupported",
  "data_source": null,
  "updated_at": null
}
```

### credit_refresh_all

批量刷新所有已启用账号的积分；单个账号失败不影响其他账号。

- 参数：

```json
{
  "platform_ids": [],
  "account_ids": [],
  "max_concurrency": 3
}
```

- 返回：`CreditRefreshItem[]`

```json
{
  "account_id": "uuid",
  "task_id": "task-uuid 或 null",
  "ok": false,
  "credit": null,
  "error_code": "UNSUPPORTED_CAPABILITY",
  "error_message": "平台 workbuddy 未提供公开积分查询接口"
}
```

- 支持全部账号 / 指定平台 / 指定账号；每个账号为独立任务（任务中心可见）。

### credit_history

- 参数：`{ "account_id": "uuid", "start_date": null, "end_date": null, "page": 1, "page_size": 30 }`
- 返回：`{ "items": CreditSnapshot[], "total": 60 }`

### credit_statistics

- 参数：无
- 返回：`CreditStatistics`

```json
{
  "total_available_credits": 1234.5,
  "unit": "credits",
  "accounts_with_data": 2,
  "today_gained": 10.0,
  "last_7_days_delta": 32.5,
  "last_30_days_delta": 120.0,
  "platform_distribution": [
    { "platform_id": "qoder", "total_credits": 3000, "available_credits": 2199.75, "unit": "credits", "account_count": 1 }
  ]
}
```

- 仅统计同一单位、相同统计口径且来源可靠（`data_status = ok`）的数据。

---

## 5. 签到

### checkin_get_status / checkin_get_all_status

- 返回：`CheckinStatusInfo`

```json
{
  "account_id": "uuid",
  "platform_id": "workbuddy",
  "checkin_date": "2026-12-15",
  "status": "unknown"
}
```

- status 取值：`checked_in / not_checked_in / manual_required / unknown / failed / skipped`

### checkin_prepare_batch

准备批量签到任务。

- 参数：`{ "account_ids": [], "platform_ids": [] }`
- 返回：

```json
{
  "supported": 0,
  "manual_required": 2,
  "unsupported": 1,
  "unauthorized": 0,
  "items": [
    {
      "account_id": "uuid",
      "platform_id": "workbuddy",
      "account_name": "WorkBuddy 主账号",
      "mode": "manual_required",
      "reason": "平台无签到 API，请在官方客户端手动签到后回来确认"
    }
  ]
}
```

### checkin_execute

执行指定账号自动签到。

- 参数：`{ "account_id": "uuid" }`
- 返回：`{ "task_id": "uuid" }`；任务完成后可在任务中心查看结果。
- 后端强制校验平台能力声明 `checkin_automation = true` 且平台官方接口明确支持，否则返回 `UNSUPPORTED_CAPABILITY`。

### checkin_confirm_manual

用户人工签到后确认结果。

- 参数：

```json
{
  "account_id": "uuid",
  "checkin_date": "2026-12-15",
  "status": "success",
  "reward": "+10 credits"
}
```

- 人工确认数据标记 `operation_type = "manual_confirmation"`、`source = "user_confirmation"`、`verified = false`，不伪装成平台验证数据。

### checkin_history

- 参数：`{ "account_id": null, "platform_id": null, "start_date": null, "end_date": null, "page": 1, "page_size": 30 }`

### checkin_open_official

打开平台官方签到入口。

- 参数：`{ "account_id": "uuid" }`
- 仅允许打开适配器声明的经过验证的 `https` 官方地址；未声明则返回 `UNSUPPORTED_CAPABILITY`。

---

## 6. 任务

- `task_create`：`{ "task_type": "validate_accounts" | "checkin_batch", "account_ids": null, "platform_ids": null }` → `{ "task_ids": [] }`
- `task_get`：`{ "task_id": "uuid" }`
- `task_list`：`{ "status": null, "task_type": null, "page": 1, "page_size": 30 }`
- `task_cancel`：`{ "task_id": "uuid" }`
- `task_retry`：`{ "task_id": "uuid" }`（仅失败/已取消任务）
- `task_get_progress`：`{ "task_id": "uuid" }`
- `task_get_logs`：`{ "task_id": "uuid" }`

任务字段：UUID、创建时间、开始时间、结束时间、状态（pending/running/succeeded/failed/cancelled）、错误信息、目标账号、平台 ID、payload、result、进度。

---

## 7. 日志

- `log_list`：`{ "level": null, "category": null, "keyword": null, "page": 1, "page_size": 50 }`
- `log_get`：`{ "log_id": 1 }`
- `log_clear`：清空日志，返回删除条数
- `log_export`：`{ "dest_path": "C:/.../logs.json" }`（路径来自前端文件对话框）

日志禁止输出密码、完整 Token、Cookie、Client Secret（写入前自动脱敏）。

---

## 8. 其他 AI 工具余额（external）

> 详见 [AI_TOOLS_BALANCE.md](./AI_TOOLS_BALANCE.md)。

- `external_providers` → 内置平台列表（deepseek / moonshot / siliconflow / openai）
- `external_entry_list` → 条目 + 最新余额（扁平结构 ExternalEntryView）
- `external_entry_add`：`{ "name", "provider_id", "api_key", "currency", "note" }`（API 条目立即校验，失败回滚）；手动条目 provider_id 为 null
- `external_entry_update` / `external_entry_delete`（级联删除历史）
- `external_manual_set`：`{ "entry_id", "balance", "remark" }`（手动设置余额，追加 manual_edit 快照）
- `external_key_set`：`{ "entry_id", "api_key" }`（Key 只入凭证管理器）
- `external_query` / `external_query_all` → `ExternalBalanceInfo`（ok / error）
- `external_transaction_add`：`{ "entry_id", "tx_type": "recharge|consume|adjust", "amount", "remark" }`（consume 记负数，自动追加余额快照）
- `external_transaction_list` / `external_record_list`：`{ "entry_id", "page", "page_size" }`
- `api_server_start` / `api_server_stop` / `api_server_status` / `api_server_set_port`：本地 HTTP API 服务管理，返回 `{running, port, token, base_url}`
- `external_platform_balances`：平台账号积分只读汇总

---

## 10. 桌面余额小组件

- `widget_toggle`：固定/关闭桌面小组件（无边框、置顶、不进任务栏，默认贴主窗口右上角，标题栏可拖动）
- `widget_status`：小组件是否已固定
- `widget_open_main`：从小组件唤起主窗口

小组件页面路由 `/widget`（WidgetView.vue）：显示平台账号积分、AI 工具余额汇总、待签到提醒，
快捷操作「刷新余额 / 一键签到」，每分钟自动轻量刷新。

---

## 9. 设置与安全

- `settings_get_all`：返回非敏感设置与各平台凭证就绪状态（不暴露机密值）
- `settings_set`：`{ "key": "app.max_concurrency", "value": "3" }`（白名单键，机密走下一接口）
- `platform_credential_set`：`{ "platform_id": "trae_enterprise", "name": "app_secret", "value": "..." }` → 写入 Windows 凭证管理器
- `platform_credential_delete`：`{ "platform_id": "trae_enterprise", "name": "app_secret" }`
- `database_backup`：`{ "dest_path": "C:/.../backup.db" }`（VACUUM INTO）

允许的设置键：

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| app.max_concurrency | 3 | 全局任务并发上限（1-64，立即生效） |
| app.timeout_seconds | 30 | HTTP 超时（1-300，重启后生效） |
| app.retry_max_attempts | 3 | 可重试 GET 请求最大尝试次数 |
| app.keep_history_on_delete | true | 删除账号时默认保留历史 |
| trae_enterprise.base_url | - | TRAE 企业版 API 地址（必须 https） |
| trae_enterprise.app_id | - | TRAE 企业版应用凭据 app_id |

机密凭证（只入凭证管理器）：

| 平台 | 键名 | 说明 |
| --- | --- | --- |
| trae_enterprise | app_secret | 企业应用密钥 |

个人平台（WorkBuddy / TRAE / Qoder）的登录凭据由账号添加向导写入凭证管理器，无需在此配置。
