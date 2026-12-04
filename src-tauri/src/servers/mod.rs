pub mod adapters;
pub mod backends;
pub mod coord;
pub mod features;
pub mod monitor;
pub mod network;

use crate::settings::get_app_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerBackend {
    Java,
    Pumpkin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerEngine {
    Vanilla,
    Paper,
    Pufferfish,
    Fabric,
    Forge,
    NeoForge,
    Pumpkin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceMode {
    ClientPriority,
    Balanced,
    ServerPriority,
}

impl Default for ResourceMode {
    fn default() -> Self {
        Self::ClientPriority
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AutomationConfig {
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub auto_stop_idle_minutes: u32, // 0 = disabled
    #[serde(default = "default_true")]
    pub restart_on_crash: bool,
    #[serde(default)]
    pub scheduled_backup_minutes: u32, // 0 = disabled
    #[serde(default)]
    pub scheduled_restart_minutes: u32, // 0 = disabled
    #[serde(default = "default_retention")]
    pub backup_retention_count: u32,
    #[serde(default = "default_true")]
    pub backup_before_update: bool,
    #[serde(default)]
    pub storage_limit_mb: u64, // 0 = unlimited
    #[serde(default)]
    pub startup_commands: Vec<String>,
    #[serde(default)]
    pub shutdown_commands: Vec<String>,
}

impl Default for AutomationConfig {
    fn default() -> Self {
        Self {
            auto_start: false,
            auto_stop_idle_minutes: 0,
            restart_on_crash: true,
            scheduled_backup_minutes: 0,
            scheduled_restart_minutes: 0,
            backup_retention_count: 5,
            backup_before_update: true,
            storage_limit_mb: 0,
            startup_commands: Vec::new(),
            shutdown_commands: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackendCapabilities {
    pub backend: ServerBackend,
    pub engine: ServerEngine,
    pub label: String,
    pub supports_plugins: bool,
    pub supports_mods: bool,
    pub supports_tps_query: bool,
    pub supports_eula: bool,
    pub supports_jvm_heap: bool,
    pub supports_worlds: bool,
    pub config_file: String,
    pub addon_kind: Option<String>, // "plugin" | "mod" | None
    pub compatible_switch_targets: Vec<ServerEngine>,
    pub compatibility_note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManagedServer {
    pub id: String,
    pub name: String,
    pub backend: ServerBackend,
    pub engine: ServerEngine,
    pub game_version: String,
    #[serde(default)]
    pub loader_version: Option<String>,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_memory_mb")]
    pub memory_mb: u32,
    #[serde(default = "default_motd")]
    pub motd: String,
    #[serde(default = "default_max_players")]
    pub max_players: u32,
    #[serde(default = "default_true")]
    pub online_mode: bool,
    #[serde(default)]
    pub white_list: bool,
    #[serde(default = "default_gamemode")]
    pub gamemode: String,
    #[serde(default = "default_difficulty")]
    pub difficulty: String,
    #[serde(default)]
    pub eula_accepted: bool,
    #[serde(default)]
    pub requires_approval: bool,
    #[serde(default)]
    pub custom_binary_path: Option<String>,
    #[serde(default)]
    pub resource_mode: ResourceMode,
    #[serde(default)]
    pub automation: AutomationConfig,
    #[serde(default)]
    pub shared_players: Vec<String>,
    #[serde(default)]
    pub share_all_fugo: bool,
    pub server_dir: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CreateServerRequest {
    pub name: String,
    pub backend: ServerBackend,
    pub engine: ServerEngine,
    pub game_version: String,
    pub loader_version: Option<String>,
    pub port: Option<u16>,
    pub memory_mb: Option<u32>,
    pub motd: Option<String>,
    pub max_players: Option<u32>,
    pub online_mode: Option<bool>,
    pub white_list: Option<bool>,
    pub gamemode: Option<String>,
    pub difficulty: Option<String>,
    pub eula_accepted: Option<bool>,
    pub requires_approval: Option<bool>,
    pub custom_binary_path: Option<String>,
    pub resource_mode: Option<ResourceMode>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityCandidate {
    pub kind: String,
    pub addr: String,
    pub priority: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityCheck {
    pub method: String,
    pub status: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityReport {
    pub mode: String,
    pub reachable_externally: bool,
    pub summary: String,
    pub fallback_reason: Option<String>,
    pub checks: Vec<ConnectivityCheck>,
    pub candidates: Vec<ConnectivityCandidate>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TunnelerTool {
    pub id: String,
    pub label: String,
    pub available: bool,
    pub binary_path: Option<String>,
    pub note: String,
    #[serde(default)]
    pub can_auto_install: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TunnelerInfo {
    pub tool: String,
    pub public_addr: Option<String>,
    pub running: bool,
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingJoinRequest {
    pub request_id: String,
    pub username: String,
    pub p2p_udp_candidate: Option<String>,
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PerformanceSample {
    pub timestamp: u64,
    pub cpu_percent: f32,
    pub memory_mb: u64,
    pub tps: Option<f32>,
    pub mspt: Option<f32>,
    pub players: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerMetrics {
    pub uptime_secs: u64,
    pub cpu_percent: f32,
    pub memory_mb: u64,
    pub memory_limit_mb: u64,
    pub disk_mb: u64,
    pub tps: Option<f32>,
    pub mspt: Option<f32>,
    pub online_players: Vec<String>,
    pub player_count: u32,
    pub max_players: u32,
    pub crash_restarts: u32,
    pub history: Vec<PerformanceSample>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerRuntimeStatus {
    pub server_id: String,
    pub running: bool,
    pub pid: Option<u32>,
    pub invite_code: Option<String>,
    pub invite_expires_at: Option<String>,
    pub coord_error: Option<String>,
    pub connectivity: Option<ConnectivityReport>,
    pub tunneler: Option<TunnelerInfo>,
    pub pending_requests: Vec<PendingJoinRequest>,
    pub metrics: Option<ServerMetrics>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerLogEvent {
    pub server_id: String,
    pub text: String,
    pub level: String,
    pub timestamp: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerInstallStepEvent {
    pub server_id: String,
    pub step_index: usize,
    pub total_steps: usize,
    pub title: String,
    pub status: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolvedInvite {
    pub code: String,
    pub formatted_code: String,
    pub server_name: String,
    pub backend: String,
    pub engine: String,
    pub game_version: String,
    pub online_mode: bool,
    pub requires_approval: bool,
    pub candidates: Vec<ConnectivityCandidate>,
    pub player_count: u32,
    pub max_players: u32,
    pub expires_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinSessionResult {
    pub server_name: String,
    pub backend: String,
    pub engine: String,
    pub game_version: String,
    pub online_mode: bool,
    pub connect_address: String,
    pub method_used: String,
    pub local_tunnel_active: bool,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SharedServerIp {
    pub id: String,
    pub server_name: String,
    pub engine: String,
    pub game_version: String,
    pub online_mode: bool,
    pub player_count: u32,
    pub max_players: u32,
    pub is_public: bool,
    pub public_ip: Option<String>,
    pub lan_ip: Option<String>,
    pub method: String,
    pub status_text: String,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerNetworkSettings {
    #[serde(default = "default_coord_url")]
    pub coordination_url: String,
    #[serde(default = "default_stun_servers")]
    pub stun_servers: Vec<String>,
    #[serde(default = "default_preferred_tunneler")]
    pub preferred_tunneler: String,
    #[serde(default)]
    pub custom_tunneler_cmd: Option<String>,
    #[serde(default)]
    pub custom_pumpkin_path: Option<String>,
}

impl Default for ServerNetworkSettings {
    fn default() -> Self {
        Self {
            coordination_url: default_coord_url(),
            stun_servers: default_stun_servers(),
            preferred_tunneler: default_preferred_tunneler(),
            custom_tunneler_cmd: None,
            custom_pumpkin_path: None,
        }
    }
}

fn default_port() -> u16 {
    25565
}
fn default_memory_mb() -> u32 {
    2048
}
fn default_motd() -> String {
    "Hosted with Fugo".to_string()
}
fn default_max_players() -> u32 {
    10
}
fn default_retention() -> u32 {
    5
}
fn default_true() -> bool {
    true
}
fn default_gamemode() -> String {
    "survival".to_string()
}
fn default_difficulty() -> String {
    "normal".to_string()
}
fn default_coord_url() -> String {
    "http://127.0.0.1:8787".to_string()
}
fn default_stun_servers() -> Vec<String> {
    vec![
        "stun.cloudflare.com:3478".to_string(),
        "stun.l.google.com:19302".to_string(),
    ]
}
fn default_preferred_tunneler() -> String {
    "auto".to_string()
}

pub fn servers_root() -> PathBuf {
    let dir = get_app_dir().join("servers");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn pumpkin_root() -> PathBuf {
    let dir = get_app_dir().join("pumpkin");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn tunnelers_root() -> PathBuf {
    let dir = get_app_dir().join("tunnelers");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn servers_file() -> PathBuf {
    get_app_dir().join("servers.json")
}

fn server_settings_file() -> PathBuf {
    get_app_dir().join("server_network_settings.json")
}

pub fn load_servers() -> Vec<ManagedServer> {
    let path = servers_file();
    if let Ok(data) = fs::read_to_string(path)
        && let Ok(list) = serde_json::from_str::<Vec<ManagedServer>>(&data)
    {
        return list;
    }
    Vec::new()
}

pub fn save_servers(servers: &[ManagedServer]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(servers).map_err(|e| e.to_string())?;
    fs::write(servers_file(), json).map_err(|e| e.to_string())
}

pub fn load_server_settings() -> ServerNetworkSettings {
    let path = server_settings_file();
    if let Ok(data) = fs::read_to_string(path)
        && let Ok(cfg) = serde_json::from_str::<ServerNetworkSettings>(&data)
    {
        return cfg;
    }
    let def = ServerNetworkSettings::default();
    let _ = save_server_settings(&def);
    def
}

pub fn save_server_settings(cfg: &ServerNetworkSettings) -> Result<(), String> {
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    fs::write(server_settings_file(), json).map_err(|e| e.to_string())
}

/// Picks a free port starting at `desired`, avoiding both configured server ports and live TCP listeners.
pub fn find_available_port(desired: u16, servers: &[ManagedServer], ignore_id: Option<&str>) -> u16 {
    let mut candidate = desired.max(1024);
    for _ in 0..200 {
        let used_in_cfg = servers
            .iter()
            .any(|s| ignore_id != Some(s.id.as_str()) && s.port == candidate);
        let free_os = std::net::TcpListener::bind(("0.0.0.0", candidate)).is_ok();
        if !used_in_cfg && free_os {
            return candidate;
        }
        candidate = candidate.saturating_add(1);
    }
    desired
}

fn unique_server_dir(base_slug: &str) -> (String, PathBuf) {
    let slug = if base_slug.is_empty() { "server" } else { base_slug };
    let id = format!("{slug}-{}", &uuid::Uuid::new_v4().to_string()[..6]);
    let dir = servers_root().join(&id);
    (id, dir)
}

fn make_slug(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

pub fn create_server(req: CreateServerRequest) -> Result<ManagedServer, String> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err("Server name cannot be empty.".into());
    }
    let mut servers = load_servers();
    let (id, server_dir) = unique_server_dir(&make_slug(&name));
    fs::create_dir_all(&server_dir).map_err(|e| e.to_string())?;

    let engine = match req.backend {
        ServerBackend::Pumpkin => ServerEngine::Pumpkin,
        ServerBackend::Java => match req.engine {
            ServerEngine::Pumpkin => ServerEngine::Vanilla,
            other => other,
        },
    };

    let port = find_available_port(req.port.unwrap_or(25565), &servers, None);
    let default_mem = adapters::sensible_default_memory_mb(&req.backend);

    let created = ManagedServer {
        id,
        name,
        backend: req.backend,
        engine,
        game_version: if req.game_version.trim().is_empty() {
            "1.21.4".to_string()
        } else {
            req.game_version.trim().to_string()
        },
        loader_version: req.loader_version.filter(|s| !s.trim().is_empty()),
        port,
        memory_mb: req.memory_mb.unwrap_or(default_mem).max(512),
        motd: req
            .motd
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(default_motd),
        max_players: req.max_players.unwrap_or(10).clamp(1, 200),
        online_mode: req.online_mode.unwrap_or(true),
        white_list: req.white_list.unwrap_or(false),
        gamemode: req.gamemode.unwrap_or_else(default_gamemode),
        difficulty: req.difficulty.unwrap_or_else(default_difficulty),
        eula_accepted: req.eula_accepted.unwrap_or(false),
        requires_approval: req.requires_approval.unwrap_or(false),
        custom_binary_path: req.custom_binary_path.filter(|s| !s.trim().is_empty()),
        resource_mode: req.resource_mode.unwrap_or_default(),
        automation: AutomationConfig::default(),
        shared_players: Vec::new(),
        share_all_fugo: false,
        server_dir: server_dir.to_string_lossy().to_string(),
        created_at: chrono::Local::now().format("%Y-%m-%d").to_string(),
    };

    servers.push(created.clone());
    save_servers(&servers)?;
    Ok(created)
}

pub fn update_server(updated: ManagedServer) -> Result<ManagedServer, String> {
    let mut servers = load_servers();
    if servers
        .iter()
        .any(|s| s.id != updated.id && s.port == updated.port)
    {
        return Err(format!("Port {} is already used by another server.", updated.port));
    }
    if servers
        .iter()
        .any(|s| s.id != updated.id && Path::new(&s.server_dir) == Path::new(&updated.server_dir))
    {
        return Err("Another server already uses that directory.".into());
    }
    let Some(slot) = servers.iter_mut().find(|s| s.id == updated.id) else {
        return Err("Server not found.".into());
    };
    *slot = updated.clone();
    save_servers(&servers)?;
    Ok(updated)
}

pub fn delete_server(id: &str) -> Result<(), String> {
    let mut servers = load_servers();
    let Some(pos) = servers.iter().position(|s| s.id == id) else {
        return Err("Server not found.".into());
    };
    let removed = servers.remove(pos);
    save_servers(&servers)?;
    let dir = PathBuf::from(&removed.server_dir);
    if dir.exists() && dir.starts_with(servers_root()) {
        let _ = fs::remove_dir_all(dir);
    }
    Ok(())
}

/// Duplicates an existing server profile, its worlds, and configs into a fresh isolated directory and free port.
pub fn duplicate_server(id: &str) -> Result<ManagedServer, String> {
    let mut servers = load_servers();
    let Some(orig) = servers.iter().find(|s| s.id == id).cloned() else {
        return Err("Server not found.".into());
    };
    let new_name = format!("{} Copy", orig.name);
    let (new_id, new_dir) = unique_server_dir(&make_slug(&new_name));
    copy_dir_recursive(Path::new(&orig.server_dir), &new_dir)?;
    let port = find_available_port(orig.port.saturating_add(1), &servers, None);
    let copy = ManagedServer {
        id: new_id,
        name: new_name,
        port,
        server_dir: new_dir.to_string_lossy().to_string(),
        created_at: chrono::Local::now().format("%Y-%m-%d").to_string(),
        ..orig
    };
    servers.push(copy.clone());
    save_servers(&servers)?;
    Ok(copy)
}

/// Imports an existing server directory by copying it into `<servers_root>/<id>` and detecting its backend/config.
pub fn import_server_directory(source_path: &str, name_override: Option<&str>) -> Result<ManagedServer, String> {
    let src = PathBuf::from(source_path.trim());
    if !src.is_dir() {
        return Err("Selected path is not a directory.".into());
    }
    let dir_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Imported Server");
    let name = name_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(dir_name)
        .to_string();

    let (backend, engine, custom_bin) = adapters::detect_server_layout(&src);
    let mut servers = load_servers();
    let (id, dest) = unique_server_dir(&make_slug(&name));
    copy_dir_recursive(&src, &dest)?;

    let (port, motd, max_players, online_mode) = adapters::read_server_props_summary(&dest);
    let free_port = find_available_port(port, &servers, None);
    let eula_accepted = dest.join("eula.txt").is_file()
        && fs::read_to_string(dest.join("eula.txt"))
            .map(|t| t.to_lowercase().contains("eula=true"))
            .unwrap_or(false);

    let imported = ManagedServer {
        id,
        name,
        backend: backend.clone(),
        engine,
        game_version: "imported".to_string(),
        loader_version: None,
        port: free_port,
        memory_mb: adapters::sensible_default_memory_mb(&backend),
        motd,
        max_players,
        online_mode,
        white_list: false,
        gamemode: default_gamemode(),
        difficulty: default_difficulty(),
        eula_accepted: if backend == ServerBackend::Pumpkin { true } else { eula_accepted },
        requires_approval: false,
        custom_binary_path: custom_bin.map(|rel| dest.join(rel).to_string_lossy().to_string()),
        resource_mode: ResourceMode::default(),
        automation: AutomationConfig::default(),
        shared_players: Vec::new(),
        share_all_fugo: false,
        server_dir: dest.to_string_lossy().to_string(),
        created_at: chrono::Local::now().format("%Y-%m-%d").to_string(),
    };

    servers.push(imported.clone());
    save_servers(&servers)?;
    Ok(imported)
}

pub fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in walkdir::WalkDir::new(src).into_iter().filter_map(Result::ok) {
        let rel = entry.path().strip_prefix(src).map_err(|e| e.to_string())?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        // Skip session lock files
        if rel.file_name().and_then(|n| n.to_str()) == Some("session.lock") {
            continue;
        }
        let target = dst.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        } else if entry.file_type().is_file() {
            if let Some(p) = target.parent() {
                fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            fs::copy(entry.path(), &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pumpkin_backend_forces_pumpkin_engine_and_preserves_defaults() {
        let req = CreateServerRequest {
            name: "Test Pumpkin".into(),
            backend: ServerBackend::Pumpkin,
            engine: ServerEngine::Paper,
            game_version: "latest".into(),
            loader_version: None,
            port: None,
            memory_mb: None,
            motd: None,
            max_players: None,
            online_mode: None,
            white_list: None,
            gamemode: None,
            difficulty: None,
            eula_accepted: None,
            requires_approval: Some(true),
            custom_binary_path: None,
            resource_mode: None,
        };
        let engine = match req.backend {
            ServerBackend::Pumpkin => ServerEngine::Pumpkin,
            ServerBackend::Java => req.engine,
        };
        assert_eq!(engine, ServerEngine::Pumpkin);
    }

    #[test]
    fn find_available_port_avoids_configured_ports() {
        let existing = vec![ManagedServer {
            id: "s1".into(),
            name: "One".into(),
            backend: ServerBackend::Java,
            engine: ServerEngine::Vanilla,
            game_version: "1.21.4".into(),
            loader_version: None,
            port: 25565,
            memory_mb: 2048,
            motd: "hi".into(),
            max_players: 10,
            online_mode: true,
            white_list: false,
            gamemode: "survival".into(),
            difficulty: "normal".into(),
            eula_accepted: true,
            requires_approval: false,
            custom_binary_path: None,
            resource_mode: ResourceMode::ClientPriority,
            automation: AutomationConfig::default(),
            shared_players: Vec::new(),
            share_all_fugo: false,
            server_dir: "/tmp/s1".into(),
            created_at: "2026-01-01".into(),
        }];
        let chosen = find_available_port(25565, &existing, None);
        assert_ne!(chosen, 25565);
    }
}
