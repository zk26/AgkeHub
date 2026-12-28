//! Qoder 适配器（客户端会话协议版）
//!
//! 基于官方客户端使用的会话接口（openapi.qoder.com.cn CN / openapi.qoder.sh 国际）：
//! - PAT 换 jobToken：POST /api/v1/jobToken/exchange（cosy-clienttype: 5）
//! - 活动列表：GET /sash/api/v1/me/campaigns（cosy-clienttype: 10），
//!   筛 actionType=CLAIM_BENEFIT 且 claimStatus=CLAIMABLE（轮次每天北京 10:00 切换）
//! - 领取：POST /sash/api/v1/me/campaigns/{id}/claim（replayed=true 表示已领，幂等）
//! - 用量：GET /sash/api/v2/me/usage（剩余积分 / 到期日）
//!
//! 凭据来源：桌面端凭据导入 / 手动粘贴 Personal Access Token（pt-）。

use crate::adapters::PlatformAdapter;
use crate::error::{AgError, AgResult, ErrorCode};
use crate::models::*;
use crate::services::{http, logger, Services};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;

/// CN / 国际域
const CN_API: &str = "https://openapi.qoder.com.cn";
const INTL_API: &str = "https://openapi.qoder.sh";

const CLIENT_UA: &str = "Qoder";

pub struct QoderAdapter {
    services: Arc<Services>,
}

impl QoderAdapter {
    pub fn new(services: Arc<Services>) -> Self {
        Self { services }
    }

    fn region_of(bundle: &TokenBundle) -> &'static str {
        match bundle.extra_str("region").as_deref() {
            Some("intl") => "intl",
            _ => "cn",
        }
    }

    fn base_of(region: &str) -> &'static str {
        if region == "intl" {
            INTL_API
        } else {
            CN_API
        }
    }

    /// jobToken 会话头（sash 接口）
    fn session_headers(bundle: &TokenBundle) -> Vec<(String, String)> {
        vec![
            ("authorization".to_string(), format!("Bearer {}", bundle.access_token)),
            ("cosy-clienttype".to_string(), "10".to_string()),
            ("cosy-version".to_string(), "1.0.1".to_string()),
            ("User-Agent".to_string(), CLIENT_UA.to_string()),
        ]
    }

    /// GET sash 接口
    async fn session_get(
        &self,
        account_id: &str,
        path: &str,
        bundle: &TokenBundle,
    ) -> AgResult<Value> {
        let url = format!("{}{}", Self::base_of(Self::region_of(bundle)), path);
        let headers = Self::session_headers(bundle);
        http::get_json(&self.services, &url, &headers, &[], "qoder")
            .await
            .map_err(|e| e.with_account(account_id))
    }

    /// POST sash 接口
    async fn session_post(
        &self,
        account_id: &str,
        path: &str,
        bundle: &TokenBundle,
        body: &Value,
    ) -> AgResult<Value> {
        let url = format!("{}{}", Self::base_of(Self::region_of(bundle)), path);
        let headers = Self::session_headers(bundle);
        http::post_json(&self.services, &url, &headers, body, "qoder")
            .await
            .map_err(|e| e.with_account(account_id))
    }

    /// PAT 换 jobToken
    async fn exchange_pat(&self, pat: &str, region: &str) -> AgResult<String> {
        let url = format!("{}/api/v1/jobToken/exchange", Self::base_of(region));
        let headers = [
            ("cosy-clienttype".to_string(), "5".to_string()),
            ("cosy-version".to_string(), "1.0.1".to_string()),
            ("User-Agent".to_string(), CLIENT_UA.to_string()),
        ];
        #[derive(serde::Deserialize)]
        struct ExchangeResp {
            #[serde(alias = "jobToken", alias = "data")]
            token: Option<String>,
            #[serde(default)]
            message: Option<String>,
        }
        let resp: ExchangeResp = http::post_json(
            &self.services,
            &url,
            &headers,
            &serde_json::json!({ "personal_token": pat }),
            "qoder",
        )
        .await?;
        let token = resp
            .token
            .filter(|t| !t.is_empty())
            .ok_or_else(|| {
                AgError::new(
                    ErrorCode::AuthRevoked,
                    format!(
                        "PAT 交换失败：{}",
                        resp.message.unwrap_or_else(|| "平台未返回 jobToken".to_string())
                    ),
                )
                .with_platform("qoder")
            })?;
        Ok(token)
    }

    /// 拉取活动列表
    async fn fetch_campaigns(&self, account_id: &str, bundle: &TokenBundle) -> AgResult<Vec<Value>> {
        let resp = self
            .session_get(account_id, "/sash/api/v1/me/campaigns", bundle)
            .await?;
        // 兼容 data.data / data / 顶层数组三种包裹
        let arr = resp
            .get("data")
            .map(|d| {
                d.get("data")
                    .and_then(|x| x.as_array())
                    .cloned()
                    .or_else(|| d.as_array().cloned())
            })
            .flatten()
            .or_else(|| resp.as_array().cloned())
            .unwrap_or_default();
        Ok(arr)
    }

    fn is_claimable(c: &Value) -> bool {
        let action = c.get("actionType").and_then(|v| v.as_str()).unwrap_or("");
        let claim = c
            .get("claimStatus")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        action == "CLAIM_BENEFIT" && claim == "CLAIMABLE"
    }

    fn campaign_benefit(c: &Value) -> Option<f64> {
        c.get("benefit")
            .and_then(|b| {
                b.get("amount")
                    .and_then(|a| a.as_f64())
                    .or_else(|| b.get("quantity").and_then(|a| a.as_f64()))
            })
    }

    fn campaign_id(c: &Value) -> Option<String> {
        c.get("id")
            .or_else(|| c.get("campaignId"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .or_else(|| {
                c.get("id")
                    .and_then(|v| v.as_i64())
                    .map(|i| i.to_string())
            })
    }
}

#[async_trait]
impl PlatformAdapter for QoderAdapter {
    fn services(&self) -> &Arc<Services> {
        &self.services
    }

    fn info(&self) -> PlatformInfo {
        PlatformInfo {
            platform_id: "qoder".into(),
            platform_name: "Qoder".into(),
            description: "Qoder 个人账号：每日活动权益领取（CLAIM_BENEFIT）、剩余积分查询。凭据来自桌面端导入或 Personal Access Token。".into(),
            homepage_url: "https://qoder.com".into(),
            official_checkin_url: Some("https://qoder.com".into()),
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
        vec!["desktop_import".to_string(), "token_paste".to_string()]
    }

    async fn authorize(&self, _account_id: &str) -> AgResult<AuthStart> {
        Err(AgError::user_action(
            "Qoder 无网页授权流程。请使用「桌面端导入」或粘贴 Personal Access Token（pt- 开头）。",
        )
        .with_platform("qoder"))
    }

    // ============ 凭据导入 ============

    async fn apply_credentials(
        &self,
        account_id: &str,
        credentials: &Value,
    ) -> AgResult<AuthOutcome> {
        let region = credentials
            .get("region")
            .and_then(|v| v.as_str())
            .unwrap_or("cn")
            .to_string();

        let mut bundle = TokenBundle::new(String::new());
        bundle.set_extra("region", region.clone());

        if let Some(pat) = credentials.get("pat").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
            let pat = pat.trim().to_string();
            // PAT → jobToken
            bundle.access_token = self.exchange_pat(&pat, &region).await?;
            bundle.set_extra("pat", pat);
        } else if let Some(token) = credentials
            .get("access_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            bundle.access_token = token.trim().to_string();
            if let Some(r) = credentials.get("refresh_token").and_then(|v| v.as_str()) {
                if !r.trim().is_empty() {
                    bundle = bundle.with_refresh(r.trim().to_string());
                }
            }
        } else {
            return Err(AgError::validation(
                "缺少凭据：请提供 Personal Access Token（pt-）或桌面端会话 Token",
            )
            .with_platform("qoder"));
        }
        if let Some(uid) = credentials.get("user_id").and_then(|v| v.as_str()) {
            if !uid.trim().is_empty() {
                bundle.open_id = Some(uid.trim().to_string());
            }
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
                    &format!("Qoder 凭据已保存，在线校验未完成：{}", e.message),
                    Some("qoder"),
                    Some(account_id),
                );
                self.set_account_auth_status(account_id, AuthStatus::Pending)?;
                return Ok(AuthOutcome {
                    account_id: account_id.to_string(),
                    platform_id: "qoder".to_string(),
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
                "Qoder 凭据已保存，平台拒绝当前登录态，请核对凭据后重新粘贴",
                Some("qoder"),
                Some(account_id),
            );
            self.set_account_auth_status(account_id, status)?;
            return Ok(AuthOutcome {
                account_id: account_id.to_string(),
                platform_id: "qoder".to_string(),
                platform_account_id: bundle.open_id.clone(),
                nickname: None,
                auth_status: status,
            });
        }
        logger::log_event(
            &self.services,
            "info",
            "auth",
            "Qoder 账号凭据导入成功",
            Some("qoder"),
            Some(account_id),
        );
        Ok(AuthOutcome {
            account_id: account_id.to_string(),
            platform_id: "qoder".to_string(),
            platform_account_id: bundle.open_id.clone(),
            nickname: None,
            auth_status: AuthStatus::Authorized,
        })
    }

    // ============ Token 刷新（重新交换 PAT） ============

    async fn refresh_auth(&self, account_id: &str) -> AgResult<()> {
        let bundle = self.load_token(account_id)?;
        let new_bundle = if let Some(pat) = bundle.extra_str("pat") {
            let mut b = TokenBundle::new(self.exchange_pat(&pat, Self::region_of(&bundle)).await?);
            b.set_extra("pat", pat);
            b.set_extra("region", Self::region_of(&bundle));
            b.open_id = bundle.open_id.clone();
            b
        } else if bundle.refresh_token.is_some() {
            // 桌面端导入的会话凭据：refreshToken 字段即新 token（Qoder 会话令牌无独立刷新端点，直接换用）
            let mut b = TokenBundle::new(bundle.refresh_token.clone().unwrap());
            b.set_extra("region", Self::region_of(&bundle));
            b.open_id = bundle.open_id.clone();
            b
        } else {
            return Err(AgError::user_action(
                "该账号没有 PAT 或 RefreshToken，无法刷新，请重新导入凭据",
            )
            .with_platform("qoder"));
        };
        self.save_token(account_id, &new_bundle)?;
        self.set_account_auth_status(account_id, AuthStatus::Authorized)?;
        logger::log_event(
            &self.services,
            "info",
            "auth",
            "Qoder jobToken 已刷新",
            Some("qoder"),
            Some(account_id),
        );
        Ok(())
    }

    // ============ 校验 ============

    async fn validate_auth(&self, account_id: &str) -> AgResult<AuthStatus> {
        let bundle = match self.services.creds.load_token(account_id)? {
            Some(b) => b,
            None => return Ok(AuthStatus::Pending),
        };
        match self.fetch_campaigns(account_id, &bundle).await {
            Ok(_) => {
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

    // ============ 积分（用量接口的剩余额度） ============

    async fn get_credit_balance(&self, account_id: &str) -> AgResult<CreditInfo> {
        let bundle = self.load_token(account_id)?;
        let resp = self
            .session_get(account_id, "/sash/api/v2/me/usage", &bundle)
            .await?;
        let data = resp.get("data").cloned().unwrap_or(resp.clone());
        // 剩余积分 / 到期日字段名兼容多种返回（含嵌套 data.usage / data.quota / data.credits）
        let pick_f64 = |keys: &[&str]| -> Option<f64> {
            for k in keys {
                if let Some(v) = data.get(*k).and_then(|v| v.as_f64()) {
                    return Some(v);
                }
            }
            for nest in ["usage", "quota", "credits", "balance"] {
                if let Some(obj) = data.get(nest) {
                    for k in keys {
                        if let Some(v) = obj.get(*k).and_then(|v| v.as_f64()) {
                            return Some(v);
                        }
                    }
                }
            }
            None
        };
        let remaining = pick_f64(&[
            "remainingCredits",
            "remainCredits",
            "remaining",
            "creditsRemaining",
            "availableCredits",
            "remaining_credits",
            "available_credits",
            "leftCredits",
            "left",
        ]);
        let total = pick_f64(&["totalCredits", "credits", "total_credits", "total", "limit"]);
        let expire = data
            .get("expireAt")
            .or_else(|| data.get("expiredAt"))
            .or_else(|| data.get("expireTime"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .or_else(|| {
                data.get("usage")
                    .or_else(|| data.get("quota"))
                    .and_then(|o| o.get("expireAt").or_else(|| o.get("expiresAt")))
                    .and_then(|v| v.as_str())
                    .map(String::from)
            });
        // 用量接口可达但缺积分字段：按 0 落库展示（而非报错丢数据），账号卡片/小组件始终可见
        let remaining = remaining.or(Some(0.0));
        Ok(CreditInfo {
            account_id: account_id.to_string(),
            platform_id: "qoder".to_string(),
            account_scope: "personal".to_string(),
            total_credits: total,
            available_credits: remaining,
            used_credits: total.zip(remaining).map(|(t, r)| (t - r).max(0.0)),
            unit: "credits".to_string(),
            data_status: "ok".to_string(),
            data_source: Some("platform_api".to_string()),
            updated_at: Some(now_rfc3339()),
        })
        .map(|mut c| {
            if let Some(exp) = expire {
                c.data_source = Some(format!("platform_api（额度到期：{exp}）"));
            }
            c
        })
    }

    // ============ 签到（活动权益领取） ============

    async fn get_checkin_status(&self, account_id: &str) -> AgResult<CheckinStatusInfo> {
        let bundle = self.load_token(account_id)?;
        let campaigns = self.fetch_campaigns(account_id, &bundle).await?;
        let has_claimable = campaigns.iter().any(Self::is_claimable);
        // 无 CLAIMABLE 活动：已领完（视为已签）或本轮无活动
        let status = if has_claimable {
            "not_checked_in"
        } else if campaigns
            .iter()
            .any(|c| c.get("actionType").and_then(|v| v.as_str()) == Some("CLAIM_BENEFIT"))
        {
            "checked_in"
        } else {
            "unknown"
        };
        Ok(CheckinStatusInfo {
            account_id: account_id.to_string(),
            platform_id: "qoder".to_string(),
            checkin_date: today_date(),
            status: status.to_string(),
        })
    }

    async fn execute_checkin(&self, account_id: &str) -> AgResult<CheckinRecord> {
        let bundle = self.load_token(account_id)?;
        let campaigns = self.fetch_campaigns(account_id, &bundle).await?;
        let target = match campaigns.iter().find(|c| Self::is_claimable(c)) {
            Some(t) => t,
            None => {
                // 无可领活动是正常业务态（已领完/本轮无活动），记为跳过而非失败
                logger::log_event(
                    &self.services,
                    "info",
                    "checkin",
                    "Qoder 当前没有可领取的活动（CLAIMABLE），本轮跳过。轮次每天北京时间 10:00 切换",
                    Some("qoder"),
                    Some(account_id),
                );
                return Ok(CheckinRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    account_id: account_id.to_string(),
                    platform_id: "qoder".to_string(),
                    checkin_date: today_date(),
                    status: "skipped".to_string(),
                    reward: Some("当前没有可领取的活动（CLAIMABLE）".to_string()),
                    operation_type: CHECKIN_OP_API.to_string(),
                    verified: true,
                    source: "platform_api".to_string(),
                    created_at: now_rfc3339(),
                });
            }
        };
        let cid = Self::campaign_id(target).ok_or_else(|| {
            AgError::new(ErrorCode::InvalidResponse, "活动缺少 id")
                .with_platform("qoder")
                .with_account(account_id)
        })?;
        let path = format!("/sash/api/v1/me/campaigns/{cid}/claim");
        let resp = self
            .session_post(account_id, &path, &bundle, &serde_json::json!({}))
            .await?;
        let data = resp.get("data").cloned().unwrap_or(resp.clone());
        let replayed = data
            .get("replayed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let claimed = data
            .get("status")
            .and_then(|v| v.as_str())
            .map(|s| s == "CLAIMED")
            .unwrap_or(false);
        if !replayed && !claimed {
            return Err(AgError::new(
                ErrorCode::PlatformError,
                format!("Qoder 领取未确认：{}", serde_json::to_string(&data).unwrap_or_default()),
            )
            .with_platform("qoder")
            .with_account(account_id));
        }
        let reward = Self::campaign_benefit(target)
            .map(|a| {
                if replayed {
                    format!("当日已领取（幂等，{} credits）", a)
                } else {
                    format!("{} credits", a)
                }
            })
            .or_else(|| Some("已领取".to_string()));
        logger::log_event(
            &self.services,
            "info",
            "checkin",
            &format!("Qoder 活动权益领取完成（replayed={replayed}）"),
            Some("qoder"),
            Some(account_id),
        );
        Ok(CheckinRecord {
            id: uuid::Uuid::new_v4().to_string(),
            account_id: account_id.to_string(),
            platform_id: "qoder".to_string(),
            checkin_date: today_date(),
            status: "success".to_string(),
            reward,
            operation_type: CHECKIN_OP_API.to_string(),
            verified: true,
            source: "platform_api".to_string(),
            created_at: now_rfc3339(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_claimable() {
        let c = serde_json::json!({"actionType": "CLAIM_BENEFIT", "claimStatus": "CLAIMABLE", "id": "x1", "benefit": {"amount": 500}});
        assert!(QoderAdapter::is_claimable(&c));
        assert_eq!(QoderAdapter::campaign_id(&c).as_deref(), Some("x1"));
        assert_eq!(QoderAdapter::campaign_benefit(&c), Some(500.0));
        let c2 = serde_json::json!({"actionType": "CLAIM_BENEFIT", "claimStatus": "CLAIMED"});
        assert!(!QoderAdapter::is_claimable(&c2));
    }

    #[test]
    fn test_region_base() {
        assert_eq!(QoderAdapter::base_of("cn"), CN_API);
        assert_eq!(QoderAdapter::base_of("intl"), INTL_API);
    }
}
