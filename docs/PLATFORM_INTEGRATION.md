# Agkehub PLATFORM_INTEGRATION

> 平台适配指南。核心系统不依赖任何单个平台：新增平台只需新增 Adapter，无需重构核心。

## 1. 适配器架构

```
Platform Registry（注册表）
        │
        ├── WorkBuddyAdapter        （workbuddy）
        ├── TraeAdapter             （trae，个人版）
        ├── TraeEnterpriseAdapter   （trae_enterprise）
        └── QoderAdapter            （qoder）
```

所有适配器实现统一 Trait `PlatformAdapter`（`src-tauri/src/adapters/mod.rs`）：

| 方法 | 说明 |
| --- | --- |
| `info()` | 平台名称 / 主页 / 已验证官方签到入口 / 是否需要配置 |
| `capabilities()` | 能力声明（见下） |
| `login_methods()` | 登录方式声明：`desktop_import` / `qr` / `token_paste` |
| `config_ready()` | 凭证配置是否就绪（决定能否添加账号） |
| `authorize()` | 启动登录流程（WorkBuddy 为官方扫码轮询） |
| `apply_credentials()` | 应用凭据（桌面端导入 / 手动粘贴），先校验后保存 |
| `refresh_auth()` | 刷新凭证（轮换后写回凭证库） |
| `validate_auth()` | 授权校验（401 → Expired） |
| `get_account_profile()` | 账号资料 |
| `get_credit_balance()` | 积分余额（真实平台数据） |
| `get_checkin_status()` | 签到状态（真实平台数据） |
| `execute_checkin()` | 自动签到（仅 checkin_automation） |
| `official_checkin_url()` | 经过验证的官方签到入口 |
| `adapter_action()` | 平台特定扩展操作 |
| `disconnect()` | 断开连接（清除本地凭证） |

**铁律：**

1. 所有不支持的方法返回 `UNSUPPORTED_CAPABILITY`，不得用 0 / 空字符串 / 伪造成功掩盖。
2. 凭据只存系统凭证库；数据库只存引用。
3. 限流 / 风控以 HTTP 200 + body code 表达的平台，必须按业务码分类处理（限流 / 幂等 / 失效），不得当作成功。

## 2. 能力声明矩阵（当前实现）

| 能力 | WorkBuddy / CodeBuddy | TRAE 个人版 | TRAE 企业版 | Qoder |
| --- | :-: | :-: | :-: | :-: |
| account_profile | ✅ 扫码登录 | ❌ | ❌ | ❌ |
| credit_balance | ✅ 资源包求和 | ✅ entitlement usage_summary | ❌ 配额≠积分 | ✅ usage 剩余额度 |
| usage_statistics | ❌ | ❌ | ⏳ 待接入 | ❌ |
| checkin_status | ✅ checkin-activity-status | ✅ checkin_credits/status | ❌ | ✅ campaigns 可领状态 |
| checkin_automation | ✅ daily-checkin | ✅ checkin_credits/claim | ❌ | ✅ campaigns claim |
| manual_checkin | ✅ | ✅ | ✅ | ✅ |
| token_refresh | ✅ token/refresh | ✅ ExchangeToken 两轮轮换 | ✅（重新获取） | ✅（PAT 重新交换） |

## 3. WorkBuddy / CodeBuddy（workbuddy）

客户端会话协议（腾讯 CodeBuddy CN 域 / WorkBuddy 国际域）：

- CN 域：账务 `https://www.codebuddy.cn`、聊天 `https://copilot.tencent.com`、productCode `codebuddy`
- 国际域：`https://www.workbuddy.ai`、productCode `workbuddy`
- 必需请求头：`Authorization: Bearer`、`X-Domain`、`X-Product: SaaS`、`X-Product-Code`、`X-User-Id`、`X-Enterprise-Id`、`X-Tenant-Id`、UA `CodeBuddyIDE/*`（缺失任一只返回 401 HTML）
- 登录方式：
  - 扫码（推荐）：`POST /v2/plugin/auth/state?platform=ide` → `{state, authUrl}` → 轮询 `GET /v2/plugin/auth/token?state=`（11217=未确认）→ `GET /v2/plugin/login/account?state=`（12151=暂无账号信息）
  - 桌面端导入：`%LOCALAPPDATA%\CodeBuddyExtension\Data\Public\auth\workbuddy-desktop.info`（明文 JSON，auth.accessToken / account.uid）
  - 粘贴凭据：access_token + refresh_token + uid + enterprise_id + region
- 已接入：
  - `POST /v2/billing/meter/checkin-activity-status`（active / today_checked_in / streak_days / daily_credit / total_credits）
  - `POST /v2/billing/meter/daily-checkin`（code 0 成功；10001/1001 已签幂等；1002 无资格；1003 活动结束）
  - `POST /v2/billing/meter/get-user-resource`（body PageNumber/PageSize/ProductCode `p_tcaca`/Status [0,3]，packages[].CycleCapacityRemain 求和为可用积分）
  - `POST {chat 域}/v2/plugin/auth/token/refresh`（头 x-refresh-token + x-auth-refresh-source: workbuddy）

## 4. TRAE（trae，个人版）

客户端会话协议（基座 `https://api.trae.cn`）：

- 鉴权头：`Authorization: Cloud-IDE-JWT <ideToken>` + `x-device-id`（必须真实设备号，假值 → body 码 9074，缺失 → 9004）
- 登录方式：
  - 桌面端导入：`%APPDATA%\Trae CN\User\globalStorage\storage.json` 键 `iCubeAuthInfo://trae-cn`（解密候选链：明文 JSON → base64 → DPAPI → 结构化密文 header[6]+key[32]+hmac[64]+cipher 的 AES-CBC / AES-GCM / XOR，以"解密结果为会话 JSON"验证）；设备号在 `aha/TinyStorage` 键 `aha.device.device_id`
  - 粘贴凭据：token + refresh_token + user_id + device_id
- 已接入：
  - `POST /trae/api/v2/ug/checkin_credits/status`（enable / checked_in / credits）
  - `POST /trae/api/v2/ug/checkin_credits/claim`（code 0 成功；9074 风控限流；1001 登录态失效）
  - `POST /trae/api/v2/pay/user_current_entitlement_list`（usage_summary.total_amount - consumed_amount）
  - `POST /cloudide/api/v3/trae/oauth/ExchangeToken`（ClientID + RefreshToken 两轮交换完成轮换，新 Token 写回凭证库）

## 5. TRAE 企业版（trae_enterprise）

- 官方文档：https://docs.trae.cn/enterprise_authentication?lang=zh
- 前置：企业控制台 → 企业配置 → 开放平台 → 应用凭据（app_id / app_secret），按最小权限授予。
- 配置项：`trae_enterprise.base_url`（https）、`trae_enterprise.app_id`（设置页）+ `app_secret`（凭证管理器）
- 已接入：
  - `POST {BASE_URL}/openapi/v1/auth/token`（app_id + app_secret 换 access_token，默认 7200s，提前 5 分钟刷新）
  - `GET {BASE_URL}/openapi/v1/users`（users:read，企业成员查询，经 `adapter_action: list_users` 暴露）
- 待接入：statistics:read / quota:read 对应的统计与配额接口路径未在公开文档确认，暂不实现。
- 注意：企业用量与配额**不等于**个人签到积分余额，不得进入个人积分统计。

## 6. Qoder（qoder）

客户端会话协议：

- 域：CN `https://openapi.qoder.com.cn` / 国际 `https://openapi.qoder.sh`
- 登录方式：
  - 桌面端导入：`%APPDATA%\com.qodercn.app.stable\auth.v1.dat`（国际 com.qoder.app.stable；Chromium 风格 v10/v11 前缀，解密候选链：PBKDF2('saltysalt',1003,sha1) + AES-128-CBC(iv=0x20) / AES-256-GCM / Local State os_crypt 密钥 / DPAPI）
  - 粘贴凭据：Personal Access Token（`pt-` 开头）→ `POST /api/v1/jobToken/exchange`（头 cosy-clienttype:5）换 `jt-` jobToken
- 已接入：
  - `GET /sash/api/v1/me/campaigns`（头 cosy-clienttype:10；筛 `actionType=CLAIM_BENEFIT` 且 `claimStatus=CLAIMABLE`；轮次每天北京时间 10:00 切换）
  - `POST /sash/api/v1/me/campaigns/{id}/claim`（`replayed=true` 表示已领，幂等；数额在 benefit.amount）
  - `GET /sash/api/v2/me/usage`（剩余积分 / 到期日）

## 7. 桌面端凭据导入（desktop_credential.rs）

- 原则：只解析本机官方客户端已保存的登录会话，不修改客户端数据；解密失败时给出明确提示并引导手动粘贴。
- 解密采用"候选链 + JSON 校验"：多种候选算法按顺序尝试，以"解密结果能解析为含 token 字段的会话 JSON"为正确性判据。
- Windows DPAPI 通过 `windows` crate `CryptUnprotectData` 实现（仅 cfg(windows)）。

## 8. 新增平台步骤

1. 在 `src-tauri/src/adapters/` 新建 `xxx.rs`，实现 `PlatformAdapter`。
2. 不支持的方法保留默认实现（自动返回 `UNSUPPORTED_CAPABILITY`）。
3. 在 `lib.rs` 注册进 Registry。
4. 在 `platform_register` 命令的内置平台分支中增加匹配。
5. 按需实现 `login_methods()` / `apply_credentials()`；如需桌面端导入，在 `desktop_credential.rs` 增加 `scan_xxx`。
6. 为适配器编写单元测试（解析、参数校验、能力声明）。
7. 更新本文档与 `API_REFERENCE.md`。
