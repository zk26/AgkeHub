//! 系统安全凭证库封装（对应规范第九章）
//!
//! 所有 Token / Secret 仅保存在 Windows Credential Manager，
//! 数据库中只保存引用（account_id / 键名），绝不落库。

use crate::error::{AgError, AgResult};
use crate::models::TokenBundle;

const SERVICE_NAME: &str = "AgkeHub";

/// Windows 凭据库单条目 blob 上限为 2560 字节（即 1280 个 UTF-16 编码单元，
/// keyring 的报错文案写 "2560 chars" 有误导，实际按字节校验）。
/// 部分平台的 accessToken（超长 JWT）会导致整包 JSON 超限，
/// 因此超过阈值时自动拆分为多条目存储（key#0、key#1…），读取时重组。
/// 每片 1200 个 UTF-16 单元 = 2400 字节，留出余量。
const MAX_CHUNK_UTF16: usize = 1200;
const MAX_CHUNKS: usize = 64;

fn entry(key: &str) -> AgResult<keyring::Entry> {
    keyring::Entry::new(SERVICE_NAME, key)
        .map_err(|e| AgError::internal(format!("无法创建凭证条目：{e}")))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CredentialStore;

impl CredentialStore {
    /// 保存任意敏感值（超长时自动分片）
    pub fn save(&self, key: &str, value: &str) -> AgResult<()> {
        self.clear_chunks(key)?;
        let units: Vec<u16> = value.encode_utf16().collect();
        if units.len() <= MAX_CHUNK_UTF16 {
            return self.save_raw(key, value);
        }
        let mut chunks: Vec<String> = Vec::new();
        let mut start = 0;
        while start < units.len() {
            let mut end = (start + MAX_CHUNK_UTF16).min(units.len());
            // 不拆散代理对（增补平面字符占 2 个单元）
            if end < units.len() {
                while end > start && (0xD800..=0xDBFF).contains(&units[end - 1]) {
                    end -= 1;
                }
            }
            chunks.push(
                String::from_utf16(&units[start..end])
                    .map_err(|e| AgError::internal(format!("凭据分片编码失败：{e}")))?,
            );
            start = end;
        }
        for (i, c) in chunks.iter().enumerate() {
            self.save_raw(&format!("{key}#{i}"), c)?;
        }
        // 主条目存分片元信息，读取时据此重组
        self.save_raw(key, &format!("chunks:{}", chunks.len()))
    }

    /// 读取敏感值，不存在时返回 None（自动重组分片）
    pub fn load(&self, key: &str) -> AgResult<Option<String>> {
        match self.load_raw(key)? {
            Some(v) if v.starts_with("chunks:") => {
                let n: usize = v
                    .trim_start_matches("chunks:")
                    .parse()
                    .map_err(|_| AgError::internal("凭证分片元信息损坏"))?;
                let mut buf = String::new();
                for i in 0..n {
                    match self.load_raw(&format!("{key}#{i}"))? {
                        Some(c) => buf.push_str(&c),
                        None => {
                            return Err(AgError::internal(format!(
                                "凭证分片 {i} 缺失，数据不完整"
                            )))
                        }
                    }
                }
                Ok(Some(buf))
            }
            // 兜底：主条目缺失但分片存在（元信息写入中断）
            None => {
                let mut buf = String::new();
                let mut i = 0;
                while let Some(c) = self.load_raw(&format!("{key}#{i}"))? {
                    buf.push_str(&c);
                    i += 1;
                    if i >= MAX_CHUNKS {
                        break;
                    }
                }
                Ok(if buf.is_empty() { None } else { Some(buf) })
            }
            Some(v) => Ok(Some(v)),
        }
    }

    /// 删除敏感值（含全部分片）
    pub fn delete(&self, key: &str) -> AgResult<()> {
        self.clear_chunks(key)?;
        match entry(key)?.delete_credential() {
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(AgError::internal(format!("凭证删除失败：{err}"))),
        }
    }

    fn save_raw(&self, key: &str, value: &str) -> AgResult<()> {
        let e = entry(key)?;
        e.set_password(value)
            .map_err(|err| AgError::internal(format!("凭证写入失败：{err}")))
    }

    fn load_raw(&self, key: &str) -> AgResult<Option<String>> {
        let e = entry(key)?;
        match e.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(AgError::internal(format!("凭证读取失败：{err}"))),
        }
    }

    /// 清理该 key 的历史分片
    fn clear_chunks(&self, key: &str) -> AgResult<()> {
        for i in 0..MAX_CHUNKS {
            let e = entry(&format!("{key}#{i}"))?;
            match e.delete_credential() {
                Ok(_) => continue,
                Err(keyring::Error::NoEntry) => break,
                Err(err) => return Err(AgError::internal(format!("凭证删除失败：{err}"))),
            }
        }
        Ok(())
    }

    fn token_key(account_id: &str) -> String {
        format!("token:{account_id}")
    }

    /// 保存账号 Token 束
    pub fn save_token(&self, account_id: &str, bundle: &TokenBundle) -> AgResult<()> {
        let json = serde_json::to_string(bundle)
            .map_err(|e| AgError::internal(format!("Token 序列化失败：{e}")))?;
        self.save(&Self::token_key(account_id), &json)
    }

    /// 读取账号 Token 束
    pub fn load_token(&self, account_id: &str) -> AgResult<Option<TokenBundle>> {
        match self.load(&Self::token_key(account_id))? {
            Some(json) => Ok(Some(serde_json::from_str(&json)?)),
            None => Ok(None),
        }
    }

    /// 删除账号 Token 束
    pub fn delete_token(&self, account_id: &str) -> AgResult<()> {
        self.delete(&Self::token_key(account_id))
    }

    /// 保存平台机密配置（client_secret / app_secret / api_key）
    pub fn save_platform_secret(&self, platform_id: &str, name: &str, value: &str) -> AgResult<()> {
        self.save(&format!("secret:{platform_id}:{name}"), value)
    }

    /// 读取平台机密配置
    pub fn load_platform_secret(&self, platform_id: &str, name: &str) -> AgResult<Option<String>> {
        self.load(&format!("secret:{platform_id}:{name}"))
    }

    /// 删除平台机密配置
    pub fn delete_platform_secret(&self, platform_id: &str, name: &str) -> AgResult<()> {
        self.delete(&format!("secret:{platform_id}:{name}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_token_roundtrip() {
        // keyring 在测试环境依赖系统凭证库，Windows CI 下可用
        let store = CredentialStore;
        let key = format!("test-{}", uuid::Uuid::new_v4());
        let bundle = TokenBundle {
            access_token: "abc".into(),
            refresh_token: Some("r".into()),
            expires_at: None,
            token_type: "Bearer".into(),
            scope: None,
            open_id: None,
            extra: Default::default(),
        };
        if store.save_token(&key, &bundle).is_err() {
            return; // 凭证库不可用时跳过
        }
        let loaded = store.load_token(&key).unwrap().unwrap();
        assert_eq!(loaded.access_token, "abc");
        store.delete_token(&key).unwrap();
        assert!(store.load_token(&key).unwrap().is_none());
    }

    #[test]
    fn test_chunked_roundtrip() {
        // 模拟超长 JWT：超过单条目 2560 字节（1280 UTF-16 单元）时自动分片，读取重组一致
        let store = CredentialStore;
        let key = format!("test-chunk-{}", uuid::Uuid::new_v4());
        // 先用小值确认凭据库可用，不可用则跳过（避免静默掩盖分片失败）
        if store.save(&format!("{key}-probe"), "probe").is_err() {
            return;
        }
        let _ = store.delete(&format!("{key}-probe"));
        let value = "x".repeat(6000) + "尾部中文内容验证";
        store
            .save(&key, &value)
            .expect("分片保存不应失败（单片 1200 UTF-16 单元 < 2560 字节）");
        let loaded = store.load(&key).unwrap().unwrap();
        assert_eq!(loaded, value);
        store.delete(&key).unwrap();
        assert!(store.load(&key).unwrap().is_none());
    }
}
