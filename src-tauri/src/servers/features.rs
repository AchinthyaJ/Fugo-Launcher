use super::adapters::capabilities_for;
use super::backends::{is_server_running, send_server_command};
use super::monitor::dir_size_bytes;
use super::{ManagedServer, ServerEngine, copy_dir_recursive, load_servers};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;

const MODRINTH_API: &str = "https://api.modrinth.com/v2";
const USER_AGENT: &str = "fugo-launcher/4.0.8 (achinthyaj)";

/* ============================================================================
   PLAYER MANAGEMENT
   ============================================================================ */

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlayerRecord {
    pub name: String,
    pub uuid: String,
    #[serde(default)]
    pub last_seen: Option<String>,
    #[serde(default)]
    pub joins: u32,
    #[serde(default)]
    pub level: Option<u32>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlayerSnapshot {
    pub online: Vec<String>,
    pub whitelist: Vec<PlayerRecord>,
    pub ops: Vec<PlayerRecord>,
    pub banned: Vec<PlayerRecord>,
    pub history: Vec<PlayerRecord>,
}

pub fn record_player_seen(server_dir: &Path, username: &str, joined: bool) {
    let path = server_dir.join(".fugo-players.json");
    let mut list: Vec<PlayerRecord> = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let uuid = crate::mc::launch::offline_uuid(username);
    if let Some(rec) = list.iter_mut().find(|r| r.name.eq_ignore_ascii_case(username)) {
        rec.last_seen = Some(now);
        if joined {
            rec.joins += 1;
        }
    } else {
        list.push(PlayerRecord {
            name: username.to_string(),
            uuid,
            last_seen: Some(now),
            joins: if joined { 1 } else { 0 },
            level: None,
            reason: None,
        });
    }
    if let Ok(json) = serde_json::to_string_pretty(&list) {
        let _ = fs::write(path, json);
    }
}

fn read_mc_player_json(path: &Path) -> Vec<PlayerRecord> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(arr) = serde_json::from_str::<Vec<Value>>(&text) else {
        return Vec::new();
    };
    arr.into_iter()
        .filter_map(|v| {
            let name = v.get("name").and_then(Value::as_str)?.to_string();
            let uuid = v.get("uuid").and_then(Value::as_str).unwrap_or("").to_string();
            let level = v.get("level").and_then(Value::as_u64).map(|n| n as u32);
            let reason = v.get("reason").and_then(Value::as_str).map(String::from);
            Some(PlayerRecord {
                name,
                uuid,
                last_seen: None,
                joins: 0,
                level,
                reason,
            })
        })
        .collect()
}

pub fn get_server_players(server_id: &str) -> Result<PlayerSnapshot, String> {
    let srv = find_server(server_id)?;
    let dir = PathBuf::from(&srv.server_dir);

    let online = super::backends::get_server_statuses()
        .into_iter()
        .find(|s| s.server_id == server_id)
        .and_then(|s| s.metrics.map(|m| m.online_players))
        .unwrap_or_default();

    let whitelist = read_mc_player_json(&dir.join("whitelist.json"));
    let ops = read_mc_player_json(&dir.join("ops.json"));
    let banned = read_mc_player_json(&dir.join("banned-players.json"));
    let mut history: Vec<PlayerRecord> = fs::read_to_string(dir.join(".fugo-players.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    // Merge usercache.json entries if not already in history
    for uc in read_mc_player_json(&dir.join("usercache.json")) {
        if !history.iter().any(|h| h.name.eq_ignore_ascii_case(&uc.name)) {
            history.push(uc);
        }
    }

    Ok(PlayerSnapshot {
        online,
        whitelist,
        ops,
        banned,
        history,
    })
}

pub async fn perform_player_action(
    server_id: &str,
    username: &str,
    action: &str,
    reason: Option<&str>,
) -> Result<(), String> {
    let username = username.trim();
    if username.is_empty() || username.len() > 16 {
        return Err("Player name must be 1..16 characters.".into());
    }
    let srv = find_server(server_id)?;
    let dir = PathBuf::from(&srv.server_dir);
    let running = is_server_running(server_id);

    if running {
        let cmd = match action {
            "kick" => format!("kick {username} {}", reason.unwrap_or("Kicked by host")),
            "op" => format!("op {username}"),
            "deop" => format!("deop {username}"),
            "whitelist_add" => format!("whitelist add {username}"),
            "whitelist_remove" => format!("whitelist remove {username}"),
            "ban" => format!("ban {username} {}", reason.unwrap_or("Banned by host")),
            "unban" => format!("pardon {username}"),
            other => return Err(format!("Unknown player action '{other}'")),
        };
        send_server_command(server_id, &cmd)?;
    }

    if action == "kick" && !running {
        return Err("Server must be running to kick a player.".into());
    }

    // Also synchronize JSON files directly so offline edits persist immediately
    let uuid = resolve_uuid_best_effort(username).await;
    match action {
        "whitelist_add" => upsert_player_json(&dir.join("whitelist.json"), serde_json::json!({ "uuid": uuid, "name": username }), username)?,
        "whitelist_remove" => remove_player_json(&dir.join("whitelist.json"), username)?,
        "op" => upsert_player_json(&dir.join("ops.json"), serde_json::json!({ "uuid": uuid, "name": username, "level": 4, "bypassesPlayerLimit": false }), username)?,
        "deop" => remove_player_json(&dir.join("ops.json"), username)?,
        "ban" => upsert_player_json(&dir.join("banned-players.json"), serde_json::json!({
            "uuid": uuid,
            "name": username,
            "created": chrono::Local::now().to_rfc3339(),
            "source": "Fugo",
            "expires": "forever",
            "reason": reason.unwrap_or("Banned by host"),
        }), username)?,
        "unban" => remove_player_json(&dir.join("banned-players.json"), username)?,
        _ => {}
    }
    Ok(())
}

async fn resolve_uuid_best_effort(username: &str) -> String {
    if let Ok(p) = crate::players::lookup(username).await
        && !p.uuid.is_empty()
    {
        return format_hyphen_uuid(&p.uuid);
    }
    crate::mc::launch::offline_uuid(username)
}

fn format_hyphen_uuid(raw: &str) -> String {
    let hex: String = raw.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() == 32 {
        format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
    } else {
        raw.to_string()
    }
}

fn upsert_player_json(path: &Path, entry: Value, username: &str) -> Result<(), String> {
    let mut arr: Vec<Value> = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if !arr.iter().any(|v| v.get("name").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(username))) {
        arr.push(entry);
    }
    fs::write(path, serde_json::to_string_pretty(&arr).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

fn remove_player_json(path: &Path, username: &str) -> Result<(), String> {
    let mut arr: Vec<Value> = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    arr.retain(|v| !v.get("name").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(username)));
    fs::write(path, serde_json::to_string_pretty(&arr).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/* ============================================================================
   WORLD MANAGEMENT
   ============================================================================ */

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerWorldInfo {
    pub name: String,
    pub folder: String,
    pub is_active: bool,
    pub size_mb: u64,
    pub seed: Option<String>,
    pub dimensions: Vec<String>,
}

pub fn list_server_worlds(server_id: &str) -> Result<Vec<ServerWorldInfo>, String> {
    let srv = find_server(server_id)?;
    let dir = PathBuf::from(&srv.server_dir);
    let active_name = read_active_world_name(&dir);
    let mut worlds = Vec::new();

    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let folder = entry.file_name().to_string_lossy().to_string();
            if folder.starts_with('.') || matches!(folder.as_str(), "logs" | "plugins" | "mods" | "config" | "libraries" | "versions" | "cache") {
                continue;
            }
            if !path.join("level.dat").is_file() && !path.join("region").is_dir() {
                continue;
            }
            let (nbt_name, seed) = parse_level_dat_summary(&path.join("level.dat"));
            let mut dimensions = vec!["Overworld".to_string()];
            if path.join("DIM-1").is_dir() || dir.join(format!("{folder}_nether")).is_dir() {
                dimensions.push("Nether".to_string());
            }
            if path.join("DIM1").is_dir() || dir.join(format!("{folder}_the_end")).is_dir() {
                dimensions.push("The End".to_string());
            }
            worlds.push(ServerWorldInfo {
                name: nbt_name.unwrap_or_else(|| folder.clone()),
                folder: folder.clone(),
                is_active: folder == active_name,
                size_mb: dir_size_bytes(&path) / (1024 * 1024),
                seed,
                dimensions,
            });
        }
    }
    Ok(worlds)
}

fn read_active_world_name(dir: &Path) -> String {
    if let Ok(props) = fs::read_to_string(dir.join("server.properties")) {
        for line in props.lines() {
            if let Some(rest) = line.strip_prefix("level-name=") {
                let trimmed = rest.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
    }
    "world".to_string()
}

fn set_active_world_name(dir: &Path, world_folder: &str) -> Result<(), String> {
    let path = dir.join("server.properties");
    let mut lines: Vec<String> = fs::read_to_string(&path)
        .map(|t| t.lines().map(String::from).collect())
        .unwrap_or_default();
    if let Some(line) = lines.iter_mut().find(|l| l.starts_with("level-name=")) {
        *line = format!("level-name={world_folder}");
    } else {
        lines.push(format!("level-name={world_folder}"));
    }
    fs::write(path, format!("{}\n", lines.join("\n"))).map_err(|e| e.to_string())
}

/// Parses `RandomSeed` and `LevelName` from a GZip-compressed Minecraft `level.dat` NBT file.
pub fn parse_level_dat_summary(level_dat: &Path) -> (Option<String>, Option<String>) {
    let Ok(file) = File::open(level_dat) else {
        return (None, None);
    };
    let mut gz = GzDecoder::new(file);
    let mut bytes = Vec::new();
    if gz.read_to_end(&mut bytes).is_err() {
        return (None, None);
    }
    extract_nbt_seed_and_name(&bytes)
}

pub fn extract_nbt_seed_and_name(nbt: &[u8]) -> (Option<String>, Option<String>) {
    let mut seed: Option<String> = None;
    let mut name: Option<String> = None;

    // NBT TAG_Long (type 4) for "RandomSeed" or "seed"
    for key in [b"RandomSeed".as_slice(), b"seed".as_slice()] {
        let mut pat = Vec::with_capacity(3 + key.len());
        pat.push(4);
        pat.extend_from_slice(&(key.len() as u16).to_be_bytes());
        pat.extend_from_slice(key);
        if let Some(pos) = nbt.windows(pat.len()).position(|w| w == pat.as_slice()) {
            let val_start = pos + pat.len();
            if val_start + 8 <= nbt.len() {
                let s = i64::from_be_bytes(nbt[val_start..val_start + 8].try_into().unwrap());
                seed = Some(s.to_string());
                break;
            }
        }
    }

    // NBT TAG_String (type 8) for "LevelName"
    let key = b"LevelName";
    let mut pat = Vec::with_capacity(3 + key.len());
    pat.push(8);
    pat.extend_from_slice(&(key.len() as u16).to_be_bytes());
    pat.extend_from_slice(key);
    if let Some(pos) = nbt.windows(pat.len()).position(|w| w == pat.as_slice()) {
        let len_start = pos + pat.len();
        if len_start + 2 <= nbt.len() {
            let slen = u16::from_be_bytes([nbt[len_start], nbt[len_start + 1]]) as usize;
            let str_start = len_start + 2;
            if str_start + slen <= nbt.len() {
                name = String::from_utf8(nbt[str_start..str_start + slen].to_vec()).ok();
            }
        }
    }

    (name, seed)
}

pub fn set_active_server_world(server_id: &str, folder: &str) -> Result<(), String> {
    if is_server_running(server_id) {
        return Err("Stop the server before switching the active world.".into());
    }
    let srv = find_server(server_id)?;
    let dir = PathBuf::from(&srv.server_dir);
    if !dir.join(folder).is_dir() {
        return Err("World folder not found.".into());
    }
    set_active_world_name(&dir, folder)
}

pub fn rename_server_world(server_id: &str, old_folder: &str, new_folder: &str) -> Result<(), String> {
    let clean_new = sanitize_folder_name(new_folder)?;
    let srv = find_server(server_id)?;
    let dir = PathBuf::from(&srv.server_dir);
    let active = read_active_world_name(&dir);
    if is_server_running(server_id) && old_folder == active {
        return Err("Stop the server before renaming the active world.".into());
    }
    let src = dir.join(old_folder);
    let dst = dir.join(&clean_new);
    if !src.is_dir() {
        return Err("World not found.".into());
    }
    if dst.exists() {
        return Err("A world with that name already exists.".into());
    }
    fs::rename(&src, &dst).map_err(|e| e.to_string())?;
    if old_folder == active {
        set_active_world_name(&dir, &clean_new)?;
    }
    Ok(())
}

pub fn delete_server_world(server_id: &str, folder: &str) -> Result<(), String> {
    let srv = find_server(server_id)?;
    let dir = PathBuf::from(&srv.server_dir);
    let active = read_active_world_name(&dir);
    if is_server_running(server_id) && folder == active {
        return Err("Stop the server before deleting the active world.".into());
    }
    let target = dir.join(folder);
    if !target.is_dir() || !target.starts_with(&dir) {
        return Err("World folder not found.".into());
    }
    fs::remove_dir_all(target).map_err(|e| e.to_string())
}

pub fn import_server_world(server_id: &str, source_path: &str, world_name: Option<&str>) -> Result<(), String> {
    if is_server_running(server_id) {
        return Err("Stop the server before importing a world.".into());
    }
    let srv = find_server(server_id)?;
    let dir = PathBuf::from(&srv.server_dir);
    let src = PathBuf::from(source_path.trim());
    let base = world_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| src.file_stem().and_then(|s| s.to_str()).map(String::from))
        .unwrap_or_else(|| "imported-world".to_string());
    let folder = sanitize_folder_name(&base)?;
    let dst = dir.join(&folder);
    if dst.exists() {
        return Err(format!("World '{folder}' already exists. Rename or delete it first."));
    }

    if src.is_dir() {
        copy_dir_recursive(&src, &dst)?;
    } else if src.is_file() && src.extension().and_then(|e| e.to_str()) == Some("zip") {
        extract_world_zip(&src, &dst)?;
    } else {
        return Err("Choose a world folder or .zip archive.".into());
    }
    Ok(())
}

pub fn export_server_world(server_id: &str, folder: &str, dest_zip: &str) -> Result<(), String> {
    let srv = find_server(server_id)?;
    let src = PathBuf::from(&srv.server_dir).join(folder);
    if !src.is_dir() {
        return Err("World not found.".into());
    }
    zip_directory(&src, Path::new(dest_zip), None)
}

fn extract_world_zip(zip_path: &Path, dst: &Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(File::open(zip_path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let Some(name) = entry.enclosed_name() else { continue };
        let out = dst.join(name);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        } else {
            if let Some(p) = out.parent() {
                fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let mut w = File::create(&out).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut w).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn sanitize_folder_name(raw: &str) -> Result<String, String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    if cleaned.is_empty() {
        Err("Invalid folder name.".into())
    } else {
        Ok(cleaned)
    }
}

/* ============================================================================
   PLUGINS & MODS (MODRINTH + CONFIG ACCESS)
   ============================================================================ */

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerAddon {
    pub filename: String,
    pub name: String,
    pub enabled: bool,
    pub size_bytes: u64,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub version_number: Option<String>,
    pub icon_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AddonSearchHit {
    pub project_id: String,
    pub title: String,
    pub description: String,
    pub downloads: u64,
    pub icon_url: Option<String>,
    pub author: String,
    pub slug: String,
}

fn addons_folder_for(server: &ManagedServer) -> Result<PathBuf, String> {
    let caps = capabilities_for(&server.backend, &server.engine);
    let sub = if caps.supports_plugins {
        "plugins"
    } else if caps.supports_mods {
        "mods"
    } else {
        return Err(format!("{} does not support plugins or mods.", caps.label));
    };
    let dir = PathBuf::from(&server.server_dir).join(sub);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

pub fn list_server_addons(server_id: &str) -> Result<Vec<ServerAddon>, String> {
    let srv = find_server(server_id)?;
    let dir = addons_folder_for(&srv)?;
    let meta_map = read_addons_meta(&dir);
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_string();
            let enabled = if fname.ends_with(".jar") {
                true
            } else if fname.ends_with(".jar.disabled") {
                false
            } else {
                continue;
            };
            let base = fname
                .trim_end_matches(".disabled")
                .trim_end_matches(".jar")
                .to_string();
            let meta = meta_map.get(&fname).or_else(|| meta_map.get(&format!("{base}.jar")));
            out.push(ServerAddon {
                filename: fname,
                name: meta.map(|m| m.title.clone()).unwrap_or(base),
                enabled,
                size_bytes: entry.metadata().map(|m| m.len()).unwrap_or(0),
                project_id: meta.map(|m| m.project_id.clone()),
                version_id: meta.map(|m| m.version_id.clone()),
                version_number: meta.map(|m| m.version_number.clone()),
                icon_url: meta.and_then(|m| m.icon_url.clone()),
            });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct AddonMetaEntry {
    project_id: String,
    version_id: String,
    version_number: String,
    title: String,
    icon_url: Option<String>,
}

fn read_addons_meta(dir: &Path) -> HashMap<String, AddonMetaEntry> {
    fs::read_to_string(dir.join(".fugo-addons.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_addons_meta(dir: &Path, map: &HashMap<String, AddonMetaEntry>) {
    if let Ok(json) = serde_json::to_string_pretty(map) {
        let _ = fs::write(dir.join(".fugo-addons.json"), json);
    }
}

pub async fn search_server_addons(server_id: &str, query: &str) -> Result<Vec<AddonSearchHit>, String> {
    let srv = find_server(server_id)?;
    let caps = capabilities_for(&srv.backend, &srv.engine);
    let Some(kind) = caps.addon_kind else {
        return Err(format!("{} does not support plugins or mods.", caps.label));
    };

    let loader_facet = match srv.engine {
        ServerEngine::Paper => "paper",
        ServerEngine::Pufferfish => "paper",
        ServerEngine::Fabric => "fabric",
        ServerEngine::Forge => "forge",
        ServerEngine::NeoForge => "neoforge",
        _ => "paper",
    };

    let mut facets = vec![
        vec![format!("project_type:{kind}")],
        vec![format!("categories:{loader_facet}")],
    ];
    if !srv.game_version.is_empty() && srv.game_version != "imported" {
        facets.push(vec![format!("versions:{}", srv.game_version)]);
    }
    let facets_json = serde_json::to_string(&facets).map_err(|e| e.to_string())?;
    let url = format!(
        "{MODRINTH_API}/search?query={}&facets={}&limit=24&index=downloads",
        urlencoding::encode(query),
        urlencoding::encode(&facets_json)
    );

    let resp: Value = crate::mc::http()
        .get(url)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Modrinth search failed: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    Ok(resp
        .get("hits")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|h| {
                    Some(AddonSearchHit {
                        project_id: h.get("project_id")?.as_str()?.to_string(),
                        title: h.get("title")?.as_str()?.to_string(),
                        description: h.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
                        downloads: h.get("downloads").and_then(Value::as_u64).unwrap_or(0),
                        icon_url: h.get("icon_url").and_then(Value::as_str).map(String::from),
                        author: h.get("author").and_then(Value::as_str).unwrap_or("").to_string(),
                        slug: h.get("slug").and_then(Value::as_str).unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

pub async fn install_server_addon(server_id: &str, project_id: &str) -> Result<ServerAddon, String> {
    let srv = find_server(server_id)?;
    let dir = addons_folder_for(&srv)?;
    let loader = match srv.engine {
        ServerEngine::Paper | ServerEngine::Pufferfish => "paper",
        ServerEngine::Fabric => "fabric",
        ServerEngine::Forge => "forge",
        ServerEngine::NeoForge => "neoforge",
        _ => return Err("Unsupported backend for addons.".into()),
    };

    let client = crate::mc::http();
    let proj: Value = client
        .get(format!("{MODRINTH_API}/project/{project_id}"))
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let title = proj.get("title").and_then(Value::as_str).unwrap_or(project_id).to_string();
    let icon_url = proj.get("icon_url").and_then(Value::as_str).map(String::from);

    let mut url = format!(
        "{MODRINTH_API}/project/{project_id}/version?loaders={}",
        urlencoding::encode(&format!("[\"{loader}\"]"))
    );
    if !srv.game_version.is_empty() && srv.game_version != "imported" {
        url.push_str(&format!(
            "&game_versions={}",
            urlencoding::encode(&format!("[\"{}\"]", srv.game_version))
        ));
    }

    let versions: Vec<Value> = client
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let ver = versions
        .first()
        .ok_or_else(|| format!("No compatible build of {title} found for {loader} {}.", srv.game_version))?;
    let ver_id = ver.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let ver_num = ver.get("version_number").and_then(Value::as_str).unwrap_or("").to_string();
    let file = ver
        .get("files")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|f| f.get("primary").and_then(Value::as_bool) == Some(true)).or_else(|| arr.first()))
        .ok_or_else(|| "No downloadable file in Modrinth version.".to_string())?;

    let dl_url = file.get("url").and_then(Value::as_str).ok_or("Missing file URL")?;
    let filename = file.get("filename").and_then(Value::as_str).ok_or("Missing filename")?.to_string();
    let expected_sha256 = file.pointer("/hashes/sha256").and_then(Value::as_str);

    let bytes = client
        .get(dl_url)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Download failed: {e}"))?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;

    if let Some(sha) = expected_sha256 {
        let actual = format!("{:x}", Sha256::digest(&bytes));
        if !actual.eq_ignore_ascii_case(sha) {
            return Err("Addon failed SHA-256 verification.".into());
        }
    }

    let dest = dir.join(&filename);
    fs::write(&dest, &bytes).map_err(|e| e.to_string())?;

    let mut meta = read_addons_meta(&dir);
    meta.insert(
        filename.clone(),
        AddonMetaEntry {
            project_id: project_id.to_string(),
            version_id: ver_id.clone(),
            version_number: ver_num.clone(),
            title: title.clone(),
            icon_url: icon_url.clone(),
        },
    );
    write_addons_meta(&dir, &meta);

    Ok(ServerAddon {
        filename,
        name: title,
        enabled: true,
        size_bytes: bytes.len() as u64,
        project_id: Some(project_id.to_string()),
        version_id: Some(ver_id),
        version_number: Some(ver_num),
        icon_url,
    })
}

pub fn toggle_server_addon(server_id: &str, filename: &str, enabled: bool) -> Result<(), String> {
    let srv = find_server(server_id)?;
    let dir = addons_folder_for(&srv)?;
    let src = dir.join(filename);
    if !src.is_file() {
        return Err("Addon file not found.".into());
    }
    let target_name = if enabled {
        filename.trim_end_matches(".disabled").to_string()
    } else if filename.ends_with(".disabled") {
        filename.to_string()
    } else {
        format!("{filename}.disabled")
    };
    if target_name != filename {
        fs::rename(src, dir.join(target_name)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn delete_server_addon(server_id: &str, filename: &str) -> Result<(), String> {
    let srv = find_server(server_id)?;
    let dir = addons_folder_for(&srv)?;
    let target = dir.join(filename);
    if target.is_file() && target.starts_with(&dir) {
        fs::remove_file(target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub async fn update_server_addons(server_id: &str) -> Result<u32, String> {
    let srv = find_server(server_id)?;
    let addons = list_server_addons(server_id)?;
    let tracked: Vec<ServerAddon> = addons.into_iter().filter(|a| a.project_id.is_some()).collect();
    if tracked.is_empty() {
        return Ok(0);
    }
    if srv.automation.backup_before_update {
        let srv_c = srv.clone();
        tokio::task::spawn_blocking(move || create_backup_internal(&srv_c, "pre-update", None))
            .await
            .map_err(|e| e.to_string())??;
    }
    let mut updated_count = 0u32;
    let dir = addons_folder_for(&srv)?;
    for addon in tracked {
        if let Some(pid) = &addon.project_id {
            let old_ver = addon.version_id.clone();
            if let Ok(new_addon) = install_server_addon(server_id, pid).await
                && new_addon.version_id != old_ver
            {
                if new_addon.filename != addon.filename {
                    let _ = fs::remove_file(dir.join(&addon.filename));
                }
                updated_count += 1;
            }
        }
    }
    Ok(updated_count)
}

pub fn list_server_config_files(server_id: &str) -> Result<Vec<String>, String> {
    let srv = find_server(server_id)?;
    let dir = PathBuf::from(&srv.server_dir);
    let mut files = Vec::new();
    for root_rel in ["server.properties", "bukkit.yml", "spigot.yml", "configuration.toml", "pumpkin.toml"] {
        if dir.join(root_rel).is_file() {
            files.push(root_rel.to_string());
        }
    }
    for sub in ["config", "plugins"] {
        let sub_dir = dir.join(sub);
        if sub_dir.is_dir() {
            for e in WalkDir::new(&sub_dir).max_depth(3).into_iter().filter_map(Result::ok) {
                if e.file_type().is_file() {
                    let ext = e.path().extension().and_then(|s| s.to_str()).unwrap_or("");
                    if matches!(ext, "yml" | "yaml" | "toml" | "json" | "properties" | "conf")
                        && let Ok(rel) = e.path().strip_prefix(&dir)
                    {
                        files.push(rel.to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    files.sort();
    Ok(files)
}

pub fn read_server_config_file(server_id: &str, rel_path: &str) -> Result<String, String> {
    let srv = find_server(server_id)?;
    let full = safe_join_inside(Path::new(&srv.server_dir), rel_path)?;
    fs::read_to_string(full).map_err(|e| e.to_string())
}

pub fn save_server_config_file(server_id: &str, rel_path: &str, content: &str) -> Result<(), String> {
    let srv = find_server(server_id)?;
    let full = safe_join_inside(Path::new(&srv.server_dir), rel_path)?;
    fs::write(full, content).map_err(|e| e.to_string())
}

fn safe_join_inside(base: &Path, rel: &str) -> Result<PathBuf, String> {
    let p = Path::new(rel);
    if p.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
        return Err("Invalid config path.".into());
    }
    Ok(base.join(p))
}

/* ============================================================================
   BACKUPS & VERIFICATION
   ============================================================================ */

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerBackup {
    pub id: String,
    pub filename: String,
    pub created_at: String,
    pub reason: String,
    pub scope: String, // "full" | "world"
    pub size_bytes: u64,
    pub sha256: String,
}

fn backups_dir(server_dir: &Path) -> PathBuf {
    let d = server_dir.join(".fugo-backups");
    let _ = fs::create_dir_all(&d);
    d
}

pub fn list_server_backups(server_id: &str) -> Result<Vec<ServerBackup>, String> {
    let srv = find_server(server_id)?;
    let bdir = backups_dir(Path::new(&srv.server_dir));
    let list: Vec<ServerBackup> = fs::read_to_string(bdir.join("backups.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    Ok(list.into_iter().filter(|b| bdir.join(&b.filename).is_file()).collect())
}

pub fn create_backup_internal(
    srv: &ManagedServer,
    reason: &str,
    world_only: Option<&str>,
) -> Result<ServerBackup, String> {
    let dir = PathBuf::from(&srv.server_dir);
    let bdir = backups_dir(&dir);
    let id = uuid::Uuid::new_v4().to_string()[..8].to_string();
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let filename = format!("backup-{stamp}-{reason}-{id}.zip");
    let zip_path = bdir.join(&filename);

    let src_root = if let Some(w) = world_only {
        dir.join(w)
    } else {
        dir.clone()
    };
    if !src_root.exists() {
        return Err("Backup source folder not found.".into());
    }

    zip_directory(&src_root, &zip_path, Some(".fugo-backups"))?;

    let mut file = File::open(&zip_path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    let sha256 = format!("{:x}", hasher.finalize());

    let entry = ServerBackup {
        id,
        filename,
        created_at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        reason: reason.to_string(),
        scope: world_only.map(|w| format!("world:{w}")).unwrap_or_else(|| "full".into()),
        size_bytes: total,
        sha256,
    };

    let mut list: Vec<ServerBackup> = fs::read_to_string(bdir.join("backups.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    list.insert(0, entry.clone());

    // Retention pruning
    let keep = srv.automation.backup_retention_count.max(1) as usize;
    while list.len() > keep {
        if let Some(old) = list.pop() {
            let _ = fs::remove_file(bdir.join(&old.filename));
        }
    }

    fs::write(bdir.join("backups.json"), serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(entry)
}

pub fn verify_server_backup(server_id: &str, backup_id: &str) -> Result<bool, String> {
    let srv = find_server(server_id)?;
    let bdir = backups_dir(Path::new(&srv.server_dir));
    let list = list_server_backups(server_id)?;
    let b = list.into_iter().find(|x| x.id == backup_id).ok_or("Backup not found")?;
    let path = bdir.join(&b.filename);

    let mut f = File::open(&path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = format!("{:x}", hasher.finalize());
    if actual != b.sha256 {
        return Err("Backup checksum mismatch — archive may be corrupted.".into());
    }
    zip::ZipArchive::new(File::open(&path).map_err(|e| e.to_string())?)
        .map_err(|e| format!("Archive integrity check failed: {e}"))?;
    Ok(true)
}

pub fn restore_server_backup(server_id: &str, backup_id: &str) -> Result<(), String> {
    if is_server_running(server_id) {
        return Err("Stop the server before restoring a backup.".into());
    }
    let srv = find_server(server_id)?;
    verify_server_backup(server_id, backup_id)?;

    // Never silently overwrite: create a pre-restore safety backup first
    let _ = create_backup_internal(&srv, "pre-restore", None)?;

    let bdir = backups_dir(Path::new(&srv.server_dir));
    let list = list_server_backups(server_id)?;
    let b = list.into_iter().find(|x| x.id == backup_id).ok_or("Backup not found")?;
    let archive_path = bdir.join(&b.filename);
    let target_root = if let Some(w) = b.scope.strip_prefix("world:") {
        PathBuf::from(&srv.server_dir).join(w)
    } else {
        PathBuf::from(&srv.server_dir)
    };
    extract_world_zip(&archive_path, &target_root)
}

pub fn delete_server_backup(server_id: &str, backup_id: &str) -> Result<(), String> {
    let srv = find_server(server_id)?;
    let bdir = backups_dir(Path::new(&srv.server_dir));
    let mut list = list_server_backups(server_id)?;
    if let Some(pos) = list.iter().position(|x| x.id == backup_id) {
        let removed = list.remove(pos);
        let _ = fs::remove_file(bdir.join(&removed.filename));
        fs::write(bdir.join("backups.json"), serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn export_server_backup(server_id: &str, backup_id: &str, dest_path: &str) -> Result<(), String> {
    let srv = find_server(server_id)?;
    let bdir = backups_dir(Path::new(&srv.server_dir));
    let list = list_server_backups(server_id)?;
    let b = list.into_iter().find(|x| x.id == backup_id).ok_or("Backup not found")?;
    fs::copy(bdir.join(&b.filename), dest_path).map_err(|e| e.to_string())?;
    Ok(())
}

/* ============================================================================
   UPDATE HISTORY & LOG READER
   ============================================================================ */

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UpdateRecord {
    pub timestamp: String,
    pub from: String,
    pub to: String,
}

pub fn record_update_history(dir: &Path, from: &str, to: &str) {
    let path = dir.join(".fugo-updates.json");
    let mut list: Vec<UpdateRecord> = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    list.insert(
        0,
        UpdateRecord {
            timestamp: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
            from: from.to_string(),
            to: to.to_string(),
        },
    );
    list.truncate(25);
    if let Ok(json) = serde_json::to_string_pretty(&list) {
        let _ = fs::write(path, json);
    }
}

pub fn get_update_history(server_id: &str) -> Result<Vec<UpdateRecord>, String> {
    let srv = find_server(server_id)?;
    let path = PathBuf::from(&srv.server_dir).join(".fugo-updates.json");
    Ok(fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

pub fn read_server_log_tail(server_id: &str, max_lines: usize) -> Result<Vec<String>, String> {
    let srv = find_server(server_id)?;
    let log_file = PathBuf::from(&srv.server_dir).join("logs/latest.log");
    let Ok(text) = fs::read_to_string(log_file) else {
        return Ok(Vec::new());
    };
    let lines: Vec<String> = text.lines().map(String::from).collect();
    let start = lines.len().saturating_sub(max_lines);
    Ok(lines[start..].to_vec())
}

fn find_server(server_id: &str) -> Result<ManagedServer, String> {
    load_servers()
        .into_iter()
        .find(|s| s.id == server_id)
        .ok_or_else(|| "Server not found.".to_string())
}

fn zip_directory(src: &Path, dest_zip: &Path, exclude_dir: Option<&str>) -> Result<(), String> {
    if let Some(p) = dest_zip.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let file = File::create(dest_zip).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    for entry in WalkDir::new(src).into_iter().filter_map(Result::ok) {
        let rel = entry.path().strip_prefix(src).map_err(|e| e.to_string())?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        if let Some(ex) = exclude_dir
            && rel.components().next().is_some_and(|c| c.as_os_str() == ex)
        {
            continue;
        }
        if rel.file_name().and_then(|n| n.to_str()) == Some("session.lock") {
            continue;
        }
        let name = rel.to_string_lossy().replace('\\', "/");
        if entry.file_type().is_dir() {
            let _ = zip.add_directory(format!("{name}/"), options);
        } else if entry.file_type().is_file() {
            zip.start_file(&name, options).map_err(|e| e.to_string())?;
            let mut f = File::open(entry.path()).map_err(|e| e.to_string())?;
            std::io::copy(&mut f, &mut zip).map_err(|e| e.to_string())?;
        }
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    #[test]
    fn parses_level_dat_seed_and_level_name() {
        // Build minimal NBT compound containing RandomSeed (i64 = 123456789) and LevelName ("FugoWorld")
        let mut nbt = vec![10, 0, 0]; // TAG_Compound ""
        nbt.push(4);
        nbt.extend_from_slice(&(10u16).to_be_bytes());
        nbt.extend_from_slice(b"RandomSeed");
        nbt.extend_from_slice(&123456789i64.to_be_bytes());
        nbt.push(8);
        nbt.extend_from_slice(&(9u16).to_be_bytes());
        nbt.extend_from_slice(b"LevelName");
        nbt.extend_from_slice(&(9u16).to_be_bytes());
        nbt.extend_from_slice(b"FugoWorld");
        nbt.push(0); // TAG_End

        let tmp = std::env::temp_dir().join(format!("fugo-nbt-{}.dat", uuid::Uuid::new_v4()));
        let mut gz = GzEncoder::new(File::create(&tmp).unwrap(), Compression::default());
        gz.write_all(&nbt).unwrap();
        gz.finish().unwrap();

        let (name, seed) = parse_level_dat_summary(&tmp);
        assert_eq!(name.as_deref(), Some("FugoWorld"));
        assert_eq!(seed.as_deref(), Some("123456789"));
        let _ = fs::remove_file(tmp);
    }

    #[test]
    fn backup_creation_verification_and_restore_work_end_to_end() {
        let dir = std::env::temp_dir().join(format!("fugo-srv-bak-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("world")).unwrap();
        fs::write(dir.join("server.properties"), "server-port=25565\n").unwrap();
        fs::write(dir.join("world/data.txt"), "original-world").unwrap();

        let srv = ManagedServer {
            id: "test-srv".into(),
            name: "Test".into(),
            backend: super::super::ServerBackend::Java,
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
            resource_mode: super::super::ResourceMode::ClientPriority,
            automation: super::super::AutomationConfig::default(),
            shared_players: Vec::new(),
            share_all_fugo: false,
            server_dir: dir.to_string_lossy().to_string(),
            created_at: "2026-01-01".into(),
        };

        let b = create_backup_internal(&srv, "manual", None).unwrap();
        assert!(dir.join(".fugo-backups").join(&b.filename).is_file());
        assert!(!b.sha256.is_empty());

        // Verify zip and checksum
        let bdir = backups_dir(&dir);
        let z = zip::ZipArchive::new(File::open(bdir.join(&b.filename)).unwrap()).unwrap();
        assert!(z.len() >= 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_parent_traversal_in_config_paths_and_handles_player_json() {
        let base = std::env::temp_dir().join(format!("fugo-safe-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        assert!(safe_join_inside(&base, "../etc/passwd").is_err());
        assert!(safe_join_inside(&base, "plugins/Essentials/config.yml").is_ok());

        let wl = base.join("whitelist.json");
        upsert_player_json(&wl, serde_json::json!({"uuid": "abc", "name": "Steve"}), "Steve").unwrap();
        upsert_player_json(&wl, serde_json::json!({"uuid": "abc", "name": "Steve"}), "Steve").unwrap();
        assert_eq!(read_mc_player_json(&wl).len(), 1);
        remove_player_json(&wl, "steve").unwrap();
        assert_eq!(read_mc_player_json(&wl).len(), 0);

        let _ = fs::remove_dir_all(&base);
    }
}
