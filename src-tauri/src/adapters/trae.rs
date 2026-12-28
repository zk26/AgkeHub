//! TRAE 个人版适配器（会话协议版）
//!
//! 基于官方桌面客户端使用的会话接口（api.trae.cn）：
//! - 鉴权头：Authorization: Cloud-IDE-JWT <ideToken> + x-device-id
//! - 每日签到状态 / 领取（checkin_credits）
//! - 积分余额（pay entitlement usage_summary）
//! - RefreshToken 两轮交换轮换（oauth/ExchangeToken）
//!
//! 凭据来源：桌面端凭据导入 / 手动粘贴。限流与风控以 HTTP 200 + body code 表达。

use crate::adapters::PlatformAdapter;
use crate::error::{AgError, AgResult, ErrorCode};
use crate::models::*;
use crate::services::{http, logger, Services};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::{Arc, OnceLock};
use tokio::sync::Mutex;

pub const API_BASE: &str = "https://api.trae.cn";
/// TRAE 桌面端 Token 交换使用的 ClientID（TRAE 谱系，与 SOLO 谱系 en1oxy7wnw8j9n 不交叉）
const EXCHANGE_CLIENT_ID: &str = "ono9krqynydwx5";
/// 签到请求体 req_source：谱系标识。TRAE 谱系 = 1，SOLO 谱系 = 2。
/// 2026-09-04 起上游加强活动校验，body 与 token 谱系不匹配（含空 body）时 claim 被 9074 拒绝；
/// status 只读不受校验。来源：trae-signin-gui / magpie 实测。
const CHECKIN_REQ_SOURCE: i64 = 1;
/// 桌面端版本号（x-app-version / UA 与真实客户端保持一致）。
/// 开源社区实测：非客户端 UA（Bun/reqwest）会被网关风控拒成 9074/444，
/// 设备头（x-os-version/x-app-version/x-device-type）缺失同样被拒。
pub(crate) const IDE_VERSION: &str = "1.107.1";

/// TRAE 会话/交换接口全局串行锁：批量任务并发时段（多账号同时签到/查状态/续期）
/// 易触发网关 444 风控（X-TT-System-Error: 3 Access Denied），压成串行可规避。
/// 网页登录兑换/设备证明续期（trae_oauth）共用同一把锁。
pub(crate) fn trae_api_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// 网关级风控/限流错误可退避重试（444 WAF / 429）；9074 设备号被拒不重试
fn is_risk_control_retryable(e: &AgError) -> bool {
    if e.code != ErrorCode::RateLimited {
        return false;
    }
    let m = e.message.as_str();
    m.contains("444") || m.contains("429") || m.contains("风控") || m.contains("频繁")
}

/// 解析 JWT payload（不验签，仅提取身份声明；非 JWT 时返回 None）
fn jwt_claims(token: &str) -> Option<serde_json::Value> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    if payload.len() < 8 {
        return None;
    }
    use base64::Engine;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
        .ok()?;
    serde_json::from_slice(&decoded).ok()
}

fn claim_str(v: &serde_json::Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
        if let Some(n) = v.get(*k).and_then(|x| x.as_i64()) {
            return Some(n.to_string());
        }
    }
    None
}

/// 从 Token 的 JWT 声明提取用户 ID。
/// 粘贴 Token 账号常缺 user_id → x-user-id 头缺失、RefreshToken 交换 UserID 为空，
/// 是“非桌面登录账号接口签到 401”的根因，这里自动补全。
pub(crate) fn jwt_user_id(token: &str) -> Option<String> {
    let c = jwt_claims(token)?;
    claim_str(
        &c,
        &[
            "user_id",
            "userId",
            "uid",
            "open_id",
            "openId",
            "sub",
            "account_id",
            "accountId",
        ],
    )
}

pub struct TraeAdapter {
    services: Arc<Services>,
}

impl TraeAdapter {
    pub fn new(services: Arc<Services>) -> Self {
        Self { services }
    }

    /// 组装会话请求头（对齐桌面端 _applyUgDeviceHeaders + 客户端 UA）。
    /// 只发小写 x-device-id（大小写同发会被判异常客户端）；
    /// x-device-brand 默认不发（桌面端为 device_model，伪造品牌是机器人特征）
    fn session_headers(bundle: &TokenBundle) -> Vec<(String, String)> {
        let mut h = vec![
            (
                "Authorization".to_string(),
                format!("Cloud-IDE-JWT {}", bundle.access_token),
            ),
            ("User-Agent".to_string(), format!("Trae/{IDE_VERSION}")),
            ("X-User-Region".to_string(), "CN".to_string()),
            ("x-app-version".to_string(), IDE_VERSION.to_string()),
            ("x-os-version".to_string(), "10.0.19045".to_string()),
            ("x-device-type".to_string(), "Windows".to_string()),
        ];
        if let Some(device) = bundle.extra_str("device_id") {
            h.push(("x-device-id".to_string(), device));
        }
        if let Some(brand) = bundle.extra_str("device_brand") {
            h.push(("x-device-brand".to_string(), brand));
        }
        if let Some(uid) = bundle
            .open_id
            .clone()
            .or_else(|| bundle.extra_str("user_id"))
            .or_else(|| jwt_user_id(&bundle.access_token))
        {
            h.push(("x-user-id".to_string(), uid));
        }
        h
    }

    /// 签到请求头：使用账号专属的 15 位派生设备号（见 sign_device_id）
    fn sign_headers(bundle: &TokenBundle, account_id: &str) -> Vec<(String, String)> {
        let mut h = Self::session_headers(bundle);
        let dev = Self::sign_device_id(bundle, account_id);
        h.retain(|(k, _)| k != "x-device-id");
        h.push(("x-device-id".to_string(), dev));
        h
    }

    /// 签到专用设备号：每账号独立且固定的 15 位数字。
    /// 开源社区实测（magpie 插件 0.2.16→0.2.30）：19/16 位 device_id 签到被 9074 拒绝，
    /// 15 位可被接受（随机未注册的也行）；同一设备号一天只能签一个账号，
    /// 因此按账号 uid 确定性派生，永不轮换、互不相同、首位非 0。
    fn sign_device_id(bundle: &TokenBundle, account_id: &str) -> String {
        // 用户手动补填过 15 位签到设备号则直接用
        if let Some(d) = bundle.extra_str("checkin_device_id") {
            let ok = d.len() == 15
                && d.chars().all(|c| c.is_ascii_digit())
                && !d.starts_with('0');
            if ok {
                return d.to_string();
            }
        }
        let seed = bundle
            .open_id
            .clone()
            .or_else(|| bundle.extra_str("user_id"))
            .or_else(|| bundle.extra_str("device_id"))
            .unwrap_or_else(|| account_id.to_string());
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(format!("agkehub-trae-sign:{seed}"));
        let bytes = hasher.finalize();
        let mut digits: String = bytes.iter().map(|b| char::from(b'0' + (b % 10))).take(15).collect();
        if digits.starts_with('0') {
            digits.replace_range(0..1, "1");
        }
        digits
    }

    /// 指定请求头的 POST（签到链路使用账号专属设备号）。
    /// 全局串行 + 444/429 风控退避重试（最多 3 次）。
    async fn session_post_headers(
        &self,
        account_id: &str,
        path: &str,
        body: &Value,
        headers: Vec<(String, String)>,
    ) -> AgResult<Value> {
        let url = format!("{API_BASE}{path}");
        let _guard = trae_api_lock().lock().await;
        let mut attempt = 0u32;
        loop {
            if attempt > 0 {
                // 退避：1.2s、3.6s + 抖动，避免整点批量撞进风控窗
                let backoff_ms = 1200u64 * 3u64.pow(attempt - 1) + (attempt as u64 * 173) % 400;
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
            }
            let result = http::post_json::<Value>(&self.services, &url, &headers, body, "trae").await;
            let mapped = match result {
                Ok(resp) => self
                    .check_body_code(&resp)
                    .map(|_| resp)
                    .map_err(|e| e.with_platform("trae").with_account(account_id)),
                Err(e) => Err(e.with_platform("trae").with_account(account_id)),
            };
            match mapped {
                Ok(resp) => return Ok(resp),
                Err(e) => {
                    if is_risk_control_retryable(&e) && attempt < 2 {
                        logger::log_event(
                            &self.services,
                            "warn",
                            "adapter",
                            &format!("TRAE 接口 {path} 触发风控/限流，退避后重试：{}", e.message),
                            Some("trae"),
                            Some(account_id),
                        );
                        attempt += 1;
                        continue;
                    }
                    logger::log_event(
                        &self.services,
                        "warn",
                        "adapter",
                        &format!("TRAE 接口 {path} 返回异常：{e}"),
                        Some("trae"),
                        Some(account_id),
                    );
                    return Err(e);
                }
            }
        }
    }

    /// TRAE 以 HTTP 200 + body code 表达限流 / 风控 / 凭据失效
    fn check_body_code(&self, resp: &Value) -> AgResult<()> {
        let code = resp.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
        let msg = resp
            .get("message")
            .or_else(|| resp.get("msg"))
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        match code {
            0 | 200 | 9095 => Ok(()),
            // 已签到（9095 = 该设备今日已签）等幂等场景由调用方自行判断，这里放行
            9074 => Err(AgError::new(
                ErrorCode::RateLimited,
                "TRAE 返回 9074：平台未接受本次签到的设备号。已启用账号专属 15 位设备号；\
                 若仍出现，可能是账号被风控，请稍后在官方客户端正常签到一次后重试",
            )),
            429 => Err(AgError::new(
                ErrorCode::RateLimited,
                "TRAE 返回 429：请求过于频繁，请稍后重试",
            )),
            9004 => Err(AgError::user_action(
                "TRAE 返回 9004：缺少有效设备号，请重新从桌面端导入凭据或补填设备号",
            )),
            1001 => Err(AgError::new(ErrorCode::AuthExpired, "TRAE 登录态已失效，请重新导入或粘贴 Token")),
            // 4014 = Cloud-IDE-JWT 过期/被撤销（"not able to authenticate you"）。
            // 调用方会先尝试 RefreshToken 轮换续期后重试，仍失败才抛到这里。
            4014 => Err(AgError::new(
                ErrorCode::AuthExpired,
                "TRAE 返回 4014：登录态已失效（Token 过期或被撤销），自动续期未成功。\
                 请重新从 TRAE 桌面端导入凭据（可带 RefreshToken 实现自动续期）或粘贴新 Token",
            )),
            401 | 403 => Err(AgError::new(
                ErrorCode::AuthExpired,
                format!("TRAE 鉴权失败（{code}）：{msg}"),
            )),
            _ => Err(AgError::new(
                ErrorCode::PlatformError,
                format!("TRAE 返回业务码 {code}：{msg}"),
            )),
        }
    }

    fn device_missing(&self, bundle: &TokenBundle) -> AgResult<()> {
        if bundle.extra_str("device_id").is_none() {
            return Err(AgError::user_action(
                "该账号缺少设备号（device_id）。TRAE 接口要求真实设备号，\
                 请重新从桌面端导入凭据，或在编辑凭据时补填。",
            )
            .with_platform("trae"));
        }
        Ok(())
    }

    /// 用 RefreshToken 完成一轮 Token 交换（同样走串行锁，避免批量续期触发 444）
    async fn exchange_once(&self, refresh_token: &str, user_id: Option<&str>) -> AgResult<Value> {
        let url = format!("{API_BASE}/cloudide/api/v3/trae/oauth/ExchangeToken");
        let body = serde_json::json!({
            "ClientID": EXCHANGE_CLIENT_ID,
            "RefreshToken": refresh_token,
            "ClientSecret": "-",
            "UserID": user_id.unwrap_or(""),
        });
        let _guard = trae_api_lock().lock().await;
        let mut attempt = 0u32;
        loop {
            if attempt > 0 {
                let backoff_ms = 1200u64 * 3u64.pow(attempt - 1) + (attempt as u64 * 173) % 400;
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
            }
            let result = async {
                let resp = self
                    .services
                    .http
                    .post(&url)
                    .header("User-Agent", format!("Trae/{IDE_VERSION}"))
                    .header("Accept", "application/json")
                    .json(&body)
                    .send()
                    .await
                    .map_err(|e| AgError::from(e).with_platform("trae"))?;
                let resp = http::ensure_ok(&self.services, resp, "trae").await?;
                let v: Value = resp.json().await.map_err(|e| {
                    AgError::new(ErrorCode::InvalidResponse, format!("交换响应解析失败：{e}"))
                        .with_platform("trae")
                })?;
                self.check_body_code(&v)?;
                Ok(v)
            }
            .await;
            match result {
                Ok(v) => return Ok(v),
                Err(e) => {
                    if is_risk_control_retryable(&e) && attempt < 2 {
                        attempt += 1;
                        continue;
                    }
                    return Err(e);
                }
            }
        }
    }

    /// 执行 Token 轮换，返回新 TokenBundle。
    /// 网页登录账号（保存了虚拟设备私钥）走新版端点 + 设备证明续期；
    /// 桌面端导入/粘贴 Token 账号保持原有两轮交换。
    async fn rotate_token(&self, bundle: &TokenBundle) -> AgResult<TokenBundle> {
        let refresh = bundle
            .refresh_token
            .clone()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AgError::user_action("该账号没有 RefreshToken，无法自动刷新，请重新粘贴 Token")
                    .with_platform("trae")
            })?;
        // UserID 必须与 Token 归属一致，否则交换出的 Token 无法通过鉴权（401）：
        // 粘贴 Token 账号缺 user_id 时从 JWT 声明自动提取（含 RefreshToken 自身）
        let user_id = bundle
            .open_id
            .clone()
            .or_else(|| bundle.extra_str("user_id"))
            .or_else(|| jwt_user_id(&bundle.access_token))
            .or_else(|| bundle.refresh_token.as_deref().and_then(jwt_user_id));
        if let Some(device) = super::trae_oauth::VirtualDevice::from_bundle(bundle) {
            // 网页登录账号：Token 归 AgkeHub 所有，设备证明续期不依赖桌面端登录态
            //（exchange_with_proof 未返回新 refreshToken 时沿用旧值）
            let (access, new_refresh) =
                super::trae_oauth::exchange_with_proof(&self.services, &refresh, &device).await?;
            let mut new_bundle = TokenBundle::new(access).with_refresh(new_refresh);
            new_bundle.open_id = user_id;
            new_bundle.extra = bundle.extra.clone();
            return Ok(new_bundle);
        }
        // 第一轮：换取中间凭据
        let first = self.exchange_once(&refresh, user_id.as_deref()).await?;
        let mid_refresh = first
            .get("refreshToken")
            .or_else(|| first.get("refresh_token"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .unwrap_or(refresh);
        // 第二轮：完成轮换
        let second = self.exchange_once(&mid_refresh, user_id.as_deref()).await?;
        let new_access = second
            .get("token")
            .or_else(|| second.get("accessToken"))
            .or_else(|| second.get("access_token"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .ok_or_else(|| AgError::new(ErrorCode::InvalidResponse, "交换响应缺少 token"))?;
        let new_refresh = second
            .get("refreshToken")
            .or_else(|| second.get("refresh_token"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .unwrap_or(mid_refresh);

        let mut new_bundle = TokenBundle::new(new_access).with_refresh(new_refresh);
        new_bundle.open_id = user_id;
        new_bundle.extra = bundle.extra.clone();
        Ok(new_bundle)
    }

    /// 组装请求头：use_sign=true 用签到专属设备号，false 用会话设备号
    fn build_headers(bundle: &TokenBundle, account_id: &str, use_sign: bool) -> Vec<(String, String)> {
        if use_sign {
            Self::sign_headers(bundle, account_id)
        } else {
            Self::session_headers(bundle)
        }
    }

    /// POST + Token 失效自动续期重试（开源社区标准做法）：
    /// 4014/1001 等登录态失效 → 用 RefreshToken 轮换续期（写回凭证库）→ 重试一次。
    /// 返回响应与（可能已轮换的）最新 bundle，供后续请求复用新 Token。
    async fn post_with_token_refresh(
        &self,
        account_id: &str,
        path: &str,
        bundle: &TokenBundle,
        body: &Value,
        use_sign: bool,
    ) -> AgResult<(Value, TokenBundle)> {
        let headers = Self::build_headers(bundle, account_id, use_sign);
        match self
            .session_post_headers(account_id, path, body, headers)
            .await
        {
            Ok(v) => Ok((v, bundle.clone())),
            Err(first_err) if first_err.code == ErrorCode::AuthExpired => {
                let has_refresh = bundle
                    .refresh_token
                    .as_deref()
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !has_refresh {
                    return Err(AgError::new(
                        ErrorCode::AuthExpired,
                        "TRAE 登录态已失效，且该账号未保存 RefreshToken，无法自动续期。\
                         请重新从 TRAE 桌面端导入凭据（推荐，可带 RefreshToken 实现自动续期）或粘贴新 Token",
                    )
                    .with_platform("trae")
                    .with_account(account_id));
                }
                logger::log_event(
                    &self.services,
                    "warn",
                    "auth",
                    &format!("TRAE 登录态失效（{}），尝试 RefreshToken 自动续期", first_err.message),
                    Some("trae"),
                    Some(account_id),
                );
                let new_bundle = match self.rotate_token(bundle).await {
                    Ok(b) => b,
                    Err(re) => {
                        logger::log_event(
                            &self.services,
                            "warn",
                            "auth",
                            &format!("TRAE Token 自动续期失败：{}", re.message),
                            Some("trae"),
                            Some(account_id),
                        );
                        // 续期失败多为 RefreshToken 已失效（已在其他设备登录/登出导致轮换失效）
                        let _ = self.set_account_auth_status(account_id, AuthStatus::Expired);
                        return Err(AgError::new(
                            ErrorCode::AuthExpired,
                            format!(
                                "TRAE 登录态已失效，自动续期失败（{}）。\
                                 RefreshToken 通常已在其他设备登录或登出时被轮换失效；\
                                 请在 TRAE 桌面端重新登录该账号后，重新导入凭据",
                                re.message
                            ),
                        )
                        .with_platform("trae")
                        .with_account(account_id));
                    }
                };
                self.save_token(account_id, &new_bundle)?;
                let headers = Self::build_headers(&new_bundle, account_id, use_sign);
                let v = self
                    .session_post_headers(account_id, path, body, headers)
                    .await?;
                self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
                logger::log_event(
                    &self.services,
                    "info",
                    "auth",
                    "TRAE Token 自动续期成功（RefreshToken 已轮换写回）",
                    Some("trae"),
                    Some(account_id),
                );
                Ok((v, new_bundle))
            }
            Err(e) => Err(e),
        }
    }
}

#[async_trait]
impl PlatformAdapter for TraeAdapter {
    fn services(&self) -> &Arc<Services> {
        &self.services
    }

    fn info(&self) -> PlatformInfo {
        PlatformInfo {
            platform_id: "trae".into(),
            platform_name: "TRAE 个人版".into(),
            description: "TRAE 个人账号：每日签到、积分余额查询。推荐用「网页登录」\
             （Token 归本应用所有 + 虚拟设备自动续期，换号不再过期）；也支持桌面端导入、粘贴 Token。"
                .into(),
            homepage_url: "https://www.trae.cn".into(),
            official_checkin_url: Some("https://www.trae.cn".into()),
            requires_config: false,
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            account_profile: false,
            credit_balance: true,
            usage_statistics: false,
            checkin_status: true,
            checkin_automation: true,
            manual_checkin: true,
            token_refresh: true,
        }
    }

    fn login_methods(&self) -> Vec<String> {
        // 网页登录（qr 复用现有「打开登录页并等待」UI）排在首位并作默认：
        // Token 归 AgkeHub 所有 + 虚拟设备续期，是「换号即过期」的根治方案
        vec!["qr".to_string(), "desktop_import".to_string(), "token_paste".to_string()]
    }

    /// 发起网页 OAuth 登录：生成虚拟设备 + PKCE 授权 URL，后台等回调并兑换
    async fn authorize(&self, account_id: &str) -> AgResult<AuthStart> {
        let login = super::trae_oauth::WebLogin::start()?;
        let auth_url = login.auth_url.clone();
        let svc = Arc::clone(&self.services);
        let aid = account_id.to_string();
        let fut = super::trae_oauth::web_login_task(svc, aid, login);
        self.services.tasks.spawn(
            &self.services,
            "web_login",
            Some("trae".to_string()),
            Some(account_id.to_string()),
            serde_json::json!({ "mode": "web_oauth", "port": super::trae_oauth::CALLBACK_PORT }),
            fut,
        )?;
        Ok(AuthStart {
            auth_url,
            redirect_uri: format!(
                "http://127.0.0.1:{}{}",
                super::trae_oauth::CALLBACK_PORT,
                "/authorize"
            ),
            state: String::new(),
            expires_in_seconds: 300,
        })
    }

    async fn apply_credentials(
        &self,
        account_id: &str,
        credentials: &Value,
    ) -> AgResult<AuthOutcome> {
        let token = credentials
            .get("token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AgError::validation("缺少 token（TRAE 客户端登录态 Token）"))?
            .trim()
            .to_string();

        let mut bundle = TokenBundle::new(token);
        if let Some(r) = credentials.get("refresh_token").and_then(|v| v.as_str()) {
            if !r.trim().is_empty() {
                bundle = bundle.with_refresh(r.trim().to_string());
            }
        }
        for key in ["user_id", "device_id"] {
            if let Some(v) = credentials.get(key).and_then(|v| v.as_str()) {
                if !v.trim().is_empty() {
                    bundle.set_extra(key, v.trim().to_string());
                }
            }
        }
        if let Some(uid) = credentials.get("user_id").and_then(|v| v.as_str()) {
            bundle.open_id = Some(uid.trim().to_string());
        }
        // 粘贴单个 Token 也能接口直签：user_id 缺失时从 JWT 声明自动补全
        //（x-user-id 头与 RefreshToken 交换 UserID 都依赖它，缺失即 401）
        if bundle.open_id.is_none() {
            if let Some(uid) = jwt_user_id(&bundle.access_token) {
                bundle.set_extra("user_id", uid.clone());
                bundle.open_id = Some(uid);
            }
        }

        // 先保存再校验：凭据保留在本地，校验只决定授权状态，不阻塞账号创建。
        // 校验失败（网络 / 限流 / 风控 / 凭据待补全）时标记为待验证，用户可稍后重新验证。
        self.save_token(account_id, &bundle)?;
        let status = match self.validate_auth(account_id).await {
            Ok(s) => s,
            Err(e) => {
                logger::log_event(
                    &self.services,
                    "warn",
                    "auth",
                    &format!("TRAE 凭据已保存，在线校验未完成：{}", e.message),
                    Some("trae"),
                    Some(account_id),
                );
                self.set_account_auth_status(account_id, AuthStatus::Pending)?;
                return Ok(AuthOutcome {
                    account_id: account_id.to_string(),
                    platform_id: "trae".to_string(),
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
                "TRAE 凭据已保存，平台拒绝当前登录态，请核对 Token 与设备号后重新粘贴",
                Some("trae"),
                Some(account_id),
            );
            self.set_account_auth_status(account_id, status)?;
            return Ok(AuthOutcome {
                account_id: account_id.to_string(),
                platform_id: "trae".to_string(),
                platform_account_id: bundle.open_id.clone(),
                nickname: None,
                auth_status: status,
            });
        }
        logger::log_event(
            &self.services,
            "info",
            "auth",
            "TRAE 账号凭据导入成功",
            Some("trae"),
            Some(account_id),
        );
        Ok(AuthOutcome {
            account_id: account_id.to_string(),
            platform_id: "trae".to_string(),
            platform_account_id: bundle.open_id.clone(),
            nickname: None,
            auth_status: AuthStatus::Authorized,
        })
    }

    async fn refresh_auth(&self, account_id: &str) -> AgResult<()> {
        let bundle = self.load_token(account_id)?;
        let new_bundle = self.rotate_token(&bundle).await?;
        self.save_token(account_id, &new_bundle)?;
        self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
        logger::log_event(
            &self.services,
            "info",
            "auth",
            "TRAE Token 已刷新（RefreshToken 已轮换写回）",
            Some("trae"),
            Some(account_id),
        );
        Ok(())
    }

    async fn validate_auth(&self, account_id: &str) -> AgResult<AuthStatus> {
        let bundle = match self.services.creds.load_token(account_id)? {
            Some(b) => b,
            None => return Ok(AuthStatus::Pending),
        };
        match self.fetch_checkin_state(account_id, &bundle).await {
            Ok(_) => {
                self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
                Ok(AuthStatus::Authorized)
            }
            Err(e) if e.code == ErrorCode::AuthExpired => {
                self.set_account_auth_status(account_id, AuthStatus::Expired)?;
                Ok(AuthStatus::Expired)
            }
            Err(e) if e.code == ErrorCode::RateLimited => {
                // 限流不代表凭据失效
                Ok(AuthStatus::Authorized)
            }
            Err(e) => Err(e),
        }
    }

    async fn get_credit_balance(&self, account_id: &str) -> AgResult<CreditInfo> {
        let bundle = self.load_token(account_id)?;
        self.device_missing(&bundle)?;
        let (resp, _bundle) = self
            .post_with_token_refresh(
                account_id,
                "/trae/api/v2/pay/user_current_entitlement_list",
                &bundle,
                &serde_json::json!({}),
                false,
            )
            .await?;
        let usage = resp.get("usage_summary").cloned().unwrap_or(Value::Null);
        let total = usage
            .get("total_amount")
            .and_then(|v| v.as_f64())
            .or_else(|| usage.get("totalAmount").and_then(|v| v.as_f64()));
        let consumed = usage
            .get("consumed_amount")
            .and_then(|v| v.as_f64())
            .or_else(|| usage.get("consumedAmount").and_then(|v| v.as_f64()));
        let available = total.zip(consumed).map(|(t, c)| t - c);
        if total.is_none() {
            return Err(AgError::new(
                ErrorCode::InvalidResponse,
                "TRAE 积分响应缺少 usage_summary 字段",
            )
            .with_platform("trae")
            .with_account(account_id));
        }
        Ok(CreditInfo {
            account_id: account_id.to_string(),
            platform_id: "trae".to_string(),
            account_scope: "personal".to_string(),
            total_credits: total,
            available_credits: available,
            used_credits: consumed,
            unit: "credits".to_string(),
            data_status: "ok".to_string(),
            data_source: Some("platform_api".to_string()),
            updated_at: Some(now_rfc3339()),
        })
    }

    /// 查询签到状态（checked_in 字段）
    async fn get_checkin_status(&self, account_id: &str) -> AgResult<CheckinStatusInfo> {
        let bundle = self.load_token(account_id)?;
        let state = self.fetch_checkin_state(account_id, &bundle).await?;
        let status = if state.checked_in {
            "checked_in"
        } else if state.enable {
            "not_checked_in"
        } else {
            "unknown"
        };
        Ok(CheckinStatusInfo {
            account_id: account_id.to_string(),
            platform_id: "trae".to_string(),
            checkin_date: today_date(),
            status: status.to_string(),
        })
    }

    async fn execute_checkin(&self, account_id: &str) -> AgResult<CheckinRecord> {
        let bundle = self.load_token(account_id)?;
        // 签到用账号专属 15 位派生设备号（同设备多账号互不冲突）；
        // Token 失效（4014）自动 RefreshToken 续期后重试一次
        let (resp, bundle) = self
            .post_with_token_refresh(
                account_id,
                "/trae/api/v2/ug/checkin_credits/claim",
                &bundle,
                // body 必须带 req_source（谱系标识）：2026-09 起空 body 的 claim 被 9074 拒绝；
                // token 来自 TRAE 桌面端谱系 → req_source=1。status 只读接口不受校验
                &serde_json::json!({ "req_source": CHECKIN_REQ_SOURCE }),
                true,
            )
            .await?;
        let code = resp.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
        let reward_amount = resp
            .get("credits")
            .or_else(|| resp.get("amount"))
            .and_then(|v| v.as_f64());

        // code != 0（含 9095 该设备今日已签）时复核状态：可能为幂等（今天已签）
        let (status, reward) = if code == 0 {
            ("success", reward_amount.map(|a| a.to_string()))
        } else {
            let state = self.fetch_checkin_state(account_id, &bundle).await?;
            if state.checked_in {
                ("success", Some("当日已签到（平台幂等）".to_string()))
            } else {
                return Err(AgError::new(
                    ErrorCode::PlatformError,
                    format!("TRAE 签到失败：业务码 {code}"),
                )
                .with_platform("trae")
                .with_account(account_id));
            }
        };

        logger::log_event(
            &self.services,
            "info",
            "checkin",
            &format!("TRAE 签到执行完成：{status}"),
            Some("trae"),
            Some(account_id),
        );
        Ok(CheckinRecord {
            id: uuid::Uuid::new_v4().to_string(),
            account_id: account_id.to_string(),
            platform_id: "trae".to_string(),
            checkin_date: today_date(),
            status: status.to_string(),
            reward,
            operation_type: CHECKIN_OP_API.to_string(),
            verified: true,
            source: "platform_api".to_string(),
            created_at: now_rfc3339(),
        })
    }

    fn official_checkin_url(&self) -> Option<String> {
        Some("https://www.trae.cn".into())
    }
}

struct TraeCheckinState {
    enable: bool,
    checked_in: bool,
}

impl TraeAdapter {
    /// 查询签到状态。状态查询与签到使用同一账号专属设备号，状态才对应得上；
    /// Token 失效（4014）自动 RefreshToken 续期后重试一次
    async fn fetch_checkin_state(&self, account_id: &str, bundle: &TokenBundle) -> AgResult<TraeCheckinState> {
        let (resp, _bundle) = self
            .post_with_token_refresh(
                account_id,
                "/trae/api/v2/ug/checkin_credits/status",
                bundle,
                &serde_json::json!({}),
                true,
            )
            .await?;
        Ok(TraeCheckinState {
            enable: resp.get("enable").and_then(|v| v.as_bool()).unwrap_or(false),
            checked_in: resp
                .get("checked_in")
                .or_else(|| resp.get("checkedIn"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        })
    }
}
