use super::{BackendCapabilities, ManagedServer, ServerBackend, ServerEngine, pumpkin_root};
use serde_json::Value;
use sha1::{Digest as Sha1Digest, Sha1};
use sha2::Sha256;
use std::path::{Path, PathBuf};
use tokio::process::Command;
use tokio::time::Duration;

/// Returns the explicit capability matrix for a given backend & engine.
/// Never conflates Java ecosystems with Pumpkin or implies features that are unsupported.
pub fn capabilities_for(backend: &ServerBackend, engine: &ServerEngine) -> BackendCapabilities {
    match (backend, engine) {
        (ServerBackend::Pumpkin, _) | (_, ServerEngine::Pumpkin) => BackendCapabilities {
            backend: ServerBackend::Pumpkin,
            engine: ServerEngine::Pumpkin,
            label: "Pumpkin".into(),
            supports_plugins: false,
            supports_mods: false,
            supports_tps_query: false,
            supports_eula: false,
            supports_jvm_heap: false,
            supports_worlds: true,
            config_file: "pumpkin.toml".into(),
            addon_kind: None,
            compatible_switch_targets: vec![],
            compatibility_note: "Pumpkin (Rust) uses pumpkin.toml and targets recent Java/Bedrock releases (e.g. Java 26.3 & Bedrock 1.26.63); Java mods, plugins, and worlds are not interchangeable.".into(),
        },
        (ServerBackend::Java, ServerEngine::Vanilla) => BackendCapabilities {
            backend: ServerBackend::Java,
            engine: ServerEngine::Vanilla,
            label: "Vanilla".into(),
            supports_plugins: false,
            supports_mods: false,
            supports_tps_query: false,
            supports_eula: true,
            supports_jvm_heap: true,
            supports_worlds: true,
            config_file: "server.properties".into(),
            addon_kind: None,
            compatible_switch_targets: vec![ServerEngine::Paper, ServerEngine::Pufferfish, ServerEngine::Fabric],
            compatibility_note: "Official Mojang server. Worlds can move safely to Paper or Pufferfish.".into(),
        },
        (ServerBackend::Java, ServerEngine::Paper) => BackendCapabilities {
            backend: ServerBackend::Java,
            engine: ServerEngine::Paper,
            label: "Paper".into(),
            supports_plugins: true,
            supports_mods: false,
            supports_tps_query: true,
            supports_eula: true,
            supports_jvm_heap: true,
            supports_worlds: true,
            config_file: "server.properties".into(),
            addon_kind: Some("plugin".into()),
            compatible_switch_targets: vec![ServerEngine::Pufferfish, ServerEngine::Vanilla],
            compatibility_note: "Paper supports Bukkit/Spigot/Paper plugins in plugins/ and live TPS reporting.".into(),
        },
        (ServerBackend::Java, ServerEngine::Pufferfish) => BackendCapabilities {
            backend: ServerBackend::Java,
            engine: ServerEngine::Pufferfish,
            label: "Pufferfish".into(),
            supports_plugins: true,
            supports_mods: false,
            supports_tps_query: true,
            supports_eula: true,
            supports_jvm_heap: true,
            supports_worlds: true,
            config_file: "server.properties".into(),
            addon_kind: Some("plugin".into()),
            compatible_switch_targets: vec![ServerEngine::Paper, ServerEngine::Vanilla],
            compatibility_note: "Pufferfish is a Paper fork with extra entity/chunk optimizations and Paper plugin support.".into(),
        },
        (ServerBackend::Java, ServerEngine::Fabric) => BackendCapabilities {
            backend: ServerBackend::Java,
            engine: ServerEngine::Fabric,
            label: "Fabric".into(),
            supports_plugins: false,
            supports_mods: true,
            supports_tps_query: false,
            supports_eula: true,
            supports_jvm_heap: true,
            supports_worlds: true,
            config_file: "server.properties".into(),
            addon_kind: Some("mod".into()),
            compatible_switch_targets: vec![ServerEngine::Vanilla],
            compatibility_note: "Fabric runs lightweight Java mods in mods/. Paper plugins are not compatible.".into(),
        },
        (ServerBackend::Java, ServerEngine::Forge) => BackendCapabilities {
            backend: ServerBackend::Java,
            engine: ServerEngine::Forge,
            label: "Forge".into(),
            supports_plugins: false,
            supports_mods: true,
            supports_tps_query: true,
            supports_eula: true,
            supports_jvm_heap: true,
            supports_worlds: true,
            config_file: "server.properties".into(),
            addon_kind: Some("mod".into()),
            compatible_switch_targets: vec![],
            compatibility_note: "Forge runs Forge mods in mods/. Switching away can break modded blocks/items.".into(),
        },
        (ServerBackend::Java, ServerEngine::NeoForge) => BackendCapabilities {
            backend: ServerBackend::Java,
            engine: ServerEngine::NeoForge,
            label: "NeoForge".into(),
            supports_plugins: false,
            supports_mods: true,
            supports_tps_query: true,
            supports_eula: true,
            supports_jvm_heap: true,
            supports_worlds: true,
            config_file: "server.properties".into(),
            addon_kind: Some("mod".into()),
            compatible_switch_targets: vec![],
            compatibility_note: "NeoForge runs NeoForge mods in mods/. Switching away can break modded blocks/items.".into(),
        },
    }
}

/// Chooses sensible default memory allocation based on total system RAM (keeping headroom for a local client).
pub fn sensible_default_memory_mb(backend: &ServerBackend) -> u32 {
    if *backend == ServerBackend::Pumpkin {
        return 512;
    }
    let total_mb = read_total_system_ram_mb().unwrap_or(8192);
    if total_mb >= 16384 {
        3072
    } else if total_mb >= 8192 {
        2048
    } else {
        1536
    }
}

pub fn read_total_system_ram_mb() -> Option<u64> {
    #[cfg(target_os = "linux")]
    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                let kb: u64 = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse().ok())?;
                return Some(kb / 1024);
            }
        }
    }
    None
}

pub fn detect_server_layout(dir: &Path) -> (ServerBackend, ServerEngine, Option<String>) {
    if dir.join("configuration.toml").is_file()
        || dir.join("config/configuration.toml").is_file()
        || dir.join("pumpkin.toml").is_file()
    {
        let bin = ["pumpkin", "pumpkin.exe"]
            .into_iter()
            .find(|b| dir.join(b).is_file())
            .map(String::from);
        return (ServerBackend::Pumpkin, ServerEngine::Pumpkin, bin);
    }

    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.contains("pufferfish") && name.ends_with(".jar") {
                return (ServerBackend::Java, ServerEngine::Pufferfish, Some(entry.file_name().to_string_lossy().into()));
            }
            if name.contains("paper") && name.ends_with(".jar") {
                return (ServerBackend::Java, ServerEngine::Paper, Some(entry.file_name().to_string_lossy().into()));
            }
            if name.contains("fabric") && name.ends_with(".jar") {
                return (ServerBackend::Java, ServerEngine::Fabric, Some(entry.file_name().to_string_lossy().into()));
            }
            if name.contains("neoforge") {
                return (ServerBackend::Java, ServerEngine::NeoForge, None);
            }
            if name.contains("forge") {
                return (ServerBackend::Java, ServerEngine::Forge, None);
            }
        }
    }
    if dir.join("libraries/net/neoforged").exists() {
        return (ServerBackend::Java, ServerEngine::NeoForge, None);
    }
    if dir.join("libraries/net/minecraftforge").exists() {
        return (ServerBackend::Java, ServerEngine::Forge, None);
    }
    if dir.join("plugins").is_dir() {
        return (ServerBackend::Java, ServerEngine::Paper, None);
    }
    if dir.join("mods").is_dir() {
        return (ServerBackend::Java, ServerEngine::Fabric, None);
    }
    (ServerBackend::Java, ServerEngine::Vanilla, None)
}

pub fn read_server_props_summary(dir: &Path) -> (u16, String, u32, bool) {
    let mut port = 25565u16;
    let mut motd = "Hosted with Fugo".to_string();
    let mut max_players = 10u32;
    let mut online_mode = true;
    if let Ok(text) = std::fs::read_to_string(dir.join("server.properties")) {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') || trimmed.is_empty() {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                match k.trim() {
                    "server-port" => {
                        if let Ok(p) = v.trim().parse::<u16>() {
                            port = p;
                        }
                    }
                    "motd" => {
                        if !v.trim().is_empty() {
                            motd = v.trim().to_string();
                        }
                    }
                    "max-players" => {
                        if let Ok(m) = v.trim().parse::<u32>() {
                            max_players = m.clamp(1, 200);
                        }
                    }
                    "online-mode" => {
                        online_mode = v.trim().eq_ignore_ascii_case("true");
                    }
                    _ => {}
                }
            }
        }
    }
    (port, motd, max_players, online_mode)
}

pub fn required_java_major(mc_version: &str) -> u32 {
    let base = mc_version.split(['-', '+']).next().unwrap_or(mc_version);
    let mut nums = base.split('.').filter_map(|p| p.parse::<u32>().ok());
    let major = nums.next().unwrap_or(21);
    let minor = nums.next().unwrap_or(0);
    let patch = nums.next().unwrap_or(0);

    if major >= 26 {
        25
    } else if major == 1 {
        if minor >= 21 || (minor == 20 && patch >= 5) {
            21
        } else if minor >= 17 {
            17
        } else {
            8
        }
    } else {
        21
    }
}

fn parse_mc_version_key(v: &str) -> ([u64; 4], u8, u64, String) {
    let (core, pre) = v.split_once('-').map_or((v, None), |(c, p)| (c, Some(p)));
    let mut nums = [0u64; 4];
    for (idx, part) in core.split('.').take(4).enumerate() {
        nums[idx] = part.parse::<u64>().unwrap_or(0);
    }
    let (stage_rank, stage_num, pre_str) = match pre {
        None => (4u8, u64::MAX, String::new()),
        Some(p) => {
            let lower = p.to_ascii_lowercase();
            let rank = if lower.starts_with("rc") {
                3
            } else if lower.starts_with("pre") {
                2
            } else if lower.starts_with("snapshot") {
                1
            } else {
                0
            };
            let tail_num = lower
                .rsplit(|c: char| !c.is_ascii_digit())
                .find(|s| !s.is_empty())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            (rank, tail_num, lower)
        }
    };
    (nums, stage_rank, stage_num, pre_str)
}

fn compare_mc_versions_desc(a: &str, b: &str) -> std::cmp::Ordering {
    parse_mc_version_key(b).cmp(&parse_mc_version_key(a))
}

fn neoforge_build_to_mc(build: &str) -> Option<String> {
    let base = build.split('-').next()?;
    let mut parts = base.split('.');
    let maj: u32 = parts.next()?.parse().ok()?;
    let mino: u32 = parts.next()?.parse().ok()?;
    let pat: u32 = parts.next()?.parse().ok()?;
    if maj >= 26 {
        Some(if pat == 0 {
            format!("{maj}.{mino}")
        } else {
            format!("{maj}.{mino}.{pat}")
        })
    } else if maj >= 20 {
        Some(if mino == 0 {
            format!("1.{maj}")
        } else {
            format!("1.{maj}.{mino}")
        })
    } else {
        None
    }
}

pub async fn list_versions_for_engine(engine: &str) -> Result<Vec<String>, String> {
    let client = crate::mc::http();
    match engine {
        "vanilla" => {
            let manifest: Value = client
                .get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
                .timeout(Duration::from_secs(12))
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|e| format!("Could not fetch Mojang versions: {e}"))?
                .json()
                .await
                .map_err(|e| e.to_string())?;
            let mut versions = Vec::new();
            let mut seen_release = false;
            if let Some(arr) = manifest.get("versions").and_then(Value::as_array) {
                for v in arr {
                    let Some(id) = v.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
                    if kind == "release" {
                        seen_release = true;
                        versions.push(id.to_string());
                    } else if !seen_release {
                        // Include newer pre-release / RC candidates ahead of the latest release (e.g. 26.4-rc-1)
                        versions.push(id.to_string());
                    }
                }
            }
            Ok(versions)
        }
        "fabric" => {
            let resp = client
                .get("https://meta.fabricmc.net/v2/versions/game")
                .timeout(Duration::from_secs(12))
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|e| format!("Could not fetch Fabric versions: {e}"))?
                .json::<Vec<Value>>()
                .await
                .map_err(|e| e.to_string())?;
            let mut versions = Vec::new();
            let mut seen_stable = false;
            for v in resp {
                let Some(id) = v.get("version").and_then(Value::as_str) else {
                    continue;
                };
                let stable = v.get("stable").and_then(Value::as_bool).unwrap_or(false);
                if stable {
                    seen_stable = true;
                    versions.push(id.to_string());
                } else if !seen_stable {
                    versions.push(id.to_string());
                }
            }
            Ok(versions)
        }
        "paper" => {
            let proj: Value = client
                .get("https://fill.papermc.io/v3/projects/paper")
                .timeout(Duration::from_secs(12))
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|e| format!("Could not fetch Paper versions: {e}"))?
                .json()
                .await
                .map_err(|e| e.to_string())?;
            let mut versions: Vec<String> = Vec::new();
            if let Some(groups) = proj.get("versions").and_then(Value::as_object) {
                for arr in groups.values() {
                    if let Some(list) = arr.as_array() {
                        for item in list {
                            if let Some(s) = item.as_str() {
                                versions.push(s.to_string());
                            }
                        }
                    }
                }
            } else if let Some(arr) = proj.get("versions").and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        versions.push(s.to_string());
                    }
                }
            }
            versions.sort_by(|a, b| compare_mc_versions_desc(a, b));
            versions.dedup();
            Ok(versions)
        }
        "pufferfish" => {
            let resp = client
                .get("https://ci.pufferfish.host/api/json?tree=jobs[name]")
                .timeout(Duration::from_secs(8))
                .send()
                .await;
            if let Ok(r) = resp
                && let Ok(val) = r.json::<Value>().await
            {
                let mut versions: Vec<String> = val
                    .get("jobs")
                    .and_then(Value::as_array)
                    .map(|jobs| {
                        jobs.iter()
                            .filter_map(|j| j.get("name").and_then(Value::as_str))
                            .filter_map(|n| n.strip_prefix("Pufferfish-"))
                            .filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default();
                versions.sort_by(|a, b| compare_mc_versions_desc(a, b));
                versions.dedup();
                if !versions.is_empty() {
                    return Ok(versions);
                }
            }
            Ok(vec![
                "1.21".into(),
                "1.20".into(),
                "1.19".into(),
                "1.18".into(),
                "1.17".into(),
            ])
        }
        "forge" => {
            if let Ok(resp) = client
                .get("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml")
                .timeout(Duration::from_secs(12))
                .send()
                .await
                && let Ok(ok) = resp.error_for_status()
                && let Ok(xml) = ok.text().await
            {
                let mut set = std::collections::HashSet::new();
                for chunk in xml.split("<version>").skip(1) {
                    if let Some(ver) = chunk.split("</version>").next()
                        && let Some((mc, _)) = ver.trim().split_once('-')
                        && mc.contains('.')
                    {
                        set.insert(mc.to_string());
                    }
                }
                if !set.is_empty() {
                    let mut out: Vec<String> = set.into_iter().collect();
                    out.sort_by(|a, b| compare_mc_versions_desc(a, b));
                    return Ok(out);
                }
            }
            Ok(vec![
                "26.3".into(), "1.21.4".into(), "1.21.1".into(), "1.20.4".into(),
                "1.20.1".into(), "1.19.2".into(), "1.18.2".into(), "1.16.5".into(),
                "1.12.2".into(), "1.7.10".into(),
            ])
        }
        "neoforge" => {
            if let Ok(resp) = client
                .get("https://maven.neoforged.net/releases/net/neoforged/neoforge/maven-metadata.xml")
                .timeout(Duration::from_secs(12))
                .send()
                .await
                && let Ok(ok) = resp.error_for_status()
                && let Ok(xml) = ok.text().await
            {
                let mut set = std::collections::HashSet::new();
                for chunk in xml.split("<version>").skip(1) {
                    if let Some(ver) = chunk.split("</version>").next()
                        && let Some(mc) = neoforge_build_to_mc(ver.trim())
                    {
                        set.insert(mc);
                    }
                }
                if !set.is_empty() {
                    let mut out: Vec<String> = set.into_iter().collect();
                    out.sort_by(|a, b| compare_mc_versions_desc(a, b));
                    return Ok(out);
                }
            }
            Ok(vec![
                "26.3".into(), "26.1.2".into(), "1.21.11".into(), "1.21.4".into(),
                "1.21.1".into(), "1.20.6".into(), "1.20.4".into(),
            ])
        }
        "pumpkin" => {
            let resp = client
                .get("https://api.github.com/repos/Pumpkin-MC/Pumpkin/releases?per_page=15")
                .header("Accept", "application/vnd.github+json")
                .timeout(Duration::from_secs(8))
                .send()
                .await;
            if let Ok(r) = resp
                && let Ok(arr) = r.json::<Vec<Value>>().await
            {
                let tags: Vec<String> = arr
                    .into_iter()
                    .filter_map(|v| v.get("tag_name").and_then(Value::as_str).map(String::from))
                    .collect();
                if !tags.is_empty() {
                    return Ok(tags);
                }
            }
            Ok(vec!["nightly".to_string(), "canary".to_string()])
        }
        _ => Ok(vec!["26.3".to_string()]),
    }
}

pub async fn write_server_properties(dir: &Path, server: &ManagedServer) -> Result<(), String> {
    let path = dir.join("server.properties");
    let mut lines: Vec<String> = if let Ok(existing) = tokio::fs::read_to_string(&path).await {
        existing.lines().map(String::from).collect()
    } else {
        vec!["#Minecraft server properties (managed by Fugo)".to_string()]
    };

    let updates = [
        ("server-port", server.port.to_string()),
        ("motd", server.motd.clone()),
        ("max-players", server.max_players.to_string()),
        ("online-mode", server.online_mode.to_string()),
        ("white-list", server.white_list.to_string()),
        ("gamemode", server.gamemode.clone()),
        ("difficulty", server.difficulty.clone()),
    ];

    for (k, v) in updates {
        let entry = format!("{k}={v}");
        if let Some(line) = lines.iter_mut().find(|l| l.starts_with(&format!("{k}="))) {
            *line = entry;
        } else {
            lines.push(entry);
        }
    }

    tokio::fs::write(path, format!("{}\n", lines.join("\n")))
        .await
        .map_err(|e| e.to_string())
}

fn find_available_udp_port(start: u16) -> u16 {
    for offset in 0..64u16 {
        let candidate = start.saturating_add(offset);
        if candidate > 1024 && std::net::UdpSocket::bind(("0.0.0.0", candidate)).is_ok() {
            return candidate;
        }
    }
    start
}

pub async fn update_pumpkin_config_if_present(dir: &Path, server: &ManagedServer) {
    let desired_bedrock = 19132u16.saturating_add(server.port.saturating_sub(25565));
    let bedrock_port = find_available_udp_port(desired_bedrock);

    let mut patched_any = false;
    for rel in [
        "pumpkin.toml",
        "config/pumpkin.toml",
        "config/configuration.toml",
        "configuration.toml",
    ] {
        let p = dir.join(rel);
        if let Ok(text) = tokio::fs::read_to_string(&p).await {
            let next = patch_pumpkin_toml_with_bedrock(&text, server, bedrock_port);
            let _ = tokio::fs::write(&p, next).await;
            patched_any = true;
        }
    }

    // Seed minimal pumpkin.toml before first launch if non-default ports are needed.
    if !patched_any && (server.port != 25565 || bedrock_port != 19132 || !server.online_mode) {
        let motd_escaped = server.motd.replace('"', "\\\"");
        let seed = format!(
            "[networking.java]\naddress = \"0.0.0.0:{}\"\nonline_mode = {}\nmax_players = {}\nmotd = \"{motd_escaped}\"\n\n[networking.bedrock]\nonline_mode = {}\nmax_players = {}\nmotd = \"{motd_escaped}\"\n\n[networking.bedrock.nethernet]\naddress = \"0.0.0.0:{bedrock_port}\"\n",
            server.port,
            server.online_mode,
            server.max_players,
            server.online_mode,
            server.max_players
        );
        let _ = tokio::fs::write(dir.join("pumpkin.toml"), seed).await;
    }
}

/// Section-aware TOML patcher for Pumpkin (`pumpkin.toml` / `configuration.toml`).
/// Updates `[networking.java]` and `[networking.bedrock.nethernet]` addresses so multiple
/// Pumpkin instances never collide on Java TCP or Bedrock NetherNet UDP ports.
pub fn patch_pumpkin_toml(text: &str, server: &ManagedServer) -> String {
    let desired_bedrock = 19132u16.saturating_add(server.port.saturating_sub(25565));
    patch_pumpkin_toml_with_bedrock(text, server, desired_bedrock)
}

pub fn patch_pumpkin_toml_with_bedrock(text: &str, server: &ManagedServer, bedrock_port: u16) -> String {
    let mut section = String::new();
    let mut updated = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed.trim_matches(|c| c == '[' || c == ']').trim().to_string();
            updated.push(line.to_string());
            continue;
        }

        if trimmed.starts_with("address") && trimmed.contains('=') {
            if section == "networking.java" || section == "networking" || section.is_empty() {
                updated.push(format!("address = \"0.0.0.0:{}\"", server.port));
                continue;
            } else if section.starts_with("networking.bedrock") {
                updated.push(format!("address = \"0.0.0.0:{bedrock_port}\""));
                continue;
            }
        } else if trimmed.starts_with("server_address") && trimmed.contains('=') {
            updated.push(format!("server_address = \"0.0.0.0:{}\"", server.port));
            continue;
        } else if trimmed.starts_with("port") && trimmed.split_once('=').is_some_and(|(k, _)| k.trim() == "port") {
            updated.push(format!("port = {}", server.port));
            continue;
        } else if trimmed.starts_with("online_mode") && trimmed.contains('=') {
            updated.push(format!("online_mode = {}", server.online_mode));
            continue;
        } else if trimmed.starts_with("allow_chat_reports") && trimmed.contains('=') && !server.online_mode {
            updated.push("allow_chat_reports = false".to_string());
            continue;
        } else if trimmed.starts_with("max_players") && trimmed.contains('=') {
            updated.push(format!("max_players = {}", server.max_players));
            continue;
        } else if trimmed.starts_with("motd") && trimmed.contains('=') {
            updated.push(format!("motd = \"{}\"", server.motd.replace('"', "\\\"")));
            continue;
        } else if (trimmed.starts_with("white_list") || trimmed.starts_with("use_whitelist")) && trimmed.contains('=') {
            let key = if trimmed.starts_with("white_list") { "white_list" } else { "use_whitelist" };
            updated.push(format!("{key} = {}", server.white_list));
            continue;
        } else if section == "logging" && trimmed.starts_with("color") && trimmed.contains('=') {
            updated.push("color = false".to_string());
            continue;
        }
        updated.push(line.to_string());
    }

    format!("{}\n", updated.join("\n"))
}

/// Downloads/verifies the artifact and returns the ready `tokio::process::Command` for the backend.
pub async fn prepare_server_command<F>(
    client: &reqwest::Client,
    server: &ManagedServer,
    dir: &Path,
    custom_pumpkin_default: Option<&str>,
    log_fn: F,
) -> Result<Command, String>
where
    F: Fn(&str) + Send + Sync + Clone + 'static,
{
    if server.backend == ServerBackend::Pumpkin {
        let custom = server
            .custom_binary_path
            .as_deref()
            .or(custom_pumpkin_default)
            .filter(|s| !s.trim().is_empty());
        let bin_path = if let Some(c) = custom {
            let p = PathBuf::from(c);
            if !p.is_file() {
                return Err(format!("Custom Pumpkin binary not found: {c}"));
            }
            p
        } else {
            ensure_pumpkin_binary(client, &server.game_version, &log_fn).await?
        };
        update_pumpkin_config_if_present(dir, server).await;
        return Ok(Command::new(bin_path));
    }

    if !server.eula_accepted {
        return Err("Accept the Minecraft EULA before starting a Java server.".into());
    }
    tokio::fs::write(dir.join("eula.txt"), "eula=true\n")
        .await
        .map_err(|e| e.to_string())?;
    write_server_properties(dir, server).await?;

    if let Some(custom) = &server.custom_binary_path {
        let p = PathBuf::from(custom);
        if !p.is_file() {
            return Err(format!("Custom server jar not found: {custom}"));
        }
        return build_java_jar_cmd(client, server, p, 21, log_fn).await;
    }

    let java_major = required_java_major(&server.game_version);
    match server.engine {
        ServerEngine::Vanilla => {
            let (jar, vanilla_java) = download_vanilla_server(client, server, dir, &log_fn).await?;
            build_java_jar_cmd(client, server, jar, vanilla_java, log_fn).await
        }
        ServerEngine::Paper => {
            let jar = download_paper_server(client, server, dir, &log_fn).await?;
            build_java_jar_cmd(client, server, jar, java_major, log_fn).await
        }
        ServerEngine::Pufferfish => {
            let jar = download_pufferfish_server(client, server, dir, &log_fn).await?;
            build_java_jar_cmd(client, server, jar, java_major, log_fn).await
        }
        ServerEngine::Fabric => {
            let jar = download_fabric_server(client, server, dir, &log_fn).await?;
            build_java_jar_cmd(client, server, jar, java_major, log_fn).await
        }
        ServerEngine::Forge | ServerEngine::NeoForge => {
            prepare_forge_or_neoforge_server(client, server, dir, log_fn).await
        }
        ServerEngine::Pumpkin => Err("Invalid engine for Java backend.".into()),
    }
}

async fn build_java_jar_cmd<F>(
    client: &reqwest::Client,
    server: &ManagedServer,
    jar_path: PathBuf,
    java_major: u32,
    log_fn: F,
) -> Result<Command, String>
where
    F: Fn(&str) + Send + Sync + 'static,
{
    let jlog = move |stage: &str, _done: usize, _total: usize| log_fn(stage);
    let java_bin = crate::mc::java::ensure_java(client, java_major, None, &jlog).await?;
    let mut cmd = Command::new(java_bin);
    cmd.arg(format!("-Xmx{}M", server.memory_mb))
        .arg(format!("-Xms{}M", server.memory_mb.min(512)))
        .arg("-jar")
        .arg(jar_path)
        .arg("nogui");
    Ok(cmd)
}

async fn download_vanilla_server<F: Fn(&str)>(
    client: &reqwest::Client,
    server: &ManagedServer,
    dir: &Path,
    log_fn: &F,
) -> Result<(PathBuf, u32), String> {
    let jar_path = dir.join("server.jar");
    log_fn(&format!("Checking Mojang server jar for {}...", server.game_version));

    let manifest: Value = client
        .get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Failed fetching Mojang manifest: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let ver_url = manifest
        .get("versions")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|v| v.get("id").and_then(Value::as_str) == Some(&server.game_version))
        })
        .and_then(|v| v.get("url").and_then(Value::as_str))
        .ok_or_else(|| format!("Minecraft version '{}' not found.", server.game_version))?
        .to_string();

    let meta: Value = client
        .get(ver_url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let java_major = meta
        .pointer("/javaVersion/majorVersion")
        .and_then(Value::as_u64)
        .unwrap_or(21) as u32;

    if jar_path.is_file() {
        return Ok((jar_path, java_major));
    }

    let dl_url = meta
        .pointer("/downloads/server/url")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            format!(
                "Mojang does not publish an official server jar for {} (official server jars start at 1.2.5). Use a custom server file or select 1.2.5+.",
                server.game_version
            )
        })?;
    let expected_sha1 = meta.pointer("/downloads/server/sha1").and_then(Value::as_str);

    log_fn("Downloading Vanilla server.jar...");
    let bytes = client
        .get(dl_url)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Failed downloading server.jar: {e}"))?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;

    if let Some(sha1) = expected_sha1 {
        let actual = format!("{:x}", Sha1::digest(&bytes));
        if !actual.eq_ignore_ascii_case(sha1) {
            return Err("Downloaded server.jar failed SHA-1 verification.".into());
        }
    }

    write_atomic(&jar_path, &bytes).await?;
    Ok((jar_path, java_major))
}

async fn download_paper_server<F: Fn(&str)>(
    client: &reqwest::Client,
    server: &ManagedServer,
    dir: &Path,
    log_fn: &F,
) -> Result<PathBuf, String> {
    let jar_path = dir.join("paper-server.jar");
    if jar_path.is_file() {
        return Ok(jar_path);
    }
    log_fn(&format!("Fetching Paper builds for {}...", server.game_version));
    let builds_url = format!(
        "https://fill.papermc.io/v3/projects/paper/versions/{}/builds",
        server.game_version
    );
    let builds: Vec<Value> = client
        .get(&builds_url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Paper build lookup failed for {}: {e}", server.game_version))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let latest = builds
        .iter()
        .filter(|b| b.get("channel").and_then(Value::as_str) == Some("STABLE"))
        .max_by_key(|b| b.get("id").and_then(Value::as_u64).unwrap_or(0))
        .or_else(|| {
            builds
                .iter()
                .max_by_key(|b| b.get("id").and_then(Value::as_u64).unwrap_or(0))
        })
        .ok_or_else(|| format!("No Paper builds found for {}.", server.game_version))?;

    let build_num = latest
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| "Missing Paper build ID.".to_string())?;
    let dl_entry = latest
        .pointer("/downloads/server:default")
        .or_else(|| latest.pointer("/downloads/application"))
        .ok_or_else(|| "Missing Paper server download entry.".to_string())?;
    let dl_url = dl_entry
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing Paper download URL.".to_string())?;
    let expected_sha256 = dl_entry
        .pointer("/checksums/sha256")
        .or_else(|| dl_entry.get("sha256"))
        .and_then(Value::as_str);

    log_fn(&format!("Downloading Paper build #{build_num}..."));
    let bytes = client
        .get(dl_url)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Paper download failed: {e}"))?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;

    if let Some(sha256) = expected_sha256 {
        let actual = format!("{:x}", Sha256::digest(&bytes));
        if !actual.eq_ignore_ascii_case(sha256) {
            return Err("Downloaded Paper jar failed SHA-256 verification.".into());
        }
    }

    write_atomic(&jar_path, &bytes).await?;
    Ok(jar_path)
}

async fn download_pufferfish_server<F: Fn(&str)>(
    client: &reqwest::Client,
    server: &ManagedServer,
    dir: &Path,
    log_fn: &F,
) -> Result<PathBuf, String> {
    let jar_path = dir.join("pufferfish-server.jar");
    if jar_path.is_file() {
        return Ok(jar_path);
    }
    let parts: Vec<&str> = server.game_version.split('.').collect();
    let job_ver = if parts.len() >= 2 {
        format!("{}.{}", parts[0], parts[1])
    } else {
        server.game_version.clone()
    };
    let job_name = format!("Pufferfish-{job_ver}");
    log_fn(&format!("Checking Pufferfish CI ({job_name})..."));
    let api = format!("https://ci.pufferfish.host/job/{job_name}/lastSuccessfulBuild/api/json");
    let build: Value = client
        .get(&api)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Pufferfish lookup failed for {job_ver}: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let rel_path = build
        .get("artifacts")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .filter_map(|a| a.get("relativePath").and_then(Value::as_str))
                .find(|p| p.ends_with(".jar") && !p.contains("sources") && !p.contains("javadoc"))
        })
        .ok_or_else(|| format!("No Pufferfish jar artifact found for {job_ver}."))?;

    let dl_url = format!(
        "https://ci.pufferfish.host/job/{job_name}/lastSuccessfulBuild/artifact/{rel_path}"
    );
    log_fn("Downloading Pufferfish server jar...");
    let bytes = client
        .get(&dl_url)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Pufferfish download failed: {e}"))?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;

    write_atomic(&jar_path, &bytes).await?;
    Ok(jar_path)
}

async fn download_fabric_server<F: Fn(&str)>(
    client: &reqwest::Client,
    server: &ManagedServer,
    dir: &Path,
    log_fn: &F,
) -> Result<PathBuf, String> {
    let jar_path = dir.join("fabric-server-launch.jar");
    if jar_path.is_file() {
        return Ok(jar_path);
    }

    log_fn(&format!("Resolving Fabric server for {}...", server.game_version));
    let loaders: Vec<Value> = client
        .get(format!("https://meta.fabricmc.net/v2/versions/loader/{}", server.game_version))
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Fabric loader lookup failed: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let loader_ver = server
        .loader_version
        .clone()
        .or_else(|| {
            loaders
                .iter()
                .find(|x| x.pointer("/loader/stable").and_then(Value::as_bool) == Some(true))
                .or_else(|| loaders.first())
                .and_then(|x| x.pointer("/loader/version").and_then(Value::as_str))
                .map(String::from)
        })
        .ok_or_else(|| format!("No Fabric loader build found for {}.", server.game_version))?;

    let installers: Vec<Value> = client
        .get("https://meta.fabricmc.net/v2/versions/installer")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let installer_ver = installers
        .iter()
        .find(|x| x.get("stable").and_then(Value::as_bool) == Some(true))
        .or_else(|| installers.first())
        .and_then(|x| x.get("version").and_then(Value::as_str))
        .ok_or_else(|| "No Fabric installer version found.".to_string())?;

    let dl_url = format!(
        "https://meta.fabricmc.net/v2/versions/loader/{}/{}/{}/server/jar",
        server.game_version, loader_ver, installer_ver
    );
    log_fn("Downloading Fabric server jar...");
    let bytes = client
        .get(dl_url)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Fabric download failed: {e}"))?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;

    write_atomic(&jar_path, &bytes).await?;
    Ok(jar_path)
}

async fn prepare_forge_or_neoforge_server<F>(
    client: &reqwest::Client,
    server: &ManagedServer,
    dir: &Path,
    log_fn: F,
) -> Result<Command, String>
where
    F: Fn(&str) + Send + Sync + Clone + 'static,
{
    let loader_name = if server.engine == ServerEngine::NeoForge {
        "neoforge"
    } else {
        "forge"
    };
    let jlog = {
        let lf = log_fn.clone();
        move |stage: &str, _done: usize, _total: usize| lf(stage)
    };
    let java_bin = crate::mc::java::ensure_java(
        client,
        required_java_major(&server.game_version),
        None,
        &jlog,
    )
    .await?;

    // If already installed, reuse libraries/args file
    if let Some(cmd) = build_installed_forge_cmd(&java_bin, dir, server.memory_mb) {
        return Ok(cmd);
    }

    log_fn(&format!("Finding {loader_name} installer for {}...", server.game_version));
    let versions = crate::mc::forge::list_versions(client, loader_name, &server.game_version).await?;
    let build_ver = server
        .loader_version
        .clone()
        .unwrap_or_else(|| versions[0].clone());

    let installer_url = if loader_name == "neoforge" {
        format!(
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/{build_ver}/neoforge-{build_ver}-installer.jar"
        )
    } else {
        format!(
            "https://maven.minecraftforge.net/net/minecraftforge/forge/{}-{build_ver}/forge-{}-{build_ver}-installer.jar",
            server.game_version, server.game_version
        )
    };

    let installer_jar = dir.join(format!("{loader_name}-installer.jar"));
    log_fn(&format!("Downloading {loader_name} {build_ver} installer..."));
    let bytes = client
        .get(&installer_url)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Failed downloading {loader_name} installer: {e}"))?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;
    write_atomic(&installer_jar, &bytes).await?;

    log_fn(&format!("Running {loader_name} --installServer (this may take a moment)..."));
    let output = Command::new(&java_bin)
        .current_dir(dir)
        .arg("-jar")
        .arg(&installer_jar)
        .arg("--installServer")
        .output()
        .await
        .map_err(|e| format!("Could not execute {loader_name} installer: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{loader_name} installer failed: {stderr}"));
    }

    build_installed_forge_cmd(&java_bin, dir, server.memory_mb)
        .ok_or_else(|| format!("{loader_name} installed but startup args file was not found."))
}

pub fn build_installed_forge_cmd(java_bin: &Path, dir: &Path, memory_mb: u32) -> Option<Command> {
    let args_name = if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" };
    for base in [
        dir.join("libraries/net/minecraftforge/forge"),
        dir.join("libraries/net/neoforged/neoforge"),
    ] {
        if let Ok(entries) = std::fs::read_dir(&base) {
            for entry in entries.flatten() {
                let candidate = entry.path().join(args_name);
                if candidate.is_file() {
                    let mut cmd = Command::new(java_bin);
                    cmd.arg(format!("-Xmx{memory_mb}M"))
                        .arg(format!("-Xms{}M", memory_mb.min(512)))
                        .arg(format!("@{}", candidate.to_string_lossy()))
                        .arg("nogui");
                    return Some(cmd);
                }
            }
        }
    }
    None
}

async fn ensure_pumpkin_binary<F: Fn(&str)>(
    client: &reqwest::Client,
    tag_hint: &str,
    log_fn: &F,
) -> Result<PathBuf, String> {
    let bin_name = if cfg!(windows) { "pumpkin.exe" } else { "pumpkin" };
    let target_dir = pumpkin_root().join(if tag_hint.is_empty() { "latest" } else { tag_hint });
    let cached = target_dir.join(bin_name);
    if cached.is_file() {
        return Ok(cached);
    }

    log_fn("Checking Pumpkin-MC/Pumpkin GitHub releases...");
    let api_url = if tag_hint == "latest" || tag_hint.is_empty() {
        "https://api.github.com/repos/Pumpkin-MC/Pumpkin/releases?per_page=5".to_string()
    } else {
        format!("https://api.github.com/repos/Pumpkin-MC/Pumpkin/releases/tags/{tag_hint}")
    };

    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not query Pumpkin releases: {e}"))?;

    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    let release = if val.is_array() {
        val.as_array()
            .and_then(|a| a.first())
            .cloned()
            .ok_or_else(|| "No Pumpkin release binary available yet. Set a custom local Pumpkin binary path.".to_string())?
    } else {
        val
    };

    let assets = release
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| "Pumpkin release has no downloadable assets.".to_string())?;

    let os_hint = match std::env::consts::OS {
        "linux" => "linux",
        "windows" => "windows",
        "macos" => "macos",
        other => other,
    };
    let arch_hint = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => other,
    };

    let asset = assets
        .iter()
        .find(|a| {
            let n = a.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase();
            !n.ends_with(".sha256")
                && !n.contains("musl")
                && n.contains(os_hint)
                && (n.contains(arch_hint)
                    || (arch_hint == "x86_64" && n.contains("x64"))
                    || (arch_hint == "aarch64" && n.contains("arm64")))
        })
        .or_else(|| {
            assets.iter().find(|a| {
                let n = a.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase();
                !n.ends_with(".sha256")
                    && n.contains(os_hint)
                    && (n.contains(arch_hint)
                        || (arch_hint == "x86_64" && n.contains("x64"))
                        || (arch_hint == "aarch64" && n.contains("arm64")))
            })
        })
        .or_else(|| {
            assets.iter().find(|a| {
                let n = a.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase();
                !n.ends_with(".sha256") && n.contains(os_hint)
            })
        })
        .ok_or_else(|| format!("No prebuilt Pumpkin binary found for {os_hint}/{arch_hint}."))?;

    let name = asset.get("name").and_then(Value::as_str).unwrap_or(bin_name);
    let dl_url = asset
        .get("browser_download_url")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing Pumpkin asset URL.".to_string())?;

    log_fn(&format!("Downloading Pumpkin ({name})..."));
    let bytes = client
        .get(dl_url)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Failed downloading Pumpkin binary: {e}"))?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;

    tokio::fs::create_dir_all(&target_dir)
        .await
        .map_err(|e| e.to_string())?;

    if name.ends_with(".zip") {
        let archive_path = target_dir.join(name);
        write_atomic(&archive_path, &bytes).await?;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&archive_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
            if entry.name().to_lowercase().contains("pumpkin") && !entry.is_dir() {
                let mut out = std::fs::File::create(&cached).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
                break;
            }
        }
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        let archive_path = target_dir.join(name);
        write_atomic(&archive_path, &bytes).await?;
        let dec = flate2::read::GzDecoder::new(std::fs::File::open(&archive_path).map_err(|e| e.to_string())?);
        for entry in tar::Archive::new(dec).entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path().map_err(|e| e.to_string())?.into_owned();
            if path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.to_lowercase().contains("pumpkin"))
            {
                entry.unpack(&cached).map_err(|e| e.to_string())?;
                break;
            }
        }
    } else {
        write_atomic(&cached, &bytes).await?;
    }

    if !cached.is_file() {
        return Err("Downloaded Pumpkin archive did not contain the pumpkin binary.".into());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&cached, std::fs::Permissions::from_mode(0o755));
    }

    Ok(cached)
}

/// Atomic file write via temp file + rename so interrupted downloads never leave corrupted jars.
async fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension("part");
    tokio::fs::write(&tmp, bytes).await.map_err(|e| e.to_string())?;
    tokio::fs::rename(&tmp, dest).await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_capabilities_are_explicit_and_accurate() {
        let pumpkin = capabilities_for(&ServerBackend::Pumpkin, &ServerEngine::Pumpkin);
        assert!(!pumpkin.supports_plugins);
        assert!(!pumpkin.supports_mods);
        assert!(!pumpkin.supports_eula);
        assert!(!pumpkin.supports_jvm_heap);
        assert_eq!(pumpkin.config_file, "pumpkin.toml");

        let paper = capabilities_for(&ServerBackend::Java, &ServerEngine::Paper);
        assert!(paper.supports_plugins);
        assert!(!paper.supports_mods);
        assert!(paper.supports_tps_query);
        assert_eq!(paper.addon_kind.as_deref(), Some("plugin"));

        let puffer = capabilities_for(&ServerBackend::Java, &ServerEngine::Pufferfish);
        assert!(puffer.supports_plugins);
        assert!(puffer.supports_tps_query);

        let fabric = capabilities_for(&ServerBackend::Java, &ServerEngine::Fabric);
        assert!(fabric.supports_mods);
        assert!(!fabric.supports_plugins);
        assert_eq!(fabric.addon_kind.as_deref(), Some("mod"));

        let forge = capabilities_for(&ServerBackend::Java, &ServerEngine::Forge);
        let neoforge = capabilities_for(&ServerBackend::Java, &ServerEngine::NeoForge);
        assert!(forge.supports_mods && neoforge.supports_mods);
    }

    #[test]
    fn detects_server_layout_from_files() {
        let tmp = std::env::temp_dir().join(format!("fugo-detect-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("configuration.toml"), "port = 25565").unwrap();
        let (backend, engine, _) = detect_server_layout(&tmp);
        assert_eq!(backend, ServerBackend::Pumpkin);
        assert_eq!(engine, ServerEngine::Pumpkin);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn patches_pumpkin_toml_networking_java_and_bedrock_addresses() {
        let sample = "\
[networking.java]
address = \"0.0.0.0:25565\"
online_mode = true
max_players = 1000
motd = \"Old\"

[networking.bedrock.nethernet]
address = \"0.0.0.0:19132\"
";
        let srv = ManagedServer {
            id: "p1".into(),
            name: "Pumpkin".into(),
            backend: ServerBackend::Pumpkin,
            engine: ServerEngine::Pumpkin,
            game_version: "nightly".into(),
            loader_version: None,
            port: 25567,
            memory_mb: 512,
            motd: "Fugo Test".into(),
            max_players: 20,
            online_mode: false,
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
            server_dir: "/tmp/p1".into(),
            created_at: "2026-01-01".into(),
        };
        let patched = patch_pumpkin_toml(sample, &srv);
        assert!(patched.contains("address = \"0.0.0.0:25567\""));
        assert!(patched.contains("address = \"0.0.0.0:19134\""));
        assert!(patched.contains("online_mode = false"));
        assert!(patched.contains("max_players = 20"));
        assert!(patched.contains("motd = \"Fugo Test\""));
    }

    #[test]
    fn sorts_versions_and_computes_java_requirements() {
        let mut versions = vec!["1.0", "1.12.2", "26.3-rc-3", "26.3", "26.4-rc-1", "1.21.4"];
        versions.sort_by(|a, b| compare_mc_versions_desc(a, b));
        assert_eq!(versions, vec!["26.4-rc-1", "26.3", "26.3-rc-3", "1.21.4", "1.12.2", "1.0"]);

        assert_eq!(required_java_major("26.4-rc-1"), 25);
        assert_eq!(required_java_major("26.3"), 25);
        assert_eq!(required_java_major("1.21.4"), 21);
        assert_eq!(required_java_major("1.20.4"), 17);
        assert_eq!(required_java_major("1.12.2"), 8);
        assert_eq!(neoforge_build_to_mc("26.3.0.119").as_deref(), Some("26.3"));
        assert_eq!(neoforge_build_to_mc("26.1.2.130").as_deref(), Some("26.1.2"));
        assert_eq!(neoforge_build_to_mc("21.1.268").as_deref(), Some("1.21.1"));
    }
}
