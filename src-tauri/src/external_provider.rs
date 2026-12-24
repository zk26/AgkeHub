//! 内置 AI 平台余额查询适配
//!
//! 支持提供公开余额查询 API 的平台，用户填入自己的 API Key 即可自动查询：
//! - DeepSeek：GET https://api.deepseek.com/user/balance
//! - Moonshot（Kimi）：GET https://api.moonshot.cn/v1/users/me/balance
//! - SiliconFlow（硅基流动）：GET https://api.siliconflow.cn/v1/user/info
//! - OpenAI：GET /v1/dashboard/billing/subscription + /usage（余额 = hard_limit - 已用）
//!
//! 仅做只读查询，不会产生任何消耗性调用。

use crate::error::{AgError, AgResult, ErrorCode};
use crate::services::Services;
use serde_json::Value;

#[derive(serde::Serialize, Clone)]
pub struct ProviderInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub key_hint: &'static str,
    pub currency: &'static str,
    /// 是否支持 API Key 自动查询余额；false 时条目创建为手动记账
    pub api_query: bool,
}

pub const PROVIDERS: &[ProviderInfo] = &[
    ProviderInfo {
        id: "deepseek",
        name: "DeepSeek",
        key_hint: "sk-…（DeepSeek 开放平台 API Key）",
        currency: "CNY",
        api_query: true,
    },
    ProviderInfo {
        id: "moonshot",
        name: "Moonshot / Kimi",
        key_hint: "sk-…（Moonshot 开放平台 API Key）",
        currency: "CNY",
        api_query: true,
    },
    ProviderInfo {
        id: "siliconflow",
        name: "SiliconFlow 硅基流动",
        key_hint: "sk-…（硅基流动 API Key）",
        currency: "CNY",
        api_query: true,
    },
    ProviderInfo {
        id: "openai",
        name: "OpenAI",
        key_hint: "sk-…（OpenAI API Key，需具备 billing 读取权限）",
        currency: "USD",
        api_query: true,
    },
    // 以下平台暂无公开确认的余额查询 API，按项目铁律不猜测接口，先支持手动记账
    ProviderInfo {
        id: "zhipu",
        name: "智谱 GLM",
        key_hint: "手动记账（智谱暂无公开余额查询接口）",
        currency: "CNY",
        api_query: false,
    },
    ProviderInfo {
        id: "doubao",
        name: "豆包 / 火山方舟",
        key_hint: "手动记账（火山方舟暂无公开余额查询接口）",
        currency: "CNY",
        api_query: false,
    },
    ProviderInfo {
        id: "mimo",
        name: "MiMo / 小米",
        key_hint: "手动记账（MiMo 暂无公开余额查询接口）",
        currency: "CNY",
        api_query: false,
    },
    ProviderInfo {
        id: "custom",
        name: "自定义（OpenAI 兼容）",
        key_hint: "API Key，并填写兼容接口地址（如 https://api.example.com）",
        currency: "CNY",
        api_query: true,
    },
];

pub fn provider_by_id(id: &str) -> Option<&'static ProviderInfo> {
    PROVIDERS.iter().find(|p| p.id == id)
}

async fn get_json(
    svc: &Services,
    url: &str,
    api_key: &str,
    provider_id: &str,
) -> AgResult<Value> {
    let resp = svc
        .http
        .get(url)
        .header("Authorization", format!("Bearer {api_key}"))
        .send()
        .await
        .map_err(|e| AgError::from(e).with_platform(provider_id))?;
    let status = resp.status();
    let body: Value = resp
        .json()
        .await
        .map_err(|_| AgError::new(ErrorCode::InvalidResponse, "响应不是有效 JSON"))?;
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(AgError::new(
            ErrorCode::AuthExpired,
            "API Key 无效或无权限（401/403）",
        )
        .with_platform(provider_id));
    }
    if !status.is_success() {
        return Err(AgError::new(
            ErrorCode::PlatformError,
            format!("平台返回 {status}：{}", body).chars().take(200).collect::<String>(),
        )
        .with_platform(provider_id));
    }
    Ok(body)
}

fn parse_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(|x| {
        x.as_str()
            .and_then(|s| s.replace(",", "").parse::<f64>().ok())
            .or_else(|| x.as_f64())
    })
}

/// 查询指定平台的余额，返回 (余额, 币种)；custom 需要用户配置的兼容接口地址
pub async fn query_balance(
    svc: &Services,
    provider_id: &str,
    api_key: &str,
    base_url: Option<&str>,
) -> AgResult<(f64, String)> {
    match provider_id {
        // {"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":"110.00",...}]}
        "deepseek" => {
            let v = get_json(svc, "https://api.deepseek.com/user/balance", api_key, provider_id).await?;
            let info = v
                .get("balance_infos")
                .and_then(|a| a.as_array())
                .and_then(|a| a.first())
                .ok_or_else(|| AgError::new(ErrorCode::InvalidResponse, "响应缺少 balance_infos"))?;
            let balance = parse_f64(info.get("total_balance"))
                .ok_or_else(|| AgError::new(ErrorCode::InvalidResponse, "响应缺少 total_balance"))?;
            let currency = info
                .get("currency")
                .and_then(|c| c.as_str())
                .unwrap_or("CNY")
                .to_string();
            Ok((balance, currency))
        }
        // {"code":0,"data":{"available_balance":"…","voucher_balance":"…","cash_balance":"…"}}
        "moonshot" => {
            let v = get_json(svc, "https://api.moonshot.cn/v1/users/me/balance", api_key, provider_id).await?;
            let data = v.get("data").ok_or_else(|| {
                AgError::new(ErrorCode::InvalidResponse, "响应缺少 data 字段")
            })?;
            let cash = parse_f64(data.get("cash_balance")).unwrap_or(0.0);
            let voucher = parse_f64(data.get("voucher_balance")).unwrap_or(0.0);
            let balance = parse_f64(data.get("available_balance"))
                .unwrap_or(cash + voucher);
            Ok((balance, "CNY".to_string()))
        }
        // {"code":200,"data":{"balance":"10.00","totalBalance":"…",...}}
        "siliconflow" => {
            let v = get_json(svc, "https://api.siliconflow.cn/v1/user/info", api_key, provider_id).await?;
            let data = v.get("data").ok_or_else(|| {
                AgError::new(ErrorCode::InvalidResponse, "响应缺少 data 字段")
            })?;
            let balance = parse_f64(data.get("balance")).ok_or_else(|| {
                AgError::new(ErrorCode::InvalidResponse, "响应缺少 balance 字段")
            })?;
            Ok((balance, "CNY".to_string()))
        }
        // 余额 = hard_limit_usd - 当月已用（total_usage 单位为美分）
        "openai" => {
            let sub = get_json(
                svc,
                "https://api.openai.com/v1/dashboard/billing/subscription",
                api_key,
                provider_id,
            )
            .await?;
            let hard_limit = parse_f64(sub.get("hard_limit_usd")).ok_or_else(|| {
                AgError::new(ErrorCode::InvalidResponse, "响应缺少 hard_limit_usd（API Key 可能无 billing 权限）")
            })?;
            let now = chrono::Local::now();
            let start = now.format("%Y-%m-01").to_string();
            let end = (now + chrono::Duration::days(1)).format("%Y-%m-%d").to_string();
            let usage = get_json(
                svc,
                &format!(
                    "https://api.openai.com/v1/dashboard/billing/usage?start_date={start}&end_date={end}"
                ),
                api_key,
                provider_id,
            )
            .await
            .ok();
            let used = usage
                .as_ref()
                .and_then(|u| u.get("total_usage"))
                .and_then(|t| t.as_f64())
                .map(|c| c / 100.0)
                .unwrap_or(0.0);
            Ok((hard_limit - used, "USD".to_string()))
        }
        // 自定义：OpenAI/DeepSeek 兼容中转站普遍支持 GET {base}/user/balance
        // {"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":"110.00"}]}
        "custom" => {
            let base = base_url
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty() && (s.starts_with("http://") || s.starts_with("https://")))
                .ok_or_else(|| {
                    AgError::validation("自定义平台请在编辑中填写兼容接口地址（http/https）")
                })?;
            let url = format!("{base}/user/balance");
            let v = get_json(svc, &url, api_key, provider_id).await?;
            let info = v
                .get("balance_infos")
                .and_then(|a| a.as_array())
                .and_then(|a| a.first())
                .ok_or_else(|| {
                    AgError::new(ErrorCode::InvalidResponse, "响应缺少 balance_infos（非 DeepSeek 兼容格式），可改用手动记账")
                })?;
            let balance = parse_f64(info.get("total_balance")).ok_or_else(|| {
                AgError::new(ErrorCode::InvalidResponse, "响应缺少 total_balance")
            })?;
            let currency = info
                .get("currency")
                .and_then(|c| c.as_str())
                .unwrap_or("CNY")
                .to_string();
            Ok((balance, currency))
        }
        other => Err(AgError::validation(format!("未知的内置平台：{other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_provider_lookup() {
        assert!(provider_by_id("deepseek").is_some());
        assert!(provider_by_id("nope").is_none());
        assert_eq!(provider_by_id("openai").unwrap().currency, "USD");
    }

    #[test]
    fn test_parse_f64() {
        assert_eq!(parse_f64(Some(&Value::from("110.00"))), Some(110.0));
        assert_eq!(parse_f64(Some(&Value::from(42))), Some(42.0));
        assert_eq!(parse_f64(Some(&Value::Null)), None);
    }
}
