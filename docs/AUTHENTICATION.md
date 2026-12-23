# Agkehub AUTHENTICATION

> 授权与凭证管理。

## 1. 总则

1. 所有账号使用**独立凭证**（按 account_id 隔离）。
2. 所有 Token / Secret 存入 **Windows Credential Manager**（keyring，服务名 `Agkehub`）。
3. 数据库仅存凭证引用（account_id），不存任何 Token。
4. Token 不进入日志（写入前自动脱敏：`token=`、`Bearer xxx`、`"access_token":"..."` 等）。
5. client_secret / app_secret / API Key 不写入前端或普通配置文件。
6. 所有第三方请求使用 HTTPS。
7. 前端禁止携带平台 Token 请求第三方 API；一切平台调用经 Rust 后端完成。

## 2. 个人平台登录方式（WorkBuddy / TRAE / Qoder）

个人平台支持三种登录方式（按平台能力声明 `login_methods` 展示）：

1. **桌面端导入**（推荐）：读取本机官方客户端已保存的登录会话，解密后写入凭证库。
   - WorkBuddy：明文 JSON 凭据文件
   - TRAE / Qoder：加密存储，解密候选链 + 会话 JSON 校验
   - 失败时给出明确提示，引导改用粘贴 Token
2. **扫码登录**（WorkBuddy / CodeBuddy）：官方 `/v2/plugin/auth/state` 发起 →
   后台任务轮询 `/v2/plugin/auth/token`（约 5 分钟）→ 确认后保存 Token、
   更新账号状态、发出 `auth://completed` 事件。
3. **粘贴凭据**：用户在平台侧获取 Token / PAT 后粘贴，后端先校验（真实平台探测）
   再保存；校验失败自动清除。

### WorkBuddy 扫码轮询流程

```
Agkehub                          CodeBuddy / WorkBuddy
  │ 1. account_authorize            │
  │ ─── POST /v2/plugin/auth/state?platform=ide ─▶│
  │  ◀── { state, authUrl }         │
  │ 2. 打开浏览器 authUrl，用户扫码确认
  │ 3. 后台任务每 3s 轮询            │
  │ ─── GET /v2/plugin/auth/token?state= ─▶│
  │  ◀── 11217（未确认）→ 继续；确认 → accessToken/refreshToken
  │ 4. GET /v2/plugin/login/account?state= → uid / 昵称
  │ 5. Token 写凭证库，账号 authorized，emit "auth://completed"
```

### Token 刷新

- WorkBuddy：`POST {chat 域}/v2/plugin/auth/token/refresh`（x-refresh-token / x-auth-refresh-source）。
- TRAE：`POST /cloudide/api/v3/trae/oauth/ExchangeToken` 两轮交换完成 RefreshToken 轮换，新 Token 写回凭证库。
- Qoder：用保存的 PAT 重新交换 jobToken。
- `validate_auth` 遇 401：支持刷新则刷新并重试一次；不支持（无 refresh_token）→ `AUTH_EXPIRED`。

## 3. TRAE 企业版（服务端鉴权）

```
Agkehub ─── POST {BASE_URL}/openapi/v1/auth/token ──▶ TRAE 企业版
             { "app_id": "...", "app_secret": "..." }
         ◀── { code: 0, data: { access_token, expire: 7200 } }
```

- Token 有效期默认 7200 秒；Agkehub 提前 5 分钟重新获取。
- 鉴权由 `account_authorize` 一步完成（无需浏览器参与）。
- app_id 存设置表（非敏感），app_secret 存凭证管理器。

## 4. Qoder PAT（个人）

- `POST /api/v1/jobToken/exchange`（cosy-clienttype: 5）将 PAT 换为 `jt-` jobToken。
- PAT 保存于 TokenBundle.extra，jobToken 作为 access_token 使用；PAT 可随时重新交换刷新。
- 会话接口头：`authorization: Bearer {jobToken}` + `cosy-clienttype: 10`。

## 5. 凭证存储布局

| 凭证库条目 | 内容 |
| --- | --- |
| `token:{account_id}` | TokenBundle JSON（access_token / refresh_token / expires_at / scope / open_id / extra：device_id、region、pat 等） |
| `secret:trae_enterprise:app_secret` | TRAE 企业版应用密钥 |

数据库 `auth_sessions` 表：state → account_id / platform_id / redirect_uri / expires_at。
账号授权状态机：`pending → authorized ⇄ expired`，`→ revoked`（本地撤销）。

## 6. 失效检测与恢复

- 每次平台调用遇 401：先判断是否支持刷新 Token → 支持则自动刷新并重试一次；不支持（无 refresh_token）→ `AUTH_EXPIRED`。
- 平台以 HTTP 200 + body code 表达失效（如 TRAE 1001）时同样按 `AUTH_EXPIRED` 处理。
- 403：`PERMISSION_DENIED`，不自动重试。
- 授权状态可随时通过 `account_validate` 主动校验。
- 单账号可独立删除授权（`account_disconnect` / `account_revoke_token`），不影响其他账号。
