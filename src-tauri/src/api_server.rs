//! 本地 HTTP API 服务
//!
//! 在 127.0.0.1 上提供只读为主的管理 REST API，供其他 AI 工具 / 脚本
//! 查询余额、推送流水记录。仅绑定回环地址，需 Bearer Token 鉴权。
//!
//! 端点（全部 JSON，前缀 /api/v1）：
//! - GET  ping                     存活检查
//! - GET  balances                 平台账号积分 + AI 工具条目余额汇总
//! - GET  entries                  AI 工具条目列表
//! - POST entries                  新建手动条目 {name, currency, initial_balance?, note?}
//! - POST entries/{id}/balance     手动设置余额 {balance, remark?}
//! - POST entries/{id}/transactions 记录流水 {tx_type: recharge|consume|adjust, amount, remark?}
//! - GET  entries/{id}/records     余额历史（?page=&page_size=）
//! - GET  entries/{id}/transactions 流水历史（?page=&page_size=）

use crate::error::AgResult;
use crate::models::*;
use crate::services::{logger, Services};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Response, Server};

pub const SET_API_PORT: &str = "api_server.port";
pub const DEFAULT_PORT: u16 = 17888;

pub struct ApiServerState {
    running: Mutex<Option<ServerHandle>>,
}

struct ServerHandle {
    shutdown: Arc<AtomicBool>,
    port: u16,
}

impl ApiServerState {
    pub fn new() -> Self {
        Self {
            running: Mutex::new(None),
        }
    }

    pub fn status(&self) -> Option<u16> {
        self.running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|h| h.port)
    }

    pub fn start(&self, svc: &Arc<Services>) -> AgResult<u16> {
        let mut guard = self.running.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(h) = guard.as_ref() {
            return Ok(h.port);
        }
        let port = svc
            .db
            .get_setting(SET_API_PORT)
            .and_then(|p| p.parse().ok())
            .unwrap_or(DEFAULT_PORT);
        let server = Server::http(SocketAddr::from(([127, 0, 0, 1], port)))
            .map_err(|e| crate::error::AgError::internal(format!("端口 {port} 绑定失败：{e}")))?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let handle = ServerHandle {
            shutdown: Arc::clone(&shutdown),
            port,
        };
        let svc_clone = Arc::clone(svc);
        let shutdown_thread = Arc::clone(&shutdown);
        std::thread::spawn(move || {
            server_loop(server, svc_clone, shutdown_thread);
        });
        *guard = Some(handle);
        logger::log_event(
            svc,
            "info",
            "api_server",
            &format!("本地 HTTP API 已启动：127.0.0.1:{port}"),
            None,
            None,
        );
        Ok(port)
    }

    pub fn stop(&self, svc: &Arc<Services>) -> AgResult<()> {
        if let Some(h) = self
            .running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            h.shutdown.store(true, Ordering::SeqCst);
            logger::log_event(svc, "info", "api_server", "本地 HTTP API 已停止", None, None);
        }
        Ok(())
    }
}

fn auth_ok(svc: &Services, req: &tiny_http::Request) -> bool {
    let expected = match svc.db.get_setting("api_server.token") {
        Some(t) if !t.is_empty() => t,
        _ => return false, // 未生成令牌时拒绝一切请求
    };
    let provided = req
        .headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case("authorization"))
        .and_then(|h| h.value.as_str().to_string().strip_prefix("Bearer ").map(String::from));
    provided.map(|p| p.trim() == expected).unwrap_or(false)
}

fn json_response(code: u16, body: &serde_json::Value) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body.to_string())
        .with_status_code(code)
        .with_header(
            Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap(),
        )
}

fn server_loop(server: Server, svc: Arc<Services>, shutdown: Arc<AtomicBool>) {
    // try_recv 非阻塞轮询，保证停机标志能被及时检查
    loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        match server.try_recv() {
            Ok(Some(request)) => {
                let svc = Arc::clone(&svc);
                handle_request(request, svc);
            }
            Ok(None) => {
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            Err(_) => {
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
        }
    }
}

fn handle_request(mut request: tiny_http::Request, svc: Arc<Services>) {
    let method = request.method().as_str().to_ascii_uppercase();
    let url = request.url().to_string();
    let path = url.split('?').next().unwrap_or("").to_string();
    let query = url.split('?').nth(1).unwrap_or("").to_string();

    // ping 免鉴权（仅存活检查，无数据）
    if method == "GET" && path == "/api/v1/ping" {
        let _ = request.respond(json_response(200, &serde_json::json!({"ok": true})));
        return;
    }

    if !auth_ok(&svc, &request) {
        let _ = request.respond(json_response(
            401,
            &serde_json::json!({"ok": false, "error": "unauthorized"}),
        ));
        return;
    }

    let outcome = route(&svc, &method, &path, &query, &mut request);
    match outcome {
        Ok((code, body)) => {
            let _ = request.respond(json_response(code, &body));
        }
        Err(e) => {
            let _ = request.respond(json_response(
                400,
                &serde_json::json!({"ok": false, "code": e.code.as_str(), "message": e.message}),
            ));
        }
    }
}

fn read_body_json(request: &mut tiny_http::Request) -> AgResult<serde_json::Value> {
    let mut body = String::new();
    request
        .as_reader()
        .read_to_string(&mut body)
        .map_err(|e| crate::error::AgError::internal(format!("读取请求体失败：{e}")))?;
    if body.trim().is_empty() {
        return Ok(serde_json::json!({}));
    }
    serde_json::from_str(&body).map_err(|e| {
        crate::error::AgError::validation(format!("请求体 JSON 无效：{e}"))
    })
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let mut it = pair.splitn(2, '=');
        if it.next()? == key {
            Some(it.next().unwrap_or("").to_string())
        } else {
            None
        }
    })
}

type RouteResult = AgResult<(u16, serde_json::Value)>;

fn route(
    svc: &Arc<Services>,
    method: &str,
    path: &str,
    query: &str,
    request: &mut tiny_http::Request,
) -> RouteResult {
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    // /api/v1/...
    if segs.len() < 3 || segs[0] != "api" || segs[1] != "v1" {
        return Ok((
            404,
            serde_json::json!({"ok": false, "error": "not found"}),
        ));
    }

    match (method, segs.len()) {
        // GET /api/v1/balances
        ("GET", 3) if segs[2] == "balances" => {
            let mut external = Vec::new();
            for (e, balance, updated) in svc.db.external_entries_with_balance()? {
                if !e.enabled {
                    continue;
                }
                external.push(serde_json::json!({
                    "entry_id": e.id,
                    "name": e.name,
                    "provider_id": e.provider_id,
                    "kind": e.kind,
                    "currency": e.currency,
                    "balance": balance,
                    "updated_at": updated,
                }));
            }
            // 平台账号积分（来源 credits 表，data_status = ok）
            let platforms: Vec<serde_json::Value> = (|| -> Option<Vec<serde_json::Value>> {
                let conn = svc.db.conn();
                let mut stmt = conn
                    .prepare(
                        "SELECT c.account_id, a.account_name, c.platform_id, c.available_credits, c.unit, c.updated_at
                         FROM credits c LEFT JOIN accounts a ON a.id = c.account_id
                         WHERE c.data_status = 'ok'",
                    )
                    .ok()?;
                let rows = stmt
                    .query_map([], |r| {
                        Ok(serde_json::json!({
                            "account_id": r.get::<_, String>(0)?,
                            "account_name": r.get::<_, Option<String>>(1)?,
                            "platform_id": r.get::<_, String>(2)?,
                            "available_credits": r.get::<_, Option<f64>>(3)?,
                            "unit": r.get::<_, String>(4)?,
                            "updated_at": r.get::<_, Option<String>>(5)?,
                        }))
                    })
                    .ok()?;
                Some(rows.flatten().collect())
            })()
            .unwrap_or_default();
            Ok((
                200,
                serde_json::json!({"ok": true, "platforms": platforms, "external": external}),
            ))
        }
        // GET /api/v1/entries
        ("GET", 3) if segs[2] == "entries" => {
            let mut out = Vec::new();
            for (e, balance, updated) in svc.db.external_entries_with_balance()? {
                out.push(serde_json::json!({
                    "entry_id": e.id,
                    "name": e.name,
                    "provider_id": e.provider_id,
                    "kind": e.kind,
                    "currency": e.currency,
                    "note": e.note,
                    "enabled": e.enabled,
                    "balance": balance,
                    "updated_at": updated,
                }));
            }
            Ok((200, serde_json::json!({"ok": true, "entries": out})))
        }
        // POST /api/v1/entries
        ("POST", 3) if segs[2] == "entries" => {
            let body = read_body_json(request)?;
            let name = body
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| crate::error::AgError::validation("缺少 name"))?;
            let currency = body
                .get("currency")
                .and_then(|v| v.as_str())
                .unwrap_or("CNY")
                .to_string();
            let now = now_rfc3339();
            let entry = ExternalEntry {
                id: uuid::Uuid::new_v4().to_string(),
                name: name.trim().to_string(),
                provider_id: None,
                kind: "manual".to_string(),
                currency,
                note: body.get("note").and_then(|v| v.as_str()).map(String::from),
                enabled: true,
                created_at: now.clone(),
                updated_at: now,
                avatar: None,
            };
            svc.db.insert_external_entry(&entry)?;
            if let Some(b) = body.get("initial_balance").and_then(|v| v.as_f64()) {
                svc.db.append_external_record(&ExternalBalanceRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    entry_id: entry.id.clone(),
                    balance: Some(b),
                    currency: entry.currency.clone(),
                    source: "manual_edit".to_string(),
                    remark: Some("初始余额（HTTP API）".to_string()),
                    recorded_at: now_rfc3339(),
                })?;
            }
            logger::log_event(
                svc,
                "info",
                "api_server",
                &format!("HTTP API 新建手动条目：{}", entry.name),
                None,
                Some(&entry.id),
            );
            Ok((
                200,
                serde_json::json!({"ok": true, "entry_id": entry.id}),
            ))
        }
        // /api/v1/entries/{id}/...
        (m, 5) if segs[2] == "entries" => {
            let entry_id = segs[3].to_string();
            let entry = svc
                .db
                .external_entry_by_id(&entry_id)?
                .ok_or_else(|| crate::error::AgError::not_found("条目不存在"))?;
            match (m, segs[4]) {
                ("POST", "balance") => {
                    let body = read_body_json(request)?;
                    let balance = body
                        .get("balance")
                        .and_then(|v| v.as_f64())
                        .ok_or_else(|| crate::error::AgError::validation("缺少 balance"))?;
                    svc.db.append_external_record(&ExternalBalanceRecord {
                        id: uuid::Uuid::new_v4().to_string(),
                        entry_id: entry.id.clone(),
                        balance: Some(balance),
                        currency: entry.currency.clone(),
                        source: "manual_edit".to_string(),
                        remark: body.get("remark").and_then(|v| v.as_str()).map(String::from),
                        recorded_at: now_rfc3339(),
                    })?;
                    Ok((200, serde_json::json!({"ok": true})))
                }
                ("POST", "transactions") => {
                    let body = read_body_json(request)?;
                    let tx_type = body
                        .get("tx_type")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| crate::error::AgError::validation("缺少 tx_type"))?;
                    if !matches!(tx_type, "recharge" | "consume" | "adjust") {
                        return Err(crate::error::AgError::validation(
                            "tx_type 仅允许 recharge / consume / adjust",
                        ));
                    }
                    let amount = body
                        .get("amount")
                        .and_then(|v| v.as_f64())
                        .ok_or_else(|| crate::error::AgError::validation("缺少 amount"))?;
                    let tx_type = tx_type.to_string();
                    let amount = if tx_type == "consume" { -amount } else { amount };
                    let latest = svc.db.latest_external_balance(&entry.id)?;
                    let balance_after = latest.map(|b| b + amount).or(Some(amount));
                    let now = now_rfc3339();
                    let tx = ExternalTransaction {
                        id: uuid::Uuid::new_v4().to_string(),
                        entry_id: entry.id.clone(),
                        tx_type,
                        amount,
                        currency: entry.currency.clone(),
                        balance_after,
                        remark: body.get("remark").and_then(|v| v.as_str()).map(String::from),
                        created_at: now.clone(),
                    };
                    svc.db.insert_external_transaction(&tx)?;
                    svc.db.append_external_record(&ExternalBalanceRecord {
                        id: uuid::Uuid::new_v4().to_string(),
                        entry_id: entry.id.clone(),
                        balance: balance_after,
                        currency: entry.currency.clone(),
                        source: "transaction".to_string(),
                        remark: tx.remark.clone(),
                        recorded_at: now,
                    })?;
                    Ok((200, serde_json::json!({"ok": true, "balance_after": balance_after})))
                }
                ("GET", "records") | ("GET", "transactions") => {
                    let page = query_param(query, "page")
                        .and_then(|p| p.parse().ok())
                        .unwrap_or(1i64)
                        .max(1);
                    let page_size = query_param(query, "page_size")
                        .and_then(|p| p.parse().ok())
                        .unwrap_or(30i64)
                        .clamp(1, 200);
                    if segs[4] == "records" {
                        let (items, total) =
                            svc.db.external_records(&entry.id, page, page_size)?;
                        Ok((200, serde_json::json!({"ok": true, "items": items, "total": total})))
                    } else {
                        let (items, total) =
                            svc.db.external_transactions(&entry.id, page, page_size)?;
                        Ok((200, serde_json::json!({"ok": true, "items": items, "total": total})))
                    }
                }
                _ => Ok((404, serde_json::json!({"ok": false, "error": "not found"}))),
            }
        }
        _ => Ok((404, serde_json::json!({"ok": false, "error": "not found"}))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_query_param() {
        assert_eq!(query_param("page=2&page_size=50", "page").as_deref(), Some("2"));
        assert_eq!(query_param("a=1", "b"), None);
    }
}
