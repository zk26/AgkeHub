//! TRAE 企业版适配器（对应规范 5.2）
//!
//! 官方文档：https://docs.trae.cn/enterprise_authentication?lang=zh
//! - Token：POST {BASE_URL}/openapi/v1/auth/token（app_id + app_secret）
//! - 企业成员：GET {BASE_URL}/openapi/v1/users（users:read）
//! - 用量统计 / 配额：官方文档未提供确认的接口路径 → 待接入（不猜测 URL）
//!
//! 注意：企业用量与配额不等于个人签到积分余额。

use crate::adapters::PlatformAdapter;
use crate::error::{AgError, AgResult, ErrorCode};
use crate::models::*;
use crate::services::{http, logger, Services, SET_TE_APP_ID, SET_TE_BASE_URL};
use async_trait::async_trait;
use serde::Deserialize;
use std::sync::Arc;

pub struct TraeEnterpriseAdapter {
    services: Arc<Services>,
}

impl TraeEnterpriseAdapter {
    pub fn new(services: Arc<Services>) -> Self {
        Self { services }
    }

    /// 读取企业版配置（base_url / app_id / app_secret）
    fn ensure_config(&self) -> AgResult<(String, String, String)> {
        let base_url = self
            .services
            .setting(SET_TE_BASE_URL)
            .filter(|s| !s.trim().is_empty() && s.starts_with("https://"))
            .ok_or_else(|| {
                AgError::user_action(
                    "尚未配置 TRAE 企业版 API Base URL（必须为 https 地址），请前往设置页面填写",
                )
            })?;
        let app_id = self
            .services
            .setting(SET_TE_APP_ID)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                AgError::user_action("尚未配置 TRAE 企业版 app_id，请前往设置页面填写")
            })?;
        let app_secret = self
            .services
            .creds
            .load_platform_secret("trae_enterprise", "app_secret")?
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                AgError::user_action("尚未配置 TRAE 企业版 app_secret，请前往设置页面填写")
            })?;
        Ok((base_url.trim_end_matches('/').to_string(), app_id, app_secret))
    }

    /// 服务端鉴权：用 app_id / app_secret 换取 access_token
    async fn fetch_token(&self) -> AgResult<TokenBundle> {
        let (base_url, app_id, app_secret) = self.ensure_config()?;
        let url = format!("{base_url}/openapi/v1/auth/token");
        #[derive(Deserialize)]
        struct TokenData {
            access_token: Option<String>,
            expire: Option<i64>,
            token_type: Option<String>,
        }
        #[derive(Deserialize)]
        struct TokenResp {
            code: Option<i64>,
            message: Option<String>,
            request_id: Option<String>,
            data: Option<TokenData>,
        }
        let resp: TokenResp = http::post_json(
            &self.services,
            &url,
            &[("Content-Type".to_string(), "application/json".to_string())],
            &serde_json::json!({ "app_id": app_id, "app_secret": app_secret }),
            "trae_enterprise",
        )
        .await?;
        if let Some(c) = resp.code {
            if c != 0 {
                let mut err = AgError::new(
                    ErrorCode::PlatformError,
                    format!(
                        "TRAE 企业版鉴权失败：{}",
                        resp.message.unwrap_or_else(|| "未知错误".into())
                    ),
                )
                .with_platform("trae_enterprise");
                if let Some(rid) = resp.request_id {
                    err = err.with_request_id(rid);
                }
                return Err(err);
            }
        }
        let data = resp
            .data
            .ok_or_else(|| AgError::new(ErrorCode::InvalidResponse, "TRAE 企业版鉴权响应缺少 data 字段").with_platform("trae_enterprise"))?;
        let access_token = data
            .access_token
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AgError::new(ErrorCode::InvalidResponse, "TRAE 企业版鉴权响应缺少 access_token").with_platform("trae_enterprise"))?;
        // Token 有效期默认 7200 秒，提前 5 分钟过期
        let expires_at = data
            .expire
            .map(|secs| (chrono::Utc::now() + chrono::Duration::seconds(secs - 300)).to_rfc3339());
        Ok(TokenBundle {
            access_token,
            refresh_token: None,
            expires_at,
            token_type: data.token_type.unwrap_or_else(|| "Bearer".into()),
            scope: None,
            open_id: None,
            extra: Default::default(),
        })
    }

    async fn valid_token(&self, account_id: &str) -> AgResult<TokenBundle> {
        let bundle = self
            .services
            .creds
            .load_token(account_id)?
            .ok_or_else(|| AgError::auth_required(account_id))?;
        // 过期前 5 分钟重新获取
        if bundle.is_expiring() {
            let new_bundle = self.fetch_token().await?;
            self.services.creds.save_token(account_id, &new_bundle)?;
            self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
            return Ok(new_bundle);
        }
        Ok(bundle)
    }

    /// 查询企业成员列表（users:read）
    async fn list_users(&self, params: &serde_json::Value) -> AgResult<serde_json::Value> {
        let (base_url, _, _) = self.ensure_config()?;
        let account_id = params
            .get("account_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgError::validation("list_users 需要在参数中提供 account_id"))?;
        let token = self.valid_token(account_id).await?;
        let url = format!("{base_url}/openapi/v1/users");
        #[derive(Deserialize)]
        struct ApiResponse {
            code: Option<i64>,
            message: Option<String>,
            data: Option<serde_json::Value>,
        }
        let resp: ApiResponse = http::get_json(
            &self.services,
            &url,
            &[(
                "Authorization".to_string(),
                format!("Bearer {}", token.access_token),
            )],
            &[],
            "trae_enterprise",
        )
        .await?;
        if let Some(c) = resp.code {
            if c != 0 {
                return Err(AgError::new(
                    ErrorCode::PlatformError,
                    format!("TRAE 企业版成员查询失败：{}", resp.message.unwrap_or_default()),
                )
                .with_platform("trae_enterprise"));
            }
        }
        Ok(resp.data.unwrap_or(serde_json::Value::Null))
    }
}

#[async_trait]
impl PlatformAdapter for TraeEnterpriseAdapter {
    fn services(&self) -> &Arc<Services> {
        &self.services
    }

    fn info(&self) -> PlatformInfo {
        PlatformInfo {
            platform_id: "trae_enterprise".into(),
            platform_name: "TRAE 企业版".into(),
            description: "TRAE 企业版 OpenAPI。支持应用凭据鉴权与企业成员查询；用量/配额接口待官方文档确认后接入。".into(),
            homepage_url: "https://docs.trae.cn/enterprise_authentication".into(),
            official_checkin_url: None,
            requires_config: true,
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            account_profile: false,
            credit_balance: false,
            // statistics:read 权限已确认，但接口路径未在公开文档确认 → 待接入
            usage_statistics: false,
            checkin_status: false,
            checkin_automation: false,
            manual_checkin: true,
            token_refresh: true,
        }
    }

    fn config_ready(&self) -> bool {
        self.ensure_config().is_ok()
    }

    fn login_methods(&self) -> Vec<String> {
        vec![] // 企业版通过设置页配置 app 凭据，无需逐账号登录
    }

    fn config_missing_message(&self) -> String {
        "请先在设置页面配置 TRAE 企业版的 Base URL、app_id 与 app_secret".to_string()
    }

    /// 服务端鉴权无需用户参与：直接完成 Token 获取
    async fn authorize(&self, account_id: &str) -> AgResult<AuthStart> {
        let bundle = self.fetch_token().await?;
        self.services.creds.save_token(account_id, &bundle)?;
        self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
        logger::log_event(
            &self.services,
            "info",
            "auth",
            "TRAE 企业版应用凭据鉴权成功",
            Some("trae_enterprise"),
            Some(account_id),
        );
        Ok(AuthStart {
            auth_url: String::new(),
            redirect_uri: String::new(),
            state: String::new(),
            expires_in_seconds: 0,
        })
    }

    async fn refresh_auth(&self, account_id: &str) -> AgResult<()> {
        let bundle = self.fetch_token().await?;
        self.services.creds.save_token(account_id, &bundle)?;
        self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
        Ok(())
    }

    async fn validate_auth(&self, account_id: &str) -> AgResult<AuthStatus> {
        let bundle = match self.services.creds.load_token(account_id)? {
            Some(b) => b,
            None => return Ok(AuthStatus::Pending),
        };
        if bundle.is_expiring() {
            match self.fetch_token().await {
                Ok(nb) => {
                    self.services.creds.save_token(account_id, &nb)?;
                    self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
                    Ok(AuthStatus::Authorized)
                }
                Err(_) => {
                    self.set_account_auth_status(account_id, AuthStatus::Expired)?;
                    Ok(AuthStatus::Expired)
                }
            }
        } else {
            self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
            Ok(AuthStatus::Authorized)
        }
    }

    async fn adapter_action(
        &self,
        _account_id: Option<&str>,
        action: &str,
        params: &serde_json::Value,
    ) -> AgResult<serde_json::Value> {
        match action {
            "list_users" => self.list_users(params).await,
            _ => Err(AgError::unsupported(
                "trae_enterprise",
                &format!("扩展操作 {action}"),
            )),
        }
    }
}
