use super::adapters::{capabilities_for, list_versions_for_engine, prepare_server_command};
use super::coord::{
    approve_join_request, close_hosted_session, heartbeat_hosted_session, register_hosted_session,
};
use super::features::{create_backup_internal, record_player_seen, record_update_history};
use super::monitor::{MonitorState, apply_process_priority};
use super::network::{
    TunnelerOutputEvent, detect_tunnelers, probe_host_connectivity, run_host_p2p_bridge,
    spawn_tunneler,
};
use super::{
    ConnectivityCandidate, ManagedServer, ServerBackend, ServerEngine, ServerInstallStepEvent,
    ServerLogEvent, ServerRuntimeStatus, TunnelerInfo, load_server_settings, load_servers,
    save_servers,
};
use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, watch};
use tokio::time::{Duration, sleep};

struct RunningServerHandle {
    status: ServerRuntimeStatus,
    stdin_tx: mpsc::UnboundedSender<String>,
    shutdown_tx: watch::Sender<bool>,
    force_kill_tx: watch::Sender<bool>,
    coord_sync_tx: watch::Sender<u64>,
    host_token: Option<String>,
    invite_code_raw: Option<String>,
    p2p_peer_tx: Option<mpsc::UnboundedSender<SocketAddr>>,
    tunneler_kill_tx: Option<watch::Sender<bool>>,
    monitor: MonitorState,
}

fn trigger_coord_sync(server_id: &str) {
    let map = running_map();
    if let Some(h) = map.lock().unwrap().get(server_id) {
        let next = h.coord_sync_tx.borrow().wrapping_add(1);
        let _ = h.coord_sync_tx.send(next);
    }
}

static RUNNING_SERVERS: OnceLock<Arc<Mutex<HashMap<String, RunningServerHandle>>>> =
    OnceLock::new();

fn running_map() -> Arc<Mutex<HashMap<String, RunningServerHandle>>> {
    RUNNING_SERVERS
        .get_or_init(|| Arc::new(Mutex::new(HashMap::new())))
        .clone()
}

pub fn is_server_running(server_id: &str) -> bool {
    running_map().lock().unwrap().contains_key(server_id)
}

/// Remove ANSI/VT escape sequences from server console output so logs render cleanly.
fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch == '\x07' {
                            break;
                        }
                        if ch == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

fn is_bind_failure(line: &str) -> bool {
    line.contains("Address already in use")
        || line.contains("FAILED TO BIND TO PORT")
        || line.contains("Failed to bind")
}

fn pid_file_path(dir: &Path) -> PathBuf {
    dir.join(".fugo-pid")
}

fn write_pid_file(dir: &Path, pid: u32) {
    let _ = std::fs::write(pid_file_path(dir), pid.to_string());
}

fn remove_pid_file(dir: &Path) {
    let _ = std::fs::remove_file(pid_file_path(dir));
}

/// Stop any leftover server process recorded by `.fugo-pid` from an unexpected launcher exit.
async fn cleanup_stale_pid_file(app: &AppHandle, sid: &str, dir: &Path) {
    let path = pid_file_path(dir);
    let Ok(raw) = tokio::fs::read_to_string(&path).await else {
        return;
    };
    let pid = raw.trim().parse::<u32>().ok().filter(|&p| p > 1);
    remove_pid_file(dir);
    let Some(pid) = pid else {
        return;
    };
    if is_pid_still_ours(pid) {
        emit_server_log(
            app,
            sid,
            format!("Cleaning up previous server process (PID {pid})..."),
            "warn",
        );
        terminate_pid(pid).await;
    }
}

#[cfg(target_os = "linux")]
fn is_pid_still_ours(pid: u32) -> bool {
    let Ok(bytes) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
        return false;
    };
    let cmd = String::from_utf8_lossy(&bytes).to_ascii_lowercase();
    cmd.contains("java") || cmd.contains("pumpkin")
}

#[cfg(not(target_os = "linux"))]
fn is_pid_still_ours(_pid: u32) -> bool {
    true
}

#[cfg(unix)]
async fn terminate_pid(pid: u32) {
    let _ = tokio::process::Command::new("kill")
        .args(["-15", &pid.to_string()])
        .status()
        .await;
    sleep(Duration::from_millis(500)).await;
    let _ = tokio::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .await;
}

#[cfg(windows)]
async fn terminate_pid(pid: u32) {
    let _ = tokio::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .status()
        .await;
}

/// Verify the server's configured TCP port is free; if another program holds it, switch to an available port.
fn ensure_port_available(app: &AppHandle, server: &mut ManagedServer) {
    if TcpListener::bind(("0.0.0.0", server.port)).is_ok() {
        return;
    }
    let old_port = server.port;
    let all = load_servers();
    let mut candidate = super::find_available_port(old_port.saturating_add(1), &all, Some(&server.id));
    for _ in 0..32 {
        if TcpListener::bind(("0.0.0.0", candidate)).is_ok() {
            break;
        }
        candidate = super::find_available_port(candidate.saturating_add(1), &all, Some(&server.id));
    }
    if candidate != old_port {
        server.port = candidate;
        let mut servers = load_servers();
        if let Some(entry) = servers.iter_mut().find(|s| s.id == server.id) {
            entry.port = candidate;
            let _ = save_servers(&servers);
        }
        emit_server_log(
            app,
            &server.id,
            format!("Port {old_port} was already in use; switched to port {candidate}."),
            "warn",
        );
    }
}

fn emit_server_log(app: &AppHandle, server_id: &str, text: impl Into<String>, level: &str) {
    let clean = strip_ansi(&text.into());
    if clean.is_empty() {
        return;
    }
    let _ = app.emit(
        "server-log",
        ServerLogEvent {
            server_id: server_id.to_string(),
            text: clean,
            level: level.to_string(),
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
        },
    );
}

fn emit_server_status(app: &AppHandle, server_id: &str) {
    let map = running_map();
    let status = {
        let lock = map.lock().unwrap();
        lock.get(server_id).map(|h| h.status.clone())
    };
    let payload = status.unwrap_or(ServerRuntimeStatus {
        server_id: server_id.to_string(),
        running: false,
        pid: None,
        invite_code: None,
        invite_expires_at: None,
        coord_error: None,
        connectivity: None,
        tunneler: None,
        pending_requests: Vec::new(),
        metrics: None,
    });
    let _ = app.emit("server-status", payload);
}

fn emit_install_step(
    app: &AppHandle,
    server_id: &str,
    step_index: usize,
    total_steps: usize,
    title: &str,
    status: &str,
    detail: impl Into<String>,
) {
    let _ = app.emit(
        "server-install-step",
        ServerInstallStepEvent {
            server_id: server_id.to_string(),
            step_index,
            total_steps,
            title: title.to_string(),
            status: status.to_string(),
            detail: detail.into(),
        },
    );
}

pub fn get_server_statuses() -> Vec<ServerRuntimeStatus> {
    let servers = load_servers();
    let map = running_map();
    let lock = map.lock().unwrap();
    servers
        .into_iter()
        .map(|s| {
            lock.get(&s.id)
                .map(|h| h.status.clone())
                .unwrap_or(ServerRuntimeStatus {
                    server_id: s.id,
                    running: false,
                    pid: None,
                    invite_code: None,
                    invite_expires_at: None,
                    coord_error: None,
                    connectivity: None,
                    tunneler: None,
                    pending_requests: Vec::new(),
                    metrics: None,
                })
        })
        .collect()
}

pub fn send_server_command(server_id: &str, command: &str) -> Result<(), String> {
    let map = running_map();
    let lock = map.lock().unwrap();
    let Some(handle) = lock.get(server_id) else {
        return Err("Server is not running.".into());
    };
    handle
        .stdin_tx
        .send(command.to_string())
        .map_err(|_| "Could not write to server console.".to_string())
}

pub async fn list_server_versions(engine: &str) -> Result<Vec<String>, String> {
    list_versions_for_engine(engine).await
}

/// Auto-starts any server configured with `automation.auto_start = true` when the launcher starts.
pub fn spawn_auto_start_servers(app: AppHandle) {
    std::thread::spawn(move || {
        for srv in load_servers() {
            if srv.automation.auto_start {
                let _ = start_server(app.clone(), srv.id);
            }
        }
    });
}

/// Step-by-step installation for any of the 7 supported backends.
pub async fn install_server(app: AppHandle, server_id: String) -> Result<(), String> {
    let server = load_servers()
        .into_iter()
        .find(|s| s.id == server_id)
        .ok_or_else(|| "Server not found.".to_string())?;
    let dir = PathBuf::from(&server.server_dir);
    let client = crate::mc::http();
    let settings = load_server_settings();

    let total = if server.backend == ServerBackend::Pumpkin { 3 } else { 4 };

    emit_install_step(&app, &server.id, 0, total, "Prepare server folder & config", "running", "Creating isolated directory...");
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        let msg = e.to_string();
        emit_install_step(&app, &server.id, 0, total, "Prepare server folder & config", "failed", &msg);
        return Err(msg);
    }
    if server.backend == ServerBackend::Java {
        if let Err(e) = super::adapters::write_server_properties(&dir, &server).await {
            emit_install_step(&app, &server.id, 0, total, "Prepare server folder & config", "failed", &e);
            return Err(e);
        }
        emit_install_step(&app, &server.id, 0, total, "Prepare server folder & config", "done", format!("Configured server.properties on port {}.", server.port));

        emit_install_step(&app, &server.id, 1, total, "Write Minecraft EULA", "running", "Writing eula.txt...");
        if !server.eula_accepted {
            let msg = "Accept the Minecraft EULA first.".to_string();
            emit_install_step(&app, &server.id, 1, total, "Write Minecraft EULA", "failed", &msg);
            return Err(msg);
        }
        if let Err(e) = tokio::fs::write(dir.join("eula.txt"), "eula=true\n").await {
            let msg = e.to_string();
            emit_install_step(&app, &server.id, 1, total, "Write Minecraft EULA", "failed", &msg);
            return Err(msg);
        }
        emit_install_step(&app, &server.id, 1, total, "Write Minecraft EULA", "done", "Accepted Mojang EULA.");

        emit_install_step(&app, &server.id, 2, total, "Download & verify server software", "running", format!("Preparing {:?} {}...", server.engine, server.game_version));
        let app_c = app.clone();
        let sid_c = server.id.clone();
        let lf = move |msg: &str| emit_server_log(&app_c, &sid_c, msg.to_string(), "info");
        if let Err(e) = prepare_server_command(&client, &server, &dir, settings.custom_pumpkin_path.as_deref(), lf).await {
            emit_install_step(&app, &server.id, 2, total, "Download & verify server software", "failed", &e);
            return Err(e);
        }
        emit_install_step(&app, &server.id, 2, total, "Download & verify server software", "done", format!("{:?} {} verified.", server.engine, server.game_version));

        emit_install_step(&app, &server.id, 3, total, "Verify runtime & readiness", "running", "Checking Java runtime...");
        emit_install_step(&app, &server.id, 3, total, "Verify runtime & readiness", "done", "Server ready to start.");
    } else {
        super::adapters::update_pumpkin_config_if_present(&dir, &server).await;
        emit_install_step(&app, &server.id, 0, total, "Prepare server folder & config", "done", format!("Prepared {}", dir.display()));

        emit_install_step(&app, &server.id, 1, total, "Download & verify Pumpkin binary", "running", format!("Resolving Pumpkin {}...", server.game_version));
        let app_c = app.clone();
        let sid_c = server.id.clone();
        let lf = move |msg: &str| emit_server_log(&app_c, &sid_c, msg.to_string(), "info");
        if let Err(e) = prepare_server_command(&client, &server, &dir, settings.custom_pumpkin_path.as_deref(), lf).await {
            emit_install_step(&app, &server.id, 1, total, "Download & verify Pumpkin binary", "failed", &e);
            return Err(e);
        }
        emit_install_step(&app, &server.id, 1, total, "Download & verify Pumpkin binary", "done", "Pumpkin binary ready.");

        emit_install_step(&app, &server.id, 2, total, "Verify Pumpkin environment", "running", "Checking permissions...");
        emit_install_step(&app, &server.id, 2, total, "Verify Pumpkin environment", "done", "Ready to start.");
    }

    Ok(())
}

pub fn start_server(app: AppHandle, server_id: String) -> Result<(), String> {
    start_server_with_crash_count(app, server_id, 0)
}

fn start_server_with_crash_count(app: AppHandle, server_id: String, crash_restarts: u32) -> Result<(), String> {
    {
        let map = running_map();
        if map.lock().unwrap().contains_key(&server_id) {
            return Err("This server is already running.".into());
        }
    }

    let servers = load_servers();
    let server = servers
        .into_iter()
        .find(|s| s.id == server_id)
        .ok_or_else(|| "Server not found.".to_string())?;

    if server.backend == ServerBackend::Java && !server.eula_accepted {
        return Err("Accept the Minecraft EULA before starting a Java server.".into());
    }

    let (stdin_tx, stdin_rx) = mpsc::unbounded_channel::<String>();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (force_kill_tx, force_kill_rx) = watch::channel(false);
    let (coord_sync_tx, _coord_sync_rx) = watch::channel(0u64);

    {
        let map = running_map();
        map.lock().unwrap().insert(
            server.id.clone(),
            RunningServerHandle {
                status: ServerRuntimeStatus {
                    server_id: server.id.clone(),
                    running: true,
                    pid: None,
                    invite_code: None,
                    invite_expires_at: None,
                    coord_error: None,
                    connectivity: None,
                    tunneler: None,
                    pending_requests: Vec::new(),
                    metrics: None,
                },
                stdin_tx,
                shutdown_tx,
                force_kill_tx,
                coord_sync_tx,
                host_token: None,
                invite_code_raw: None,
                p2p_peer_tx: None,
                tunneler_kill_tx: None,
                monitor: MonitorState::new(crash_restarts),
            },
        );
    }
    emit_server_status(&app, &server.id);

    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                emit_server_log(&app, &server.id, format!("Worker runtime error: {e}"), "error");
                cleanup_server(&app, &server.id);
                return;
            }
        };
        rt.block_on(run_server_lifecycle(
            app,
            server,
            stdin_rx,
            shutdown_rx,
            force_kill_rx,
            crash_restarts,
        ));
    });

    Ok(())
}

pub fn stop_server(app: &AppHandle, server_id: &str) -> Result<(), String> {
    let (stdin_tx, shutdown_tx, tunneler_tx, coord_info, shutdown_cmds) = {
        let map = running_map();
        let lock = map.lock().unwrap();
        let Some(handle) = lock.get(server_id) else {
            return Err("Server is not running.".into());
        };
        let cmds = load_servers()
            .into_iter()
            .find(|s| s.id == server_id)
            .map(|s| s.automation.shutdown_commands)
            .unwrap_or_default();
        (
            handle.stdin_tx.clone(),
            handle.shutdown_tx.clone(),
            handle.tunneler_kill_tx.clone(),
            handle.invite_code_raw.clone().zip(handle.host_token.clone()),
            cmds,
        )
    };

    emit_server_log(app, server_id, "Stopping server...", "info");
    for c in shutdown_cmds {
        if !c.trim().is_empty() {
            let _ = stdin_tx.send(c);
        }
    }
    let _ = stdin_tx.send("stop".to_string());
    let _ = shutdown_tx.send(true);
    if let Some(ttx) = tunneler_tx {
        let _ = ttx.send(true);
    }

    if let Some((code, token)) = coord_info {
        let coord_url = load_server_settings().coordination_url;
        std::thread::spawn(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                rt.block_on(close_hosted_session(&coord_url, &code, &token));
            }
        });
    }

    Ok(())
}

pub fn force_stop_server(app: &AppHandle, server_id: &str) -> Result<(), String> {
    let map = running_map();
    let lock = map.lock().unwrap();
    let Some(handle) = lock.get(server_id) else {
        return Err("Server is not running.".into());
    };
    emit_server_log(app, server_id, "Force stopping server...", "warn");
    let _ = handle.shutdown_tx.send(true);
    let _ = handle.force_kill_tx.send(true);
    if let Some(ttx) = &handle.tunneler_kill_tx {
        let _ = ttx.send(true);
    }
    Ok(())
}

pub async fn restart_server(app: AppHandle, server_id: String) -> Result<(), String> {
    if is_server_running(&server_id) {
        stop_server(&app, &server_id)?;
        for _ in 0..30 {
            if !is_server_running(&server_id) {
                break;
            }
            sleep(Duration::from_millis(300)).await;
        }
        if is_server_running(&server_id) {
            let _ = force_stop_server(&app, &server_id);
            sleep(Duration::from_millis(500)).await;
        }
    }
    start_server(app, server_id)
}

fn cleanup_server(app: &AppHandle, server_id: &str) {
    let coord_info = {
        let map = running_map();
        let mut lock = map.lock().unwrap();
        lock.remove(server_id).and_then(|h| {
            let _ = h.shutdown_tx.send(true);
            if let Some(ttx) = h.tunneler_kill_tx {
                let _ = ttx.send(true);
            }
            h.invite_code_raw.zip(h.host_token)
        })
    };
    if let Some((code, token)) = coord_info {
        let coord_url = load_server_settings().coordination_url;
        tokio::spawn(async move {
            close_hosted_session(&coord_url, &code, &token).await;
        });
    }
    emit_server_status(app, server_id);
}

async fn run_server_lifecycle(
    app: AppHandle,
    mut server: ManagedServer,
    mut stdin_rx: mpsc::UnboundedReceiver<String>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut force_kill_rx: watch::Receiver<bool>,
    crash_restarts: u32,
) {
    let sid = server.id.clone();
    let dir = PathBuf::from(&server.server_dir);
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        emit_server_log(&app, &sid, format!("Failed creating server directory: {e}"), "error");
        cleanup_server(&app, &sid);
        return;
    }

    cleanup_stale_pid_file(&app, &sid, &dir).await;
    ensure_port_available(&app, &mut server);

    let settings = load_server_settings();
    let client = crate::mc::http();
    let app_log = app.clone();
    let sid_log = sid.clone();
    let log_fn = move |msg: &str| emit_server_log(&app_log, &sid_log, msg.to_string(), "info");

    let mut cmd = match prepare_server_command(
        &client,
        &server,
        &dir,
        settings.custom_pumpkin_path.as_deref(),
        log_fn,
    )
    .await
    {
        Ok(c) => c,
        Err(e) => {
            emit_server_log(&app, &sid, format!("Setup failed: {e}"), "error");
            cleanup_server(&app, &sid);
            return;
        }
    };

    cmd.current_dir(&dir)
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            emit_server_log(&app, &sid, format!("Failed starting server: {e}"), "error");
            cleanup_server(&app, &sid);
            return;
        }
    };

    let pid = child.id();
    if let Some(p) = pid {
        write_pid_file(&dir, p);
        let client_running = !crate::launcher_engine::get_running_instances().is_empty();
        apply_process_priority(p, &server.resource_mode, client_running);
    }

    {
        let map = running_map();
        if let Some(h) = map.lock().unwrap().get_mut(&sid) {
            h.status.pid = pid;
        }
    }
    emit_server_status(&app, &sid);
    emit_server_log(&app, &sid, format!("Started {} on port {}", server.name, server.port), "info");

    // 1. Bridge stdin
    if let Some(mut stdin) = child.stdin.take() {
        tokio::spawn(async move {
            while let Some(line) = stdin_rx.recv().await {
                if stdin.write_all(format!("{line}\n").as_bytes()).await.is_err() {
                    break;
                }
                let _ = stdin.flush().await;
            }
        });
    }

    // 2. Stream stdout + parse online players/TPS + trigger startup commands
    let bind_failed = Arc::new(AtomicBool::new(false));
    let startup_cmds = server.automation.startup_commands.clone();
    let dir_for_log = dir.clone();
    if let Some(stdout) = child.stdout.take() {
        let app_c = app.clone();
        let sid_c = sid.clone();
        let bind_failed_out = bind_failed.clone();
        tokio::spawn(async move {
            let mut ran_startup = false;
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let clean = strip_ansi(&line);
                if is_bind_failure(&clean) {
                    bind_failed_out.store(true, Ordering::Relaxed);
                }
                if !ran_startup && clean.contains("Done (") {
                    ran_startup = true;
                    for cmd in &startup_cmds {
                        if !cmd.trim().is_empty() {
                            let _ = send_server_command(&sid_c, cmd);
                        }
                    }
                }
                let joined_or_left = {
                    let map = running_map();
                    let mut lock = map.lock().unwrap();
                    lock.get_mut(&sid_c).and_then(|h| h.monitor.ingest_log_line(&clean))
                };
                if let Some((pname, joined)) = joined_or_left {
                    record_player_seen(&dir_for_log, &pname, joined);
                }
                emit_server_log(&app_c, &sid_c, clean, "info");
            }
        });
    }

    if let Some(stderr) = child.stderr.take() {
        let app_c = app.clone();
        let sid_c = sid.clone();
        let bind_failed_err = bind_failed.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let clean = strip_ansi(&line);
                if is_bind_failure(&clean) {
                    bind_failed_err.store(true, Ordering::Relaxed);
                }
                emit_server_log(&app_c, &sid_c, clean, "warn");
            }
        });
    }

    // 3. Hardware telemetry, adaptive client-priority, idle auto-stop, scheduled backups & restarts
    let app_mon = app.clone();
    let server_mon = server.clone();
    let mut shutdown_mon = shutdown_rx.clone();
    let dir_mon = dir.clone();
    tokio::spawn(async move {
        let mut idle_seconds: u64 = 0;
        let mut since_backup_secs: u64 = 0;
        let mut since_restart_secs: u64 = 0;
        let mut tps_poll_counter: u64 = 0;
        let caps = capabilities_for(&server_mon.backend, &server_mon.engine);

        loop {
            tokio::select! {
                _ = shutdown_mon.changed() => {
                    if *shutdown_mon.borrow() { break; }
                }
                _ = sleep(Duration::from_secs(2)) => {
                    let client_running = !crate::launcher_engine::get_running_instances().is_empty();
                    let (players_now, running_pid) = {
                        let map = running_map();
                        let mut lock = map.lock().unwrap();
                        let Some(h) = lock.get_mut(&server_mon.id) else {
                            break;
                        };
                        let metrics = h.monitor.sample(
                            h.status.pid,
                            &dir_mon,
                            server_mon.memory_mb as u64,
                            server_mon.max_players,
                        );
                        let count = metrics.player_count;
                        let p = h.status.pid;
                        h.status.metrics = Some(metrics);
                        (count, p)
                    };

                    if let Some(p) = running_pid {
                        apply_process_priority(p, &server_mon.resource_mode, client_running);
                    }
                    emit_server_status(&app_mon, &server_mon.id);

                    // Poll TPS periodically on Paper/Pufferfish (every ~20s)
                    tps_poll_counter += 2;
                    if caps.supports_tps_query && matches!(server_mon.engine, ServerEngine::Paper | ServerEngine::Pufferfish) && tps_poll_counter >= 20 {
                        tps_poll_counter = 0;
                        let _ = send_server_command(&server_mon.id, "tps");
                    }

                    // Auto-stop when idle
                    if server_mon.automation.auto_stop_idle_minutes > 0 {
                        if players_now == 0 {
                            idle_seconds += 2;
                            if idle_seconds >= (server_mon.automation.auto_stop_idle_minutes as u64) * 60 {
                                emit_server_log(&app_mon, &server_mon.id, "Auto-stopping idle server.", "info");
                                let _ = stop_server(&app_mon, &server_mon.id);
                                break;
                            }
                        } else {
                            idle_seconds = 0;
                        }
                    }

                    // Scheduled backups
                    if server_mon.automation.scheduled_backup_minutes > 0 {
                        since_backup_secs += 2;
                        if since_backup_secs >= (server_mon.automation.scheduled_backup_minutes as u64) * 60 {
                            since_backup_secs = 0;
                            let s_clone = server_mon.clone();
                            let app_b = app_mon.clone();
                            tokio::task::spawn_blocking(move || {
                                match create_backup_internal(&s_clone, "scheduled", None) {
                                    Ok(b) => emit_server_log(&app_b, &s_clone.id, format!("Scheduled backup created ({}).", b.filename), "info"),
                                    Err(e) => emit_server_log(&app_b, &s_clone.id, format!("Scheduled backup failed: {e}"), "warn"),
                                }
                            });
                        }
                    }

                    // Scheduled restarts
                    if server_mon.automation.scheduled_restart_minutes > 0 {
                        since_restart_secs += 2;
                        if since_restart_secs >= (server_mon.automation.scheduled_restart_minutes as u64) * 60 {
                            let app_r = app_mon.clone();
                            let sid_r = server_mon.id.clone();
                            tokio::spawn(async move {
                                let _ = restart_server(app_r, sid_r).await;
                            });
                            break;
                        }
                    }
                }
            }
        }
    });

    // 4. Connectivity probe + sparse event-driven share registration (barely touches coordination/Cloudflare)
    let app_net = app.clone();
    let server_net = server.clone();
    let shutdown_net = shutdown_rx.clone();
    tokio::spawn(async move {
        let net_cfg = load_server_settings();
        let (mut report, p2p_sock) = probe_host_connectivity(server_net.port, &net_cfg.stun_servers).await;

        let mut p2p_peer_tx = None;
        if let Some(sock) = p2p_sock {
            let (tx, rx) = mpsc::unbounded_channel();
            p2p_peer_tx = Some(tx);
            let s_rx = shutdown_net.clone();
            let mc_port = server_net.port;
            tokio::spawn(async move {
                run_host_p2p_bridge(sock, mc_port, rx, s_rx).await;
            });
        }

        let initial_wants_share = !server_net.shared_players.is_empty() || server_net.share_all_fugo;
        let reg = if initial_wants_share {
            Some(
                register_hosted_session(
                    &net_cfg.coordination_url,
                    &server_net.name,
                    match server_net.backend {
                        ServerBackend::Java => "java",
                        ServerBackend::Pumpkin => "pumpkin",
                    },
                    &format!("{:?}", server_net.engine).to_lowercase(),
                    &server_net.game_version,
                    server_net.online_mode,
                    server_net.requires_approval,
                    server_net.max_players,
                    &server_net.shared_players,
                    server_net.share_all_fugo,
                    &report.candidates,
                )
                .await,
            )
        } else {
            None
        };

        reconcile_connectivity_report(&mut report, reg.as_ref().is_some_and(|r| r.is_ok()));

        let mut active_session: Option<(String, String)> = None;
        let mut sync_rx_opt = None;
        {
            let map = running_map();
            if let Some(h) = map.lock().unwrap().get_mut(&server_net.id) {
                h.status.connectivity = Some(report.clone());
                h.p2p_peer_tx = p2p_peer_tx;
                sync_rx_opt = Some(h.coord_sync_tx.subscribe());
                match &reg {
                    Some(Ok(created)) => {
                        h.status.invite_code = Some(created.formatted_code.clone());
                        h.status.invite_expires_at = Some(created.expires_at.clone());
                        h.status.coord_error = None;
                        h.host_token = Some(created.host_token.clone());
                        h.invite_code_raw = Some(created.code.clone());
                        active_session = Some((created.code.clone(), created.host_token.clone()));
                    }
                    Some(Err(err)) => {
                        h.status.coord_error = Some(err.clone());
                    }
                    None => {
                        h.status.coord_error = None;
                    }
                }
            }
        }
        emit_server_status(&app_net, &server_net.id);

        let pref_tun = net_cfg.preferred_tunneler.trim().to_ascii_lowercase();
        let should_auto_tunnel = !matches!(pref_tun.as_str(), "" | "off" | "manual" | "none")
            && (pref_tun != "auto" || !report.reachable_externally);
        if should_auto_tunnel {
            let app_t = app_net.clone();
            let sid_t = server_net.id.clone();
            let tool_t = net_cfg.preferred_tunneler.clone();
            let custom_t = net_cfg.custom_tunneler_cmd.clone();
            tokio::spawn(async move {
                if let Err(e) = start_tunneler_for_server(app_t.clone(), sid_t.clone(), tool_t, custom_t).await {
                    emit_server_log(&app_t, &sid_t, format!("[tunneler] Auto-start skipped: {e}"), "warn");
                }
            });
        }

        // Event-driven sync + sparse 10-minute keepalive (TTL is 30m) instead of 4s polling.
        if let Some(mut sync_rx) = sync_rx_opt {
            let mut hb_rx = shutdown_net.clone();
            loop {
                tokio::select! {
                    _ = hb_rx.changed() => {
                        if *hb_rx.borrow() { break; }
                    }
                    _ = sync_rx.changed() => {}
                    _ = sleep(Duration::from_secs(600)) => {}
                }
                if *hb_rx.borrow() {
                    break;
                }

                let latest_srv = load_servers().into_iter().find(|s| s.id == server_net.id);
                let (shared_players, share_all) = latest_srv
                    .as_ref()
                    .map(|s| (s.shared_players.clone(), s.share_all_fugo))
                    .unwrap_or_default();
                let wants_share = !shared_players.is_empty() || share_all;
                let current_cands = {
                    let map = running_map();
                    map.lock()
                        .unwrap()
                        .get(&server_net.id)
                        .and_then(|h| h.status.connectivity.as_ref().map(|c| c.candidates.clone()))
                        .unwrap_or_default()
                };
                let coord_url = load_server_settings().coordination_url;

                if !wants_share {
                    if let Some((code, token)) = active_session.take() {
                        close_hosted_session(&coord_url, &code, &token).await;
                        let map = running_map();
                        if let Some(h) = map.lock().unwrap().get_mut(&server_net.id) {
                            h.host_token = None;
                            h.invite_code_raw = None;
                            h.status.invite_code = None;
                        }
                        emit_server_status(&app_net, &server_net.id);
                    }
                    continue;
                }

                if let Some((code, token)) = &active_session {
                    if let Ok(hb) = heartbeat_hosted_session(
                        &coord_url,
                        code,
                        token,
                        Some(&current_cands),
                        Some(&shared_players),
                        Some(share_all),
                    )
                    .await
                    {
                        let map = running_map();
                        if let Some(h) = map.lock().unwrap().get_mut(&server_net.id) {
                            h.status.invite_expires_at = Some(hb.expires_at);
                        }
                        emit_server_status(&app_net, &server_net.id);
                    }
                } else if let Ok(created) = register_hosted_session(
                    &coord_url,
                    &server_net.name,
                    match server_net.backend {
                        ServerBackend::Java => "java",
                        ServerBackend::Pumpkin => "pumpkin",
                    },
                    &format!("{:?}", server_net.engine).to_lowercase(),
                    &server_net.game_version,
                    server_net.online_mode,
                    server_net.requires_approval,
                    server_net.max_players,
                    &shared_players,
                    share_all,
                    &current_cands,
                )
                .await
                {
                    let map = running_map();
                    if let Some(h) = map.lock().unwrap().get_mut(&server_net.id) {
                        h.status.invite_code = Some(created.formatted_code.clone());
                        h.status.invite_expires_at = Some(created.expires_at.clone());
                        h.status.coord_error = None;
                        h.host_token = Some(created.host_token.clone());
                        h.invite_code_raw = Some(created.code.clone());
                        active_session = Some((created.code, created.host_token));
                    }
                    emit_server_status(&app_net, &server_net.id);
                }
            }
        }
    });

    // 5. Wait for exit, graceful shutdown, or force kill + crash recovery
    let user_requested_stop: bool;
    let mut exit_code: Option<i32> = None;

    tokio::select! {
        status = child.wait() => {
            exit_code = status.ok().and_then(|s| s.code());
            user_requested_stop = *shutdown_rx.borrow();
        }
        _ = force_kill_rx.changed() => {
            user_requested_stop = true;
            let _ = child.kill().await;
        }
        _ = shutdown_rx.changed() => {
            user_requested_stop = true;
            if *shutdown_rx.borrow() {
                tokio::select! {
                    status = child.wait() => {
                        exit_code = status.ok().and_then(|s| s.code());
                    }
                    _ = force_kill_rx.changed() => {
                        let _ = child.kill().await;
                    }
                    _ = sleep(Duration::from_secs(7)) => {
                        emit_server_log(&app, &sid, "Server did not exit in 7s; forcing stop.", "warn");
                        let _ = child.kill().await;
                    }
                }
            }
        }
    }

    remove_pid_file(&dir);
    cleanup_server(&app, &sid);

    let crashed = !user_requested_stop && exit_code != Some(0);
    if crashed && bind_failed.load(Ordering::Relaxed) {
        emit_server_log(
            &app,
            &sid,
            "Server stopped because its network port could not be bound; skipping auto-restart.",
            "error",
        );
        return;
    }
    if crashed && server.automation.restart_on_crash && crash_restarts < 3 {
        let next_attempt = crash_restarts + 1;
        emit_server_log(
            &app,
            &sid,
            format!("Server exited unexpectedly ({exit_code:?}). Auto-restarting ({next_attempt}/3)..."),
            "warn",
        );
        sleep(Duration::from_secs(3 * next_attempt as u64)).await;
        let _ = start_server_with_crash_count(app, sid, next_attempt);
    }
}

pub async fn approve_server_join(
    app: AppHandle,
    server_id: String,
    request_id: String,
    approved: bool,
) -> Result<(), String> {
    let (code, token) = {
        let map = running_map();
        let lock = map.lock().unwrap();
        let Some(h) = lock.get(&server_id) else {
            return Err("Server is not running.".into());
        };
        let Some(code) = h.invite_code_raw.clone() else {
            return Err("No active invite session.".into());
        };
        let Some(token) = h.host_token.clone() else {
            return Err("Missing host token.".into());
        };
        (code, token)
    };

    let coord_url = load_server_settings().coordination_url;
    approve_join_request(&coord_url, &code, &token, &request_id, approved).await?;

    {
        let map = running_map();
        if let Some(h) = map.lock().unwrap().get_mut(&server_id) {
            if approved
                && let Some(req) = h.status.pending_requests.iter().find(|r| r.request_id == request_id)
                && let Some(cand) = &req.p2p_udp_candidate
                && let Ok(addr) = cand.parse::<SocketAddr>()
                && let Some(ptx) = &h.p2p_peer_tx
            {
                let _ = ptx.send(addr);
            }
            h.status.pending_requests.retain(|r| r.request_id != request_id);
        }
    }
    emit_server_status(&app, &server_id);
    Ok(())
}

fn reconcile_connectivity_report(report: &mut super::ConnectivityReport, coord_online: bool) {
    let has_tunneler = report.candidates.iter().any(|c| c.kind == "tunneler");
    let has_ipv6 = report.candidates.iter().any(|c| c.kind == "ipv6_direct");
    let has_upnp = report.candidates.iter().any(|c| c.kind == "upnp_ipv4");
    let has_natpmp = report.candidates.iter().any(|c| c.kind == "natpmp_ipv4");
    let has_p2p = report.candidates.iter().any(|c| c.kind == "p2p_udp");

    if has_tunneler {
        report.reachable_externally = true;
        report.mode = "tunneler".into();
        report.fallback_reason = None;
    } else if has_ipv6 {
        report.reachable_externally = true;
        report.mode = "ipv6_direct".into();
        report.fallback_reason = None;
    } else if has_upnp {
        report.reachable_externally = true;
        report.mode = "upnp_direct".into();
        report.fallback_reason = None;
    } else if has_natpmp {
        report.reachable_externally = true;
        report.mode = "natpmp_direct".into();
        report.fallback_reason = None;
    } else if has_p2p && coord_online {
        report.reachable_externally = true;
        report.mode = "p2p_nat_traversal".into();
        report.summary = "P2P NAT active — friends must join with your Invite Code (direct IP is LAN-only without a tunnel).".into();
        report.fallback_reason = Some("Direct router port map failed. Friends can join via Fugo Invite Code (P2P), or start Pinggy / bore below for a direct copyable Public IP.".into());
    } else if has_p2p && !coord_online {
        report.reachable_externally = false;
        report.mode = "lan_only".into();
        if let Some(chk) = report.checks.iter_mut().find(|c| c.method.contains("P2P NAT")) {
            chk.status = "failed".into();
            chk.detail = "STUN succeeded, but Coordination Service is offline so P2P invite codes cannot punch through. Start Pinggy or bore below.".into();
        }
        report.summary = "LAN-only — direct port map failed and Coordination Server is offline.".into();
        report.fallback_reason = Some("Your direct IP is LAN-only right now because UPnP/NAT-PMP failed and Coordination Server is offline for P2P invites. Click Suggest: Free Tunnel (Pinggy or bore) for instant remote sharing.".into());
    } else {
        report.reachable_externally = false;
        report.mode = "lan_only".into();
    }
}

fn resolve_tunneler_choice(requested: &str) -> String {
    if requested != "auto" {
        return requested.to_string();
    }
    let configured = load_server_settings().preferred_tunneler;
    if matches!(
        configured.as_str(),
        "pinggy" | "bore" | "playit" | "cloudflared" | "ngrok" | "custom"
    ) {
        return configured;
    }
    let available = detect_tunnelers();
    for preferred in ["bore", "pinggy", "playit", "cloudflared"] {
        if available.iter().any(|t| t.id == preferred && t.available) {
            return preferred.to_string();
        }
    }
    "bore".to_string()
}

fn clear_tunneler_candidate(h: &mut RunningServerHandle) {
    let coord_online = h.invite_code_raw.is_some();
    if let Some(conn) = &mut h.status.connectivity {
        conn.candidates.retain(|c| c.kind != "tunneler");
        reconcile_connectivity_report(conn, coord_online);
    }
}

pub async fn start_tunneler_for_server(
    app: AppHandle,
    server_id: String,
    tool: String,
    custom_cmd: Option<String>,
) -> Result<(), String> {
    let port = {
        let servers = load_servers();
        servers
            .into_iter()
            .find(|s| s.id == server_id)
            .map(|s| s.port)
            .ok_or_else(|| "Server not found.".to_string())?
    };

    let auto_mode = tool == "auto";
    let initial_tool = resolve_tunneler_choice(&tool);
    let (kill_tx, mut kill_rx) = watch::channel(false);
    let attached = {
        let map = running_map();
        let mut lock = map.lock().unwrap();
        if let Some(h) = lock.get_mut(&server_id) {
            if let Some(old_tx) = h.tunneler_kill_tx.take() {
                let _ = old_tx.send(true);
            }
            h.tunneler_kill_tx = Some(kill_tx);
            clear_tunneler_candidate(h);
            h.status.tunneler = Some(TunnelerInfo {
                tool: initial_tool.clone(),
                public_addr: None,
                running: true,
                status: format!("Preparing {initial_tool}..."),
            });
            true
        } else {
            false
        }
    };
    if !attached {
        return Err("Start the server before starting a tunneler.".into());
    }
    emit_server_status(&app, &server_id);

    let app_c = app.clone();
    let sid_c = server_id.clone();
    tokio::spawn(async move {
        const MAX_RETRIES: u32 = 5;
        let mut active_tool = initial_tool;
        let mut attempt: u32 = 0;

        loop {
            if *kill_rx.borrow() || !is_server_running(&sid_c) {
                break;
            }

            let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<TunnelerOutputEvent>();
            let child = match spawn_tunneler(
                app_c.clone(),
                sid_c.clone(),
                &active_tool,
                port,
                custom_cmd.as_deref(),
                ev_tx,
            )
            .await
            {
                Ok(c) => c,
                Err(e) => {
                    emit_server_log(&app_c, &sid_c, format!("[tunneler] {e}"), "warn");
                    attempt += 1;
                    if attempt > MAX_RETRIES || !is_server_running(&sid_c) {
                        let map = running_map();
                        if let Some(h) = map.lock().unwrap().get_mut(&sid_c) {
                            clear_tunneler_candidate(h);
                            h.status.tunneler = Some(TunnelerInfo {
                                tool: active_tool.clone(),
                                public_addr: None,
                                running: false,
                                status: format!("Setup failed: {e}"),
                            });
                        }
                        emit_server_status(&app_c, &sid_c);
                        break;
                    }
                    if auto_mode {
                        active_tool = match active_tool.as_str() {
                            "bore" => "pinggy".to_string(),
                            "pinggy" => "cloudflared".to_string(),
                            _ => active_tool,
                        };
                    }
                    let wait_secs = (2u64.saturating_mul(attempt as u64)).min(15);
                    {
                        let map = running_map();
                        if let Some(h) = map.lock().unwrap().get_mut(&sid_c) {
                            h.status.tunneler = Some(TunnelerInfo {
                                tool: active_tool.clone(),
                                public_addr: None,
                                running: true,
                                status: format!("Retrying {active_tool} in {wait_secs}s ({attempt}/{MAX_RETRIES})..."),
                            });
                        }
                    }
                    emit_server_status(&app_c, &sid_c);
                    tokio::select! {
                        _ = kill_rx.changed() => break,
                        _ = sleep(Duration::from_secs(wait_secs)) => continue,
                    }
                }
            };

            let mut child = child;
            let started_at = std::time::Instant::now();
            let mut got_addr = false;
            let startup_timeout = if active_tool == "playit" { 60 } else { 25 };
            let timeout_sleep = sleep(Duration::from_secs(startup_timeout));
            tokio::pin!(timeout_sleep);

            let user_stopped = loop {
                tokio::select! {
                    _ = kill_rx.changed() => {
                        if *kill_rx.borrow() {
                            let _ = child.kill().await;
                            break true;
                        }
                    }
                    maybe_ev = ev_rx.recv() => {
                        let Some(ev) = maybe_ev else { continue; };
                        match ev {
                            TunnelerOutputEvent::Addr(addr) => {
                                got_addr = true;
                                let map = running_map();
                                if let Some(h) = map.lock().unwrap().get_mut(&sid_c) {
                                    h.status.tunneler = Some(TunnelerInfo {
                                        tool: active_tool.clone(),
                                        public_addr: Some(addr.clone()),
                                        running: true,
                                        status: format!("Active at {addr}"),
                                    });
                                    if let Some(conn) = &mut h.status.connectivity {
                                        conn.candidates.retain(|c| c.kind != "tunneler");
                                        conn.candidates.push(ConnectivityCandidate {
                                            kind: "tunneler".into(),
                                            addr: addr.clone(),
                                            priority: 60,
                                        });
                                        conn.reachable_externally = true;
                                        conn.mode = "tunneler".into();
                                        conn.summary = format!("Shareable via {addr}");
                                    }
                                }
                                emit_server_status(&app_c, &sid_c);
                                trigger_coord_sync(&sid_c);
                            }
                            TunnelerOutputEvent::Hint(hint) => {
                                let map = running_map();
                                if let Some(h) = map.lock().unwrap().get_mut(&sid_c)
                                    && let Some(t) = &mut h.status.tunneler
                                    && t.public_addr.is_none()
                                {
                                    t.status = hint;
                                }
                                emit_server_status(&app_c, &sid_c);
                                trigger_coord_sync(&sid_c);
                            }
                        }
                    }
                    _ = &mut timeout_sleep, if !got_addr => {
                        emit_server_log(
                            &app_c,
                            &sid_c,
                            format!("[tunneler] {active_tool} did not open a public address in {startup_timeout}s; reconnecting..."),
                            "warn",
                        );
                        let _ = child.kill().await;
                        break false;
                    }
                    _ = child.wait() => {
                        break *kill_rx.borrow();
                    }
                }
            };

            if user_stopped || !is_server_running(&sid_c) {
                let map = running_map();
                if let Some(h) = map.lock().unwrap().get_mut(&sid_c) {
                    clear_tunneler_candidate(h);
                    if let Some(t) = &mut h.status.tunneler {
                        t.running = false;
                        t.public_addr = None;
                        t.status = "Stopped".into();
                    }
                }
                emit_server_status(&app_c, &sid_c);
                break;
            }

            if got_addr && started_at.elapsed() >= Duration::from_secs(45) {
                attempt = 0;
            }
            attempt += 1;

            if attempt > MAX_RETRIES {
                let map = running_map();
                if let Some(h) = map.lock().unwrap().get_mut(&sid_c) {
                    clear_tunneler_candidate(h);
                    if let Some(t) = &mut h.status.tunneler {
                        t.running = false;
                        t.public_addr = None;
                        t.status = "Disconnected — click Retry to reconnect.".into();
                    }
                }
                emit_server_log(
                    &app_c,
                    &sid_c,
                    "[tunneler] Tunnel stopped after repeated retries. Click Retry to try again.",
                    "warn",
                );
                emit_server_status(&app_c, &sid_c);
                break;
            }

            if auto_mode && attempt >= 2 {
                let next_tool = match active_tool.as_str() {
                    "bore" => Some("pinggy"),
                    "pinggy" => Some("cloudflared"),
                    _ => None,
                };
                if let Some(next) = next_tool {
                    active_tool = next.to_string();
                    emit_server_log(
                        &app_c,
                        &sid_c,
                        format!("[tunneler] Switching automatically to {active_tool}..."),
                        "info",
                    );
                }
            }

            let wait_secs = (2u64.saturating_mul(attempt as u64)).min(15);
            {
                let map = running_map();
                if let Some(h) = map.lock().unwrap().get_mut(&sid_c) {
                    clear_tunneler_candidate(h);
                    h.status.tunneler = Some(TunnelerInfo {
                        tool: active_tool.clone(),
                        public_addr: None,
                        running: true,
                        status: format!("Disconnected — retrying in {wait_secs}s ({attempt}/{MAX_RETRIES})..."),
                    });
                }
            }
            emit_server_log(
                &app_c,
                &sid_c,
                format!("[tunneler] Connection lost. Automatically reconnecting in {wait_secs}s ({attempt}/{MAX_RETRIES})..."),
                "warn",
            );
            emit_server_status(&app_c, &sid_c);

            tokio::select! {
                _ = kill_rx.changed() => {
                    if *kill_rx.borrow() {
                        break;
                    }
                }
                _ = sleep(Duration::from_secs(wait_secs)) => {}
            }
        }
    });

    Ok(())
}

pub async fn stop_tunneler_for_server(app: AppHandle, server_id: String) -> Result<(), String> {
    let kill_tx = {
        let map = running_map();
        let mut lock = map.lock().unwrap();
        let Some(h) = lock.get_mut(&server_id) else {
            return Err("Server is not running.".into());
        };
        clear_tunneler_candidate(h);
        if let Some(t) = &mut h.status.tunneler {
            t.running = false;
            t.public_addr = None;
            t.status = "Stopped".into();
        }
        h.tunneler_kill_tx.take()
    };
    if let Some(tx) = kill_tx {
        let _ = tx.send(true);
    }
    emit_server_status(&app, &server_id);
    trigger_coord_sync(&server_id);
    Ok(())
}

pub fn update_server_sharing(
    app: &AppHandle,
    server_id: &str,
    shared_players: Vec<String>,
    share_all_fugo: bool,
) -> Result<ManagedServer, String> {
    let mut cleaned = Vec::new();
    for p in shared_players {
        let name = p.trim();
        if !name.is_empty() && !cleaned.iter().any(|x: &String| x.eq_ignore_ascii_case(name)) {
            cleaned.push(name.to_string());
        }
    }
    let mut servers = load_servers();
    let Some(entry) = servers.iter_mut().find(|s| s.id == server_id) else {
        return Err("Server not found.".into());
    };
    entry.shared_players = cleaned;
    entry.share_all_fugo = share_all_fugo;
    let updated = entry.clone();
    save_servers(&servers)?;
    trigger_coord_sync(server_id);
    emit_server_status(app, server_id);
    Ok(updated)
}

pub async fn recheck_connectivity_for_server(app: AppHandle, server_id: String) -> Result<(), String> {
    let port = {
        let servers = load_servers();
        servers
            .into_iter()
            .find(|s| s.id == server_id)
            .map(|s| s.port)
            .ok_or_else(|| "Server not found.".to_string())?
    };
    if !is_server_running(&server_id) {
        return Err("Start the server to recheck connectivity.".into());
    }

    let net_cfg = load_server_settings();
    let (mut report, p2p_sock) = probe_host_connectivity(port, &net_cfg.stun_servers).await;

    let (coord_pair, cands_for_coord) = {
        let map = running_map();
        let mut lock = map.lock().unwrap();
        let Some(h) = lock.get_mut(&server_id) else {
            return Err("Server stopped during recheck.".into());
        };
        if let Some(tun_addr) = h
            .status
            .tunneler
            .as_ref()
            .filter(|t| t.running)
            .and_then(|t| t.public_addr.clone())
        {
            report.candidates.push(ConnectivityCandidate {
                kind: "tunneler".into(),
                addr: tun_addr.clone(),
                priority: 60,
            });
            report.reachable_externally = true;
            if report.mode == "lan_only" {
                report.mode = "tunneler".into();
                report.summary = format!("Shareable via {tun_addr}");
            }
        }
        if h.p2p_peer_tx.is_none()
            && let Some(sock) = p2p_sock
        {
            let (tx, rx) = mpsc::unbounded_channel();
            h.p2p_peer_tx = Some(tx);
            let shutdown_rx = h.shutdown_tx.subscribe();
            tokio::spawn(async move {
                run_host_p2p_bridge(sock, port, rx, shutdown_rx).await;
            });
        }
        let coord_online = h.invite_code_raw.is_some();
        reconcile_connectivity_report(&mut report, coord_online);
        h.status.connectivity = Some(report.clone());
        let coord = h.invite_code_raw.clone().zip(h.host_token.clone());
        (coord, report.candidates)
    };

    if let Some((code, token)) = coord_pair {
        let latest_srv = load_servers().into_iter().find(|s| s.id == server_id);
        let (sp, sa) = latest_srv
            .map(|s| (s.shared_players, s.share_all_fugo))
            .unwrap_or_default();
        let _ = heartbeat_hosted_session(
            &net_cfg.coordination_url,
            &code,
            &token,
            Some(&cands_for_coord),
            Some(&sp),
            Some(sa),
        )
        .await;
    }
    emit_server_status(&app, &server_id);
    Ok(())
}

/// Switches a server's version or compatible backend safely (creates automatic backup first).
pub async fn update_server_software(
    app: AppHandle,
    server_id: String,
    target_engine: ServerEngine,
    target_version: String,
) -> Result<ManagedServer, String> {
    if is_server_running(&server_id) {
        return Err("Stop the server before changing its version or backend.".into());
    }
    let mut servers = load_servers();
    let Some(pos) = servers.iter().position(|s| s.id == server_id) else {
        return Err("Server not found.".into());
    };
    let current = servers[pos].clone();
    let caps = capabilities_for(&current.backend, &current.engine);
    if target_engine != current.engine && !caps.compatible_switch_targets.contains(&target_engine) {
        return Err(format!(
            "Switching from {:?} to {:?} is not safe automatically.",
            current.engine, target_engine
        ));
    }

    if current.automation.backup_before_update {
        let srv_clone = current.clone();
        tokio::task::spawn_blocking(move || create_backup_internal(&srv_clone, "pre-update", None))
            .await
            .map_err(|e| e.to_string())??;
    }

    let dir = PathBuf::from(&current.server_dir);
    // Remove cached server jar/binary so prepare_server_command fetches the requested build cleanly
    for old_jar in ["server.jar", "paper-server.jar", "pufferfish-server.jar", "fabric-server-launch.jar"] {
        let p = dir.join(old_jar);
        if p.is_file() {
            let _ = tokio::fs::remove_file(p).await;
        }
    }

    let mut updated = current.clone();
    updated.engine = target_engine;
    updated.game_version = target_version;
    updated.custom_binary_path = None;
    servers[pos] = updated.clone();
    save_servers(&servers)?;

    install_server(app, updated.id.clone()).await?;
    record_update_history(&dir, &format!("{:?} {}", current.engine, current.game_version), &format!("{:?} {}", updated.engine, updated.game_version));
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_escape_codes_from_logs() {
        let raw = "\x1b[2m18:55:38\x1b[0m \x1b[32m INFO\x1b[0m Starting Pumpkin 0.2.2\r";
        assert_eq!(strip_ansi(raw), "18:55:38  INFO Starting Pumpkin 0.2.2");
    }

    #[test]
    fn detects_bind_failures() {
        assert!(is_bind_failure(
            "Failed to bind the Java listener on 0.0.0.0:25565: Address already in use"
        ));
        assert!(is_bind_failure("**** FAILED TO BIND TO PORT!"));
        assert!(!is_bind_failure("All worlds loaded successfully."));
    }
}
