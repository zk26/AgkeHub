# Agkehub ERROR_CODES

> 统一错误结构与错误码（规范 3.3）。所有 Command 失败时返回该结构。

## 错误结构

```json
{
  "code": "AUTH_EXPIRED",
  "message": "账号授权已过期",
  "platform_id": "workbuddy",
  "account_id": "uuid",
  "retryable": false,
  "request_id": null
}
```

- `retryable`：网络类错误（NETWORK_ERROR / TIMEOUT / RATE_LIMITED）默认为 true，其余为 false。
- `request_id`：平台返回请求 ID 时透传（如 TRAE 企业版）。

## 错误码一览

| 错误码 | 含义 | 可重试 | 典型场景 / 处理建议 |
| --- | --- | :-: | --- |
| AUTH_REQUIRED | 账号尚未授权 | 否 | 该账号无本地凭证；先执行 `account_authorize` |
| AUTH_EXPIRED | 授权已过期 | 否 | 平台返回 401 且刷新失败；重新授权 |
| AUTH_REVOKED | 授权已被撤销 | 否 | 平台明确返回撤销 / 刷新被拒；重新授权 |
| PERMISSION_DENIED | 无权限 | 否 | 平台返回 403；检查授权 scope / 权限授予，不自动重试 |
| UNSUPPORTED_CAPABILITY | 能力不支持 | 否 | 平台未声明该能力或官方无公开接口；不得猜测 |
| RATE_LIMITED | 触发限流 | 是 | 平台返回 429；遵守限流规则，指数退避重试 |
| NETWORK_ERROR | 网络错误 | 是 | 连接失败 / DNS 失败；检查网络 |
| PLATFORM_ERROR | 平台异常 | 否 | 平台返回非预期状态码或业务错误码 |
| INVALID_RESPONSE | 响应无法解析 | 否 | 响应体不符合预期 JSON 结构 |
| TIMEOUT | 请求超时 | 是 | 超过设置的超时时间；自动指数退避重试 |
| DATABASE_ERROR | 数据库错误 | 否 | SQLite 操作失败 |
| USER_ACTION_REQUIRED | 需要用户操作 | 否 | 平台凭证未配置等；按 message 引导前往设置 |
| VALIDATION_ERROR | 参数校验失败 | 否 | 参数非法 / state 校验失败 / 时间范围超限 |
| NOT_FOUND | 目标不存在 | 否 | 账号 / 任务 / 平台不存在 |
| ALREADY_EXISTS | 重复 | 否 | 平台重复注册 |
| CANCELLED | 已取消 | 否 | 用户取消任务 |
| INTERNAL_ERROR | 内部错误 | 否 | 凭证库异常 / IO 异常等 |

## 重试策略（规范第八章）

1. 仅对**可重试的 GET 请求**（网络错误 / 超时 / 429 / 5xx）采用指数退避：1s → 2s → 4s…，最多 `app.retry_max_attempts` 次（默认 3）。
2. 有副作用的操作（POST）不自动重试，需保证幂等控制。
3. 401：先判断是否支持刷新 Token，支持则刷新后重试一次；不支持则报 AUTH_EXPIRED。
4. 403：不允许无限重试，直接返回 PERMISSION_DENIED。
5. 429：遵守平台限流规则，退避后重试，达到上限返回 RATE_LIMITED。

## HTTP 状态码映射

| HTTP | 错误码 |
| --- | --- |
| 401 | AUTH_EXPIRED |
| 403 | PERMISSION_DENIED |
| 429 | RATE_LIMITED |
| 其他 4xx / 5xx | PLATFORM_ERROR |
| 连接失败 | NETWORK_ERROR |
| 超时 | TIMEOUT |
