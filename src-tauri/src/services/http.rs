//! 带重试与退避的 HTTP 辅助（对应规范第八章）

use crate::error::{AgError, AgResult, ErrorCode};
use crate::services::Services;
use reqwest::{Method, RequestBuilder, StatusCode};
use serde::de::DeserializeOwned;
use std::time::Duration;

/// 判断状态码是否可重试
pub fn is_retryable_status(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

/// 发送请求；对可重试错误采用指数退避（1s、2s、4s…）
pub async fn send_with_retry(
    _svc: &Services,
    build: impl Fn() -> RequestBuilder,
    max_attempts: u32,
) -> AgResult<reqwest::Response> {
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        let result = build().send().await;
        match result {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    return Ok(resp);
                }
                // 401/403 不允许无限重试
                if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
                    return Err(status_error(status, platform_of(&build())));
                }
                if is_retryable_status(status) && attempt < max_attempts {
                    tokio::time::sleep(backoff(attempt)).await;
                    continue;
                }
                if is_retryable_status(status) {
                    return Err(AgError::new(
                        ErrorCode::RateLimited,
                        format!("平台持续返回 {status}，已达到最大重试次数"),
                    ));
                }
                return Err(status_error(status, platform_of(&build())));
            }
            Err(e) => {
                let retryable = e.is_timeout() || e.is_connect() || e.is_request();
                if retryable && attempt < max_attempts {
                    tokio::time::sleep(backoff(attempt)).await;
                    continue;
                }
                return Err(e.into());
            }
        }
    }
}

fn platform_of(_builder: &RequestBuilder) -> Option<String> {
    None // 平台由调用方补充
}

fn backoff(attempt: u32) -> Duration {
    Duration::from_millis(1000u64.saturating_mul(1u64 << (attempt - 1).min(4)))
}

/// 把响应体提炼成一句可读文本（日志用，替代裸 JSON 轰炸）：
/// JSON 取常见 message 字段 + 错误码；非 JSON 压成单行截断
fn summarize_body(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return "(空响应体)".to_string();
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
        let msg = v
            .get("Message")
            .or_else(|| v.get("message"))
            .or_else(|| v.get("msg"))
            .or_else(|| v.get("error_description"))
            .and_then(|m| m.as_str())
            .map(String::from)
            .or_else(|| {
                v.pointer("/Error/Message")
                    .or_else(|| v.pointer("/error/message"))
                    .or_else(|| v.pointer("/ResponseMetadata/Error/Message"))
                    .and_then(|m| m.as_str())
                    .map(String::from)
            });
        if let Some(m) = msg {
            let code = v
                .pointer("/ResponseMetadata/Error/Code")
                .or_else(|| v.pointer("/Error/Code"))
                .or_else(|| v.get("code"))
                .or_else(|| v.get("Code"))
                .and_then(|c| {
                    c.as_str()
                        .map(String::from)
                        .or_else(|| c.as_i64().map(|i| i.to_string()))
                });
            let m = m.split_whitespace().collect::<Vec<_>>().join(" ");
            return match code {
                Some(c) => format!("{m}（Code {c}）"),
                None => clip(&m, 200),
            };
        }
        let compact = serde_json::to_string(&v).unwrap_or_else(|_| trimmed.to_string());
        return clip(&compact, 200);
    }
    clip(
        &trimmed.split_whitespace().collect::<Vec<_>>().join(" "),
        200,
    )
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max).collect();
        format!("{cut}…")
    }
}

/// 将非成功状态映射为统一错误
pub async fn ensure_ok(
    svc: &Services,
    resp: reqwest::Response,
    platform_id: &str,
) -> AgResult<reqwest::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = resp.text().await.unwrap_or_default();
    let summary = summarize_body(&body);
    let mut err = status_error(status, Some(platform_id.to_string()));
    if !matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS) && !summary.starts_with("(空响应体") {
        err.message = format!("{}：{}", err.message, summary);
    }
    err = err.with_platform(platform_id);
    crate::services::logger::log_event(
        svc,
        "warn",
        "http",
        &format!("{platform_id} 响应异常 {status}：{summary}"),
        Some(platform_id),
        None,
    );
    Err(err)
}

/// GET + JSON 解析（自动重试）
pub async fn get_json<T: DeserializeOwned>(
    svc: &Services,
    url: &str,
    headers: &[(String, String)],
    query: &[(String, String)],
    platform_id: &str,
) -> AgResult<T> {
    let attempts = svc
        .setting(crate::services::SET_RETRY_MAX_ATTEMPTS)
        .and_then(|s| s.parse().ok())
        .unwrap_or(3u32);
    let headers = headers.to_vec();
    let query = query.to_vec();
    let url = url.to_string();
    let build = move || {
        let mut b = svc.http.get(&url);
        for (k, v) in &headers {
            b = b.header(k, v);
        }
        if !query.is_empty() {
            b = b.query(&query);
        }
        b
    };
    let resp = send_with_retry(svc, build, attempts).await?;
    let resp = ensure_ok(svc, resp, platform_id).await?;
    resp.json::<T>()
        .await
        .map_err(|e| AgError::new(ErrorCode::InvalidResponse, format!("响应 JSON 解析失败：{e}")).with_platform(platform_id))
}

/// POST + JSON 解析（有副作用，不自动重试）
pub async fn post_json<T: DeserializeOwned>(
    svc: &Services,
    url: &str,
    headers: &[(String, String)],
    body: &serde_json::Value,
    platform_id: &str,
) -> AgResult<T> {
    let (value, status) = post_json_raw(svc, url, headers, body, platform_id).await?;
    if !status.is_success() {
        return Err(status_error(status, Some(platform_id.to_string())));
    }
    serde_json::from_value::<T>(value).map_err(|e| {
        AgError::new(ErrorCode::InvalidResponse, format!("响应 JSON 解析失败：{e}"))
            .with_platform(platform_id)
    })
}

/// 宽松版 POST：不做 ensure_ok 拦截，返回（解析出的 JSON, HTTP 状态码），
/// 由调用方解释非 200 响应（如 workbuddy 签到 400 + 业务码 10001 幂等）。
pub async fn post_json_raw(
    svc: &Services,
    url: &str,
    headers: &[(String, String)],
    body: &serde_json::Value,
    platform_id: &str,
) -> AgResult<(serde_json::Value, StatusCode)> {
    let mut b = svc.http.post(url);
    for (k, v) in headers {
        b = b.header(k, v);
    }
    let resp = b
        .json(body)
        .send()
        .await
        .map_err(|e| AgError::from(e).with_platform(platform_id))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            // 非 JSON 错误体（网关 HTML/纯文本/空）按 HTTP 状态映射为鉴权/限流等
            // 语义错误，避免 401 被误报成「响应 JSON 解析失败」
            if !status.is_success() {
                return Err(status_error(status, Some(platform_id.to_string())));
            }
            return Err(AgError::new(
                ErrorCode::InvalidResponse,
                format!("响应 JSON 解析失败（HTTP {status}）：{e}"),
            )
            .with_platform(platform_id));
        }
    };
    Ok((value, status))
}

/// 表单 POST（OAuth Token 接口）
pub async fn post_form<T: DeserializeOwned>(
    svc: &Services,
    url: &str,
    form: &[(&str, &str)],
    platform_id: &str,
) -> AgResult<T> {
    let resp = svc
        .http
        .post(url)
        .form(form)
        .send()
        .await
        .map_err(|e| AgError::from(e).with_platform(platform_id))?;
    let resp = ensure_ok(svc, resp, platform_id).await?;
    resp.json::<T>()
        .await
        .map_err(|e| AgError::new(ErrorCode::InvalidResponse, format!("响应 JSON 解析失败：{e}")).with_platform(platform_id))
}

fn status_error(status: StatusCode, platform: Option<String>) -> AgError {
    let mut err = match status.as_u16() {
        401 => AgError::new(ErrorCode::AuthExpired, "平台返回 401，授权凭证无效或已过期"),
        403 => AgError::new(ErrorCode::PermissionDenied, "平台返回 403，无权限访问该接口"),
        429 => AgError::new(ErrorCode::RateLimited, "平台返回 429，触发限流"),
        // 444 = 网关/WAF 主动断连（nginx close）：非客户端请求特征或频率触发风控
        444 => AgError::new(
            ErrorCode::RateLimited,
            "平台返回 444：请求被平台风控拦截（客户端特征不符或请求过频）。请稍后重试；持续出现请重新导入凭据",
        ),
        _ => AgError::new(ErrorCode::PlatformError, format!("平台返回异常状态 {status}")),
    };
    if let Some(p) = platform {
        err = err.with_platform(p);
    }
    err
}

/// 公开版：非成功状态 → 统一错误，可附带响应 body 里的提示（如平台 msg）
pub fn status_error_for(status: StatusCode, platform: &str, extra: &str) -> AgError {
    let mut err = status_error(status, None);
    if !extra.is_empty() {
        err = match err {
            mut e => {
                e.message = format!("{}：{extra}", e.message);
                e
            }
        };
    }
    err.with_platform(platform)
}

/// 构造 GET 请求（供 send_with_retry 使用）
pub fn http_get(svc: &Services, url: &str) -> RequestBuilder {
    let _ = Method::GET;
    svc.http.get(url)
}
