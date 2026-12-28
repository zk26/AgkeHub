//! 统一平台适配器接口（对应规范第三章）
//!
//! 所有不支持的能力必须返回 `UNSUPPORTED_CAPABILITY`，
//! 不得通过返回 0、空字符串或伪造成功状态来掩盖不支持。

pub mod qoder;
pub mod trae;
pub mod trae_enterprise;
pub mod trae_oauth;
pub mod workbuddy;

use crate::error::{AgError, AgResult};
use crate::models::*;
use crate::services::Services;
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

#[async_trait]
pub trait PlatformAdapter: Send + Sync {
    /// 访问共享服务（数据库 / 凭证库 / HTTP 客户端）
    fn services(&self) -> &Arc<Services>;

    fn info(&self) -> PlatformInfo;

    fn capabilities(&self) -> Capabilities;

    fn platform_id(&self) -> String {
        self.info().platform_id
    }

    /// 平台凭证配置是否就绪（决定能否添加账号）
    fn config_ready(&self) -> bool {
        true
    }

    fn config_missing_message(&self) -> String {
        "平台凭证尚未配置，请先前往设置页面完成配置".to_string()
    }

    /// 启动授权流程，返回授权地址等信息
    async fn authorize(&self, _account_id: &str) -> AgResult<AuthStart> {
        Err(AgError::unsupported(
            &self.platform_id(),
            "授权流程（authorize）",
        ))
    }

    /// 处理授权回调并交换 Token
    async fn complete_authorization(
        &self,
        _account_id: &str,
        _code: &str,
        _state: &str,
    ) -> AgResult<AuthOutcome> {
        Err(AgError::unsupported(
            &self.platform_id(),
            "授权回调（complete_authorization）",
        ))
    }

    /// 该平台支持的登录方式（供前端展示）
    /// desktop_import = 读取本机桌面端已登录凭据；token_paste = 手动粘贴凭据；qr = 扫码授权
    fn login_methods(&self) -> Vec<String> {
        vec!["token_paste".to_string()]
    }

    /// 使用用户提供的凭据（桌面端导入 / 手动粘贴）配置账号登录态。
    /// credentials 内容为平台特定 JSON，实现方负责校验并保存 Token。
    async fn apply_credentials(
        &self,
        _account_id: &str,
        _credentials: &serde_json::Value,
    ) -> AgResult<AuthOutcome> {
        Err(AgError::unsupported(
            &self.platform_id(),
            "凭据导入（apply_credentials）",
        ))
    }

    /// 刷新凭证
    async fn refresh_auth(&self, _account_id: &str) -> AgResult<()> {
        Err(AgError::unsupported(
            &self.platform_id(),
            "Token 刷新（refresh_auth）",
        ))
    }

    /// 校验授权状态
    async fn validate_auth(&self, _account_id: &str) -> AgResult<AuthStatus> {
        Err(AgError::unsupported(
            &self.platform_id(),
            "授权校验（validate_auth）",
        ))
    }

    /// 获取账号资料，None 表示平台无可用资料接口
    async fn get_account_profile(&self, _account_id: &str) -> AgResult<Option<ProfilePatch>> {
        Err(AgError::unsupported(
            &self.platform_id(),
            "账号资料（get_account_profile）",
        ))
    }

    /// 查询积分余额
    async fn get_credit_balance(&self, _account_id: &str) -> AgResult<CreditInfo> {
        Err(AgError::unsupported(
            &self.platform_id(),
            "积分余额查询（get_credit_balance）",
        ))
    }

    /// 查询用量统计（企业维度）
    async fn get_usage_statistics(
        &self,
        _account_id: &str,
        _start: Option<&str>,
        _end: Option<&str>,
    ) -> AgResult<UsageData> {
        Err(AgError::unsupported(
            &self.platform_id(),
            "用量统计（get_usage_statistics）",
        ))
    }

    /// 查询签到状态
    async fn get_checkin_status(&self, account_id: &str) -> AgResult<CheckinStatusInfo> {
        Ok(CheckinStatusInfo {
            account_id: account_id.to_string(),
            platform_id: self.platform_id(),
            checkin_date: today_date(),
            status: "unknown".to_string(),
        })
    }

    /// 执行签到（仅 checkin_automation = true 时可用）
    async fn execute_checkin(&self, _account_id: &str) -> AgResult<CheckinRecord> {
        Err(AgError::unsupported(
            &self.platform_id(),
            "自动签到（execute_checkin）",
        ))
    }

    /// 打开官方签到入口
    fn official_checkin_url(&self) -> Option<String> {
        self.info().official_checkin_url
    }

    /// 平台特定的扩展操作（如 TRAE 企业版人员列表、Qoder 资源包查询）
    async fn adapter_action(
        &self,
        _account_id: Option<&str>,
        _action: &str,
        _params: &serde_json::Value,
    ) -> AgResult<serde_json::Value> {
        Err(AgError::unsupported(
            &self.platform_id(),
            "扩展操作（adapter_action）",
        ))
    }

    /// 断开连接：返回说明信息（是否可代替平台撤销授权）
    async fn disconnect(&self, account_id: &str) -> AgResult<String> {
        self.services().creds.delete_token(account_id)?;
        self.set_account_auth_status(account_id, AuthStatus::Revoked)?;
        Ok("已在本地清除该账号的全部凭证引用。注意：本平台未提供公开的授权撤销接口，无法代替平台撤销第三方授权，请在平台侧自行管理授权。".to_string())
    }

    // ============ 共享工具方法 ============

    fn load_token(&self, account_id: &str) -> AgResult<TokenBundle> {
        self.services()
            .creds
            .load_token(account_id)?
            .ok_or_else(|| AgError::auth_required(account_id))
    }

    fn save_token(&self, account_id: &str, bundle: &TokenBundle) -> AgResult<()> {
        self.services().creds.save_token(account_id, bundle)
    }

    fn set_account_auth_status(&self, account_id: &str, status: AuthStatus) -> AgResult<()> {
        let db = &self.services().db;
        let mut account = db
            .account_by_id(account_id)?
            .ok_or_else(|| AgError::not_found("账号不存在"))?;
        account.auth_status = status;
        account.updated_at = now_rfc3339();
        if status == AuthStatus::Authorized {
            account.last_verified_at = Some(now_rfc3339());
        }
        db.update_account(&account)
    }

    fn patch_account_profile(&self, account_id: &str, patch: &ProfilePatch) -> AgResult<()> {
        let db = &self.services().db;
        let mut account = db
            .account_by_id(account_id)?
            .ok_or_else(|| AgError::not_found("账号不存在"))?;
        if patch.nickname.is_some() {
            account.nickname = patch.nickname.clone();
        }
        if patch.avatar_url.is_some() {
            account.avatar_url = patch.avatar_url.clone();
        }
        if patch.platform_account_id.is_some() {
            account.platform_account_id = patch.platform_account_id.clone();
        }
        account.updated_at = now_rfc3339();
        db.update_account(&account)
    }
}

/// 平台注册表
#[derive(Default)]
pub struct Registry {
    adapters: RwLock<HashMap<String, Arc<dyn PlatformAdapter>>>,
}

/// 需授权调用失败（令牌过期/缺失）时，自动用 refresh_token 续期并重试一次。
/// 让签到与积分查询不依赖“最近在本机登录过”——只要 refresh_token 仍有效即可自动恢复，
/// 无需手动重新登录（签到直签的关键路径）。
pub async fn call_with_refresh<T, F, Fut>(
    adapter: &dyn PlatformAdapter,
    account_id: &str,
    op: F,
) -> AgResult<T>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = AgResult<T>>,
{
    match op().await {
        Err(e)
            if e.code == crate::error::ErrorCode::AuthExpired
                || e.code == crate::error::ErrorCode::AuthRequired =>
        {
            adapter.refresh_auth(account_id).await?;
            op().await
        }
        other => other,
    }
}

impl Registry {
    /// 注册适配器（不允许重复注册）
    pub fn register(&self, adapter: Arc<dyn PlatformAdapter>) -> AgResult<()> {
        let pid = adapter.info().platform_id;
        let mut map = self.adapters.write().unwrap_or_else(|p| p.into_inner());
        if map.contains_key(&pid) {
            return Err(AgError::new(
                crate::error::ErrorCode::AlreadyExists,
                format!("平台 {pid} 已注册，不允许重复注册"),
            ));
        }
        map.insert(pid, adapter);
        Ok(())
    }

    pub fn get(&self, platform_id: &str) -> AgResult<Arc<dyn PlatformAdapter>> {
        self.adapters
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(platform_id)
            .cloned()
            .ok_or_else(|| AgError::not_found(format!("平台 {platform_id} 未注册")))
    }

    pub fn contains(&self, platform_id: &str) -> bool {
        self.adapters
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(platform_id)
    }

    pub fn list(&self) -> Vec<Arc<dyn PlatformAdapter>> {
        let mut v: Vec<Arc<dyn PlatformAdapter>> = self
            .adapters
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect();
        v.sort_by(|a, b| a.info().platform_name.cmp(&b.info().platform_name));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DummyAdapter;
    #[async_trait]
    impl PlatformAdapter for DummyAdapter {
        fn services(&self) -> &Arc<Services> {
            unreachable!("测试专用，不访问服务");
        }
        fn info(&self) -> PlatformInfo {
            PlatformInfo {
                platform_id: "dummy".into(),
                platform_name: "Dummy".into(),
                description: String::new(),
                homepage_url: String::new(),
                official_checkin_url: None,
                requires_config: false,
            }
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                account_profile: false,
                credit_balance: false,
                usage_statistics: false,
                checkin_status: false,
                checkin_automation: false,
                manual_checkin: true,
                token_refresh: false,
            }
        }
    }

    #[test]
    fn test_registry_no_duplicate() {
        let reg = Registry::default();
        reg.register(Arc::new(DummyAdapter)).unwrap();
        assert!(reg.contains("dummy"));
        assert!(reg.register(Arc::new(DummyAdapter)).is_err());
        assert!(reg.get("dummy").is_ok());
        assert!(reg.get("missing").is_err());
        assert_eq!(reg.list().len(), 1);
    }
}
