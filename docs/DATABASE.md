# Agkehub DATABASE

> SQLite 存储设计。数据库文件：`%APPDATA%/com.agkehub.app/agkehub.db`（WAL 模式）。

## 设计原则

1. 数据库**只存业务数据与凭证引用**，任何 Token / Secret 不落库。
2. 所有记录带 `created_at`；关键数据带 `updated_at` 与数据来源。
3. 人工确认数据显式标记（`manual_confirmation` / `user_confirmation`），与平台 API 数据严格区分。
4. 迁移通过 `PRAGMA user_version` 管理（当前 v1）。

## 表结构

### accounts — 账号

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| id | TEXT PK | UUID |
| platform_id | TEXT | workbuddy / trae / trae_enterprise / qoder |
| platform_account_id | TEXT? | open_id / member_id 等 |
| account_name | TEXT | 用户命名 |
| nickname / avatar_url | TEXT? | 平台资料 |
| account_type | TEXT | personal / organization / service |
| group_id | TEXT? | 分组 |
| note | TEXT? | 备注 |
| auth_status | TEXT | pending / authorized / expired / revoked / error |
| enabled | INTEGER | 是否启用 |
| created_at / updated_at | TEXT | RFC 3339 |
| last_verified_at | TEXT? | 最后校验时间 |

索引：`idx_accounts_platform(platform_id)`

### groups — 分组（id, name UNIQUE, created_at）

### credits — 积分缓存（每账号一行）

`account_id PK, platform_id, account_scope, total_credits, available_credits, used_credits, unit, data_status(ok/unsupported/error), data_source, updated_at`

### credit_history — 积分快照历史

`id PK, account_id, platform_id, total/available/used_credits, unit, recorded_at`
索引：`(account_id, recorded_at)`。仅 `data_status = ok` 的数据写入快照。

### quota_packages — 配额资源包（Qoder / 企业）

`id PK, account_id, platform_id, name, source, status, limit_value, used_value, remaining_value, unit, activated_at, expires_at, updated_at`

### checkin_records — 签到记录

`id PK, account_id, platform_id, checkin_date, status(success/failed/skipped), reward, operation_type(api/manual_confirmation), verified, source(platform_api/user_confirmation), created_at`
唯一约束：`(account_id, checkin_date)`。

### tasks — 任务记录

`id PK, task_type, platform_id, account_id, status(pending/running/succeeded/failed/cancelled), error_code, error_message, progress_total, progress_done, payload(JSON), result(JSON), created_at, started_at, finished_at`
索引：`(status)`

### task_logs — 任务日志

`id AUTOINCREMENT PK, task_id, level, message, created_at`

### usage_events — 用量事件（Qoder）

`id PK（account_id:event_id）, account_id, platform_id, event_id, ts, source, operation, model_tier, credits, cost, raw(JSON), created_at`

### logs — 应用日志

`id AUTOINCREMENT PK, level, category, message(已脱敏), platform_id, account_id, created_at`

### settings — 键值设置

`key PK, value`（仅非敏感配置；机密一律存凭证管理器）

### auth_sessions — OAuth 授权会话

`state PK, account_id, platform_id, redirect_uri, created_at, expires_at`（10 分钟有效期，自动清理）

## 备份与恢复

- 设置页"备份数据库"→ `VACUUM INTO '目标路径.db'`（在线安全备份）。
- 恢复：关闭应用后用备份文件替换数据目录下的 `agkehub.db`（WAL 文件一并删除）。

## 统计口径

- 积分统计仅聚合 `credits.data_status = 'ok'` 且单位一致的数据。
- 用量（Qoder）与配额（资源包）属于企业维度，**不进入**个人积分统计。
