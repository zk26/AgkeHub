# Agkehub SECURITY

> 数据安全与隐私设计（规范第九章）。

## 1. 凭证安全

| 规则 | 实现方式 |
| --- | --- |
| client_secret 不保存在前端 | 仅存 Windows Credential Manager（keyring，服务名 `Agkehub`） |
| Token 存入系统安全凭证库 | `token:{account_id}` 条目，离开应用不可读 |
| 数据库仅存凭证引用 | SQLite 不含任何 Token / Secret 字段 |
| Token 不进入日志 | `logger::redact` 写入前自动脱敏（token= / Bearer / "access_token":"…" / key: value） |
| API Key 不进入普通配置文件 | `secret:{platform}:{name}` 条目 |
| 每个账号独立凭证 | 按 account_id 隔离；单账号删除授权不影响其他账号 |
| OAuth state 防 CSRF | 随机 UUID + 10 分钟有效期 + 账号绑定校验 |
| code 一次性 | 交换成功后立即删除授权会话 |

## 2. 传输安全

1. 所有第三方请求使用 HTTPS；`trae_enterprise.base_url` 强制 https 前缀校验。
2. 前端禁止携带平台 Token 请求第三方 API；一切平台调用经 Rust 后端完成。
3. HTTP 客户端统一超时（默认 30s，可在设置中调整 1-300s）。
4. OAuth 回调监听仅绑定 `127.0.0.1` 回环地址随机端口。

## 3. 能力与授权边界

1. 每个平台必须声明能力（Capabilities），后端执行前二次校验（如自动签到必须 `checkin_automation = true`）。
2. 不支持的能力返回 `UNSUPPORTED_CAPABILITY`，不伪造数据。
3. 401 自动刷新一次；刷新失败标记 expired。403 不重试。
4. 有副作用的操作不自动重试（幂等控制）。
5. 官方签到入口仅允许打开适配器声明的已验证 https 地址（白名单）。

## 4. 数据完整性

1. 人工确认的签到数据标记 `manual_confirmation / user_confirmation / verified=false`，与平台 API 数据严格区分。
2. 积分统计仅聚合 `data_status = ok` 的可靠数据；企业用量 / 配额不冒充个人余额。
3. 所有数据标记来源（source / data_source）与更新时间（updated_at / recorded_at）。

## 5. 备份与恢复

- 设置页一键备份：`VACUUM INTO`，备份文件不含任何凭证（凭证在系统凭证库）。
- 恢复方法见 [DATABASE.md](./DATABASE.md)。
- 删除账号时用户可选择是否保留历史记录（积分历史 / 签到记录 / 用量数据）。

## 6. 日志脱敏规则

写入日志前按空白分词，以下形式自动打码：

- `Bearer <token>` → `Bearer ***`
- `key=value` / `key:value` / `"key":"value"`，且 key 含 `token / secret / cookie / password / authorization / api_key / access` → `key=***`
- 键值被空格分隔（`client_secret: xyz`）时，键与值同时打码

明文 Token / 密码 / Cookie / Client Secret 永不落库、永不进日志。

## 7. 本地数据位置

| 内容 | 位置 |
| --- | --- |
| SQLite 数据库 | `%APPDATA%/com.agkehub.app/agkehub.db`（WAL） |
| 应用日志 / 备份导出 | 用户选择路径 |
| Token / Secret | Windows Credential Manager |
