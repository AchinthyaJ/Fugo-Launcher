use super::network::{
    probe_stun_nat_single, start_joiner_p2p_proxy, test_tcp_reachable,
};
use super::{
    ConnectivityCandidate, JoinSessionResult, PendingJoinRequest, ResolvedInvite,
    ServerNetworkSettings,
};
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::watch;
use tokio::time::{Duration, sleep};

static ACTIVE_JOIN_SHUTDOWNS: OnceLock<Mutex<Vec<watch::Sender<bool>>>> = OnceLock::new();

fn join_shutdowns() -> &'static Mutex<Vec<watch::Sender<bool>>> {
    ACTIVE_JOIN_SHUTDOWNS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn stop_active_join_tunnels() {
    let mut list = join_shutdowns().lock().unwrap();
    for tx in list.drain(..) {
        let _ = tx.send(true);
    }
}

pub async fn check_coordination_health(coord_url: &str) -> Result<serde_json::Value, String> {
    let url = format!("{}/health", coord_url.trim_end_matches('/'));
    let resp = crate::mc::http()
        .get(url)
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .map_err(|e| format!("Coordination service unreachable: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Coordination service returned HTTP {}", resp.status()));
    }
    resp.json().await.map_err(|e| e.to_string())
}

#[derive(Deserialize)]
pub struct CreatedSession {
    pub code: String,
    pub formatted_code: String,
    pub host_token: String,
    pub expires_at: String,
}

pub async fn register_hosted_session(
    coord_url: &str,
    server_name: &str,
    backend: &str,
    engine: &str,
    game_version: &str,
    online_mode: bool,
    requires_approval: bool,
    max_players: u32,
    shared_players: &[String],
    share_all: bool,
    candidates: &[ConnectivityCandidate],
) -> Result<CreatedSession, String> {
    let url = format!("{}/v1/sessions", coord_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "server_name": server_name,
        "backend": backend,
        "engine": engine,
        "game_version": game_version,
        "online_mode": online_mode,
        "requires_approval": requires_approval,
        "ttl_seconds": 1800,
        "max_players": max_players,
        "shared_players": shared_players,
        "share_all": share_all,
        "candidates": candidates,
    });
    let resp = crate::mc::http()
        .post(url)
        .timeout(Duration::from_secs(5))
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Could not reach coordination service: {e}"))?;
    if !resp.status().is_success() {
        let txt = resp.text().await.unwrap_or_default();
        return Err(format!("Coordination service error: {txt}"));
    }
    resp.json::<CreatedSession>().await.map_err(|e| e.to_string())
}

#[derive(Deserialize)]
pub struct HeartbeatResponse {
    pub expires_at: String,
    #[serde(default)]
    pub join_requests: Vec<PendingJoinRequest>,
}

pub async fn heartbeat_hosted_session(
    coord_url: &str,
    code: &str,
    host_token: &str,
    candidates: Option<&[ConnectivityCandidate]>,
    shared_players: Option<&[String]>,
    share_all: Option<bool>,
) -> Result<HeartbeatResponse, String> {
    let url = format!(
        "{}/v1/sessions/{}/heartbeat",
        coord_url.trim_end_matches('/'),
        code
    );
    let body = serde_json::json!({
        "candidates": candidates,
        "shared_players": shared_players,
        "share_all": share_all,
        "ttl_seconds": 1800,
    });
    let resp = crate::mc::http()
        .post(url)
        .timeout(Duration::from_secs(4))
        .bearer_auth(host_token)
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Heartbeat failed ({})", resp.status()));
    }
    resp.json::<HeartbeatResponse>().await.map_err(|e| e.to_string())
}

pub async fn approve_join_request(
    coord_url: &str,
    code: &str,
    host_token: &str,
    request_id: &str,
    approved: bool,
) -> Result<(), String> {
    let url = format!(
        "{}/v1/sessions/{}/approve",
        coord_url.trim_end_matches('/'),
        code
    );
    let resp = crate::mc::http()
        .post(url)
        .timeout(Duration::from_secs(4))
        .bearer_auth(host_token)
        .json(&serde_json::json!({
            "request_id": request_id,
            "approved": approved,
        }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        let txt = resp.text().await.unwrap_or_default();
        return Err(format!("Approval update failed: {txt}"));
    }
    Ok(())
}

pub async fn close_hosted_session(coord_url: &str, code: &str, host_token: &str) {
    let url = format!("{}/v1/sessions/{}", coord_url.trim_end_matches('/'), code);
    let _ = crate::mc::http()
        .delete(url)
        .timeout(Duration::from_secs(3))
        .bearer_auth(host_token)
        .send()
        .await;
}

pub async fn lookup_invite_code(coord_url: &str, raw_code: &str) -> Result<ResolvedInvite, String> {
    let digits: String = raw_code.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 6 {
        return Err("Invite code must be 6 digits (e.g. 482-915).".into());
    }
    let url = format!("{}/v1/sessions/{}", coord_url.trim_end_matches('/'), digits);
    let resp = crate::mc::http()
        .get(url)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .map_err(|e| format!("Could not reach coordination service: {e}"))?;
    if resp.status().as_u16() == 404 {
        return Err("Invite code not found or expired.".into());
    }
    if !resp.status().is_success() {
        let txt = resp.text().await.unwrap_or_default();
        return Err(format!("Lookup failed: {txt}"));
    }
    resp.json::<ResolvedInvite>().await.map_err(|e| e.to_string())
}

#[derive(Deserialize)]
struct JoinRequestAck {
    request_id: String,
    status: String,
    #[serde(default)]
    candidates: Vec<ConnectivityCandidate>,
}

pub async fn connect_with_invite_code(
    settings: &ServerNetworkSettings,
    raw_code: &str,
    username: &str,
) -> Result<JoinSessionResult, String> {
    let info = lookup_invite_code(&settings.coordination_url, raw_code).await?;

    // Prepare STUN UDP socket so we can exchange a P2P UDP candidate if needed.
    let (p2p_sock, p2p_candidate_str) =
        probe_stun_nat_single(&settings.stun_servers).await;

    let jr_url = format!(
        "{}/v1/sessions/{}/join-request",
        settings.coordination_url.trim_end_matches('/'),
        info.code
    );
    let client = crate::mc::http();
    let resp = client
        .post(&jr_url)
        .timeout(Duration::from_secs(5))
        .json(&serde_json::json!({
            "username": username,
            "p2p_udp_candidate": p2p_candidate_str,
        }))
        .send()
        .await
        .map_err(|e| format!("Join request failed: {e}"))?;
    if !resp.status().is_success() {
        let txt = resp.text().await.unwrap_or_default();
        return Err(format!("Could not join session: {txt}"));
    }
    let mut ack: JoinRequestAck = resp.json().await.map_err(|e| e.to_string())?;

    if ack.status == "pending" {
        let status_url = format!(
            "{}/v1/sessions/{}/join-status/{}",
            settings.coordination_url.trim_end_matches('/'),
            info.code,
            ack.request_id
        );
        for _ in 0..30 {
            sleep(Duration::from_secs(1)).await;
            if let Ok(r) = client.get(&status_url).timeout(Duration::from_secs(3)).send().await
                && let Ok(next) = r.json::<JoinRequestAck>().await
            {
                ack = next;
                if ack.status != "pending" {
                    break;
                }
            }
        }
    }

    if ack.status == "denied" {
        return Err("The host declined your join request.".into());
    }
    if ack.status != "approved" {
        return Err("Timed out waiting for host approval.".into());
    }

    let mut candidates = if ack.candidates.is_empty() {
        info.candidates.clone()
    } else {
        ack.candidates
    };
    candidates.sort_by(|a, b| b.priority.cmp(&a.priority));

    // Try direct TCP paths first (IPv6, UPnP, NAT-PMP, Tunneler, LAN)
    for cand in &candidates {
        if matches!(
            cand.kind.as_str(),
            "ipv6_direct" | "upnp_ipv4" | "natpmp_ipv4" | "tunneler" | "lan_ipv4"
        ) && test_tcp_reachable(&cand.addr).await
        {
            let label = match cand.kind.as_str() {
                "ipv6_direct" => "Direct IPv6",
                "upnp_ipv4" => "Direct IPv4 (UPnP)",
                "natpmp_ipv4" => "Direct IPv4 (NAT-PMP)",
                "tunneler" => "Host Tunneler Fallback",
                _ => "Local LAN Direct",
            };
            return Ok(JoinSessionResult {
                server_name: info.server_name,
                backend: info.backend,
                engine: info.engine,
                game_version: info.game_version,
                online_mode: info.online_mode,
                connect_address: cand.addr.clone(),
                method_used: label.to_string(),
                local_tunnel_active: false,
                detail: format!("Verified direct TCP connection via {label} ({}).", cand.addr),
            });
        }
    }

    // Fallback to P2P NAT traversal (UDP hole punching + local TCP loopback proxy)
    if let (Some(sock), Some(p2p_cand)) = (
        p2p_sock,
        candidates.iter().find(|c| c.kind == "p2p_udp"),
    ) {
        if let Ok(host_udp) = p2p_cand.addr.parse::<SocketAddr>() {
            stop_active_join_tunnels();
            let (tx, rx) = watch::channel(false);
            let local_port = start_joiner_p2p_proxy(Arc::new(sock), host_udp, rx).await?;
            join_shutdowns().lock().unwrap().push(tx);
            let local_addr = format!("127.0.0.1:{local_port}");
            return Ok(JoinSessionResult {
                server_name: info.server_name,
                backend: info.backend,
                engine: info.engine,
                game_version: info.game_version,
                online_mode: info.online_mode,
                connect_address: local_addr.clone(),
                method_used: "P2P NAT Traversal".to_string(),
                local_tunnel_active: true,
                detail: format!(
                    "Direct TCP ports were closed; Fugo opened a peer-to-peer NAT traversal bridge at {local_addr} -> {}.",
                    p2p_cand.addr
                ),
            });
        }
    }

    Err(
        "Could not reach this server right now. Ask the host to check their connection or enter their IP address."
            .into(),
    )
}

/// Parses IPv4, IPv6, or hostname (with optional `:port`, defaulting to 25565).
pub fn parse_direct_server_address(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter an invite code or server address.".into());
    }
    if trimmed.starts_with('[') {
        if let Some(end) = trimmed.find(']') {
            let after = &trimmed[(end + 1)..];
            if after.is_empty() {
                return Ok(format!("{trimmed}:25565"));
            }
            if let Some(p) = after.strip_prefix(':')
                && p.parse::<u16>().is_ok()
            {
                return Ok(trimmed.to_string());
            }
        }
        return Err("Invalid IPv6 server address.".into());
    }
    if let Ok(v6) = trimmed.parse::<std::net::Ipv6Addr>() {
        return Ok(format!("[{v6}]:25565"));
    }
    if let Some((host, port_str)) = trimmed.rsplit_once(':')
        && !host.is_empty()
        && port_str.parse::<u16>().is_ok()
    {
        return Ok(trimmed.to_string());
    }
    if trimmed.contains(char::is_whitespace) {
        return Err("Server address cannot contain spaces.".into());
    }
    Ok(format!("{trimmed}:25565"))
}

/// Connects directly to an IP address or hostname as a seamless fallback when no invite code is used.
pub async fn connect_direct_address(raw_addr: &str) -> Result<JoinSessionResult, String> {
    let addr = parse_direct_server_address(raw_addr)?;
    let reachable = test_tcp_reachable(&addr).await;
    if !reachable {
        return Err(format!("Could not reach {addr}. Check the address and make sure the server is online."));
    }
    Ok(JoinSessionResult {
        server_name: addr.clone(),
        backend: "direct".to_string(),
        engine: "minecraft".to_string(),
        game_version: "".to_string(),
        online_mode: true,
        connect_address: addr.clone(),
        method_used: "Direct Address".to_string(),
        local_tunnel_active: false,
        detail: format!("Connected to {addr}"),
    })
}

/// Lists running shared server IPs for Fugo players (tunneler/public IP when available, or running not-public status).
pub async fn list_shared_ips(coord_url: &str, player_username: Option<&str>) -> Vec<super::SharedServerIp> {
    let mut results = Vec::new();
    let servers = super::load_servers();
    let statuses = super::backends::get_server_statuses();

    for srv in &servers {
        let Some(st) = statuses.iter().find(|s| s.server_id == srv.id && s.running) else {
            continue;
        };
        let cands = st
            .connectivity
            .as_ref()
            .map(|c| c.candidates.as_slice())
            .unwrap_or(&[]);

        let mut public_ip = st
            .tunneler
            .as_ref()
            .filter(|t| t.running)
            .and_then(|t| t.public_addr.clone());
        let mut method = if public_ip.is_some() {
            st.tunneler
                .as_ref()
                .map(|t| format!("{} Tunnel", t.tool))
                .unwrap_or_else(|| "Tunneler".to_string())
        } else {
            String::new()
        };

        if public_ip.is_none() {
            for (kind, label) in [
                ("tunneler", "Tunneler"),
                ("upnp_ipv4", "UPnP"),
                ("natpmp_ipv4", "NAT-PMP"),
                ("ipv6_direct", "IPv6"),
            ] {
                if let Some(c) = cands.iter().find(|c| c.kind == kind) {
                    public_ip = Some(c.addr.clone());
                    method = label.to_string();
                    break;
                }
            }
        }

        let lan_ip = cands
            .iter()
            .find(|c| c.kind == "lan_ipv4")
            .map(|c| c.addr.clone())
            .or_else(|| Some(format!("127.0.0.1:{}", srv.port)));
        let is_public = public_ip.is_some();
        let status_text = if is_public {
            format!("Public ({method})")
        } else if st.tunneler.as_ref().is_some_and(|t| t.running) {
            "Running (Not public IP — tunnel connecting)".to_string()
        } else {
            "Running (Not public IP)".to_string()
        };
        if method.is_empty() {
            method = "Local Only".to_string();
        }

        results.push(super::SharedServerIp {
            id: format!("local-{}", srv.id),
            server_name: srv.name.clone(),
            engine: format!("{:?}", srv.engine).to_lowercase(),
            game_version: srv.game_version.clone(),
            online_mode: srv.online_mode,
            player_count: st.metrics.as_ref().map(|m| m.player_count).unwrap_or(0),
            max_players: srv.max_players,
            is_public,
            public_ip,
            lan_ip,
            method,
            status_text,
            source: "local".to_string(),
        });
    }

    let player_q = player_username
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("?player={}", urlencoding::encode(s)))
        .unwrap_or_default();
    let url = format!("{}/v1/sessions{player_q}", coord_url.trim_end_matches('/'));
    if let Ok(resp) = crate::mc::http().get(url).timeout(Duration::from_secs(3)).send().await
        && let Ok(ok) = resp.error_for_status()
        && let Ok(val) = ok.json::<serde_json::Value>().await
        && let Some(arr) = val.get("sessions").and_then(|v| v.as_array())
    {
        for (idx, item) in arr.iter().enumerate() {
            let public_ip = item.get("public_ip").and_then(|v| v.as_str()).map(String::from);
            let lan_ip = item.get("lan_ip").and_then(|v| v.as_str()).map(String::from);
            let name = item.get("server_name").and_then(|v| v.as_str()).unwrap_or("Fugo Server");
            let dup = results.iter().any(|r| {
                (public_ip.is_some() && r.public_ip == public_ip)
                    || (r.server_name == name && r.lan_ip == lan_ip)
            });
            if dup {
                continue;
            }
            let is_public = item.get("is_public").and_then(|v| v.as_bool()).unwrap_or(public_ip.is_some());
            let method = item.get("method").and_then(|v| v.as_str()).unwrap_or("Not Public").to_string();
            results.push(super::SharedServerIp {
                id: format!("shared-{idx}-{name}"),
                server_name: name.to_string(),
                engine: item.get("engine").and_then(|v| v.as_str()).unwrap_or("minecraft").to_string(),
                game_version: item.get("game_version").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                online_mode: item.get("online_mode").and_then(|v| v.as_bool()).unwrap_or(true),
                player_count: item.get("player_count").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                max_players: item.get("max_players").and_then(|v| v.as_u64()).unwrap_or(20) as u32,
                is_public,
                public_ip,
                lan_ip,
                status_text: if is_public {
                    format!("Public ({method})")
                } else {
                    "Running (Not public IP)".to_string()
                },
                method,
                source: "shared".to_string(),
            });
        }
    }

    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipv4_ipv6_and_hostnames_with_default_port() {
        assert_eq!(parse_direct_server_address("play.example.com").unwrap(), "play.example.com:25565");
        assert_eq!(parse_direct_server_address("192.168.1.10:25570").unwrap(), "192.168.1.10:25570");
        assert_eq!(parse_direct_server_address("2001:db8::1").unwrap(), "[2001:db8::1]:25565");
        assert_eq!(parse_direct_server_address("[2001:db8::1]:25566").unwrap(), "[2001:db8::1]:25566");
        assert!(parse_direct_server_address("bad host").is_err());
    }
}
