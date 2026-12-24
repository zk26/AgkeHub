//! WorkBuddy / CodeBuddy 适配器（客户端会话协议版）
//!
//! 基于官方桌面客户端使用的接口（腾讯 CodeBuddy CN 域 / WorkBuddy 国际域）：
//! - 扫码登录：/v2/plugin/auth/state 发起 → 轮询 /v2/plugin/auth/token
//! - 每日签到：/v2/billing/meter/checkin-activity-status 与 daily-checkin
//! - 积分余额：/v2/billing/meter/get-user-resource 资源包求和
//! - Token 刷新：{chat 域}/v2/plugin/auth/token/refresh
//!
//! 必需请求头：Authorization / X-Domain / X-Product / X-Product-Code /
//! X-User-Id / X-Enterprise-Id / X-Tenant-Id / UA。
//! 限流与幂等以 HTTP 200 + body code 表达（10001/1001 已签，1002 无资格，1003 结束）。

use crate::adapters::PlatformAdapter;
use crate::error::{AgError, AgResult, ErrorCode};
use crate::models::*;
use crate::services::{http, logger, Services};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// CN（CodeBuddy）域配置
const CN_BILLING: &str = "https://www.codebuddy.cn";
const CN_CHAT: &str = "https://copilot.tencent.com";
const CN_PRODUCT_CODE: &str = "codebuddy";
/// 国际（WorkBuddy）域配置
const INTL_BILLING: &str = "https://www.workbuddy.ai";
const INTL_CHAT: &str = "https://www.workbuddy.ai";
const INTL_PRODUCT_CODE: &str = "workbuddy";

/// 模拟官方桌面客户端 UA（会话接口要求客户端 UA，缺失时返回 401 HTML）
const CLIENT_UA: &str = "CodeBuddyIDE/1.106.1";

/// 积分资源包查询的 ProductCode
const RESOURCE_PRODUCT_CODE: &str = "p_tcaca";

const QR_POLL_INTERVAL: Duration = Duration::from_secs(3);
const QR_POLL_MAX: usize = 100; // 3s * 100 ≈ 5 分钟

pub struct WorkBuddyAdapter {
    services: Arc<Services>,
}

impl WorkBuddyAdapter {
    pub fn new(services: Arc<Services>) -> Self {
        Self { services }
    }

    fn region_of(bundle: &TokenBundle) -> &'static str {
        match bundle.extra_str("region").as_deref() {
            Some("intl") => "intl",
            _ => "cn",
        }
    }

    fn domains(region: &str) -> (&'static str, &'static str, &'static str) {
        if region == "intl" {
            (INTL_BILLING, INTL_CHAT, INTL_PRODUCT_CODE)
        } else {
            (CN_BILLING, CN_CHAT, CN_PRODUCT_CODE)
        }
    }

    /// 账务接口必需头
    fn billing_headers(bundle: &TokenBundle, region: &str) -> Vec<(String, String)> {
        let (billing, _chat, product_code) = Self::domains(region);
        let domain_host = billing.trim_start_matches("https://");
        let uid = bundle.open_id.clone().or_else(|| bundle.extra_str("uid")).unwrap_or_default();
        let eid = bundle.extra_str("enterprise_id").unwrap_or_default();
        vec![
            ("Authorization".to_string(), format!("Bearer {}", bundle.access_token)),
            ("X-Domain".to_string(), domain_host.to_string()),
            ("X-Product".to_string(), "SaaS".to_string()),
            ("X-Product-Code".to_string(), product_code.to_string()),
            ("X-User-Id".to_string(), uid),
            ("X-Enterprise-Id".to_string(), eid.clone()),
            ("X-Tenant-Id".to_string(), eid),
            ("User-Agent".to_string(), CLIENT_UA.to_string()),
        ]
    }

    /// POST 账务接口，返回整体 JSON（业务码由调用方解释）
    async fn billing_post(
        &self,
        account_id: &str,
        path: &str,
        bundle: &TokenBundle,
        body: &Value,
    ) -> AgResult<Value> {
        let region = Self::region_of(bundle);
        let (billing, _chat, _) = Self::domains(region);
        let url = format!("{billing}{path}");
        let headers = Self::billing_headers(bundle, region);
        http::post_json(&self.services, &url, &headers, body, "workbuddy")
            .await
            .map_err(|e| e.with_account(account_id))
    }

    /// 解释业务响应：取 code 与 data，code==0 视为成功
    fn body_code(resp: &Value) -> AgResult<&Value> {
        let code = resp.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
        let msg = resp
            .get("message")
            .or_else(|| resp.get("msg"))
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        if code == 0 {
            return Ok(resp.get("data").unwrap_or(&Value::Null));
        }
        Err(AgError::new(
            ErrorCode::PlatformError,
            format!("平台返回业务码 {code}：{msg}"),
        ))
    }

    /// 从响应中提取字段（data 内或顶层）
    fn field<'a>(resp: &'a Value, data: &'a Value, keys: &[&str]) -> Option<&'a Value> {
        for k in keys {
            if let Some(v) = data.get(*k) {
                if !v.is_null() {
                    return Some(v);
                }
            }
            if let Some(v) = resp.get(*k) {
                if !v.is_null() {
                    return Some(v);
                }
            }
        }
        None
    }

    fn as_str(v: Option<&Value>) -> Option<String> {
        v.and_then(|x| x.as_str()).map(String::from).filter(|s| !s.is_empty())
    }

    fn as_f64(v: Option<&Value>) -> Option<f64> {
        v.and_then(|x| x.as_f64())
    }
}

#[async_trait]
impl PlatformAdapter for WorkBuddyAdapter {
    fn services(&self) -> &Arc<Services> {
        &self.services
    }

    fn info(&self) -> PlatformInfo {
        PlatformInfo {
            platform_id: "workbuddy".into(),
            platform_name: "WorkBuddy / CodeBuddy".into(),
            description: "腾讯 CodeBuddy（CN）与 WorkBuddy（国际）个人账号：扫码登录、每日签到、积分余额。".into(),
            homepage_url: CN_BILLING.into(),
            official_checkin_url: Some(CN_BILLING.into()),
            requires_config: false,
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            account_profile: true,
            credit_balance: true,
            usage_statistics: false,
            checkin_status: true,
            checkin_automation: true,
            manual_checkin: true,
            token_refresh: true,
        }
    }

    fn login_methods(&self) -> Vec<String> {
        vec![
            "desktop_import".to_string(),
            "qr".to_string(),
            "token_paste".to_string(),
        ]
    }

    // ============ 扫码登录 ============

    /// 发起官方扫码登录：创建 state 并在后台轮询授权结果
    async fn authorize(&self, account_id: &str) -> AgResult<AuthStart> {
        let bundle = self.services.creds.load_token(account_id)?;
        let region = bundle
            .as_ref()
            .map(|b| Self::region_of(b))
            .unwrap_or("cn");
        let (_billing, chat, _) = Self::domains(region);
        let url = format!("{chat}/v2/plugin/auth/state?platform=ide");
        let resp: Value = http::post_json(
            &self.services,
            &url,
            &[("User-Agent".to_string(), CLIENT_UA.to_string())],
            &serde_json::json!({}),
            "workbuddy",
        )
        .await?;
        let data = Self::body_code(&resp).map_err(|e| e.with_platform("workbuddy"))?;
        let state = Self::as_str(Self::field(&resp, data, &["state"]))
            .ok_or_else(|| AgError::new(ErrorCode::InvalidResponse, "扫码登录响应缺少 state"))?;
        let auth_url = Self::as_str(Self::field(&resp, data, &["authUrl", "auth_url", "url"]))
            .ok_or_else(|| AgError::new(ErrorCode::InvalidResponse, "扫码登录响应缺少 authUrl"))?;

        // 后台轮询：确认后保存 Token 并更新账号状态
        let svc = Arc::clone(&self.services);
        let aid = account_id.to_string();
        let st = state.clone();
        let fut = poll_qr_login(svc, aid, st, region.to_string());
        self.services.tasks.spawn(
            &self.services,
            "qr_login",
            Some("workbuddy".to_string()),
            Some(account_id.to_string()),
            serde_json::json!({ "state": state, "region": region }),
            fut,
        )?;

        Ok(AuthStart {
            auth_url,
            redirect_uri: String::new(),
            state,
            expires_in_seconds: 300,
        })
    }

    async fn complete_authorization(
        &self,
        _account_id: &str,
        _code: &str,
        _state: &str,
    ) -> AgResult<AuthOutcome> {
        Err(AgError::user_action(
            "WorkBuddy 采用扫码轮询登录，无需手动回调。请等待扫码确认后自动完成。",
        )
        .with_platform("workbuddy"))
    }

    // ============ 凭据导入 ============

    async fn apply_credentials(
        &self,
        account_id: &str,
        credentials: &Value,
    ) -> AgResult<AuthOutcome> {
        let access = credentials
            .get("access_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AgError::validation("缺少 access_token"))?
            .trim()
            .to_string();
        let mut bundle = TokenBundle::new(access);
        if let Some(r) = credentials.get("refresh_token").and_then(|v| v.as_str()) {
            if !r.trim().is_empty() {
                bundle = bundle.with_refresh(r.trim().to_string());
            }
        }
        if let Some(e) = credentials.get("expires_at").and_then(|v| v.as_str()) {
            if !e.trim().is_empty() {
                bundle.expires_at = Some(e.trim().to_string());
            }
        }
        for key in ["uid", "enterprise_id"] {
            if let Some(v) = credentials.get(key).and_then(|v| v.as_str()) {
                if !v.trim().is_empty() {
                    bundle.set_extra(key, v.trim().to_string());
                }
            }
        }
        bundle.set_extra(
            "region",
            credentials.get("region").and_then(|v| v.as_str()).unwrap_or("cn"),
        );
        if bundle.open_id.is_none() {
            bundle.open_id = bundle.extra_str("uid");
        }

        self.save_token(account_id, &bundle)?;
        // 凭据保留在本地，校验只决定授权状态；失败标记为待验证，不阻塞账号创建
        let status = match self.validate_auth(account_id).await {
            Ok(s) => s,
            Err(e) => {
                logger::log_event(
                    &self.services,
                    "warn",
                    "auth",
                    &format!("WorkBuddy 凭据已保存，在线校验未完成：{}", e.message),
                    Some("workbuddy"),
                    Some(account_id),
                );
                self.set_account_auth_status(account_id, AuthStatus::Pending)?;
                return Ok(AuthOutcome {
                    account_id: account_id.to_string(),
                    platform_id: "workbuddy".to_string(),
                    platform_account_id: bundle.open_id.clone(),
                    nickname: None,
                    auth_status: AuthStatus::Pending,
                });
            }
        };
        if status != AuthStatus::Authorized {
            logger::log_event(
                &self.services,
                "warn",
                "auth",
                "WorkBuddy 凭据已保存，平台拒绝当前登录态，请核对凭据后重新粘贴",
                Some("workbuddy"),
                Some(account_id),
            );
            self.set_account_auth_status(account_id, status)?;
            return Ok(AuthOutcome {
                account_id: account_id.to_string(),
                platform_id: "workbuddy".to_string(),
                platform_account_id: bundle.open_id.clone(),
                nickname: None,
                auth_status: status,
            });
        }
        if let Some(uid) = bundle.extra_str("uid") {
            let _ = self.patch_account_profile(
                account_id,
                &ProfilePatch {
                    nickname: None,
                    avatar_url: None,
                    platform_account_id: Some(uid),
                },
            );
        }
        logger::log_event(
            &self.services,
            "info",
            "auth",
            "WorkBuddy 账号凭据导入成功",
            Some("workbuddy"),
            Some(account_id),
        );
        Ok(AuthOutcome {
            account_id: account_id.to_string(),
            platform_id: "workbuddy".to_string(),
            platform_account_id: bundle.open_id.clone(),
            nickname: None,
            auth_status: AuthStatus::Authorized,
        })
    }

    // ============ Token 刷新 ============

    async fn refresh_auth(&self, account_id: &str) -> AgResult<()> {
        let bundle = self.load_token(account_id)?;
        let refresh = bundle
            .refresh_token
            .clone()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AgError::user_action("该账号没有 RefreshToken，无法自动刷新，请重新导入凭据")
                    .with_platform("workbuddy")
            })?;
        let region = Self::region_of(&bundle);
        let (_billing, chat, _) = Self::domains(region);
        let url = format!("{chat}/v2/plugin/auth/token/refresh");
        let resp: Value = http::post_json(
            &self.services,
            &url,
            &[
                ("x-refresh-token".to_string(), refresh),
                ("x-auth-refresh-source".to_string(), "workbuddy".to_string()),
                ("User-Agent".to_string(), CLIENT_UA.to_string()),
            ],
            &serde_json::json!({}),
            "workbuddy",
        )
        .await?;
        let data = Self::body_code(&resp).map_err(|e| e.with_platform("workbuddy"))?;
        let new_access = Self::as_str(Self::field(&resp, data, &["accessToken", "access_token", "token"]))
            .ok_or_else(|| AgError::new(ErrorCode::InvalidResponse, "刷新响应缺少 accessToken"))?;
        let mut new_bundle = TokenBundle::new(new_access);
        new_bundle.refresh_token = Self::as_str(Self::field(&resp, data, &["refreshToken", "refresh_token"]))
            .or(bundle.refresh_token.clone());
        new_bundle.extra = bundle.extra.clone();
        new_bundle.open_id = bundle.open_id.clone();
        self.save_token(account_id, &new_bundle)?;
        self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
        logger::log_event(
            &self.services,
            "info",
            "auth",
            "WorkBuddy Token 已刷新并写回",
            Some("workbuddy"),
            Some(account_id),
        );
        Ok(())
    }

    // ============ 校验 / 资料 ============

    async fn validate_auth(&self, account_id: &str) -> AgResult<AuthStatus> {
        let bundle = match self.services.creds.load_token(account_id)? {
            Some(b) => b,
            None => return Ok(AuthStatus::Pending),
        };
        match self.billing_post(
            account_id,
            "/v2/billing/meter/checkin-activity-status",
            &bundle,
            &serde_json::json!({}),
        )
        .await
        {
            Ok(resp) => {
                Self::body_code(&resp).map_err(|e| e.with_platform("workbuddy"))?;
                self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
                Ok(AuthStatus::Authorized)
            }
            Err(e) if e.code == ErrorCode::AuthExpired => {
                self.set_account_auth_status(account_id, AuthStatus::Expired)?;
                Ok(AuthStatus::Expired)
            }
            Err(e) => Err(e),
        }
    }

    async fn get_account_profile(&self, account_id: &str) -> AgResult<Option<ProfilePatch>> {
        let bundle = self.load_token(account_id)?;
        let uid = bundle
            .open_id
            .clone()
            .or_else(|| bundle.extra_str("uid"))
            .unwrap_or_default();
        Ok(Some(ProfilePatch {
            nickname: None,
            avatar_url: None,
            platform_account_id: Some(uid),
        }))
    }

    // ============ 积分 ============

    async fn get_credit_balance(&self, account_id: &str) -> AgResult<CreditInfo> {
        let bundle = self.load_token(account_id)?;
        let resp = self
            .billing_post(
                account_id,
                "/v2/billing/meter/get-user-resource",
                &bundle,
                &serde_json::json!({
                    "PageNumber": 1,
                    "PageSize": 100,
                    "ProductCode": RESOURCE_PRODUCT_CODE,
                    "Status": [0, 3],
                }),
            )
            .await?;
        let data = Self::body_code(&resp).map_err(|e| e.with_platform("workbuddy"))?;
        // 实测响应结构：data.Response.Data.Accounts[]（资源包数组），
        // 可用 = CycleCapacityRemain，总量 = CycleCapacitySize（Status=0 有效包）
        let mut available = 0.0f64;
        let mut total = 0.0f64;
        let accounts = data
            .get("Response")
            .and_then(|r| r.get("Data"))
            .and_then(|d| d.get("Accounts"))
            .and_then(|a| a.as_array())
            .cloned()
            .unwrap_or_default();
        for pkg in &accounts {
            // 只累计有效包（Status=0）；Status=3 为已耗尽/过期包，Remain 恒为 0，跳过更稳
            let status = pkg.get("Status").and_then(|v| v.as_i64()).unwrap_or(0);
            if status != 0 {
                continue;
            }
            let remain = pkg
                .get("CycleCapacityRemain")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let cap = pkg
                .get("CycleCapacitySize")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            available += remain;
            total += cap;
        }
        // 兜底：服务端汇总字段（TotalDosage 为总投放量），解析失败时不至于全 0
        if total == 0.0 {
            if let Some(dosage) = data
                .get("Response")
                .and_then(|r| r.get("Data"))
                .and_then(|d| d.get("TotalDosage"))
                .and_then(|v| v.as_f64())
            {
                total = dosage;
                available = dosage;
            }
        }
        Ok(CreditInfo {
            account_id: account_id.to_string(),
            platform_id: "workbuddy".to_string(),
            account_scope: "personal".to_string(),
            total_credits: Some(total),
            available_credits: Some(available),
            used_credits: Some((total - available).max(0.0)),
            unit: "credits".to_string(),
            data_status: "ok".to_string(),
            data_source: Some("platform_api".to_string()),
            updated_at: Some(now_rfc3339()),
        })
    }

    // ============ 签到 ============

    async fn get_checkin_status(&self, account_id: &str) -> AgResult<CheckinStatusInfo> {
        let bundle = self.load_token(account_id)?;
        let resp = self
            .billing_post(
                account_id,
                "/v2/billing/meter/checkin-activity-status",
                &bundle,
                &serde_json::json!({}),
            )
            .await?;
        let data = Self::body_code(&resp).map_err(|e| e.with_platform("workbuddy"))?;
        let active = Self::field(&resp, data, &["active"])
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let checked = Self::field(&resp, data, &["today_checked_in", "todayCheckedIn"])
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let status = if checked {
            "checked_in"
        } else if active {
            "not_checked_in"
        } else {
            "unknown"
        };
        Ok(CheckinStatusInfo {
            account_id: account_id.to_string(),
            platform_id: "workbuddy".to_string(),
            checkin_date: today_date(),
            status: status.to_string(),
        })
    }

    async fn execute_checkin(&self, account_id: &str) -> AgResult<CheckinRecord> {
        let bundle = self.load_token(account_id)?;
        // 签到接口对"今日已签/企业账号不支持"返回 HTTP 400 + 业务码 10001，
        // 必须拿原始响应自行解释，不能在 HTTP 层 ensure_ok 直接拦截
        let region = Self::region_of(&bundle);
        let (billing, _chat, _) = Self::domains(region);
        let url = format!("{billing}/v2/billing/meter/daily-checkin");
        let headers = Self::billing_headers(&bundle, region);
        let (resp, status) =
            crate::services::http::post_json_raw(&self.services, &url, &headers, &serde_json::json!({}), "workbuddy")
                .await
                .map_err(|e| e.with_account(account_id))?;
        let code = resp.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
        let body_msg = resp
            .get("msg")
            .or_else(|| resp.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        let data = resp.get("data").cloned().unwrap_or(Value::Null);
        let credit = Self::as_f64(Self::field(&resp, &data, &["credit"]));
        let streak = Self::as_f64(Self::field(&resp, &data, &["streak_days", "streakDays"]));

        // 幂等码：HTTP 200 下的 10001/1001，或 HTTP 400 + 10001（今日已签/账号不适用）
        if !status.is_success() {
            if status.as_u16() == 400 && (code == 10001 || code == 1001) {
                let (status_str, reward) = if body_msg.contains("已签到") {
                    ("success", Some("当日已签到（平台幂等）".to_string()))
                } else {
                    ("skipped", Some(format!("账号不适用签到（平台提示：{body_msg}）")))
                };
                logger::log_event(
                    &self.services,
                    "info",
                    "checkin",
                    &format!("WorkBuddy 签到幂等处理（HTTP 400 code=10001）：{body_msg}"),
                    Some("workbuddy"),
                    Some(account_id),
                );
                return Ok(CheckinRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    account_id: account_id.to_string(),
                    platform_id: "workbuddy".to_string(),
                    checkin_date: today_date(),
                    status: status_str.to_string(),
                    reward,
                    operation_type: CHECKIN_OP_API.to_string(),
                    verified: true,
                    source: "platform_api".to_string(),
                    created_at: now_rfc3339(),
                });
            }
            // 其余非成功状态沿用统一映射（401/403/429…）
            return Err(crate::services::http::status_error_for(status, "workbuddy", &body_msg)
                .with_account(account_id));
        }

        // 10001/1001 = 今日已签（幂等成功）；1002 无资格；1003 活动结束
        let (status, reward) = match code {
            0 => (
                "success",
                credit.map(|c| {
                    format!(
                        "{} credits{}",
                        c,
                        streak.map(|s| format!("（连续 {} 天）", s as i64)).unwrap_or_default()
                    )
                }),
            ),
            10001 | 1001 => ("success", Some("当日已签到（平台幂等）".to_string())),
            1002 => {
                return Err(AgError::user_action(
                    "当前账号不满足签到活动资格（1002）",
                )
                .with_platform("workbuddy")
                .with_account(account_id))
            }
            1003 => {
                return Err(AgError::user_action(
                    "签到活动已结束（1003）",
                )
                .with_platform("workbuddy")
                .with_account(account_id))
            }
            other => {
                let msg = resp
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("");
                return Err(AgError::new(
                    ErrorCode::PlatformError,
                    format!("WorkBuddy 签到失败：业务码 {other} {msg}"),
                )
                .with_platform("workbuddy")
                .with_account(account_id));
            }
        };

        logger::log_event(
            &self.services,
            "info",
            "checkin",
            &format!("WorkBuddy 签到执行完成：{status}"),
            Some("workbuddy"),
            Some(account_id),
        );
        Ok(CheckinRecord {
            id: uuid::Uuid::new_v4().to_string(),
            account_id: account_id.to_string(),
            platform_id: "workbuddy".to_string(),
            checkin_date: today_date(),
            status: status.to_string(),
            reward,
            operation_type: CHECKIN_OP_API.to_string(),
            verified: true,
            source: "platform_api".to_string(),
            created_at: now_rfc3339(),
        })
    }
}

/// 轮询扫码登录结果：确认后保存 Token、更新账号并发出事件
async fn poll_qr_login(
    svc: Arc<Services>,
    account_id: String,
    state: String,
    region: String,
) -> AgResult<Value> {
    let (_billing, chat, _) = if region == "intl" {
        (INTL_BILLING, INTL_CHAT, INTL_PRODUCT_CODE)
    } else {
        (CN_BILLING, CN_CHAT, CN_PRODUCT_CODE)
    };
    let token_url = format!("{chat}/v2/plugin/auth/token?state={state}");
    let account_url = format!("{chat}/v2/plugin/login/account?state={state}");
    let headers = [("User-Agent".to_string(), CLIENT_UA.to_string())];

    for _ in 0..QR_POLL_MAX {
        tokio::time::sleep(QR_POLL_INTERVAL).await;
        let resp = match svc.http.get(&token_url).headers(
            headers
                .iter()
                .map(|(k, v)| (reqwest::header::HeaderName::from_bytes(k.as_bytes()).unwrap(), reqwest::header::HeaderValue::from_str(v).unwrap()))
                .collect::<reqwest::header::HeaderMap>(),
        ).send().await {
            Ok(r) => r,
            Err(_) => continue,
        };
        let status = resp.status();
        let body: Value = match resp.json().await {
            Ok(v) => v,
            Err(_) => continue,
        };
        let code = body.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
        if status.as_u16() == 401 || code == 1001 {
            return Err(AgError::new(ErrorCode::AuthRevoked, "扫码授权已失效，请重新发起")
                .with_platform("workbuddy")
                .with_account(&account_id));
        }
        // 11217 = 用户尚未确认
        if code == 11217 {
            continue;
        }
        if code != 0 {
            return Err(AgError::new(
                ErrorCode::PlatformError,
                format!("扫码登录轮询返回业务码 {code}"),
            )
            .with_platform("workbuddy")
            .with_account(&account_id));
        }
        // 提取 Token；注意：用户尚未确认时接口也返回 code=0 但无 data/accessToken，
        // 此时不算失败，继续轮询（此前把 code=0 直接当已确认，导致首轮即退出、永远授权不了）
        let data = body.get("data").cloned().unwrap_or(Value::Null);
        let access = WorkBuddyAdapter::as_str(WorkBuddyAdapter::field(
            &body,
            &data,
            &["accessToken", "access_token", "token"],
        ));
        let Some(access) = access else {
            continue;
        };
        let refresh = WorkBuddyAdapter::as_str(WorkBuddyAdapter::field(
            &body,
            &data,
            &["refreshToken", "refresh_token"],
        ));

        // 查询账号信息（12151 = 暂无账号信息，可容忍）
        let mut uid = None;
        let mut nickname = None;
        if let Ok(resp2) = svc.http.get(&account_url).headers(
            headers
                .iter()
                .map(|(k, v)| (reqwest::header::HeaderName::from_bytes(k.as_bytes()).unwrap(), reqwest::header::HeaderValue::from_str(v).unwrap()))
                .collect::<reqwest::header::HeaderMap>(),
        ).send().await {
            if let Ok(body2) = resp2.json::<Value>().await {
                let code2 = body2.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
                if code2 == 0 {
                    let data2 = body2.get("data").cloned().unwrap_or(Value::Null);
                    uid = WorkBuddyAdapter::as_str(WorkBuddyAdapter::field(&body2, &data2, &["uid", "userId", "user_id"]));
                    nickname = WorkBuddyAdapter::as_str(WorkBuddyAdapter::field(&body2, &data2, &["nickname", "nickName", "name"]));
                }
            }
        }

        // 保存凭据并更新账号
        let mut bundle = TokenBundle::new(access);
        if let Some(r) = refresh {
            bundle = bundle.with_refresh(r);
        }
        bundle.set_extra("region", region.clone());
        if let Some(u) = &uid {
            bundle.set_extra("uid", u.clone());
            bundle.open_id = Some(u.clone());
        }
        svc.creds.save_token(&account_id, &bundle)?;

        if let Ok(mut acc) = svc
            .db
            .account_by_id(&account_id)
            .and_then(|a| a.ok_or_else(|| AgError::not_found("账号不存在")))
        {
            acc.auth_status = AuthStatus::Authorized;
            acc.last_verified_at = Some(now_rfc3339());
            if nickname.is_some() && acc.nickname.is_none() {
                acc.nickname = nickname.clone();
            }
            if acc.platform_account_id.is_none() {
                acc.platform_account_id = uid.clone();
            }
            acc.updated_at = now_rfc3339();
            let _ = svc.db.update_account(&acc);
        }
        svc.emit(
            "auth://completed",
            &serde_json::json!({
                "account_id": account_id,
                "platform_id": "workbuddy",
                "ok": true,
                "nickname": nickname,
            }),
        );
        logger::log_event(
            &svc,
            "info",
            "auth",
            "WorkBuddy 扫码登录成功",
            Some("workbuddy"),
            Some(&account_id),
        );
        return Ok(serde_json::json!({ "account_id": account_id, "status": "authorized" }));
    }
    Err(AgError::user_action("扫码登录超时：用户未在限定时间内确认")
        .with_platform("workbuddy")
        .with_account(&account_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_region_domains() {
        let (b, c, p) = WorkBuddyAdapter::domains("cn");
        assert_eq!(b, CN_BILLING);
        assert_eq!(c, CN_CHAT);
        assert_eq!(p, "codebuddy");
        let (b2, _c2, p2) = WorkBuddyAdapter::domains("intl");
        assert_eq!(b2, INTL_BILLING);
        assert_eq!(p2, "workbuddy");
    }

    #[test]
    fn test_body_code_ok() {
        let resp = serde_json::json!({"code": 0, "data": {"a": 1}});
        assert!(WorkBuddyAdapter::body_code(&resp).is_ok());
        let resp2 = serde_json::json!({"code": 1002, "message": "no"});
        assert!(WorkBuddyAdapter::body_code(&resp2).is_err());
    }

    #[test]
    fn test_field_extraction() {
        let resp = serde_json::json!({"code": 0, "data": {"credit": 100}});
        let data = resp.get("data").unwrap();
        assert_eq!(
            WorkBuddyAdapter::as_f64(WorkBuddyAdapter::field(&resp, data, &["credit"])),
            Some(100.0)
        );
    }
}
