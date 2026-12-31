use super::{
    ConnectivityCandidate, ConnectivityCheck, ConnectivityReport, ServerLogEvent, TunnelerTool,
    tunnelers_root,
};
use serde_json::Value;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::process::Command;
use tokio::sync::{Mutex, mpsc, watch};
use tokio::time::{Duration, timeout};

const P2P_MAGIC: &[u8; 4] = b"FUGO";
const FRAME_SYN: u8 = 1;
const FRAME_DATA: u8 = 2;
const FRAME_FIN: u8 = 3;
const FRAME_PUNCH: u8 = 4;

/// Discovers the machine's primary outbound LAN IPv4 address without sending packets.
pub fn detect_local_ipv4() -> Option<Ipv4Addr> {
    let sock = StdUdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_loopback() => Some(v4),
        _ => None,
    }
}

/// Discovers a globally routable IPv6 address if the host has IPv6 connectivity.
pub fn detect_global_ipv6() -> Option<Ipv6Addr> {
    let sock = StdUdpSocket::bind("[::]:0").ok()?;
    sock.connect("[2606:4700:4700::1111]:53").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V6(v6) if is_global_unicast_v6(&v6) => Some(v6),
        _ => None,
    }
}

pub fn is_global_unicast_v6(ip: &Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    let seg0 = ip.segments()[0];
    // Reject link-local (fe80::/10) and unique-local (fc00::/7)
    if (seg0 & 0xffc0) == 0xfe80 || (seg0 & 0xfe00) == 0xfc00 {
        return false;
    }
    true
}

/// Attempts UPnP IGD automatic router port mapping (SSDP discovery + SOAP AddPortMapping).
pub async fn try_upnp_port_map(
    client: &reqwest::Client,
    local_ip: Ipv4Addr,
    port: u16,
) -> Result<Ipv4Addr, String> {
    let ssdp = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| format!("UPnP socket bind failed: {e}"))?;
    let search_targets = [
        "urn:schemas-upnp-org:service:WANIPConnection:1",
        "urn:schemas-upnp-org:service:WANPPPConnection:1",
        "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
    ];

    let mut location = None;
    let mut service_type = "urn:schemas-upnp-org:service:WANIPConnection:1".to_string();

    'outer: for st in search_targets {
        let msg = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {st}\r\n\r\n"
        );
        let _ = ssdp
            .send_to(msg.as_bytes(), "239.255.255.250:1900")
            .await;
        let mut buf = [0u8; 2048];
        if let Ok(Ok((n, _))) = timeout(Duration::from_millis(900), ssdp.recv_from(&mut buf)).await {
            let text = String::from_utf8_lossy(&buf[..n]);
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("LOCATION:").or_else(|| line.strip_prefix("location:"))
                    .or_else(|| line.strip_prefix("Location:"))
                {
                    location = Some(rest.trim().to_string());
                    if st.contains("Service") || st.contains("service") {
                        service_type = st.to_string();
                    }
                    break 'outer;
                }
            }
        }
    }

    let Some(loc_url) = location else {
        return Err("No UPnP Internet Gateway Device responded on the LAN.".into());
    };

    let desc = client
        .get(&loc_url)
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .map_err(|e| format!("Failed reading UPnP gateway description: {e}"))?
        .text()
        .await
        .map_err(|e| e.to_string())?;

    let (parsed_st, control_path) = extract_upnp_control_url(&desc)
        .ok_or_else(|| "UPnP gateway did not advertise WANIPConnection or WANPPPConnection.".to_string())?;
    if !parsed_st.is_empty() {
        service_type = parsed_st;
    }

    let control_url = resolve_upnp_url(&loc_url, &control_path)?;

    // AddPortMapping for TCP
    let add_body = format!(
        r#"<?xml version="1.0"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:AddPortMapping xmlns:u="{service_type}">
      <NewRemoteHost></NewRemoteHost>
      <NewExternalPort>{port}</NewExternalPort>
      <NewProtocol>TCP</NewProtocol>
      <NewInternalPort>{port}</NewInternalPort>
      <NewInternalClient>{local_ip}</NewInternalClient>
      <NewEnabled>1</NewEnabled>
      <NewPortMappingDescription>Fugo Launcher Minecraft Server</NewPortMappingDescription>
      <NewLeaseDuration>3600</NewLeaseDuration>
    </u:AddPortMapping>
  </s:Body>
</s:Envelope>"#
    );

    let add_resp = client
        .post(&control_url)
        .timeout(Duration::from_secs(3))
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", format!("\"{service_type}#AddPortMapping\""))
        .body(add_body)
        .send()
        .await
        .map_err(|e| format!("UPnP AddPortMapping failed: {e}"))?;

    if !add_resp.status().is_success() {
        return Err(format!("UPnP router rejected port mapping (HTTP {}).", add_resp.status()));
    }

    // Query external IP
    let ext_body = format!(
        r#"<?xml version="1.0"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:GetExternalIPAddress xmlns:u="{service_type}" />
  </s:Body>
</s:Envelope>"#
    );

    let ext_xml = client
        .post(&control_url)
        .timeout(Duration::from_secs(3))
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", format!("\"{service_type}#GetExternalIPAddress\""))
        .body(ext_body)
        .send()
        .await
        .map_err(|e| format!("UPnP GetExternalIPAddress failed: {e}"))?
        .text()
        .await
        .map_err(|e| e.to_string())?;

    let ext_ip = extract_xml_tag(&ext_xml, "NewExternalIPAddress")
        .and_then(|s| s.trim().parse::<Ipv4Addr>().ok())
        .ok_or_else(|| "UPnP gateway did not return a valid external IPv4 address.".to_string())?;

    if ext_ip.is_private() || ext_ip.is_unspecified() {
        return Err(format!(
            "UPnP returned private/CGNAT WAN address ({ext_ip}); router is behind carrier-grade NAT."
        ));
    }

    Ok(ext_ip)
}

pub fn extract_upnp_control_url(xml: &str) -> Option<(String, String)> {
    for target in [
        "urn:schemas-upnp-org:service:WANIPConnection:1",
        "urn:schemas-upnp-org:service:WANIPConnection:2",
        "urn:schemas-upnp-org:service:WANPPPConnection:1",
    ] {
        if let Some(pos) = xml.find(target) {
            let slice = &xml[pos..];
            let end = slice.find("</service>").unwrap_or(slice.len());
            if let Some(ctrl) = extract_xml_tag(&slice[..end], "controlURL") {
                return Some((target.to_string(), ctrl));
            }
        }
    }
    None
}

pub fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

fn resolve_upnp_url(base: &str, path: &str) -> Result<String, String> {
    if path.starts_with("http://") || path.starts_with("https://") {
        return Ok(path.to_string());
    }
    let parsed = reqwest::Url::parse(base).map_err(|e| e.to_string())?;
    parsed
        .join(path)
        .map(|u| u.to_string())
        .map_err(|e| e.to_string())
}

/// Attempts RFC 6886 NAT-PMP port mapping on common default gateway candidates.
pub async fn try_nat_pmp_map(local_ip: Ipv4Addr, port: u16) -> Result<Ipv4Addr, String> {
    let octets = local_ip.octets();
    let gw = Ipv4Addr::new(octets[0], octets[1], octets[2], 1);
    let sock = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| e.to_string())?;
    let gw_addr = SocketAddr::new(IpAddr::V4(gw), 5351);

    // 1. Public IP request: [version=0, opcode=0]
    sock.send_to(&[0u8, 0u8], gw_addr)
        .await
        .map_err(|e| e.to_string())?;
    let mut buf = [0u8; 32];
    let n = timeout(Duration::from_millis(600), sock.recv(&mut buf))
        .await
        .map_err(|_| "NAT-PMP gateway did not respond.".to_string())?
        .map_err(|e| e.to_string())?;
    if n < 12 || buf[1] != 128 || u16::from_be_bytes([buf[2], buf[3]]) != 0 {
        return Err("NAT-PMP gateway rejected public address query.".into());
    }
    let ext_ip = Ipv4Addr::new(buf[8], buf[9], buf[10], buf[11]);
    if ext_ip.is_private() || ext_ip.is_unspecified() {
        return Err(format!("NAT-PMP returned private/CGNAT address ({ext_ip})."));
    }

    // 2. TCP mapping request: [0, 2, 0, 0, int_port(2), ext_port(2), lifetime(4)]
    let mut req = [0u8; 12];
    req[0] = 0;
    req[1] = 2; // TCP
    req[4..6].copy_from_slice(&port.to_be_bytes());
    req[6..8].copy_from_slice(&port.to_be_bytes());
    req[8..12].copy_from_slice(&3600u32.to_be_bytes());
    sock.send_to(&req, gw_addr)
        .await
        .map_err(|e| e.to_string())?;
    let n = timeout(Duration::from_millis(600), sock.recv(&mut buf))
        .await
        .map_err(|_| "NAT-PMP mapping timed out.".to_string())?
        .map_err(|e| e.to_string())?;
    if n < 16 || u16::from_be_bytes([buf[2], buf[3]]) != 0 {
        return Err("NAT-PMP gateway declined TCP mapping.".into());
    }
    Ok(ext_ip)
}

#[derive(Clone, Debug)]
pub struct StunProbeResult {
    pub mapped_addr: SocketAddr,
    pub symmetric_nat: bool,
}

/// Sends an RFC 5389 STUN Binding Request from `socket` to `server` and parses XOR-MAPPED-ADDRESS.
pub async fn stun_binding_on_socket(
    socket: &UdpSocket,
    server: &str,
) -> Result<SocketAddr, String> {
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host(server)
        .await
        .map_err(|e| format!("DNS lookup failed for {server}: {e}"))?
        .filter(|a| a.is_ipv4())
        .collect();
    let target = addrs
        .first()
        .copied()
        .ok_or_else(|| format!("No IPv4 address for STUN server {server}"))?;

    let mut tx_id = [0u8; 12];
    tx_id.copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..12]);

    let mut packet = [0u8; 20];
    packet[0..2].copy_from_slice(&0x0001u16.to_be_bytes()); // Binding Request
    packet[2..4].copy_from_slice(&0u16.to_be_bytes());
    packet[4..8].copy_from_slice(&0x2112A442u32.to_be_bytes()); // Magic cookie
    packet[8..20].copy_from_slice(&tx_id);

    socket
        .send_to(&packet, target)
        .await
        .map_err(|e| format!("STUN send failed: {e}"))?;

    let mut buf = [0u8; 512];
    let (n, _) = timeout(Duration::from_millis(1600), socket.recv_from(&mut buf))
        .await
        .map_err(|_| format!("STUN request to {server} timed out"))?
        .map_err(|e| format!("STUN recv failed: {e}"))?;

    parse_stun_binding_response(&buf[..n], &tx_id)
        .ok_or_else(|| "STUN response did not contain a mapped address".to_string())
}

pub fn parse_stun_binding_response(pkt: &[u8], expected_tx: &[u8; 12]) -> Option<SocketAddr> {
    if pkt.len() < 20 || pkt[0..2] != [0x01, 0x01] || &pkt[8..20] != expected_tx {
        return None;
    }
    let msg_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    let end = (20 + msg_len).min(pkt.len());
    let mut offset = 20;
    while offset + 4 <= end {
        let attr_type = u16::from_be_bytes([pkt[offset], pkt[offset + 1]]);
        let attr_len = u16::from_be_bytes([pkt[offset + 2], pkt[offset + 3]]) as usize;
        offset += 4;
        if offset + attr_len > end {
            break;
        }
        let val = &pkt[offset..offset + attr_len];
        // 0x0020 XOR-MAPPED-ADDRESS
        if attr_type == 0x0020 && val.len() >= 8 && val[1] == 0x01 {
            let port = u16::from_be_bytes([val[2], val[3]]) ^ 0x2112;
            let cookie = [0x21u8, 0x12, 0xA4, 0x42];
            let ip = Ipv4Addr::new(
                val[4] ^ cookie[0],
                val[5] ^ cookie[1],
                val[6] ^ cookie[2],
                val[7] ^ cookie[3],
            );
            return Some(SocketAddr::new(IpAddr::V4(ip), port));
        }
        // 0x0001 MAPPED-ADDRESS fallback
        if attr_type == 0x0001 && val.len() >= 8 && val[1] == 0x01 {
            let port = u16::from_be_bytes([val[2], val[3]]);
            let ip = Ipv4Addr::new(val[4], val[5], val[6], val[7]);
            return Some(SocketAddr::new(IpAddr::V4(ip), port));
        }
        let padded = (attr_len + 3) & !3;
        offset += padded;
    }
    None
}

/// Probes a single STUN binding for joiners so they can share a P2P UDP candidate.
pub async fn probe_stun_nat_single(stun_servers: &[String]) -> (Option<UdpSocket>, Option<String>) {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
        return (None, None);
    };
    let server = stun_servers
        .first()
        .map(String::as_str)
        .unwrap_or("stun.cloudflare.com:3478");
    match stun_binding_on_socket(&sock, server).await {
        Ok(addr) => (Some(sock), Some(addr.to_string())),
        Err(_) => (None, None),
    }
}

/// Probes connectivity methods in order: IPv6, UPnP, NAT-PMP, STUN NAT behavior, and LAN IPv4.
pub async fn probe_host_connectivity(
    port: u16,
    stun_servers: &[String],
) -> (ConnectivityReport, Option<Arc<UdpSocket>>) {
    let client = crate::mc::http();
    let mut checks = Vec::new();
    let mut candidates = Vec::new();
    let mut best_mode = "lan_only".to_string();
    let mut reachable_externally = false;

    let local_v4 = detect_local_ipv4();
    if let Some(v4) = local_v4 {
        candidates.push(ConnectivityCandidate {
            kind: "lan_ipv4".into(),
            addr: format!("{v4}:{port}"),
            priority: 30,
        });
    }

    // 1. Global IPv6
    if let Some(v6) = detect_global_ipv6() {
        checks.push(ConnectivityCheck {
            method: "IPv6 Direct".into(),
            status: "ok".into(),
            detail: format!("Public IPv6 detected: [{v6}]:{port}"),
        });
        candidates.push(ConnectivityCandidate {
            kind: "ipv6_direct".into(),
            addr: format!("[{v6}]:{port}"),
            priority: 100,
        });
        best_mode = "ipv6_direct".into();
        reachable_externally = true;
    } else {
        checks.push(ConnectivityCheck {
            method: "IPv6 Direct".into(),
            status: "unavailable".into(),
            detail: "No global IPv6 address detected on active interface.".into(),
        });
    }

    // 2. UPnP / NAT-PMP automatic port mapping
    if let Some(v4) = local_v4 {
        match try_upnp_port_map(&client, v4, port).await {
            Ok(ext_ip) => {
                checks.push(ConnectivityCheck {
                    method: "UPnP Port Map".into(),
                    status: "ok".into(),
                    detail: format!("Mapped TCP {port} via router UPnP -> {ext_ip}:{port}"),
                });
                candidates.push(ConnectivityCandidate {
                    kind: "upnp_ipv4".into(),
                    addr: format!("{ext_ip}:{port}"),
                    priority: 90,
                });
                if !reachable_externally {
                    best_mode = "upnp_direct".into();
                    reachable_externally = true;
                }
            }
            Err(err) => {
                checks.push(ConnectivityCheck {
                    method: "UPnP Port Map".into(),
                    status: "failed".into(),
                    detail: err,
                });
                match try_nat_pmp_map(v4, port).await {
                    Ok(ext_ip) => {
                        checks.push(ConnectivityCheck {
                            method: "NAT-PMP Port Map".into(),
                            status: "ok".into(),
                            detail: format!("Mapped TCP {port} via NAT-PMP -> {ext_ip}:{port}"),
                        });
                        candidates.push(ConnectivityCandidate {
                            kind: "natpmp_ipv4".into(),
                            addr: format!("{ext_ip}:{port}"),
                            priority: 85,
                        });
                        if !reachable_externally {
                            best_mode = "natpmp_direct".into();
                            reachable_externally = true;
                        }
                    }
                    Err(pmp_err) => {
                        checks.push(ConnectivityCheck {
                            method: "NAT-PMP Port Map".into(),
                            status: "unavailable".into(),
                            detail: pmp_err,
                        });
                    }
                }
            }
        }
    }

    // 3. P2P NAT Traversal STUN probe
    let mut p2p_socket: Option<Arc<UdpSocket>> = None;
    let mut symmetric_nat = false;
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await {
        let s1 = stun_servers
            .first()
            .map(String::as_str)
            .unwrap_or("stun.cloudflare.com:3478");
        match stun_binding_on_socket(&sock, s1).await {
            Ok(addr1) => {
                if let Some(s2) = stun_servers.get(1)
                    && let Ok(addr2) = stun_binding_on_socket(&sock, s2).await
                    && addr1 != addr2
                {
                    symmetric_nat = true;
                }
                if symmetric_nat {
                    checks.push(ConnectivityCheck {
                        method: "P2P NAT Traversal (STUN)".into(),
                        status: "failed".into(),
                        detail: format!(
                            "Symmetric NAT detected ({addr1} changed across STUN servers). Direct UDP hole punching will likely fail."
                        ),
                    });
                } else {
                    checks.push(ConnectivityCheck {
                        method: "P2P NAT Traversal (STUN)".into(),
                        status: "ok".into(),
                        detail: format!("Cone/endpoint-independent NAT ready at {addr1}"),
                    });
                    candidates.push(ConnectivityCandidate {
                        kind: "p2p_udp".into(),
                        addr: addr1.to_string(),
                        priority: 70,
                    });
                    if !reachable_externally {
                        best_mode = "p2p_nat_traversal".into();
                        reachable_externally = true;
                    }
                    p2p_socket = Some(Arc::new(sock));
                }
            }
            Err(e) => {
                checks.push(ConnectivityCheck {
                    method: "P2P NAT Traversal (STUN)".into(),
                    status: "failed".into(),
                    detail: format!("Could not reach STUN server: {e}"),
                });
            }
        }
    }

    let (summary, fallback_reason) = match best_mode.as_str() {
        "ipv6_direct" => (
            "Direct IPv6 connectivity active. Friends with IPv6 can connect directly with zero relay.",
            None,
        ),
        "upnp_direct" | "natpmp_direct" => (
            "Automatic router port mapping succeeded. Friends can join directly via your public IPv4.",
            None,
        ),
        "p2p_nat_traversal" => (
            "Direct router port mapping was unavailable, so Fugo prepared P2P NAT traversal (UDP hole punching + local bridge).",
            None,
        ),
        _ => {
            let reason = if symmetric_nat {
                "Your network uses Symmetric NAT (or Carrier-Grade NAT), has no public IPv6, and rejected UPnP/NAT-PMP port mapping. Direct and P2P connections from outside your LAN are blocked by your router/ISP."
            } else {
                "No public IPv6, router UPnP/NAT-PMP, or STUN P2P candidate succeeded. Only same-LAN players can join unless you start a tunneler."
            };
            (
                "LAN-only right now — external direct & P2P connectivity failed. Enable a Tunneler fallback below to let remote friends join.",
                Some(reason.to_string()),
            )
        }
    };

    (
        ConnectivityReport {
            mode: best_mode,
            reachable_externally,
            summary: summary.to_string(),
            fallback_reason,
            checks,
            candidates,
        },
        p2p_socket,
    )
}

/// Host-side P2P UDP <-> local Minecraft server TCP bridge.
/// Accepts peer punch/stream frames and forwards TCP traffic to `127.0.0.1:mc_port`.
pub async fn run_host_p2p_bridge(
    udp: Arc<UdpSocket>,
    mc_port: u16,
    mut peer_rx: mpsc::UnboundedReceiver<SocketAddr>,
    mut shutdown: watch::Receiver<bool>,
) {
    let streams: Arc<Mutex<HashMap<(SocketAddr, u32), mpsc::UnboundedSender<Vec<u8>>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let mut punch_targets: Vec<SocketAddr> = Vec::new();
    let mut buf = [0u8; 2048];
    let mut punch_tick = tokio::time::interval(Duration::from_secs(2));

    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() { break; }
            }
            Some(peer) = peer_rx.recv() => {
                if !punch_targets.contains(&peer) {
                    punch_targets.push(peer);
                }
                let mut pkt = Vec::with_capacity(13);
                pkt.extend_from_slice(P2P_MAGIC);
                pkt.extend_from_slice(&0u32.to_be_bytes());
                pkt.extend_from_slice(&0u32.to_be_bytes());
                pkt.push(FRAME_PUNCH);
                let _ = udp.send_to(&pkt, peer).await;
            }
            _ = punch_tick.tick() => {
                let mut pkt = Vec::with_capacity(13);
                pkt.extend_from_slice(P2P_MAGIC);
                pkt.extend_from_slice(&0u32.to_be_bytes());
                pkt.extend_from_slice(&0u32.to_be_bytes());
                pkt.push(FRAME_PUNCH);
                for peer in &punch_targets {
                    let _ = udp.send_to(&pkt, *peer).await;
                }
            }
            res = udp.recv_from(&mut buf) => {
                let Ok((n, peer)) = res else { continue };
                if n < 13 || &buf[..4] != P2P_MAGIC {
                    continue;
                }
                let stream_id = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
                let kind = buf[12];
                let payload = buf[13..n].to_vec();

                if kind == FRAME_PUNCH {
                    if !punch_targets.contains(&peer) {
                        punch_targets.push(peer);
                    }
                    continue;
                }

                if kind == FRAME_SYN {
                    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
                    streams.lock().await.insert((peer, stream_id), tx);
                    let udp_out = udp.clone();
                    let streams_ref = streams.clone();
                    tokio::spawn(async move {
                        let Ok(mut tcp) = TcpStream::connect(("127.0.0.1", mc_port)).await else {
                            send_p2p_frame(&udp_out, peer, stream_id, FRAME_FIN, &[]).await;
                            streams_ref.lock().await.remove(&(peer, stream_id));
                            return;
                        };
                        let (mut r, mut w) = tcp.split();
                        let udp_r = udp_out.clone();
                        let read_task = async move {
                            let mut tbuf = [0u8; 1100];
                            loop {
                                match r.read(&mut tbuf).await {
                                    Ok(0) | Err(_) => {
                                        send_p2p_frame(&udp_r, peer, stream_id, FRAME_FIN, &[]).await;
                                        break;
                                    }
                                    Ok(m) => {
                                        send_p2p_frame(&udp_r, peer, stream_id, FRAME_DATA, &tbuf[..m]).await;
                                    }
                                }
                            }
                        };
                        let write_task = async move {
                            while let Some(chunk) = rx.recv().await {
                                if w.write_all(&chunk).await.is_err() {
                                    break;
                                }
                            }
                        };
                        tokio::select! {
                            _ = read_task => {},
                            _ = write_task => {},
                        }
                        streams_ref.lock().await.remove(&(peer, stream_id));
                    });
                } else if kind == FRAME_DATA {
                    if let Some(tx) = streams.lock().await.get(&(peer, stream_id)).cloned() {
                        let _ = tx.send(payload);
                    }
                } else if kind == FRAME_FIN {
                    streams.lock().await.remove(&(peer, stream_id));
                }
            }
        }
    }
}

/// Joiner-side local TCP loopback proxy -> P2P UDP tunnel to the host.
pub async fn start_joiner_p2p_proxy(
    udp: Arc<UdpSocket>,
    host_udp: SocketAddr,
    mut shutdown: watch::Receiver<bool>,
) -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Failed binding local P2P tunnel port: {e}"))?;
    let local_port = listener.local_addr().map_err(|e| e.to_string())?.port();

    // Initial punch burst
    for _ in 0..3 {
        send_p2p_frame(&udp, host_udp, 0, FRAME_PUNCH, &[]).await;
    }

    tokio::spawn(async move {
        let streams: Arc<Mutex<HashMap<u32, mpsc::UnboundedSender<Vec<u8>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let mut next_stream_id: u32 = 1;
        let mut ubuf = [0u8; 2048];
        let mut punch_tick = tokio::time::interval(Duration::from_secs(2));

        loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() { break; }
                }
                _ = punch_tick.tick() => {
                    send_p2p_frame(&udp, host_udp, 0, FRAME_PUNCH, &[]).await;
                }
                res = listener.accept() => {
                    let Ok((mut tcp, _)) = res else { continue };
                    let sid = next_stream_id;
                    next_stream_id = next_stream_id.wrapping_add(1).max(1);
                    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
                    streams.lock().await.insert(sid, tx);
                    send_p2p_frame(&udp, host_udp, sid, FRAME_SYN, &[]).await;

                    let udp_out = udp.clone();
                    let streams_ref = streams.clone();
                    tokio::spawn(async move {
                        let (mut r, mut w) = tcp.split();
                        let udp_r = udp_out.clone();
                        let read_task = async move {
                            let mut tbuf = [0u8; 1100];
                            loop {
                                match r.read(&mut tbuf).await {
                                    Ok(0) | Err(_) => {
                                        send_p2p_frame(&udp_r, host_udp, sid, FRAME_FIN, &[]).await;
                                        break;
                                    }
                                    Ok(m) => {
                                        send_p2p_frame(&udp_r, host_udp, sid, FRAME_DATA, &tbuf[..m]).await;
                                    }
                                }
                            }
                        };
                        let write_task = async move {
                            while let Some(chunk) = rx.recv().await {
                                if w.write_all(&chunk).await.is_err() {
                                    break;
                                }
                            }
                        };
                        tokio::select! {
                            _ = read_task => {},
                            _ = write_task => {},
                        }
                        streams_ref.lock().await.remove(&sid);
                    });
                }
                res = udp.recv_from(&mut ubuf) => {
                    let Ok((n, _)) = res else { continue };
                    if n < 13 || &ubuf[..4] != P2P_MAGIC {
                        continue;
                    }
                    let sid = u32::from_be_bytes([ubuf[4], ubuf[5], ubuf[6], ubuf[7]]);
                    let kind = ubuf[12];
                    if kind == FRAME_DATA {
                        if let Some(tx) = streams.lock().await.get(&sid).cloned() {
                            let _ = tx.send(ubuf[13..n].to_vec());
                        }
                    } else if kind == FRAME_FIN {
                        streams.lock().await.remove(&sid);
                    }
                }
            }
        }
    });

    Ok(local_port)
}

async fn send_p2p_frame(udp: &UdpSocket, target: SocketAddr, stream_id: u32, kind: u8, payload: &[u8]) {
    let mut pkt = Vec::with_capacity(13 + payload.len());
    pkt.extend_from_slice(P2P_MAGIC);
    pkt.extend_from_slice(&stream_id.to_be_bytes());
    pkt.extend_from_slice(&0u32.to_be_bytes());
    pkt.push(kind);
    pkt.extend_from_slice(payload);
    let _ = udp.send_to(&pkt, target).await;
}

/// Checks if a TCP endpoint is directly reachable within 1.8s.
pub async fn test_tcp_reachable(addr: &str) -> bool {
    timeout(Duration::from_millis(1800), TcpStream::connect(addr))
        .await
        .is_ok_and(|r| r.is_ok())
}

#[derive(Clone, Debug)]
pub enum TunnelerOutputEvent {
    Addr(String),
    Hint(String),
}

fn emit_tunneler_log(app: &AppHandle, sid: &str, text: &str, level: &str) {
    let _ = app.emit(
        "server-log",
        ServerLogEvent {
            server_id: sid.to_string(),
            text: format!("[tunneler] {text}"),
            level: level.to_string(),
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
        },
    );
}

fn strip_ansi_simple(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for ch in chars.by_ref() {
                    if ('@'..='~').contains(&ch) {
                        break;
                    }
                }
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// Lists supported tunnelers for external sharing (free, zero-setup ones first).
pub fn detect_tunnelers() -> Vec<TunnelerTool> {
    let ssh_ready = find_on_path("ssh").is_some();
    let pinggy_tool = TunnelerTool {
        id: "pinggy".to_string(),
        label: "Pinggy (Free · Zero Install)".to_string(),
        available: ssh_ready,
        binary_path: find_on_path("ssh"),
        note: "Free TCP tunnel over built-in SSH (no download, auto-renews cleanly).".to_string(),
        can_auto_install: false,
    };

    let specs = [
        (
            "bore",
            "bore (Free · Zero Setup)",
            "Free open-source TCP tunnel with no signup. Fugo downloads and runs it automatically.",
            true,
        ),
        (
            "playit",
            "playit.gg (Free Minecraft)",
            "Free dedicated Minecraft tunnel agent. Fugo downloads it automatically (1-time claim link).",
            true,
        ),
        (
            "cloudflared",
            "Cloudflare Quick Tunnel (Free)",
            "Free quick tunnel via cloudflared. Fugo downloads it automatically.",
            true,
        ),
        (
            "ngrok",
            "ngrok",
            "TCP tunnel (requires your own ngrok account & auth token).",
            false,
        ),
        (
            "tailscale",
            "Tailscale",
            "Private mesh VPN — share your Tailscale IP directly with friends.",
            false,
        ),
    ];
    let mut list = vec![pinggy_tool];
    list.extend(specs.into_iter().map(|(id, label, note, can_auto_install)| {
        let binary_path = find_tunneler_binary(id);
        TunnelerTool {
            id: id.to_string(),
            label: label.to_string(),
            available: binary_path.is_some(),
            binary_path,
            note: note.to_string(),
            can_auto_install,
        }
    }));
    list
}

pub fn find_tunneler_binary(bin: &str) -> Option<String> {
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{bin}.exe"), bin.to_string()]
    } else {
        vec![bin.to_string()]
    };
    let local_root = tunnelers_root();
    for name in &names {
        let cached = local_root.join(name);
        if cached.is_file() {
            return Some(cached.to_string_lossy().to_string());
        }
    }
    find_on_path(bin)
}

fn find_on_path(bin: &str) -> Option<String> {
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{bin}.exe"), bin.to_string()]
    } else {
        vec![bin.to_string()]
    };
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in &names {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand.to_string_lossy().to_string());
            }
        }
    }
    None
}

async fn ensure_tunneler_binary(
    tool: &str,
    app: &AppHandle,
    server_id: &str,
) -> Result<String, String> {
    if let Some(existing) = find_tunneler_binary(tool) {
        return Ok(existing);
    }

    let (repo, exe_name): (&str, &str) = match tool {
        "bore" => ("ekzhang/bore", if cfg!(windows) { "bore.exe" } else { "bore" }),
        "playit" => (
            "playit-cloud/playit-agent",
            if cfg!(windows) { "playit.exe" } else { "playit" },
        ),
        "cloudflared" => (
            "cloudflare/cloudflared",
            if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" },
        ),
        _ => {
            return Err(format!(
                "'{tool}' is not installed on your system. Pick bore or playit.gg instead for automatic free setup."
            ));
        }
    };

    emit_tunneler_log(
        app,
        server_id,
        &format!("Setting up free tunneler '{tool}' automatically..."),
        "info",
    );

    let client = crate::mc::http();
    let rel: Value = client
        .get(format!("https://api.github.com/repos/{repo}/releases/latest"))
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not fetch {tool} release: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let assets = rel
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("No downloadable assets found for {tool}."))?;

    let asset = pick_tunneler_asset(tool, assets)
        .ok_or_else(|| format!("No prebuilt {tool} download found for this OS/architecture."))?;
    let name = asset
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(exe_name);
    let url = asset
        .get("browser_download_url")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing download URL for {tool}."))?;

    emit_tunneler_log(app, server_id, &format!("Downloading {name}..."), "info");
    let bytes = client
        .get(url)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Failed downloading {tool}: {e}"))?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;

    let dir = tunnelers_root();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| e.to_string())?;
    let dest = dir.join(exe_name);
    install_tunneler_bytes(name, &bytes, &dir, &dest).await?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
    }

    emit_tunneler_log(app, server_id, &format!("{tool} is ready."), "info");
    Ok(dest.to_string_lossy().to_string())
}

fn pick_tunneler_asset<'a>(tool: &str, assets: &'a [Value]) -> Option<&'a Value> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;

    let matches_arch = |n: &str| -> bool {
        if arch == "aarch64" {
            n.contains("aarch64") || n.contains("arm64")
        } else {
            n.contains("x86_64") || n.contains("amd64") || n.contains("x64")
        }
    };

    let matches_os = |n: &str| -> bool {
        match os {
            "linux" => n.contains("linux") && !n.contains(".deb") && !n.contains(".rpm"),
            "windows" => n.contains("windows") && !n.contains(".msi"),
            "macos" => (n.contains("apple-darwin") || n.contains("darwin") || n.contains("macos")) && !n.contains(".pkg"),
            _ => false,
        }
    };

    assets.iter().find(|a| {
        let n = a.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase();
        let playit_pref = if tool == "playit" && os == "linux" {
            n.contains("playit-cli") || !n.contains("gui")
        } else {
            true
        };
        let cloud_pref = if tool == "cloudflared" {
            !n.contains("fips")
        } else {
            true
        };
        !n.ends_with(".sha256")
            && !n.ends_with(".sig")
            && playit_pref
            && cloud_pref
            && matches_os(&n)
            && matches_arch(&n)
    })
}

async fn install_tunneler_bytes(
    asset_name: &str,
    bytes: &[u8],
    work_dir: &PathBuf,
    dest: &PathBuf,
) -> Result<(), String> {
    let lower = asset_name.to_lowercase();
    let part = dest.with_extension("part");
    if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let archive = work_dir.join(asset_name);
        tokio::fs::write(&archive, bytes).await.map_err(|e| e.to_string())?;
        let dec = flate2::read::GzDecoder::new(std::fs::File::open(&archive).map_err(|e| e.to_string())?);
        let mut found = false;
        for entry in tar::Archive::new(dec).entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            if entry.header().entry_type().is_file() {
                let p = entry.path().map_err(|e| e.to_string())?;
                if p.file_name().is_some() {
                    entry.unpack(&part).map_err(|e| e.to_string())?;
                    found = true;
                    break;
                }
            }
        }
        let _ = tokio::fs::remove_file(&archive).await;
        if !found {
            return Err(format!("No binary found inside {asset_name}."));
        }
        tokio::fs::rename(&part, dest).await.map_err(|e| e.to_string())?;
    } else if lower.ends_with(".zip") {
        let archive = work_dir.join(asset_name);
        tokio::fs::write(&archive, bytes).await.map_err(|e| e.to_string())?;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&archive).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let mut found = false;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
            if !entry.is_dir() {
                let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
                found = true;
                break;
            }
        }
        let _ = tokio::fs::remove_file(&archive).await;
        if !found {
            return Err(format!("No binary found inside {asset_name}."));
        }
        tokio::fs::rename(&part, dest).await.map_err(|e| e.to_string())?;
    } else {
        tokio::fs::write(&part, bytes).await.map_err(|e| e.to_string())?;
        tokio::fs::rename(&part, dest).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn ensure_empty_ssh_askpass() -> Result<PathBuf, String> {
    let dir = tunnelers_root();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if cfg!(windows) {
        let script = dir.join("fugo-askpass.cmd");
        std::fs::write(&script, "@echo off\r\necho.\r\n").map_err(|e| e.to_string())?;
        Ok(script)
    } else {
        let script = dir.join("fugo-askpass.sh");
        std::fs::write(&script, "#!/bin/sh\nprintf '\\n'\n").map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700));
        }
        Ok(script)
    }
}

/// Spawns a managed tunneler fallback process and streams parsed endpoints/hints via `event_tx`.
pub async fn spawn_tunneler(
    app: AppHandle,
    server_id: String,
    tool: &str,
    port: u16,
    custom_cmd: Option<&str>,
    event_tx: mpsc::UnboundedSender<TunnelerOutputEvent>,
) -> Result<tokio::process::Child, String> {
    let mut cmd = match tool {
        "pinggy" => {
            let ssh_bin = find_on_path("ssh")
                .ok_or_else(|| "OpenSSH ('ssh') was not found on PATH; use bore instead.".to_string())?;
            let askpass = ensure_empty_ssh_askpass()?;
            emit_tunneler_log(&app, &server_id, "Connecting free Pinggy TCP tunnel via SSH...", "info");
            let mut c = Command::new(ssh_bin);
            c.args([
                "-T",
                "-p",
                "443",
                "-o",
                "StrictHostKeyChecking=no",
                "-o",
                "UserKnownHostsFile=/dev/null",
                "-o",
                "PubkeyAuthentication=no",
                "-o",
                "ConnectTimeout=10",
                "-o",
                "ServerAliveInterval=30",
                "-R",
                &format!("0:127.0.0.1:{port}"),
                "tcp@free.pinggy.io",
            ])
            .env("SSH_ASKPASS", askpass)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env("DISPLAY", "fugo:0");
            c
        }
        "bore" => {
            let bin = ensure_tunneler_binary("bore", &app, &server_id).await?;
            let mut c = Command::new(bin);
            c.args(["local", &port.to_string(), "--to", "bore.pub"]);
            c
        }
        "playit" => {
            let bin = ensure_tunneler_binary("playit", &app, &server_id).await?;
            let mut c = Command::new(bin);
            c.arg("--stdout");
            c
        }
        "cloudflared" => {
            let bin = ensure_tunneler_binary("cloudflared", &app, &server_id).await?;
            let mut c = Command::new(bin);
            c.args(["tunnel", "--url", &format!("tcp://127.0.0.1:{port}")]);
            c
        }
        "ngrok" => {
            let bin = ensure_tunneler_binary("ngrok", &app, &server_id).await?;
            let mut c = Command::new(bin);
            c.args(["tcp", &port.to_string(), "--log=stdout"]);
            c
        }
        "custom" => {
            let raw = custom_cmd
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Custom tunneler command is empty.".to_string())?;
            let expanded = raw.replace("{port}", &port.to_string());
            let parts = crate::platform::split_command_args(&expanded);
            let (bin, args) = parts
                .split_first()
                .ok_or_else(|| "Invalid custom tunneler command.".to_string())?;
            let mut c = Command::new(bin);
            c.args(args);
            c
        }
        other => return Err(format!("Unsupported tunneler '{other}'")),
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::platform::no_window_tokio(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not start tunneler '{tool}': {e}"))?;

    if let Some(stdout) = child.stdout.take() {
        let app_c = app.clone();
        let sid = server_id.clone();
        let tx = event_tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let clean = strip_ansi_simple(&line);
                if clean.trim().is_empty() {
                    continue;
                }
                if let Some(addr) = extract_tunneler_addr(&clean) {
                    let _ = tx.send(TunnelerOutputEvent::Addr(addr));
                }
                if let Some(hint) = extract_tunneler_hint(&clean) {
                    let _ = tx.send(TunnelerOutputEvent::Hint(hint));
                }
                emit_tunneler_log(&app_c, &sid, &clean, "info");
            }
        });
    }

    if let Some(stderr) = child.stderr.take() {
        let app_c = app;
        let sid = server_id;
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let clean = strip_ansi_simple(&line);
                if clean.trim().is_empty() {
                    continue;
                }
                if let Some(addr) = extract_tunneler_addr(&clean) {
                    let _ = event_tx.send(TunnelerOutputEvent::Addr(addr));
                }
                if let Some(hint) = extract_tunneler_hint(&clean) {
                    let _ = event_tx.send(TunnelerOutputEvent::Hint(hint));
                }
                emit_tunneler_log(&app_c, &sid, &clean, "info");
            }
        });
    }

    Ok(child)
}

/// Extracts `host:port` endpoints printed by bore, ngrok, playit, or cloudflared.
pub fn extract_tunneler_addr(line: &str) -> Option<String> {
    let lower = line.to_lowercase();
    for raw_token in line.split_whitespace() {
        let token = raw_token.rsplit_once('=').map(|(_, v)| v).unwrap_or(raw_token);
        let cleaned = token
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != ':' && c != '-' && c != '/')
            .trim_start_matches("tcp://")
            .trim_start_matches("https://");
        if let Some((host, port_str)) = cleaned.rsplit_once(':')
            && let Ok(p) = port_str.parse::<u16>()
            && p > 0
            && host.contains('.')
            && !host.starts_with("127.")
            && !host.starts_with("0.0.0.0")
            && (raw_token.starts_with("tcp://")
                || lower.contains("pinggy")
                || lower.contains("listening")
                || lower.contains("tunnel")
                || lower.contains("bore.pub")
                || lower.contains("ngrok")
                || lower.contains("playit")
                || lower.contains("ply.gg")
                || lower.contains("joinmc.link")
                || lower.contains("trycloudflare.com")
                || lower.contains("address")
                || lower.contains("allocation")
                || lower.contains("forward"))
        {
            return Some(format!("{host}:{p}"));
        }
        if cleaned.ends_with(".joinmc.link") && lower.contains("joinmc.link") {
            return Some(cleaned.to_string());
        }
    }
    None
}

/// Extracts interactive claim or setup URLs (such as playit.gg claim links) from tunneler output.
pub fn extract_tunneler_hint(line: &str) -> Option<String> {
    for raw_token in line.split_whitespace() {
        let trimmed = raw_token.trim_matches(|c: char| c == ',' || c == '.' || c == ')' || c == ']' || c == '"');
        if trimmed.starts_with("https://playit.gg/claim/") {
            return Some(format!("Claim tunnel once in browser: {trimmed}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stun_xor_mapped_address_decodes_cleanly() {
        let tx = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        // Build a valid STUN Binding Response with XOR-MAPPED-ADDRESS for 203.0.113.5:41920
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&0x0101u16.to_be_bytes());
        pkt.extend_from_slice(&12u16.to_be_bytes());
        pkt.extend_from_slice(&0x2112A442u32.to_be_bytes());
        pkt.extend_from_slice(&tx);
        // Attribute 0x0020, len 8
        pkt.extend_from_slice(&0x0020u16.to_be_bytes());
        pkt.extend_from_slice(&8u16.to_be_bytes());
        pkt.push(0);
        pkt.push(1); // IPv4
        pkt.extend_from_slice(&(41920u16 ^ 0x2112).to_be_bytes());
        pkt.extend_from_slice(&[203 ^ 0x21, 0 ^ 0x12, 113 ^ 0xA4, 5 ^ 0x42]);

        let parsed = parse_stun_binding_response(&pkt, &tx).unwrap();
        assert_eq!(parsed, "203.0.113.5:41920".parse::<SocketAddr>().unwrap());
    }

    #[test]
    fn upnp_xml_extracts_wan_ip_connection_control_url() {
        let xml = r#"<root><device><serviceList><service>
            <serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>
            <controlURL>/ctl/IPConn</controlURL>
        </service></serviceList></device></root>"#;
        let (st, ctrl) = extract_upnp_control_url(xml).unwrap();
        assert_eq!(st, "urn:schemas-upnp-org:service:WANIPConnection:1");
        assert_eq!(ctrl, "/ctl/IPConn");
    }

    #[test]
    fn extracts_bore_and_ngrok_addresses() {
        assert_eq!(
            extract_tunneler_addr("listening at bore.pub:41234"),
            Some("bore.pub:41234".to_string())
        );
        assert_eq!(
            extract_tunneler_addr("started tunnel url=tcp://0.tcp.ngrok.io:18492"),
            Some("0.tcp.ngrok.io:18492".to_string())
        );
        assert_eq!(
            extract_tunneler_addr("tcp://bkgnp-49-206-23-95.run.pinggy-free.link:33725"),
            Some("bkgnp-49-206-23-95.run.pinggy-free.link:33725".to_string())
        );
        assert_eq!(
            extract_tunneler_addr("tunnel address quiet-stone.gl.at.ply.gg:19402"),
            Some("quiet-stone.gl.at.ply.gg:19402".to_string())
        );
        assert_eq!(
            extract_tunneler_hint("Visit https://playit.gg/claim/abc123 to finish"),
            Some("Claim tunnel once in browser: https://playit.gg/claim/abc123".to_string())
        );
        assert_eq!(extract_tunneler_addr("listening at 127.0.0.1:25565"), None);
    }
}
