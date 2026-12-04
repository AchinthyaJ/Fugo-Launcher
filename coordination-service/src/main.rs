use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

const MAX_BODY_BYTES: usize = 32 * 1024;
const MAX_ACTIVE_SESSIONS: usize = 10_000;
const DEFAULT_TTL_SECS: i64 = 1800;
const MIN_TTL_SECS: i64 = 60;
const MAX_TTL_SECS: i64 = 7200;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Candidate {
    pub kind: String,
    pub addr: String,
    pub priority: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateSessionRequest {
    pub server_name: String,
    pub backend: String,
    pub engine: String,
    pub game_version: String,
    #[serde(default = "default_true")]
    pub online_mode: bool,
    #[serde(default)]
    pub requires_approval: bool,
    pub ttl_seconds: Option<i64>,
    #[serde(default)]
    pub max_players: Option<u32>,
    #[serde(default)]
    pub shared_players: Vec<String>,
    #[serde(default)]
    pub share_all: bool,
    #[serde(default)]
    pub candidates: Vec<Candidate>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinRequest {
    pub request_id: String,
    pub username: String,
    pub p2p_udp_candidate: Option<String>,
    pub status: String, // "pending" | "approved" | "denied"
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug)]
struct SessionRecord {
    code: String,
    host_token: String,
    server_name: String,
    backend: String,
    engine: String,
    game_version: String,
    online_mode: bool,
    requires_approval: bool,
    candidates: Vec<Candidate>,
    player_count: u32,
    max_players: u32,
    shared_players: Vec<String>,
    share_all: bool,
    expires_at: DateTime<Utc>,
    join_requests: Vec<JoinRequest>,
}

#[derive(Clone, Debug)]
struct RateBucket {
    window_start: DateTime<Utc>,
    count: u32,
    failed_lookups: u32,
}

pub struct CoordState {
    sessions: HashMap<String, SessionRecord>,
    rates: HashMap<IpAddr, RateBucket>,
}

impl CoordState {
    pub fn new() -> Self {
        Self {
            sessions: HashMap::new(),
            rates: HashMap::new(),
        }
    }

    fn purge_expired(&mut self, now: DateTime<Utc>) {
        self.sessions.retain(|_, s| s.expires_at > now);
        self.rates
            .retain(|_, b| (now - b.window_start) < Duration::minutes(5));
    }

    fn check_rate(&mut self, ip: IpAddr, now: DateTime<Utc>, limit: u32) -> bool {
        let bucket = self.rates.entry(ip).or_insert(RateBucket {
            window_start: now,
            count: 0,
            failed_lookups: 0,
        });
        if (now - bucket.window_start) >= Duration::seconds(60) {
            bucket.window_start = now;
            bucket.count = 0;
            bucket.failed_lookups = 0;
        }
        if bucket.failed_lookups >= 15 || bucket.count >= limit {
            return false;
        }
        bucket.count += 1;
        true
    }

    fn record_failed_lookup(&mut self, ip: IpAddr) {
        if let Some(b) = self.rates.get_mut(&ip) {
            b.failed_lookups += 1;
        }
    }

    fn next_unique_code(&self) -> Option<String> {
        for _ in 0..64 {
            let bytes = uuid::Uuid::new_v4();
            let raw = u32::from_le_bytes(bytes.as_bytes()[0..4].try_into().unwrap());
            let code = format!("{:06}", raw % 1_000_000);
            if !self.sessions.contains_key(&code) {
                return Some(code);
            }
        }
        None
    }
}

pub fn normalize_code(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 6 {
        Some(digits)
    } else {
        None
    }
}

pub fn format_code(code: &str) -> String {
    if code.len() == 6 {
        format!("{}-{}", &code[..3], &code[3..])
    } else {
        code.to_string()
    }
}

#[derive(Deserialize)]
struct HeartbeatRequest {
    candidates: Option<Vec<Candidate>>,
    shared_players: Option<Vec<String>>,
    share_all: Option<bool>,
    player_count: Option<u32>,
    max_players: Option<u32>,
    ttl_seconds: Option<i64>,
}

#[derive(Deserialize)]
struct SubmitJoinRequest {
    username: String,
    p2p_udp_candidate: Option<String>,
}

#[derive(Deserialize)]
struct ApproveRequest {
    request_id: String,
    approved: bool,
}

pub async fn handle_request(
    state: Arc<Mutex<CoordState>>,
    peer_ip: IpAddr,
    method: &str,
    path: &str,
    auth_header: Option<&str>,
    body: &[u8],
) -> (u16, String) {
    let now = Utc::now();
    let (path, query_str) = path.split_once('?').unwrap_or((path, ""));
    let segments: Vec<&str> = path.trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();

    if method == "GET" && segments == ["health"] {
        let mut st = state.lock().await;
        st.purge_expired(now);
        return (
            200,
            serde_json::json!({ "ok": true, "active_sessions": st.sessions.len() }).to_string(),
        );
    }

    if method == "GET" && segments == ["v1", "sessions"] {
        let mut st = state.lock().await;
        st.purge_expired(now);
        if !st.check_rate(peer_ip, now, 30) {
            return (429, error_json("Rate limit exceeded. Wait a moment."));
        }
        let requested_player = query_str
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .find(|(k, _)| *k == "player")
            .map(|(_, v)| v.replace("%20", " ").trim().to_string())
            .filter(|s| !s.is_empty());

        let sessions: Vec<serde_json::Value> = st
            .sessions
            .values()
            .filter(|sess| {
                if sess.share_all {
                    return true;
                }
                if let Some(p) = &requested_player {
                    return sess
                        .shared_players
                        .iter()
                        .any(|allowed| allowed.eq_ignore_ascii_case(p));
                }
                false
            })
            .map(|sess| {
                let public_cand = ["tunneler", "upnp_ipv4", "natpmp_ipv4", "ipv6_direct"]
                    .into_iter()
                    .find_map(|k| sess.candidates.iter().find(|c| c.kind == k).map(|c| (k, c.addr.clone())));
                let lan_ip = sess
                    .candidates
                    .iter()
                    .find(|c| c.kind == "lan_ipv4")
                    .map(|c| c.addr.clone());
                let (method_label, public_ip) = match public_cand {
                    Some(("tunneler", addr)) => ("Tunneler", Some(addr)),
                    Some(("upnp_ipv4", addr)) => ("UPnP", Some(addr)),
                    Some(("natpmp_ipv4", addr)) => ("NAT-PMP", Some(addr)),
                    Some(("ipv6_direct", addr)) => ("IPv6", Some(addr)),
                    _ => ("Not Public", None),
                };
                serde_json::json!({
                    "server_name": sess.server_name,
                    "backend": sess.backend,
                    "engine": sess.engine,
                    "game_version": sess.game_version,
                    "online_mode": sess.online_mode,
                    "player_count": sess.player_count,
                    "max_players": sess.max_players,
                    "is_public": public_ip.is_some(),
                    "public_ip": public_ip,
                    "lan_ip": lan_ip,
                    "method": method_label,
                })
            })
            .collect();
        return (200, serde_json::json!({ "sessions": sessions }).to_string());
    }

    if method == "POST" && segments == ["v1", "sessions"] {
        let mut st = state.lock().await;
        st.purge_expired(now);
        if !st.check_rate(peer_ip, now, 12) {
            return (429, error_json("Rate limit exceeded. Wait a minute before creating another invite code."));
        }
        if st.sessions.len() >= MAX_ACTIVE_SESSIONS {
            return (503, error_json("Coordination capacity reached; try again shortly."));
        }
        let req: CreateSessionRequest = match serde_json::from_slice(body) {
            Ok(r) => r,
            Err(e) => return (400, error_json(&format!("Invalid JSON payload: {e}"))),
        };
        if req.server_name.trim().is_empty() || req.server_name.len() > 64 {
            return (400, error_json("Server name must be 1..64 characters."));
        }
        let ttl = req
            .ttl_seconds
            .unwrap_or(DEFAULT_TTL_SECS)
            .clamp(MIN_TTL_SECS, MAX_TTL_SECS);
        let Some(code) = st.next_unique_code() else {
            return (503, error_json("Could not allocate a unique 6-digit code."));
        };
        let host_token = uuid::Uuid::new_v4().to_string();
        let expires_at = now + Duration::seconds(ttl);
        let record = SessionRecord {
            code: code.clone(),
            host_token: host_token.clone(),
            server_name: req.server_name.trim().to_string(),
            backend: req.backend,
            engine: req.engine,
            game_version: req.game_version,
            online_mode: req.online_mode,
            requires_approval: req.requires_approval,
            candidates: req.candidates,
            player_count: 0,
            max_players: req.max_players.unwrap_or(20),
            shared_players: req.shared_players,
            share_all: req.share_all,
            expires_at,
            join_requests: Vec::new(),
        };
        st.sessions.insert(code.clone(), record);
        return (
            201,
            serde_json::json!({
                "code": code,
                "formatted_code": format_code(&code),
                "host_token": host_token,
                "expires_at": expires_at.to_rfc3339(),
            })
            .to_string(),
        );
    }

    // All remaining endpoints start with /v1/sessions/{code}
    if segments.len() >= 3 && segments[0] == "v1" && segments[1] == "sessions" {
        let Some(code) = normalize_code(segments[2]) else {
            return (400, error_json("Invite code must be 6 digits."));
        };
        let mut st = state.lock().await;
        st.purge_expired(now);

        if method == "GET" && segments.len() == 3 {
            if !st.check_rate(peer_ip, now, 30) {
                return (429, error_json("Too many invite code lookups. Please slow down."));
            }
            let Some(sess) = st.sessions.get(&code) else {
                st.record_failed_lookup(peer_ip);
                return (404, error_json("Invite code not found or expired."));
            };
            return (
                200,
                serde_json::json!({
                    "code": sess.code,
                    "formatted_code": format_code(&sess.code),
                    "server_name": sess.server_name,
                    "backend": sess.backend,
                    "engine": sess.engine,
                    "game_version": sess.game_version,
                    "online_mode": sess.online_mode,
                    "requires_approval": sess.requires_approval,
                    "candidates": sess.candidates,
                    "player_count": sess.player_count,
                    "max_players": sess.max_players,
                    "expires_at": sess.expires_at.to_rfc3339(),
                })
                .to_string(),
            );
        }

        if method == "POST" && segments.len() == 4 && segments[3] == "heartbeat" {
            let Some(sess) = st.sessions.get_mut(&code) else {
                return (404, error_json("Session expired or not found."));
            };
            if !valid_bearer(auth_header, &sess.host_token) {
                return (401, error_json("Invalid host token."));
            }
            let req: HeartbeatRequest = serde_json::from_slice(body).unwrap_or(HeartbeatRequest {
                candidates: None,
                shared_players: None,
                share_all: None,
                player_count: None,
                max_players: None,
                ttl_seconds: None,
            });
            if let Some(c) = req.candidates {
                sess.candidates = c;
            }
            if let Some(sp) = req.shared_players {
                sess.shared_players = sp;
            }
            if let Some(sa) = req.share_all {
                sess.share_all = sa;
            }
            if let Some(p) = req.player_count {
                sess.player_count = p;
            }
            if let Some(m) = req.max_players {
                sess.max_players = m;
            }
            let ttl = req
                .ttl_seconds
                .unwrap_or(DEFAULT_TTL_SECS)
                .clamp(MIN_TTL_SECS, MAX_TTL_SECS);
            sess.expires_at = now + Duration::seconds(ttl);
            return (
                200,
                serde_json::json!({
                    "expires_at": sess.expires_at.to_rfc3339(),
                    "join_requests": sess.join_requests,
                })
                .to_string(),
            );
        }

        if method == "POST" && segments.len() == 4 && segments[3] == "join-request" {
            if !st.check_rate(peer_ip, now, 20) {
                return (429, error_json("Too many join attempts. Wait a moment."));
            }
            let req: SubmitJoinRequest = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return (400, error_json(&format!("Invalid join request: {e}"))),
            };
            let Some(sess) = st.sessions.get_mut(&code) else {
                st.record_failed_lookup(peer_ip);
                return (404, error_json("Invite code not found or expired."));
            };
            let request_id = uuid::Uuid::new_v4().to_string();
            let status = if sess.requires_approval { "pending" } else { "approved" }.to_string();
            let entry = JoinRequest {
                request_id: request_id.clone(),
                username: req.username.chars().take(24).collect(),
                p2p_udp_candidate: req.p2p_udp_candidate,
                status: status.clone(),
                created_at: now,
            };
            sess.join_requests.push(entry);
            if sess.join_requests.len() > 64 {
                sess.join_requests.remove(0);
            }
            return (
                201,
                serde_json::json!({
                    "request_id": request_id,
                    "status": status,
                    "candidates": if status == "approved" { sess.candidates.clone() } else { vec![] },
                })
                .to_string(),
            );
        }

        if method == "GET" && segments.len() == 5 && segments[3] == "join-status" {
            let req_id = segments[4];
            let Some(sess) = st.sessions.get(&code) else {
                return (404, error_json("Session expired."));
            };
            let Some(jr) = sess.join_requests.iter().find(|r| r.request_id == req_id) else {
                return (404, error_json("Join request not found."));
            };
            return (
                200,
                serde_json::json!({
                    "request_id": jr.request_id,
                    "status": jr.status,
                    "candidates": if jr.status == "approved" { sess.candidates.clone() } else { vec![] },
                })
                .to_string(),
            );
        }

        if method == "POST" && segments.len() == 4 && segments[3] == "approve" {
            let Some(sess) = st.sessions.get_mut(&code) else {
                return (404, error_json("Session not found."));
            };
            if !valid_bearer(auth_header, &sess.host_token) {
                return (401, error_json("Invalid host token."));
            }
            let Ok(req) = serde_json::from_slice::<ApproveRequest>(body) else {
                return (400, error_json("Invalid approve payload."));
            };
            let Some(jr) = sess
                .join_requests
                .iter_mut()
                .find(|r| r.request_id == req.request_id)
            else {
                return (404, error_json("Join request not found."));
            };
            jr.status = if req.approved { "approved" } else { "denied" }.to_string();
            return (
                200,
                serde_json::json!({ "request_id": jr.request_id, "status": jr.status }).to_string(),
            );
        }

        if method == "DELETE" && segments.len() == 3 {
            let is_valid = st
                .sessions
                .get(&code)
                .is_some_and(|s| valid_bearer(auth_header, &s.host_token));
            if !st.sessions.contains_key(&code) {
                return (404, error_json("Session not found."));
            }
            if !is_valid {
                return (401, error_json("Invalid host token."));
            }
            st.sessions.remove(&code);
            return (200, serde_json::json!({ "closed": true }).to_string());
        }
    }

    (404, error_json("Endpoint not found."))
}

fn valid_bearer(header: Option<&str>, expected: &str) -> bool {
    let Some(h) = header else { return false };
    h.strip_prefix("Bearer ")
        .is_some_and(|tok| tok.trim() == expected)
}

fn error_json(msg: &str) -> String {
    serde_json::json!({ "error": msg }).to_string()
}

async fn serve_conn(mut stream: TcpStream, peer: SocketAddr, state: Arc<Mutex<CoordState>>) {
    let mut buf = vec![0u8; MAX_BODY_BYTES + 4096];
    let n = match tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut buf)).await {
        Ok(Ok(n)) if n > 0 => n,
        _ => return,
    };
    let raw = &buf[..n];
    let Some(header_end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return;
    };
    let header_str = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = header_str.lines();
    let Some(req_line) = lines.next() else { return };
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    if method == "OPTIONS" {
        let resp = "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Authorization\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes()).await;
        return;
    }

    let mut content_length = 0usize;
    let mut auth = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0).min(MAX_BODY_BYTES);
            } else if k.eq_ignore_ascii_case("authorization") {
                auth = Some(v.trim().to_string());
            }
        }
    }

    let mut body = raw[(header_end + 4)..].to_vec();
    while body.len() < content_length {
        let mut chunk = vec![0u8; (content_length - body.len()).min(4096)];
        match tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Err(_) | Ok(Err(_)) => break,
            Ok(Ok(m)) => body.extend_from_slice(&chunk[..m]),
        }
    }
    body.truncate(content_length);

    let (status, json) = handle_request(state, peer.ip(), method, path, auth.as_deref(), &body).await;
    let reason = match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n{json}",
        json.len()
    );
    let _ = stream.write_all(resp.as_bytes()).await;
}

#[tokio::main]
async fn main() {
    let bind_addr = std::env::var("FUGO_COORD_BIND").unwrap_or_else(|_| "0.0.0.0:8787".to_string());
    let listener = TcpListener::bind(&bind_addr)
        .await
        .expect("Failed to bind coordination listener");
    println!("Fugo coordination service listening on http://{bind_addr} (metadata only, no MC traffic relay)");
    let state = Arc::new(Mutex::new(CoordState::new()));
    loop {
        if let Ok((stream, peer)) = listener.accept().await {
            let st = state.clone();
            tokio::spawn(serve_conn(stream, peer, st));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[tokio::test]
    async fn session_lifecycle_enforces_tokens_expiry_and_formatting() {
        let state = Arc::new(Mutex::new(CoordState::new()));
        let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);

        let create_body = serde_json::json!({
            "server_name": "Survival SMP",
            "backend": "pumpkin",
            "engine": "pumpkin",
            "game_version": "1.21.4",
            "online_mode": true,
            "requires_approval": true,
            "shared_players": ["Friend1"],
            "share_all": false,
            "candidates": [{ "kind": "ipv6_direct", "addr": "[2001:db8::1]:25565", "priority": 100 }]
        })
        .to_string();

        let (status, body) = handle_request(state.clone(), ip, "POST", "/v1/sessions", None, create_body.as_bytes()).await;
        assert_eq!(status, 201);
        let created: serde_json::Value = serde_json::from_str(&body).unwrap();
        let code = created["code"].as_str().unwrap().to_string();
        let formatted = created["formatted_code"].as_str().unwrap().to_string();
        let host_token = created["host_token"].as_str().unwrap().to_string();
        assert_eq!(code.len(), 6);
        assert_eq!(formatted.len(), 7);

        // Friend resolves using hyphenated code
        let (status, lookup) = handle_request(state.clone(), ip, "GET", &format!("/v1/sessions/{formatted}"), None, &[]).await;
        assert_eq!(status, 200);
        let lookup_json: serde_json::Value = serde_json::from_str(&lookup).unwrap();
        assert_eq!(lookup_json["server_name"], "Survival SMP");
        assert!(lookup_json.get("host_token").is_none());

        // Friend requests join; requires approval -> pending with empty candidates
        let jr_body = serde_json::json!({ "username": "Friend1", "p2p_udp_candidate": "1.2.3.4:5000" }).to_string();
        let (status, jr_res) = handle_request(state.clone(), ip, "POST", &format!("/v1/sessions/{code}/join-request"), None, jr_body.as_bytes()).await;
        assert_eq!(status, 201);
        let jr_json: serde_json::Value = serde_json::from_str(&jr_res).unwrap();
        assert_eq!(jr_json["status"], "pending");
        let req_id = jr_json["request_id"].as_str().unwrap();

        // Wrong host token rejected
        let approve_body = serde_json::json!({ "request_id": req_id, "approved": true }).to_string();
        let (status, _) = handle_request(state.clone(), ip, "POST", &format!("/v1/sessions/{code}/approve"), Some("Bearer wrong"), approve_body.as_bytes()).await;
        assert_eq!(status, 401);

        // Valid host token approves
        let (status, _) = handle_request(state.clone(), ip, "POST", &format!("/v1/sessions/{code}/approve"), Some(&format!("Bearer {host_token}")), approve_body.as_bytes()).await;
        assert_eq!(status, 200);

        let (status, poll) = handle_request(state.clone(), ip, "GET", &format!("/v1/sessions/{code}/join-status/{req_id}"), None, &[]).await;
        assert_eq!(status, 200);
        let poll_json: serde_json::Value = serde_json::from_str(&poll).unwrap();
        assert_eq!(poll_json["status"], "approved");
        assert_eq!(poll_json["candidates"].as_array().unwrap().len(), 1);

        // List active shared sessions: hidden from unlisted players, visible to listed Friend1
        let (status, unlisted_res) = handle_request(state.clone(), ip, "GET", "/v1/sessions?player=Stranger", None, &[]).await;
        assert_eq!(status, 200);
        let unlisted_json: serde_json::Value = serde_json::from_str(&unlisted_res).unwrap();
        assert_eq!(unlisted_json["sessions"].as_array().unwrap().len(), 0);

        let (status, list_res) = handle_request(state.clone(), ip, "GET", "/v1/sessions?player=Friend1", None, &[]).await;
        assert_eq!(status, 200);
        let list_json: serde_json::Value = serde_json::from_str(&list_res).unwrap();
        assert_eq!(list_json["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(list_json["sessions"][0]["is_public"], true);

        // Delete session
        let (status, _) = handle_request(state.clone(), ip, "DELETE", &format!("/v1/sessions/{code}"), Some(&format!("Bearer {host_token}")), &[]).await;
        assert_eq!(status, 200);

        let (status, _) = handle_request(state.clone(), ip, "GET", &format!("/v1/sessions/{code}"), None, &[]).await;
        assert_eq!(status, 404);
    }
}
