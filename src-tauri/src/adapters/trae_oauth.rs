//! TRAE 网页 OAuth 登录 + 虚拟设备 + 设备证明续期
//!
//! 解决「换号即过期」：RefreshToken 是轮换链，桌面端后台轮换/登出会作废拷出的旧值。
//! 根治 = Token 归 AgkeHub 所有：每账号自造虚拟设备（ECDSA P-256 密钥对 + 16 位
//! device_id + machine_id），走官网网页 OAuth（PKCE + 127.0.0.1:17388 回调）登录，
//! 续期用新版 ExchangeToken 端点附设备证明（DeviceProof），不再依赖桌面端登录态。
//!
//! 协议来源（2026-09 抓包固化，勿按语义改写）：
//! - 开源社区 Trae-AutoCheckin：trae_sms_login.py（授权 URL / 回调 / AuthCode 兑换）、
//!   trae_checkin.py（DeviceProof ECDSA 签名 / 错误码 / 链式回写）
//! - trae-signin-gui：回调端口固定 17388、9074 自动换号、多账号串行
//!
//! 关键事实：
//! - AuthCode 兑换不需要设备私钥，只要公钥（DeviceInfo.DevicePublicKey）
//! - 回调端口必须固定 17388（官网靠探测该端口判断「客户端在线」），
//!   被 TRAE 桌面端占用时需先退出桌面端
//! - DeviceProof 签名 canonical = "POST\n{path}\n{ClientID}\n{RefreshToken}\n{ts}\n{nonce}"
//!   → SHA-256 → ECDSA P-256（low-s 归一化）→ DER → Base64
//! - 兑换/续期遇 10101/20403 换下一组 ClientID（TRAE 谱系 → SOLO 谱系）

use crate::adapters::trae::{trae_api_lock, IDE_VERSION};
use crate::error::{AgError, AgResult, ErrorCode};
use crate::models::{AuthStatus, TokenBundle};
use crate::services::{http, logger, Services};
use base64::Engine;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 授权页（国内站，国内版客户端同源）
pub const AUTHORIZE_BASE: &str = "https://www.trae.cn";
/// 兑换/续期端点 host（回调未回传 host 时的兜底）
const ACCOUNT_BASE: &str = "https://api.trae.cn";
const EXCHANGE_PROOF_PATH: &str = "/trae/api/v3/oauth/ExchangeToken";
/// 回调端口固定 17388（官网探测该端口判断客户端在线，不可换）
pub const CALLBACK_PORT: u16 = 17388;
const CALLBACK_PATH: &str = "/authorize";
const APP_VERSION: &str = "3.3.100";
const PLUGIN_VERSION: &str = "2.3.83560";
const CLIENT_ID_TRAE: &str = "ono9krqynydwx5";
/// ClientID 候选（按序尝试）：TRAE 谱系 → SOLO 谱系；仅 10101/20403 换下一组
const CLIENT_ID_CANDIDATES: [(&str, &str); 3] = [
    (CLIENT_ID_TRAE, "IDE_PC"),
    ("en1oxy7wnw8j9n", "IDE_PC"),
    ("en1oxy7wnw8j9n", "SOLO_PC"),
];
const LOGIN_TIMEOUT_SECS: u64 = 300;
/// 回调里出现任一参数 ⇒ 是真回调；一个都没有 ⇒ 只是官网的在线探测
const CRED_MARKERS: [&str; 6] = [
    "authCodeInfo",
    "code",
    "accessToken",
    "access_token",
    "refreshToken",
    "refresh_token",
];
const ACCESS_TOKEN_KEYS: [&str; 6] =
    ["Token", "AccessToken", "access_token", "token", "Jwt", "JWT"];
const REFRESH_TOKEN_KEYS: [&str; 3] = ["RefreshToken", "refresh_token", "refreshToken"];

// ══════════════════ 虚拟设备 ══════════════════

/// 每账号一个虚拟设备：ECDSA P-256 密钥对 + 16 位数字 device_id + 32 hex machine_id。
/// 私钥随 TokenBundle 存入系统凭证库（extra.device_key_pem），续期签名时取用。
pub struct VirtualDevice {
    pub device_id: String,
    pub machine_id: String,
    signing: SigningKey,
    public_pem: String,
}

impl VirtualDevice {
    pub fn generate() -> AgResult<Self> {
        use rand::RngCore;
        let mut rng = rand::rngs::OsRng;
        // 16 位数字设备号（首位非 0），形态对齐 TRAE 客户端 device_id
        let mut b = [0u8; 16];
        rng.fill_bytes(&mut b);
        let mut device_id: String =
            b.iter().map(|x| char::from(b'0' + (x % 10))).collect();
        if device_id.starts_with('0') {
            device_id.replace_range(0..1, "1");
        }
        // 32 hex machine_id
        let mut m = [0u8; 16];
        rng.fill_bytes(&mut m);
        let machine_id: String = m.iter().map(|x| format!("{x:02x}")).collect();

        let signing = SigningKey::random(&mut rng);
        let public_pem = signing
            .verifying_key()
            .to_public_key_pem(LineEnding::LF)
            .map_err(|e| AgError::new(ErrorCode::Internal, format!("生成设备公钥失败：{e}")))?;
        Ok(Self { device_id, machine_id, signing, public_pem })
    }

    /// 从已保存的 TokenBundle 恢复虚拟设备（私钥 PEM + 设备号齐全才可用）
    pub fn from_bundle(bundle: &TokenBundle) -> Option<Self> {
        let pem = bundle.extra_str("device_key_pem")?;
        let signing = SigningKey::from_pkcs8_pem(pem.trim()).ok()?;
        let device_id = bundle.extra_str("device_id")?;
        let machine_id = bundle
            .extra_str("machine_id")
            .unwrap_or_else(|| machine_id_fallback(&device_id));
        let public_pem = bundle
            .extra_str("device_pub_pem")
            .unwrap_or_else(|| {
                signing
                    .verifying_key()
                    .to_public_key_pem(LineEnding::LF)
                    .unwrap_or_default()
            });
        Some(Self { device_id, machine_id, signing, public_pem })
    }

    /// 把设备身份写入凭据扩展字段（随 TokenBundle 加密保存）
    pub fn write_extras(&self, bundle: &mut TokenBundle) {
        bundle.set_extra("device_id", self.device_id.clone());
        bundle.set_extra("machine_id", self.machine_id.clone());
        bundle.set_extra("device_pub_pem", self.public_pem.clone());
        bundle.set_extra(
            "device_key_pem",
            self.signing
                .to_pkcs8_pem(LineEnding::LF)
                .map(|d| d.to_string())
                .unwrap_or_default(),
        );
        bundle.set_extra("web_login", "1");
    }

    /// 兑换/续期请求体里的 DeviceInfo
    fn device_info_json(&self, platform_code: &str) -> Value {
        let host = hostname();
        json!({
            "DeviceID": self.device_id,
            "MachineID": self.machine_id,
            "PlatformCode": platform_code,
            "DeviceType": "PC",
            "DeviceName": host,
            "DeviceModel": "",
            "ClientVersion": IDE_VERSION,
            "DevicePublicKey": self.public_pem,
            "DeviceBrand": "",
            "DeviceCPU": "",
            "OSInfo": "Windows",
            "OSVersion": "10",
        })
    }

    /// 生成设备证明 DeviceProof（新版续期必需，缺了报 20405）。
    /// canonical = "POST\n{path}\n{ClientID}\n{RefreshToken}\n{ts}\n{nonce}"
    /// → SHA-256 → ECDSA P-256（low-s）→ DER → Base64
    fn sign_proof(&self, client_id: &str, refresh_token: &str) -> AgResult<Value> {
        let ts = chrono::Utc::now().timestamp().to_string();
        let nonce = random_hex(16);
        let canonical = format!(
            "POST\n{EXCHANGE_PROOF_PATH}\n{client_id}\n{refresh_token}\n{ts}\n{nonce}"
        );
        let sig: Signature = self.signing.sign(canonical.as_bytes());
        let der = sig_to_der_low_s(&sig);
        let signature = base64::engine::general_purpose::STANDARD.encode(der);
        Ok(json!({ "Timestamp": ts, "Nonce": nonce, "Signature": signature }))
    }
}

fn machine_id_fallback(device_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("trae-oauth-machine:{device_id}"));
    let out = hasher.finalize();
    out.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "AgkeHub".to_string())
}

fn random_hex(n_bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; n_bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

// ══════════════════ ECDSA low-s + DER（无第三方 DER 依赖的自包含实现） ══════════════════

/// secp256r1 群阶 N
const N_BYTES: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x51,
];

/// N - s（大端逐字节减法；s 恒 < N）
fn n_minus(s: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let mut borrow = 0i32;
    for i in (0..32).rev() {
        let d = N_BYTES[i] as i32 - s[i] as i32 - borrow;
        if d < 0 {
            out[i] = (d + 256) as u8;
            borrow = 1;
        } else {
            out[i] = d as u8;
            borrow = 0;
        }
    }
    out
}

/// 签名 → low-s 归一化 → DER SEQUENCE(r,s)
fn sig_to_der_low_s(sig: &Signature) -> Vec<u8> {
    let r: [u8; 32] = sig.r().to_bytes().into();
    let s: [u8; 32] = sig.s().to_bytes().into();
    // s > N/2 ⟺ s > N - s（同为规范大端编码，字典序即数值序）
    let s_final = if s.as_slice() > n_minus(&s).as_slice() {
        n_minus(&s)
    } else {
        s
    };
    let mut out = vec![0x30u8, 0];
    out.extend(der_integer(&r));
    out.extend(der_integer(&s_final));
    out[1] = (out.len() - 2) as u8;
    out
}

fn der_integer(bytes: &[u8; 32]) -> Vec<u8> {
    let mut v: Vec<u8> = bytes.iter().skip_while(|&&b| b == 0).cloned().collect();
    if v.is_empty() {
        v.push(0);
    }
    if v[0] & 0x80 != 0 {
        v.insert(0, 0);
    }
    let mut out = vec![0x02u8, v.len() as u8];
    out.extend(v);
    out
}

// ══════════════════ PKCE / 授权 URL ══════════════════

/// 一次网页登录的全部上下文：authorize() 同步生成，任务里只等回调 + 兑换
pub struct WebLogin {
    pub device: VirtualDevice,
    pub verifier: String,
    pub auth_url: String,
    pub trace_id: String,
}

impl WebLogin {
    pub fn start() -> AgResult<Self> {
        let device = VirtualDevice::generate()?;
        let verifier = random_hex(32);
        let mut hasher = Sha256::new();
        hasher.update(verifier.as_bytes());
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(hasher.finalize());
        let trace_id = uuid::Uuid::new_v4().to_string();
        let callback = format!("http://127.0.0.1:{CALLBACK_PORT}{CALLBACK_PATH}");
        let params = [
            ("login_version", "1"),
            ("auth_from", "trae"),
            ("login_channel", "native_ide"),
            ("plugin_version", PLUGIN_VERSION),
            ("auth_type", "local"),
            ("client_id", CLIENT_ID_TRAE),
            ("redirect", "0"),
            ("login_trace_id", trace_id.as_str()),
            ("auth_callback_url", callback.as_str()),
            ("machine_id", device.machine_id.as_str()),
            ("device_id", device.device_id.as_str()),
            ("x_device_id", device.device_id.as_str()),
            ("x_machine_id", device.machine_id.as_str()),
            ("x_device_brand", ""),
            ("x_device_type", "Windows"),
            ("x_os_version", "10"),
            ("x_env", ""),
            ("x_app_version", APP_VERSION),
            ("x_app_type", "stable"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("channel_name", "common"),
        ];
        let query: Vec<String> = params
            .iter()
            .map(|(k, v)| format!("{k}={}", encode_component(v)))
            .collect();
        Ok(Self {
            device,
            verifier,
            auth_url: format!("{AUTHORIZE_BASE}/authorization?{}", query.join("&")),
            trace_id,
        })
    }
}

/// RFC3986 unreserved 之外的字符全部百分号编码
fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ══════════════════ 本地回调服务 ══════════════════

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                if let (Some(h), Some(l)) = (hi, lo) {
                    out.push(((h << 4) | l) as u8);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 回调查询串解析：先按 & 切分（原串），再对每段反复解码（≤3 次），最后切 =。
/// 官方对 auth_callback_url 的值会二次编码，反复解码才能还原 authCodeInfo JSON。
fn parse_query(raw: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let mut s = pair.to_string();
        for _ in 0..3 {
            let n = percent_decode(&s);
            if n == s {
                break;
            }
            s = n;
        }
        match s.split_once('=') {
            Some((k, v)) => {
                out.insert(k.to_string(), v.to_string());
            }
            None => {
                out.insert(s.clone(), String::new());
            }
        }
    }
    out
}

/// 在 127.0.0.1:17388 等官网回调，返回带凭据标记的回调参数。
/// 无凭据标记的请求（官网在线探测）回 200 后继续等待。
async fn wait_callback(timeout: Duration) -> AgResult<HashMap<String, String>> {
    let server = tiny_http::Server::http(("127.0.0.1", CALLBACK_PORT)).map_err(|e| {
        AgError::user_action(format!(
            "本地回调端口 {CALLBACK_PORT} 被占用，无法接收登录回调（{e}）。\
             TRAE 桌面端正在运行时会占用该端口，请先退出 TRAE 桌面端再重试"
        ))
    })?;
    let (tx, rx) = std::sync::mpsc::channel::<HashMap<String, String>>();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_listener = stop.clone();
    std::thread::spawn(move || {
        loop {
            match server.recv() {
                Ok(req) => {
                    let url = req.url().to_string();
                    let query = url.split_once('?').map(|(_, q)| q).unwrap_or("");
                    let params = parse_query(query);
                    let is_cred = CRED_MARKERS.iter().any(|k| params.contains_key(*k));
                    let html = if is_cred {
                        "<html><body style=\"font-family:sans-serif\"><h3>&#10003; AgkeHub 登录成功</h3><p>请返回应用，本页面可以关闭。</p></body></html>"
                    } else {
                        ""
                    };
                    let resp = tiny_http::Response::from_string(html)
                        .with_status_code(200)
                        .with_header(
                            tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                                .unwrap(),
                        );
                    let _ = req.respond(resp);
                    if is_cred {
                        let _ = tx.send(params);
                        break;
                    }
                    if stop_listener.load(Ordering::Relaxed) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let stop_recv = stop.clone();
    let recv = tokio::task::spawn_blocking(move || {
        // 阻塞等回调（带超时）；结束后自连一次解掉阻塞在 recv 的监听线程
        let result = rx.recv_timeout(timeout).ok();
        stop_recv.store(true, Ordering::Relaxed);
        if let Ok(mut s) =
            std::net::TcpStream::connect(("127.0.0.1", CALLBACK_PORT))
        {
            use std::io::Write;
            let _ = s.write_all(
                b"GET /__agkehub_shutdown HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            );
            let _ = s.flush();
        }
        result
    });
    let deadline = Instant::now() + timeout + Duration::from_secs(3);
    match tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), recv).await {
        Ok(Ok(Some(params))) => Ok(params),
        Ok(Ok(None)) | Ok(Err(_)) => Err(AgError::user_action(format!(
            "网页登录超时：{LOGIN_TIMEOUT_SECS} 秒内未收到回调，请重试"
        ))),
        Err(_) => Err(AgError::user_action(format!(
            "网页登录超时：{LOGIN_TIMEOUT_SECS} 秒内未收到回调，请重试"
        ))),
    }
}

// ══════════════════ 回调解析 ══════════════════

struct CallbackInfo {
    auth_code: String,
    access_token: String,
    refresh_token: String,
    host: String,
    uid: String,
    nickname: String,
}

fn param_of(params: &HashMap<String, String>, keys: &[&str]) -> String {
    for k in keys {
        if let Some(v) = params.get(*k) {
            let v = v.trim().trim_matches('"').trim();
            if !v.is_empty() {
                return v.to_string();
            }
        }
    }
    String::new()
}

fn parse_callback_params(params: &HashMap<String, String>) -> AgResult<CallbackInfo> {
    let mut info = CallbackInfo {
        auth_code: String::new(),
        access_token: String::new(),
        refresh_token: String::new(),
        host: param_of(params, &["host"]),
        uid: String::new(),
        nickname: String::new(),
    };
    if let Some(raw) = params.get("authCodeInfo").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let data: Value = serde_json::from_str(raw)
            .map_err(|e| AgError::user_action(format!("回调 authCodeInfo 格式异常：{e}")))?;
        if let Some(ac) = data.get("AuthCode").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            info.auth_code = ac.to_string();
        }
    }
    if info.auth_code.is_empty() {
        info.auth_code = param_of(params, &["code"]);
    }
    info.refresh_token = param_of(params, &REFRESH_TOKEN_KEYS);
    info.access_token = param_of(params, &ACCESS_TOKEN_KEYS);

    // 用户信息：userInfo JSON（UserID/ScreenName 等）或独立参数
    let raw_ui = param_of(params, &["userInfo", "user_info", "UserInfo"]);
    if !raw_ui.is_empty() {
        if let Ok(ui) = serde_json::from_str::<Value>(&raw_ui) {
            info.uid = ["UserID", "userId", "uid"]
                .iter()
                .find_map(|k| ui.get(*k).and_then(|v| v.as_str()).map(String::from))
                .unwrap_or_default();
            info.nickname = ["ScreenName", "NickName", "nickname", "nickName", "name", "userName", "email"]
                .iter()
                .find_map(|k| ui.get(*k).and_then(|v| v.as_str()).map(String::from))
                .unwrap_or_default();
        }
    }
    if info.uid.is_empty() {
        info.uid = param_of(params, &["UserID", "userId", "user_id"]);
    }
    if info.nickname.is_empty() {
        info.nickname = param_of(params, &["userName", "user_name", "nickname"]);
    }
    Ok(info)
}

// ══════════════════ Token 兑换 ══════════════════

/// 从兑换响应提取 token 对（兼容顶层 / Result 嵌套 / data 嵌套）
fn extract_tokens(v: &Value) -> Option<(String, Option<String>)> {
    let containers = [v.get("Result").filter(|x| x.is_object()), Some(v), v.get("data").filter(|x| x.is_object())];
    for c in containers.into_iter().flatten() {
        let access = ACCESS_TOKEN_KEYS
            .iter()
            .find_map(|k| c.get(*k).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(String::from));
        if let Some(a) = access {
            let refresh = REFRESH_TOKEN_KEYS
                .iter()
                .find_map(|k| c.get(*k).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(String::from));
            return Some((a, refresh));
        }
    }
    None
}

fn response_message(v: &Value) -> String {
    let candidates = [
        v.get("Message"),
        v.get("message"),
        v.get("msg"),
        v.get("Result").and_then(|r| r.get("Message")),
        v.get("Result").and_then(|r| r.get("message")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find_map(|m| m.as_str().map(String::from))
        .unwrap_or_default()
}

fn body_code(v: &Value) -> i64 {
    let candidates = [
        v.get("code"),
        v.get("Code"),
        v.get("Result").and_then(|r| r.get("code")),
        v.get("Result").and_then(|r| r.get("Code")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find_map(|c| c.as_i64())
        .unwrap_or(0)
}

fn exchange_headers() -> Vec<(String, String)> {
    vec![
        ("User-Agent".to_string(), format!("Trae/{IDE_VERSION}")),
        ("Accept".to_string(), "application/json".to_string()),
        ("x-cloudide-token".to_string(), String::new()),
    ]
}

/// AuthCode 兑换 Token（新版端点；不需要设备私钥，只要公钥）
async fn exchange_auth_code(
    svc: &Arc<Services>,
    login: &WebLogin,
    auth_code: &str,
) -> AgResult<(String, String)> {
    let url = format!("{ACCOUNT_BASE}{EXCHANGE_PROOF_PATH}");
    let body = json!({
        "ClientID": CLIENT_ID_TRAE,
        "AuthCode": auth_code,
        "CodeVerifier": login.verifier,
        "DeviceInfo": login.device.device_info_json("IDE_PC"),
        "IDEVersion": IDE_VERSION,
    });
    let headers = exchange_headers();
    let _guard = trae_api_lock().lock().await;
    let (resp, status) = http::post_json_raw(svc, &url, &headers, &body, "trae").await?;
    if !status.is_success() {
        return Err(AgError::new(
            ErrorCode::PlatformError,
            format!("TRAE AuthCode 兑换失败（HTTP {status}）：{}", response_message(&resp)),
        )
        .with_platform("trae"));
    }
    let code = body_code(&resp);
    if code != 0 && code != 200 {
        return Err(AgError::user_action(format!(
            "TRAE 网页登录兑换失败（{code}）：{}",
            response_message(&resp)
        ))
        .with_platform("trae"));
    }
    extract_tokens(&resp)
        .map(|(a, r)| (a, r.unwrap_or_default()))
        .ok_or_else(|| {
            AgError::new(ErrorCode::InvalidResponse, "兑换响应缺少 Token/RefreshToken")
                .with_platform("trae")
        })
}

/// 设备证明续期：新版 ExchangeToken 端点（缺证明报 20405）。
/// 10101（与客户端不匹配）/20403（设备与 token 不匹配）时换下一组 ClientID。
pub async fn exchange_with_proof(
    svc: &Arc<Services>,
    refresh_token: &str,
    device: &VirtualDevice,
) -> AgResult<(String, String)> {
    let url = format!("{ACCOUNT_BASE}{EXCHANGE_PROOF_PATH}");
    let headers = exchange_headers();
    let mut last_err: Option<AgError> = None;
    for (cid, platform) in CLIENT_ID_CANDIDATES {
        let proof = device.sign_proof(cid, refresh_token)?;
        let body = json!({
            "ClientID": cid,
            "ClientSecret": "",
            "RefreshToken": refresh_token,
            "DeviceInfo": device.device_info_json(platform),
            "DeviceProof": proof,
            "IDEVersion": IDE_VERSION,
        });
        let _guard = trae_api_lock().lock().await;
        let (resp, status) = http::post_json_raw(svc, &url, &headers, &body, "trae").await?;
        if !status.is_success() {
            return Err(AgError::new(
                ErrorCode::PlatformError,
                format!("TRAE 续期失败（HTTP {status}）：{}", response_message(&resp)),
            )
            .with_platform("trae"));
        }
        let code = body_code(&resp);
        if code == 10101 || code == 20403 {
            last_err = Some(AgError::new(
                ErrorCode::AuthExpired,
                format!("TRAE 续期被拒（{code}）：{}，已尝试下一组 ClientID", response_message(&resp)),
            )
            .with_platform("trae"));
            continue;
        }
        if code != 0 && code != 200 {
            // 20101 = refreshToken 失效；20405 = 缺设备证明；9074 = 设备号不被接受
            return Err(AgError::user_action(format!(
                "TRAE Token 续期失败（{code}）：{}",
                response_message(&resp)
            ))
            .with_platform("trae"));
        }
        let (access, refresh) = extract_tokens(&resp).ok_or_else(|| {
            AgError::new(ErrorCode::InvalidResponse, "续期响应缺少 Token/RefreshToken")
                .with_platform("trae")
        })?;
        return Ok((access, refresh.unwrap_or_else(|| refresh_token.to_string())));
    }
    Err(last_err.unwrap_or_else(|| {
        AgError::new(ErrorCode::AuthExpired, "TRAE Token 续期失败：所有 ClientID 候选均被拒绝")
            .with_platform("trae")
    }))
}

// ══════════════════ 网页登录任务 ══════════════════

/// 网页登录后台任务：等回调 → 解析 → 兑换 → 落库 → 更新账号 → 发事件
pub async fn web_login_task(
    svc: Arc<Services>,
    account_id: String,
    login: WebLogin,
) -> AgResult<Value> {
    logger::log_event(
        &svc,
        "info",
        "auth",
        "TRAE 网页登录已启动，等待浏览器回调（端口 17388，5 分钟内有效）",
        Some("trae"),
        Some(&account_id),
    );
    let params = wait_callback(Duration::from_secs(LOGIN_TIMEOUT_SECS)).await?;
    let info = parse_callback_params(&params)?;

    let (mut bundle, nickname) =
        if !info.access_token.is_empty() && !info.refresh_token.is_empty() {
            // 回调直接带回 Token（官网部分形态）
            (
                TokenBundle::new(info.access_token.clone())
                    .with_refresh(info.refresh_token.clone()),
                info.nickname.clone(),
            )
        } else if !info.auth_code.is_empty() {
            let (access, refresh) = exchange_auth_code(&svc, &login, &info.auth_code).await?;
            (TokenBundle::new(access).with_refresh(refresh), info.nickname.clone())
        } else {
            return Err(AgError::user_action(
                "回调缺少 AuthCode/Token，网页登录未完成",
            )
            .with_platform("trae")
            .with_account(&account_id));
        };

    // 虚拟设备身份随凭据保存：续期走设备证明，不再依赖桌面端
    login.device.write_extras(&mut bundle);
    if bundle.open_id.is_none() && !info.uid.is_empty() {
        bundle.open_id = Some(info.uid.clone());
    }
    // 桌面端导入的账号可能已有 user_id；JWT 声明兜底
    if bundle.open_id.is_none() {
        if let Some(uid) = super::trae::jwt_user_id(&bundle.access_token) {
            bundle.open_id = Some(uid);
        }
    }

    svc.creds.save_token(&account_id, &bundle)?;

    // 更新账号状态与资料（与 WorkBuddy 扫码轮询一致）
    if let Ok(Some(mut acc)) = svc.db.account_by_id(&account_id) {
        acc.auth_status = AuthStatus::Authorized;
        acc.last_verified_at = Some(crate::models::now_rfc3339());
        if !nickname.is_empty() && acc.nickname.is_none() {
            acc.nickname = Some(nickname.clone());
        }
        if acc.platform_account_id.is_none() && !info.uid.is_empty() {
            acc.platform_account_id = Some(info.uid.clone());
        }
        acc.updated_at = crate::models::now_rfc3339();
        let _ = svc.db.update_account(&acc);
    }
    svc.emit(
        "auth://completed",
        &json!({
            "account_id": account_id,
            "platform_id": "trae",
            "ok": true,
            "nickname": if nickname.is_empty() { None } else { Some(nickname) },
        }),
    );
    logger::log_event(
        &svc,
        "info",
        "auth",
        "TRAE 网页登录成功（虚拟设备已注册，Token 归 AgkeHub 所有，可自动续期保活）",
        Some("trae"),
        Some(&account_id),
    );
    Ok(json!({ "account_id": account_id, "status": "authorized" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_percent_and_query_parse() {
        assert_eq!(percent_decode("a%20b+c"), "a b c");
        // 二次编码的 JSON
        let once = percent_decode("%7B%22AuthCode%22%3A%22abc%22%7D");
        assert_eq!(once, "{\"AuthCode\":\"abc\"}");
        let q = "authCodeInfo=%7B%22AuthCode%22%3A%22x%252Fy%22%7D&code=1";
        let m = parse_query(q);
        let raw = m.get("authCodeInfo").unwrap();
        let v: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(v["AuthCode"], "x/y");
    }

    #[test]
    fn test_pkce_pair() {
        let login = WebLogin::start().unwrap();
        assert_eq!(login.verifier.len(), 64);
        assert!(login.verifier.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(!login.auth_url.contains("verifier"));
        assert!(login.auth_url.contains("code_challenge_method=S256"));
        assert!(login.auth_url.contains("client_id=ono9krqynydwx5"));
        assert!(login
            .auth_url
            .contains(&format!("auth_callback_url=http%3A%2F%2F127.0.0.1%3A{CALLBACK_PORT}%2Fauthorize")));
    }

    #[test]
    fn test_device_roundtrip_and_proof() {
        let dev = VirtualDevice::generate().unwrap();
        assert_eq!(dev.device_id.len(), 16);
        assert!(dev.device_id.chars().all(|c| c.is_ascii_digit()));
        assert!(!dev.device_id.starts_with('0'));
        assert_eq!(dev.machine_id.len(), 32);

        let mut bundle = TokenBundle::new("t").with_refresh("r");
        dev.write_extras(&mut bundle);
        let restored = VirtualDevice::from_bundle(&bundle).expect("恢复失败");
        assert_eq!(restored.device_id, dev.device_id);
        assert_eq!(restored.machine_id, dev.machine_id);

        let proof = restored.sign_proof(CLIENT_ID_TRAE, "refresh-token-value").unwrap();
        assert!(!proof["Timestamp"].as_str().unwrap().is_empty());
        assert_eq!(proof["Nonce"].as_str().unwrap().len(), 32);
        let sig_b64 = proof["Signature"].as_str().unwrap();
        let der = base64::engine::general_purpose::STANDARD
            .decode(sig_b64)
            .expect("signature base64");
        // DER 结构：SEQUENCE + 两个 INTEGER
        assert_eq!(der[0], 0x30);
        let mut i = 2;
        assert_eq!(der[i], 0x02);
        let rlen = der[i + 1] as usize;
        i += 2 + rlen;
        assert_eq!(der[i], 0x02);
        let slen = der[i + 1] as usize;
        assert_eq!(i + 2 + slen, der.len());
    }

    #[test]
    fn test_low_s_der_deterministic() {
        // 固定私钥：RFC6979 确定性签名结果稳定
        let key_bytes: [u8; 32] = sha2::Sha256::digest(b"agkehub-test-key").into();
        let signing = SigningKey::from_slice(&key_bytes).unwrap();
        let sig: Signature = signing.sign(b"POST\n/trae/api/v3/oauth/ExchangeToken\n(cid)\n(rt)\n1\nn");
        let der = sig_to_der_low_s(&sig);
        assert!(der.len() >= 8);
        // 再次签名同消息应得到相同 DER（确定性）且 low-s 已归一
        let sig2: Signature = signing.sign(b"POST\n/trae/api/v3/oauth/ExchangeToken\n(cid)\n(rt)\n1\nn");
        assert_eq!(der, sig_to_der_low_s(&sig2));
    }

    #[test]
    fn test_extract_tokens_shapes() {
        let flat = json!({"Token": "a", "RefreshToken": "r"});
        assert_eq!(extract_tokens(&flat).unwrap().0, "a");
        let nested = json!({"code": 0, "Result": {"Token": "b", "RefreshToken": "r2"}});
        assert_eq!(extract_tokens(&nested).unwrap().0, "b");
        let none = json!({"code": 20101, "Message": "invalid"});
        assert!(extract_tokens(&none).is_none());
    }
}
