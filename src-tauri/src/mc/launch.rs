//! Starts a Java-edition or Horizon Rust Edition instance off the UI thread.
//! Uses cache-first loader resolution, bounded concurrency, parallelized independent prep steps,
//! local monotonic launch diagnostics, and clean Windows/Linux process spawning.

use super::args::{LaunchSpec, build};
use super::horizon::{self, Log};
use super::{expand_home, forge, http, install, java, loader};
use crate::diagnostics::LaunchTracker;
use crate::launcher_engine::{emit_log, register_running, spawn_log_streamers};
use crate::models::{Account, Instance, LauncherSettings};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use tauri::{AppHandle, Emitter};

/// Pins EGL (what Minecraft's window uses under Wayland) to the NVIDIA driver; the GLX vars alone do not reach it.
#[cfg(target_os = "linux")]
const NVIDIA_EGL_VENDOR: &str = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json";

/// The UUID Minecraft gives an offline player: MD5 of `OfflinePlayer:<name>`, as version 3.
pub fn offline_uuid(username: &str) -> String {
    let mut bytes = md5::compute(format!("OfflinePlayer:{username}")).0;
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes).to_string()
}

/// Removes the legacy boilerplate `-Xmx4G` that older Fugo versions wrote into every instance's
/// `java_args`, so the RAM slider (`memory_max_mb`) actually takes effect on low-RAM machines.
/// Intentionally customized flags like `-Xmx6G` are preserved.
pub fn normalize_extra_jvm_args(raw: &str, max_ram_mb: u32) -> Vec<String> {
    let tokens = crate::platform::split_command_args(raw);
    let is_legacy_default = tokens.len() == 2
        && tokens[0] == "-Xmx4G"
        && tokens[1] == "-XX:+UseG1GC";
    if is_legacy_default && max_ram_mb != 4096 {
        return vec!["-XX:+UseG1GC".to_string()];
    }
    tokens
}

/// Starts the instance on its own thread and returns at once.
pub fn start(app: AppHandle, instance: Instance, account: Account, settings: LauncherSettings) {
    start_with_server(app, instance, account, settings, None);
}

/// Starts the instance and optionally passes a server address (`host:port`) for direct multiplayer join.
pub fn start_with_server(
    app: AppHandle,
    instance: Instance,
    account: Account,
    settings: LauncherSettings,
    server_addr: Option<String>,
) {
    thread::spawn(move || {
        let id = instance.id.clone();
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(e) => {
                emit_log(&app, &id, format!("Could not start the launcher's worker: {e}"), "error");
                let _ = app.emit("instance-stopped", &id);
                return;
            }
        };
        if let Err(message) = runtime.block_on(run(&app, &instance, &account, &settings, server_addr.as_deref())) {
            emit_log(&app, &id, format!("Launch failed: {message}"), "error");
            let _ = app.emit("instance-stopped", &id);
        }
    });
}

async fn run(
    app: &AppHandle,
    instance: &Instance,
    account: &Account,
    settings: &LauncherSettings,
    server_addr: Option<&str>,
) -> Result<(), String> {
    let id = instance.id.clone();
    let tracker = LaunchTracker::new(
        &id,
        "java",
        &instance.loader,
        &instance.game_version,
        account.is_offline,
    );
    let game_dir = expand_home(&instance.game_dir);
    tokio::fs::create_dir_all(&game_dir).await.map_err(super::err)?;
    let client = http();

    // A Microsoft account's token is renewed before the game starts, when it is nearly spent.
    let auth_start = tracker.elapsed_ms();
    let renewed = super::microsoft::ensure_fresh(&client, account).await?;
    let account = &renewed;
    tracker.update(|t| t.auth_refresh_ms = Some(tracker.elapsed_ms().saturating_sub(auth_start)));

    // Check if death-profile.json specifies versionId, javaPath, or jvmArguments
    let profile_path = game_dir.join("death-profile.json");
    let mut version = instance.game_version.clone();
    let mut custom_java_from_profile = None;
    let mut extra_jvm_from_profile = None;
    if let Ok(data) = tokio::fs::read_to_string(&profile_path).await
        && let Ok(profile) = serde_json::from_str::<serde_json::Value>(&data)
    {
        if let Some(vid) = profile.get("versionId").and_then(|v| v.as_str())
            && !vid.is_empty()
            && super::versions_dir().join(vid).exists()
        {
            version = vid.to_string();
        }
        if let Some(jp) = profile.get("javaPath").and_then(|v| v.as_str())
            && !jp.is_empty()
            && std::path::Path::new(jp).exists()
        {
            custom_java_from_profile = Some(jp.to_string());
        }
        if let Some(jvm) = profile.get("jvmArguments").and_then(|v| v.as_str())
            && !jvm.trim().is_empty()
        {
            extra_jvm_from_profile = Some(jvm.to_string());
        }
    }

    emit_log(app, &id, format!("Preparing Minecraft {version}..."), "info");
    let progress_app = app.clone();
    let progress_id = id.clone();
    let progress = move |stage: &str, done: usize, total: usize| {
        let _ = progress_app.emit(
            "install-progress",
            json!({ "instanceId": progress_id, "stage": stage, "done": done, "total": total }),
        );
    };

    let custom_java = custom_java_from_profile
        .as_deref()
        .or(settings.custom_java_path.as_deref());

    let loader_start = tracker.elapsed_ms();
    match instance.loader.as_str() {
        loader_name if forge::is_installer_loader(loader_name) => {
            version = forge::ensure_installed(
                &client,
                loader_name,
                &instance.game_version,
                instance.loader_version.as_deref(),
                custom_java,
                &progress,
            )
            .await?;
        }
        loader_name if loader::is_profile_loader(loader_name) => {
            let (resolved, hit) = loader::ensure_profile_cached(
                &client,
                loader_name,
                &instance.game_version,
                instance.loader_version.as_deref(),
                &progress,
            )
            .await?;
            version = resolved;
            tracker.update(|t| t.loader_cache_hit = hit);
        }
        _ => {}
    }
    tracker.update(|t| t.loader_resolve_ms = Some(tracker.elapsed_ms().saturating_sub(loader_start)));

    emit_log(app, &id, format!("Preparing {version}..."), "info");
    let install_start = tracker.elapsed_ms();
    let installed = install::install(&client, &version, &game_dir, &progress).await?;
    tracker.update(|t| {
        t.install_validate_ms = Some(tracker.elapsed_ms().saturating_sub(install_start));
        t.install_cache_hit = installed.cache_hit;
        t.natives_cache_hit = installed.natives_cache_hit;
        t.java_major = Some(installed.java_major);
    });

    // Run independent post-install tasks concurrently: appearance deployment, Java resolution,
    // and (for offline accounts) skin/cape sync + authlib-injector fetch.
    let java_log = {
        let app = app.clone();
        let id = id.clone();
        move |stage: &str, _done: usize, _total: usize| emit_log(&app, &id, stage.to_string(), "info")
    };
    let java_start = tracker.elapsed_ms();
    let appearance_start = tracker.elapsed_ms();

    let java_fut = java::ensure_java_cached(&client, installed.java_major, custom_java, &java_log);
    let appearance_fut = async {
        super::appearance::deploy(&game_dir, account.skin_url.as_deref(), account.cape_data.as_deref())?;
        if !account.is_offline {
            return Ok::<Vec<String>, String>(Vec::new());
        }
        let skin_fut = async {
            if let Some(skin) = account.skin_url.as_deref() {
                let model = if account.skin_slim { "slim" } else { "classic" };
                if let Err(e) = super::appearance::upload_skin(&client, &account.username, skin, model).await {
                    return Some(format!("Could not upload skin: {e}"));
                }
            }
            None
        };
        let cape_fut = async {
            if let Some(cape) = account.cape_data.as_deref()
                && let Err(e) = super::appearance::upload_cape(&client, &account.username, cape).await
            {
                return Some(format!("Could not upload cape: {e}"));
            }
            None
        };
        let authlib_fut = super::appearance::authlib_injector(&client);
        let meta_fut = super::appearance::prefetched_metadata(&client);

        let (skin_warn, cape_warn, authlib_res, prefetched) =
            tokio::join!(skin_fut, cape_fut, authlib_fut, meta_fut);
        if let Some(w) = skin_warn {
            emit_log(app, &id, w, "warn");
        }
        if let Some(w) = cape_warn {
            emit_log(app, &id, w, "warn");
        }
        let mut agent_args = Vec::new();
        match authlib_res {
            Ok(jar) => {
                if let Some(prefetched) = prefetched {
                    agent_args.push(format!("-Dauthlibinjector.yggdrasil.prefetched={prefetched}"));
                }
                agent_args.push("-Dauthlibinjector.noLogFile=true".to_string());
                agent_args.push(format!("-javaagent:{}={}", jar.display(), super::appearance::SKIN_SERVER));
            }
            Err(e) => emit_log(app, &id, format!("Skins off: {e}"), "warn"),
        }
        Ok(agent_args)
    };

    let (java_res, agent_res) = tokio::join!(java_fut, appearance_fut);
    let (java_bin, java_cache_hit) = java_res?;
    let agent_args = agent_res?;
    let done_parallel = tracker.elapsed_ms();
    tracker.update(|t| {
        t.java_resolve_ms = Some(done_parallel.saturating_sub(java_start));
        t.appearance_ms = Some(done_parallel.saturating_sub(appearance_start));
        t.java_cache_hit = java_cache_hit;
    });

    let spawn_start = tracker.elapsed_ms();
    let jvm_str = extra_jvm_from_profile.unwrap_or_else(|| instance.java_args.clone());
    let mut extra_jvm = crate::platform::split_command_args(&settings.jvm_args);
    extra_jvm.extend(normalize_extra_jvm_args(&jvm_str, instance.memory_max_mb));
    extra_jvm.extend(agent_args);

    let mut cmd = build(LaunchSpec {
        java: java_bin,
        installed: &installed,
        game_dir: game_dir.clone(),
        version_id: version.clone(),
        username: account.username.clone(),
        uuid: if account.is_offline {
            offline_uuid(&account.username)
        } else {
            account.uuid.replace('-', "")
        },
        access_token: account.access_token.clone().unwrap_or_else(|| "0".into()),
        user_type: if account.is_offline { "legacy" } else { "msa" }.into(),
        memory_min_mb: instance.memory_min_mb,
        memory_max_mb: instance.memory_max_mb,
        extra_jvm,
        resolution: (settings.window_width, settings.window_height),
    });
    if let Some(addr) = server_addr {
        if installed.version_json.pointer("/arguments/game").is_some() {
            cmd.arg("--quickPlayMultiplayer").arg(addr);
        } else if let Some((host, port)) = addr.rsplit_once(':') {
            cmd.arg("--server").arg(host).arg("--port").arg(port);
        }
    }
    #[cfg(target_os = "linux")]
    if settings.discrete_gpu {
        cmd.env("__NV_PRIME_RENDER_OFFLOAD", "1")
            .env("__VK_LAYER_NV_optimus", "NVIDIA_only")
            .env("__GLX_VENDOR_LIBRARY_NAME", "nvidia")
            .env("__EGL_VENDOR_LIBRARY_FILENAMES", NVIDIA_EGL_VENDOR);
    }
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    emit_log(app, &id, format!("Starting Minecraft {version} for '{}'", account.username), "info");
    let child = cmd.spawn().map_err(|e| format!("Could not start Java: {e}"))?;
    tracker.update(|t| t.spawn_setup_ms = Some(tracker.elapsed_ms().saturating_sub(spawn_start)));
    tracker.mark_spawned(app);

    register_running(&id, child.id());
    let _ = app.emit("instance-started", &id);
    spawn_log_streamers(app.clone(), id, child, Some(tracker));
    Ok(())
}

/// Starts the Rust Edition on its own thread: the latest release, its prepared files, then the game.
pub fn start_rust(app: AppHandle, instance: Instance, account: Account, settings: LauncherSettings) {
    thread::spawn(move || {
        let id = instance.id.clone();
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(e) => {
                emit_log(&app, &id, format!("Could not start the launcher's worker: {e}"), "error");
                let _ = app.emit("instance-stopped", &id);
                return;
            }
        };
        if let Err(message) = runtime.block_on(run_rust(&app, &instance, &account, &settings)) {
            emit_log(&app, &id, format!("Launch failed: {message}"), "error");
            let _ = app.emit("instance-stopped", &id);
        }
    });
}

fn log_sink(app: &AppHandle, id: &str) -> Log {
    let app = app.clone();
    let id = id.to_string();
    Arc::new(move |message: &str| emit_log(&app, &id, message.to_string(), "info"))
}

async fn run_rust(
    app: &AppHandle,
    instance: &Instance,
    account: &Account,
    settings: &LauncherSettings,
) -> Result<(), String> {
    let id = instance.id.clone();
    let tracker = LaunchTracker::new(
        &id,
        "rust",
        "horizon-rust",
        &instance.game_version,
        account.is_offline,
    );
    let game_dir = expand_home(&instance.game_dir);
    tokio::fs::create_dir_all(&game_dir).await.map_err(super::err)?;
    let client = http();
    let log = log_sink(app, &id);
    let progress_app = app.clone();
    let progress_id = id.clone();
    let progress = move |stage: &str, done: usize, total: usize| {
        let _ = progress_app.emit(
            "install-progress",
            json!({ "instanceId": progress_id, "stage": stage, "done": done, "total": total }),
        );
    };

    let custom_binary = PathBuf::from(&settings.horizon_binary_path);
    let custom_resources = PathBuf::from(&settings.horizon_resources_path);
    let (binary, resources) = if !settings.horizon_binary_path.is_empty()
        && custom_binary.is_file()
        && horizon::is_prepared(&custom_resources)
    {
        (custom_binary, custom_resources)
    } else {
        horizon::ready(&client, &progress, &log).await?
    };
    let binary = std::path::absolute(&binary).map_err(super::err)?;
    let resources = std::path::absolute(&resources).map_err(super::err)?;

    log(&format!("Starting Horizon Rust Edition for '{}'", account.username));
    let mut cmd = std::process::Command::new(&binary);
    cmd.current_dir(&game_dir)
        .arg("--resources")
        .arg(&resources)
        .arg("--game-dir")
        .arg(&game_dir)
        .arg("--name")
        .arg(&account.username)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    crate::platform::no_window(&mut cmd);
    for (key, value) in super::appearance::horizon_env(&client, account).await {
        cmd.env(key, value);
    }
    #[cfg(target_os = "linux")]
    if settings.discrete_gpu {
        cmd.env("__NV_PRIME_RENDER_OFFLOAD", "1")
            .env("__VK_LAYER_NV_optimus", "NVIDIA_only")
            .env("__GLX_VENDOR_LIBRARY_NAME", "nvidia")
            .env("WGPU_ADAPTER_NAME", "NVIDIA")
            .env("WGPU_BACKEND", "vulkan")
            .env("__EGL_VENDOR_LIBRARY_FILENAMES", NVIDIA_EGL_VENDOR);
    }
    #[cfg(windows)]
    if settings.discrete_gpu {
        // Hint adapter name on Windows without forcing Vulkan (older GPUs may require DX11/DX12/GL).
        cmd.env("WGPU_POWER_PREFERENCE", "high");
    }
    let child = cmd.spawn().map_err(|e| format!("Could not start the Horizon game: {e}"))?;
    tracker.mark_spawned(app);
    register_running(&id, child.id());
    let _ = app.emit("instance-started", &id);
    spawn_log_streamers(app.clone(), id, child, Some(tracker));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{normalize_extra_jvm_args, offline_uuid};

    #[test]
    fn offline_uuid_matches_minecraft() {
        assert_eq!(offline_uuid("Notch"), "b50ad385-829d-3141-a216-7e7d7539ba7f");
    }

    #[test]
    fn drops_legacy_boilerplate_xmx_override() {
        assert_eq!(
            normalize_extra_jvm_args("-Xmx4G -XX:+UseG1GC", 2048),
            vec!["-XX:+UseG1GC"]
        );
        assert_eq!(
            normalize_extra_jvm_args("-Xmx6G -XX:+UseG1GC", 2048),
            vec!["-Xmx6G", "-XX:+UseG1GC"]
        );
    }
}

#[cfg(test)]
mod install_check {
    use super::super::{args::{LaunchSpec, build}, expand_home, http, install, java};
    use std::path::PathBuf;

    /// Installs a real version into the launcher's folders and prints the command that starts it.
    /// Ignored by default: it downloads hundreds of megabytes. Run with `--ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn installs_and_builds_a_real_version() {
        let version = std::env::var("FUGO_TEST_VERSION").unwrap_or_else(|_| "26.3".into());
        let game_dir: PathBuf = expand_home("~/.local/share/fugo-launcher/test-instance");
        tokio::fs::create_dir_all(&game_dir).await.unwrap();
        let client = http();
        let progress = |stage: &str, done: usize, total: usize| println!("{stage}: {done}/{total}");
        let installed = install::install(&client, &version, &game_dir, &progress).await.unwrap();
        println!("java major needed: {}", installed.java_major);
        let java_bin = java::ensure_java(&client, installed.java_major, None, &progress).await.unwrap();
        println!("java: {}", java_bin.display());
        let cmd = build(LaunchSpec {
            java: java_bin,
            installed: &installed,
            game_dir: game_dir.clone(),
            version_id: version.clone(),
            username: "TestPlayer".into(),
            uuid: super::offline_uuid("TestPlayer"),
            access_token: "0".into(),
            user_type: "legacy".into(),
            memory_min_mb: 512,
            memory_max_mb: 2048,
            extra_jvm: vec![],
            resolution: (854, 480),
        });
        println!("command: {cmd:?}");
    }
}
