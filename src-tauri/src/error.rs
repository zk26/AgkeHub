//! 统一错误类型（对应规范 3.3）
//!
//! 所有错误统一序列化为：
//! { code, message, platform_id, account_id, retryable, request_id }

use serde::Serialize;
use std::fmt;

/// 统一错误码
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum ErrorCode {
    AuthRequired,
    AuthExpired,
    AuthRevoked,
    PermissionDenied,
    UnsupportedCapability,
    RateLimited,
    NetworkError,
    PlatformError,
    InvalidResponse,
    Timeout,
    DatabaseError,
    UserActionRequired,
    ValidationError,
    NotFound,
    AlreadyExists,
    Cancelled,
    Internal,
}

impl ErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::AuthRequired => "AUTH_REQUIRED",
            ErrorCode::AuthExpired => "AUTH_EXPIRED",
            ErrorCode::AuthRevoked => "AUTH_REVOKED",
            ErrorCode::PermissionDenied => "PERMISSION_DENIED",
            ErrorCode::UnsupportedCapability => "UNSUPPORTED_CAPABILITY",
            ErrorCode::RateLimited => "RATE_LIMITED",
            ErrorCode::NetworkError => "NETWORK_ERROR",
            ErrorCode::PlatformError => "PLATFORM_ERROR",
            ErrorCode::InvalidResponse => "INVALID_RESPONSE",
            ErrorCode::Timeout => "TIMEOUT",
            ErrorCode::DatabaseError => "DATABASE_ERROR",
            ErrorCode::UserActionRequired => "USER_ACTION_REQUIRED",
            ErrorCode::ValidationError => "VALIDATION_ERROR",
            ErrorCode::NotFound => "NOT_FOUND",
            ErrorCode::AlreadyExists => "ALREADY_EXISTS",
            ErrorCode::Cancelled => "CANCELLED",
            ErrorCode::Internal => "INTERNAL_ERROR",
        }
    }

    /// 该错误码默认是否可重试
    pub fn default_retryable(&self) -> bool {
        matches!(
            self,
            ErrorCode::RateLimited | ErrorCode::NetworkError | ErrorCode::Timeout
        )
    }
}

impl Serialize for ErrorCode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 统一错误结构
#[derive(Debug, Clone)]
pub struct AgError {
    pub code: ErrorCode,
    pub message: String,
    pub platform_id: Option<String>,
    pub account_id: Option<String>,
    pub retryable: bool,
    pub request_id: Option<String>,
}

impl AgError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            retryable: code.default_retryable(),
            message: message.into(),
            platform_id: None,
            account_id: None,
            request_id: None,
        }
    }

    pub fn with_platform(mut self, platform_id: impl Into<String>) -> Self {
        self.platform_id = Some(platform_id.into());
        self
    }

    pub fn with_account(mut self, account_id: impl Into<String>) -> Self {
        self.account_id = Some(account_id.into());
        self
    }

    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    pub fn unsupported(platform: &str, what: &str) -> Self {
        AgError::new(
            ErrorCode::UnsupportedCapability,
            format!("平台 {platform} 不支持能力：{what}"),
        )
        .with_platform(platform)
    }

    pub fn auth_required(account_id: &str) -> Self {
        AgError::new(ErrorCode::AuthRequired, "账号尚未完成授权")
            .with_account(account_id)
    }

    #[allow(dead_code)]
    pub fn auth_expired(account_id: &str) -> Self {
        AgError::new(ErrorCode::AuthExpired, "账号授权已过期").with_account(account_id)
    }

    pub fn validation(message: impl Into<String>) -> Self {
        AgError::new(ErrorCode::ValidationError, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        AgError::new(ErrorCode::NotFound, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        AgError::new(ErrorCode::Internal, message)
    }

    pub fn user_action(message: impl Into<String>) -> Self {
        AgError::new(ErrorCode::UserActionRequired, message)
    }
}

impl fmt::Display for AgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code.as_str(), self.message)?;
        if let Some(p) = &self.platform_id {
            write!(f, " (platform={p})")?;
        }
        if let Some(a) = &self.account_id {
            write!(f, " (account={a})")?;
        }
        Ok(())
    }
}

impl std::error::Error for AgError {}

impl Serialize for AgError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("AgError", 6)?;
        s.serialize_field("code", &self.code)?;
        s.serialize_field("message", &self.message)?;
        s.serialize_field("platform_id", &self.platform_id)?;
        s.serialize_field("account_id", &self.account_id)?;
        s.serialize_field("retryable", &self.retryable)?;
        s.serialize_field("request_id", &self.request_id)?;
        s.end()
    }
}

pub type AgResult<T> = Result<T, AgError>;

impl From<rusqlite::Error> for AgError {
    fn from(e: rusqlite::Error) -> Self {
        AgError::new(ErrorCode::DatabaseError, format!("数据库错误：{e}"))
    }
}

impl From<reqwest::Error> for AgError {
    fn from(e: reqwest::Error) -> Self {
        let code = if e.is_timeout() {
            ErrorCode::Timeout
        } else if e.is_status() {
            match e.status() {
                Some(_) => ErrorCode::PlatformError,
                None => ErrorCode::NetworkError,
            }
        } else {
            ErrorCode::NetworkError
        };
        AgError::new(code, format!("网络请求失败：{e}"))
    }
}

impl From<keyring::Error> for AgError {
    fn from(e: keyring::Error) -> Self {
        AgError::new(
            ErrorCode::Internal,
            format!("系统凭证库操作失败：{e}"),
        )
    }
}

impl From<serde_json::Error> for AgError {
    fn from(e: serde_json::Error) -> Self {
        AgError::new(ErrorCode::InvalidResponse, format!("JSON 解析失败：{e}"))
    }
}

impl From<std::io::Error> for AgError {
    fn from(e: std::io::Error) -> Self {
        AgError::internal(format!("IO 错误：{e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_serialization() {
        let e = AgError::unsupported("workbuddy", "积分查询");
        let json = serde_json::to_value(&e).unwrap();
        assert_eq!(json["code"], "UNSUPPORTED_CAPABILITY");
        assert_eq!(json["platform_id"], "workbuddy");
        assert_eq!(json["retryable"], false);
    }

    #[test]
    fn test_retryable_defaults() {
        assert!(AgError::new(ErrorCode::RateLimited, "x").retryable);
        assert!(AgError::new(ErrorCode::Timeout, "x").retryable);
        assert!(!AgError::new(ErrorCode::AuthExpired, "x").retryable);
    }

    #[test]
    fn test_from_sqlite() {
        let e: AgError = rusqlite::Error::InvalidQuery.into();
        assert_eq!(e.code, ErrorCode::DatabaseError);
    }
}
