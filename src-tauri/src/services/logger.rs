//! 应用日志（禁止记录密码、完整 Token、Cookie、Client Secret）

use crate::services::Services;

const SENSITIVE_KEYS: &[&str] = &[
    "token",
    "secret",
    "cookie",
    "password",
    "authorization",
    "api_key",
    "access",
    "refresh_token",
];

fn is_sensitive_key(key: &str) -> bool {
    let k = key.trim().to_ascii_lowercase();
    let k = k.trim_matches(|c| c == '"' || c == '\'');
    SENSITIVE_KEYS.iter().any(|s| k.contains(s))
}

/// 脱敏：对 key=value / key: value / "key":"value" 及 Bearer 后的值打码
pub fn redact(message: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut mask_next = false;
    for word in message.split_whitespace() {
        if mask_next {
            out.push("***".to_string());
            mask_next = false;
            continue;
        }
        // Bearer <token>
        if word.eq_ignore_ascii_case("bearer") {
            out.push(word.to_string());
            mask_next = true;
            continue;
        }
        // key: value / key= value（键与值被空格分隔）
        if word.ends_with(':') || word.ends_with('=') {
            let k = word.trim_end_matches([':', '=']).trim_matches('"');
            if is_sensitive_key(k) && !k.eq_ignore_ascii_case("authorization") {
                out.push(format!("{k}=***"));
                mask_next = true;
                continue;
            }
        }
        // key=value / key: value / "key":"value"
        if let Some((k, v)) = split_kv(word) {
            if is_sensitive_key(k) && !v.is_empty() {
                out.push(format!("{k}=***"));
                continue;
            }
        }
        out.push(word.to_string());
    }
    out.join(" ")
}

/// 把 "key=value"、"key:value" 或 "\"key\":\"value\"" 拆成 (key, value)
fn split_kv(word: &str) -> Option<(&str, &str)> {
    // JSON 形式
    if word.contains("\":\"") || word.contains("\":") {
        let idx = word.find("\":").unwrap();
        let k = word[..idx + 1].trim_matches('"');
        let v = word[idx + 2..].trim_end_matches(|c| c == '"' || c == ',');
        return Some((k, v));
    }
    for sep in ['=', ':'] {
        if let Some(idx) = word.find(sep) {
            let k = &word[..idx];
            let v = &word[idx + 1..].trim_end_matches(',');
            let k = k.trim_matches(|c| c == '"' || c == '\'');
            if !k.is_empty() && !v.is_empty() {
                return Some((k, v));
            }
        }
    }
    None
}

/// 记录应用日志（同时落库与控制台）
pub fn log_event(
    svc: &Services,
    level: &str,
    category: &str,
    message: &str,
    platform_id: Option<&str>,
    account_id: Option<&str>,
) {
    let safe = redact(message);
    let _ = svc.db.insert_log(level, category, &safe, platform_id, account_id);
    #[cfg(debug_assertions)]
    println!("[{level}] [{category}] {safe}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_redact_kv() {
        assert_eq!(redact("token=abcdef123"), "token=***");
        assert_eq!(redact("client_secret: xyz"), "client_secret=*** ***");
        assert_eq!(redact("\"access_token\":\"abc\""), "access_token=***");
    }

    #[test]
    fn test_redact_bearer() {
        assert_eq!(redact("Authorization: Bearer abc.def.ghi"), "Authorization: Bearer ***");
    }

    #[test]
    fn test_redact_normal() {
        assert_eq!(redact("任务完成 3 个账号"), "任务完成 3 个账号");
        assert_eq!(redact("total=12"), "total=12");
    }
}
