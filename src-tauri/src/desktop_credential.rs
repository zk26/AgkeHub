//! 桌面端凭据导入
//!
//! 解析本机官方桌面客户端已保存的登录会话数据，提取 Token 用于 Agkehub 登录配置。
//! 各平台实测格式：
//! - WorkBuddy / CodeBuddy：IDE 的 SecretStorage（state.vscdb）中 accessToken 缓存，
//!   Chromium OSCrypt v10（AES-256-GCM，密钥由 Local State 经 DPAPI 解出）
//! - TRAE 国内版：storage.json 的 iCubeAuthInfo:// 值，自定义 "tc" 格式
//!   （SHA-512 派生密钥 + AES-128-CBC，明文前 64 字节为负载的 SHA-512 校验）
//! - Qoder：auth.v1.dat，Chromium OSCrypt v10（同上）
//!
//! 解密失败时返回明确的用户操作提示，引导改用粘贴 Token / 扫码登录。

use crate::error::{AgError, AgResult, ErrorCode};
use base64::Engine;
use rusqlite::OpenFlags;
use serde_json::Value;
use sha2::{Digest, Sha512};
use std::path::{Path, PathBuf};

/// 一条可导入的桌面端登录凭据
#[derive(Debug, Clone)]
pub struct ImportedCredential {
    /// 建议的账号名称
    pub label: String,
    /// 平台特定凭据字段（交给适配器 apply_credentials 校验并保存）
    pub credentials: Value,
}

/// 扫描指定平台的桌面端登录数据
pub fn scan_platform(platform_id: &str) -> AgResult<Vec<ImportedCredential>> {
    match platform_id {
        "workbuddy" => scan_workbuddy(),
        "trae" => scan_trae(),
        "qoder" => scan_qoder(),
        other => Err(AgError::unsupported(other, "桌面端凭据导入")),
    }
}

fn appdata() -> AgResult<PathBuf> {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .map_err(|_| AgError::user_action("无法定位用户 APPDATA 目录"))
}

fn localappdata() -> AgResult<PathBuf> {
    std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .map_err(|_| AgError::user_action("无法定位用户 LOCALAPPDATA 目录"))
}

fn first_str(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn b64_decode(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .ok()
        .or_else(|| base64::engine::general_purpose::STANDARD_NO_PAD.decode(text).ok())
}

// ============ 通用解密工具 ============

/// AES-256-GCM（data 末尾 16 字节为 tag）
fn try_aes_gcm(key: &[u8], nonce: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::aead::Aead;
    use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
    if data.len() < 16 || nonce.len() != 12 || key.len() != 32 {
        return None;
    }
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    let (ct, tag) = data.split_at(data.len() - 16);
    let mut payload = ct.to_vec();
    payload.extend_from_slice(tag);
    cipher.decrypt(Nonce::from_slice(nonce), payload.as_ref()).ok()
}

/// AES-128-CBC + PKCS7 去填充
fn try_aes128_cbc(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
    if data.is_empty() || data.len() % 16 != 0 {
        return None;
    }
    type Dec = cbc::Decryptor<aes::Aes128>;
    let mut pt = data.to_vec();
    let ok = Dec::new(key.into(), iv.into())
        .decrypt_padded_mut::<Pkcs7>(&mut pt)
        .ok()?;
    Some(ok.to_vec())
}

/// Windows DPAPI CryptUnprotectData
#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    if data.is_empty() {
        return None;
    }
    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&in_blob, None, None, None, None, 0, &mut out).ok()?;
        let slice = std::slice::from_raw_parts(out.pbData, out.cbData as usize);
        let v = slice.to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        Some(v)
    }
}

#[cfg(not(windows))]
fn dpapi_unprotect(_data: &[u8]) -> Option<Vec<u8>> {
    None
}

/// 读取 Chromium 系客户端的 os_crypt 主密钥（Local State → DPAPI）
fn chromium_master_key(app_dir: &Path) -> Option<Vec<u8>> {
    let text = std::fs::read_to_string(app_dir.join("Local State")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let enc_b64 = v
        .get("os_crypt")
        .and_then(|o| o.get("encrypted_key"))
        .and_then(|k| k.as_str())?;
    let enc = b64_decode(enc_b64)?;
    let key = if enc.starts_with(b"DPAPI") {
        dpapi_unprotect(&enc[5..])?
    } else {
        dpapi_unprotect(&enc)?
    };
    if key.len() != 32 {
        return None;
    }
    Some(key)
}

/// 解密 Chromium OSCrypt v10 值（v10 + 12 字节 nonce + 密文 + 16 字节 tag）
fn decrypt_chromium_v10(value: &[u8], app_dir: &Path) -> Option<Vec<u8>> {
    if value.len() < 3 + 12 + 16 || &value[0..3] != b"v10" {
        return None;
    }
    let key = chromium_master_key(app_dir)?;
    try_aes_gcm(&key, &value[3..15], &value[15..])
}

// ============ TRAE 国内版（storage.json，tc 加密格式） ============

/// tc 格式密钥派生使用的两段 64 字节固定掩码
const TRAE_MASK_A: [u8; 64] = [
    82, 9, 106, 213, 48, 54, 165, 56, 191, 64, 163, 158, 129, 243, 215, 251, 124, 227, 57, 130,
    155, 47, 255, 135, 52, 142, 67, 68, 196, 222, 233, 203, 84, 123, 148, 50, 166, 194, 35, 61,
    238, 76, 149, 11, 66, 250, 195, 78, 8, 46, 161, 102, 40, 217, 36, 178, 118, 91, 162, 73, 109,
    139, 209, 37,
];
const TRAE_MASK_B: [u8; 64] = [
    31, 221, 168, 51, 136, 7, 199, 49, 177, 18, 16, 89, 39, 128, 236, 95, 96, 81, 127, 169, 25,
    181, 74, 13, 45, 229, 122, 159, 147, 201, 156, 239, 160, 224, 59, 77, 174, 42, 245, 176, 200,
    235, 187, 60, 131, 83, 153, 97, 23, 43, 4, 126, 186, 119, 214, 38, 225, 105, 20, 99, 85, 33,
    12, 125,
];

/// 由 32 字节随机密钥派生 AES-128 的 key 与 iv
fn trae_derive(key32: &[u8]) -> Option<([u8; 16], [u8; 16])> {
    if key32.len() != 32 {
        return None;
    }
    let mut inner = Vec::with_capacity(128);
    inner.extend_from_slice(&Sha512::digest(key32));
    for i in 0..64 {
        inner.push(TRAE_MASK_A[i] ^ TRAE_MASK_B[i]);
    }
    let digest = Sha512::digest(&inner);
    let mut key = [0u8; 16];
    let mut iv = [0u8; 16];
    key.copy_from_slice(&digest[0..16]);
    iv.copy_from_slice(&digest[16..32]);
    Some((key, iv))
}

/// 解密 TRAE "tc" 格式：tc + 版本头(4) + 随机密钥(32) + AES-128-CBC 密文
/// 明文 = SHA-512(负载) + 负载
fn trae_decrypt_tc(raw: &[u8]) -> Option<Vec<u8>> {
    const HEADER: [u8; 6] = [116, 99, 5, 16, 0, 0];
    if raw.len() <= 38 + 64 || raw[0..6] != HEADER {
        return None;
    }
    let (key, iv) = trae_derive(&raw[6..38])?;
    let plain = try_aes128_cbc(&key, &iv, &raw[38..])?;
    if plain.len() <= 64 {
        return None;
    }
    if Sha512::digest(&plain[64..]).as_slice() != &plain[0..64] {
        return None;
    }
    Some(plain[64..].to_vec())
}

/// 解密 TRAE 存储值：tc 格式 → base64(tc) → 明文 JSON
fn trae_decrypt_value(text: &str) -> Option<Vec<u8>> {
    if let Some(raw) = b64_decode(text) {
        if let Some(pt) = trae_decrypt_tc(&raw) {
            return Some(pt);
        }
        if raw.first() == Some(&b'{') {
            return Some(raw);
        }
    }
    if text.trim_start().starts_with('{') {
        return Some(text.as_bytes().to_vec());
    }
    None
}

fn scan_trae() -> AgResult<Vec<ImportedCredential>> {
    let global = appdata()?.join("Trae CN").join("User").join("globalStorage");
    let storage_path = global.join("storage.json");
    if !storage_path.exists() {
        return Err(AgError::user_action(
            "未检测到 TRAE 桌面端登录数据（storage.json）。请先在 TRAE 客户端登录，\
             或改用手动粘贴 Token。",
        ));
    }
    let root: Value = serde_json::from_str(&std::fs::read_to_string(&storage_path)?)
        .map_err(|_| AgError::new(ErrorCode::InvalidResponse, "TRAE storage.json 无法解析"))?;

    // 登录态主体：iCubeAuthInfo://icube.cloudide
    let secret = root
        .get("iCubeAuthInfo://icube.cloudide")
        .and_then(|v| v.as_str())
        .or_else(|| {
            root.as_object()?.iter().find_map(|(k, v)| {
                if k.starts_with("iCubeAuthInfo://icube-dc:") {
                    v.as_str()
                } else {
                    None
                }
            })
        })
        .ok_or_else(|| {
            AgError::user_action(
                "TRAE storage.json 中未找到登录凭据（iCubeAuthInfo://icube.cloudide），\
                 请确认已在 TRAE 客户端登录。",
            )
        })?;

    let plain = trae_decrypt_value(secret).ok_or_else(|| {
        AgError::user_action(
            "TRAE 登录凭据解密失败：当前客户端版本使用了 Agkehub 暂不支持的加密格式。\
             请改用手动粘贴 Token。",
        )
    })?;
    let auth: Value = serde_json::from_slice(&plain)
        .map_err(|_| AgError::new(ErrorCode::InvalidResponse, "TRAE 凭据内容无法解析"))?;

    let token = first_str(&auth, &["token", "accessToken", "access_token", "ideToken"])
        .ok_or_else(|| AgError::user_action("TRAE 凭据中未找到 token，请改用手动粘贴 Token。"))?;
    let refresh = first_str(&auth, &["refreshToken", "refresh_token"]);
    let user_id = first_str(&auth, &["userId", "user_id", "uid"]);
    let nickname = auth
        .get("account")
        .and_then(|a| first_str(a, &["username", "nickname", "email"]));
    let device_id = read_trae_device_id();

    let label = nickname.unwrap_or_else(|| {
        format!(
            "TRAE {}",
            user_id
                .as_deref()
                .unwrap_or("导入账号")
                .chars()
                .take(8)
                .collect::<String>()
        )
    });
    Ok(vec![ImportedCredential {
        label,
        credentials: serde_json::json!({
            "token": token,
            "refresh_token": refresh,
            "user_id": user_id,
            "device_id": device_id,
        }),
    }])
}

/// 读取 TRAE 设备号（aha/TinyStorage 的 aha.device.device_id，值同样为 tc 加密）
fn read_trae_device_id() -> Option<String> {
    let appdata = appdata().ok()?;
    let trae = appdata.join("Trae CN");
    let candidates = [
        trae.join("aha").join("TinyStorage"),
        trae.join("aha").join("TinyStorage").join("storage.json"),
        trae.join("aha").join("TinyStorage").join("tiny.storage.json"),
    ];
    for p in &candidates {
        let Ok(text) = std::fs::read_to_string(p) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let bag = v.get("tiny_storage_data").unwrap_or(&v);
        let Some(raw) = bag.get("aha.device.device_id").and_then(|x| x.as_str()) else {
            continue;
        };
        // 明文形态
        if raw.trim_start().starts_with('{') {
            if let Ok(inner) = serde_json::from_str::<Value>(raw) {
                if let Some(id) = first_str(&inner, &["device_id_str", "device_id", "deviceId"]) {
                    return Some(id);
                }
            }
            continue;
        }
        // tc 加密形态
        if let Some(pt) = trae_decrypt_value(raw) {
            if let Ok(inner) = serde_json::from_slice::<Value>(&pt) {
                if let Some(id) = first_str(&inner, &["device_id_str", "device_id", "deviceId"]) {
                    return Some(id);
                }
            }
            if let Ok(s) = String::from_utf8(pt) {
                let s = s.trim_matches('"').trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        } else if !raw.is_empty() {
            return Some(raw.to_string());
        }
    }
    None
}

// ============ WorkBuddy / CodeBuddy（IDE SecretStorage） ============

/// 在 state.vscdb 中读取 accessToken 缓存并解密
fn scan_workbuddy() -> AgResult<Vec<ImportedCredential>> {
    let mut errors: Vec<String> = Vec::new();
    // 国内（CodeBuddy IDE）与国际版目录都尝试
    let candidates = [
        appdata()?.join("CodeBuddy CN"),
        appdata()?.join("CodeBuddy"),
        appdata()?.join("WorkBuddy"),
    ];
    for app_dir in candidates.iter() {
        let db_path = app_dir.join("User").join("globalStorage").join("state.vscdb");
        if !db_path.exists() {
            continue;
        }
        match read_workbuddy_secret(&db_path, app_dir) {
            Ok(Some(cred)) => return Ok(vec![cred]),
            Ok(None) => errors.push(format!("{}：缓存中无 accessToken", db_path.display())),
            Err(e) => errors.push(e),
        }
    }

    // 旧版客户端：auth/workbuddy-desktop.info 中 accessToken 为明文
    if let Ok(local) = localappdata() {
        let legacy = local
            .join("CodeBuddyExtension")
            .join("Data")
            .join("Public")
            .join("auth")
            .join("workbuddy-desktop.info");
        if legacy.exists() {
            if let Ok(text) = std::fs::read_to_string(&legacy) {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    if let Some(cred) = workbuddy_from_plain_info(&v) {
                        return Ok(vec![cred]);
                    }
                    errors.push(
                        "auth/workbuddy-desktop.info：新版客户端已加密 accessToken，无法直接读取"
                            .to_string(),
                    );
                }
            }
        }
    }

    let detail = if errors.is_empty() {
        "未在本机检测到 WorkBuddy / CodeBuddy 登录数据".to_string()
    } else {
        errors.join("；")
    };
    Err(AgError::user_action(format!(
        "{detail}。请先在 WorkBuddy / CodeBuddy 客户端登录，或改用「扫码登录」「粘贴 Token」。"
    )))
}

/// 从 SecretStorage 中取出并解密 accessToken 缓存
fn read_workbuddy_secret(db_path: &Path, app_dir: &Path) -> Result<Option<ImportedCredential>, String> {
    let rows = query_secret_rows(db_path)
        .map_err(|e| format!("{}：读取失败 {e}", db_path.display()))?;
    for (key, value) in rows {
        if !key.to_lowercase().contains("accesstoken") {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<Value>(&value) else {
            continue;
        };
        let bytes: Vec<u8> = match obj.get("data").and_then(|d| d.as_array()) {
            Some(arr) => arr.iter().filter_map(|x| x.as_u64()).map(|x| x as u8).collect(),
            None => continue,
        };
        let Some(plain) = decrypt_chromium_v10(&bytes, app_dir) else {
            continue;
        };
        let Ok(auth) = serde_json::from_slice::<Value>(&plain) else {
            continue;
        };
        if let Some(cred) = workbuddy_from_secret_json(&auth) {
            return Ok(Some(cred));
        }
    }
    Ok(None)
}

/// 读取 state.vscdb 的 secret:// 行；数据库被占用时复制到临时目录再读
fn query_secret_rows(db_path: &Path) -> rusqlite::Result<Vec<(String, String)>> {
    let sql = "SELECT key, value FROM ItemTable WHERE key LIKE 'secret://%'";
    let open_ro = |p: &Path| -> rusqlite::Result<Vec<(String, String)>> {
        let conn = rusqlite::Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    };
    if let Ok(rows) = open_ro(db_path) {
        return Ok(rows);
    }
    // 复制副本兜底（客户端占用 WAL 时无法只读打开）
    let tmp = std::env::temp_dir().join(format!("agkehub-vscdb-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let copy = tmp.join("state.vscdb");
    let mut ok = std::fs::copy(db_path, &copy).is_ok();
    for suffix in ["-wal", "-shm"] {
        let src = PathBuf::from(format!("{}{}", db_path.display(), suffix));
        if src.exists() {
            ok &= std::fs::copy(&src, PathBuf::from(format!("{}{}", copy.display(), suffix))).is_ok();
        }
    }
    let result = if ok { open_ro(&copy) } else { Err(rusqlite::Error::InvalidQuery) };
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

fn workbuddy_region(domain: &str) -> &'static str {
    if domain.contains("workbuddy.ai") {
        "intl"
    } else {
        "cn"
    }
}

fn workbuddy_from_secret_json(root: &Value) -> Option<ImportedCredential> {
    let auth = root.get("auth").unwrap_or(root);
    let access = first_str(auth, &["accessToken", "access_token", "token"])?;
    let refresh = first_str(auth, &["refreshToken", "refresh_token"]);
    let domain = first_str(auth, &["domain"]).unwrap_or_default();
    let account = root.get("account").cloned().unwrap_or(Value::Null);
    let uid = first_str(&account, &["uid", "id"]);
    let nickname = first_str(&account, &["nickname", "name", "label"]);
    let label = nickname
        .or_else(|| uid.clone())
        .unwrap_or_else(|| "WorkBuddy 导入账号".to_string());
    Some(ImportedCredential {
        label,
        credentials: serde_json::json!({
            "access_token": access,
            "refresh_token": refresh,
            "uid": uid,
            "enterprise_id": Value::Null,
            "region": workbuddy_region(&domain),
        }),
    })
}

fn workbuddy_from_plain_info(root: &Value) -> Option<ImportedCredential> {
    let auth = root.get("auth")?;
    let access = auth.get("accessToken").and_then(|v| v.as_str())?;
    if access.is_empty() {
        return None;
    }
    workbuddy_from_secret_json(root)
}

// ============ Qoder（auth.v1.dat） ============

fn scan_qoder() -> AgResult<Vec<ImportedCredential>> {
    let base = appdata()?;
    let candidates = [
        (base.join("com.qodercn.app.stable"), "cn"),
        (base.join("com.qoder.app.stable"), "intl"),
    ];
    let mut found = false;
    let mut decrypt_failed = false;
    for (dir, region) in &candidates {
        let path = dir.join("auth.v1.dat");
        if !path.exists() {
            continue;
        }
        found = true;
        let raw = std::fs::read(&path)?;
        let Some(plain) = decrypt_chromium_v10(&raw, dir) else {
            decrypt_failed = true;
            continue;
        };
        let Ok(auth) = serde_json::from_slice::<Value>(&plain) else {
            decrypt_failed = true;
            continue;
        };
        let token = first_str(&auth, &["token", "accessToken", "access_token", "jobToken"]);
        let refresh = first_str(&auth, &["refreshToken", "refresh_token"]);
        let user = auth.get("user").cloned().unwrap_or(Value::Null);
        let user_id = first_str(&user, &["id", "uid", "userId"])
            .or_else(|| first_str(&auth, &["userId", "uid"]));
        let nickname = first_str(&user, &["name", "nickname"]);
        let label = nickname
            .or_else(|| user_id.clone())
            .unwrap_or_else(|| "Qoder 导入账号".to_string());
        return Ok(vec![ImportedCredential {
            label,
            credentials: serde_json::json!({
                "access_token": token,
                "refresh_token": refresh,
                "user_id": user_id,
                "region": region,
            }),
        }]);
    }
    if !found {
        return Err(AgError::user_action(
            "未检测到 Qoder 桌面端登录数据（auth.v1.dat）。请先在 Qoder 客户端登录，\
             或改用手动粘贴 Personal Access Token。",
        ));
    }
    let hint = if decrypt_failed {
        "Qoder 登录凭据解密失败：可能是客户端升级导致加密格式变化。"
    } else {
        "Qoder 登录凭据不完整。"
    };
    Err(AgError::user_action(format!(
        "{hint}请先重新登录 Qoder 客户端，或改用手动粘贴 Personal Access Token。"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_trae_derive_is_stable() {
        let key = [7u8; 32];
        let (k, iv) = trae_derive(&key).unwrap();
        assert_eq!(k.len(), 16);
        assert_eq!(iv.len(), 16);
        assert_ne!(k, iv);
        let (k2, iv2) = trae_derive(&key).unwrap();
        assert_eq!(k, k2);
        assert_eq!(iv, iv2);
    }

    #[test]
    fn test_trae_decrypt_rejects_garbage() {
        assert!(trae_decrypt_tc(b"not-a-trae-blob").is_none());
        let mut fake = vec![116u8, 99, 5, 16, 0, 0];
        fake.extend_from_slice(&[0u8; 32]);
        fake.extend_from_slice(&[0u8; 128]);
        assert!(trae_decrypt_tc(&fake).is_none());
    }

    #[test]
    fn test_chromium_v10_rejects_short() {
        let dir = std::env::temp_dir();
        assert!(decrypt_chromium_v10(b"v10short", &dir).is_none());
        assert!(decrypt_chromium_v10(b"v11abcdefghijklmnopqrstuvwxyz0123456789", &dir).is_none());
    }

    #[test]
    fn test_workbuddy_plain_info_rejected_when_encrypted() {
        let v: Value = serde_json::json!({
            "auth": { "accessToken": { "$wbEncrypted": 1, "envelope": "xx" } },
            "account": { "uid": "u1" }
        });
        assert!(workbuddy_from_plain_info(&v).is_none());
    }

    #[test]
    fn test_workbuddy_secret_json_parse() {
        let v: Value = serde_json::json!({
            "account": { "uid": "u1", "nickname": "小可子" },
            "auth": { "accessToken": "abc", "refreshToken": "def", "domain": "www.codebuddy.cn" }
        });
        let cred = workbuddy_from_secret_json(&v).unwrap();
        assert_eq!(cred.label, "小可子");
        assert_eq!(cred.credentials["region"], "cn");
        assert_eq!(cred.credentials["access_token"], "abc");
    }

    #[test]
    fn test_scan_unknown_platform() {
        assert!(scan_platform("nope").is_err());
    }
}
