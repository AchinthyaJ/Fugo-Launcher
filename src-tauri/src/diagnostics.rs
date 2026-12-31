//! Lightweight, privacy-preserving local startup and launch diagnostics.
//!
//! Uses monotonic clocks (`std::time::Instant`). Stores coarse timing summaries locally under
//! `<app_dir>/diagnostics/`. Never records credentials, tokens, usernames, environment variables,
//! or private file paths, and never transmits telemetry.

use crate::platform::atomic_write;
use crate::settings::get_app_dir;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use tauri::{AppHandle, Emitter};

const MAX_HISTORY_ENTRIES: usize = 20;

static BACKEND_START: OnceLock<Instant> = OnceLock::new();
static BACKEND_INIT_MS: OnceLock<u64> = OnceLock::new();

pub fn mark_backend_start() {
    let _ = BACKEND_START.set(Instant::now());
}

pub fn mark_backend_ready() {
    if let Some(start) = BACKEND_START.get() {
        let _ = BACKEND_INIT_MS.set(start.elapsed().as_millis() as u64);
    }
}

pub fn backend_init_ms() -> Option<u64> {
    BACKEND_INIT_MS.get().copied()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LaunchTrace {
    pub instance_id: String,
    pub edition: String,
    pub loader: String,
    pub game_version: String,
    pub java_major: Option<u32>,
    pub platform: String,
    pub cpu_threads: usize,
    pub total_ram_mb: Option<u64>,
    pub offline_mode: bool,
    pub timestamp_utc: String,

    // Launcher-owned preparation milestones (monotonic ms since Play click)
    pub auth_refresh_ms: Option<u64>,
    pub loader_resolve_ms: Option<u64>,
    pub install_validate_ms: Option<u64>,
    pub assets_validate_ms: Option<u64>,
    pub natives_extract_ms: Option<u64>,
    pub java_resolve_ms: Option<u64>,
    pub appearance_ms: Option<u64>,
    pub spawn_setup_ms: Option<u64>,
    pub total_prepare_ms: Option<u64>,

    // Cache hit flags (helps separate cold vs warm launches)
    pub loader_cache_hit: bool,
    pub install_cache_hit: bool,
    pub natives_cache_hit: bool,
    pub java_cache_hit: bool,

    // Observed post-spawn milestones parsed from stdout/stderr logs (NOT guaranteed interactive state)
    pub observed_fabric_loading_mods_ms: Option<u64>,
    pub observed_mixin_init_ms: Option<u64>,
    pub observed_game_init_ms: Option<u64>,
    pub observed_window_stage_ms: Option<u64>,
    pub observed_sound_ready_ms: Option<u64>,
    pub backend_init_ms: Option<u64>,
}

/// Thread-safe handle shared between `mc::launch` and the log streamer for one launch.
pub struct LaunchTracker {
    started: Instant,
    spawned_at: Mutex<Option<Instant>>,
    pub trace: Mutex<LaunchTrace>,
}

impl LaunchTracker {
    pub fn new(
        instance_id: &str,
        edition: &str,
        loader: &str,
        game_version: &str,
        offline_mode: bool,
    ) -> Arc<Self> {
        let trace = LaunchTrace {
            instance_id: instance_id.to_string(),
            edition: edition.to_string(),
            loader: loader.to_string(),
            game_version: game_version.to_string(),
            java_major: None,
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            cpu_threads: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1),
            total_ram_mb: crate::platform::total_system_memory_mb(),
            offline_mode,
            timestamp_utc: chrono::Utc::now().to_rfc3339(),
            backend_init_ms: backend_init_ms(),
            ..LaunchTrace::default()
        };
        Arc::new(Self {
            started: Instant::now(),
            spawned_at: Mutex::new(None),
            trace: Mutex::new(trace),
        })
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    pub fn update<F: FnOnce(&mut LaunchTrace)>(&self, f: F) {
        if let Ok(mut guard) = self.trace.lock() {
            f(&mut guard);
        }
    }

    pub fn mark_spawned(&self, app: &AppHandle) {
        let total = self.elapsed_ms();
        if let Ok(mut s) = self.spawned_at.lock() {
            *s = Some(Instant::now());
        }
        let snapshot = {
            let Ok(mut guard) = self.trace.lock() else {
                return;
            };
            guard.total_prepare_ms = Some(total);
            guard.clone()
        };
        let _ = app.emit("launch-timing", &snapshot);
        persist_snapshot(&snapshot);
    }

    /// Inspects a single log line from stdout/stderr for observable startup milestones.
    /// Returns `true` if a new milestone was recorded.
    pub fn observe_log_line(&self, line: &str, app: &AppHandle) -> bool {
        let since_spawn = self
            .spawned_at
            .lock()
            .ok()
            .and_then(|s| s.as_ref().map(|t| t.elapsed().as_millis() as u64))
            .unwrap_or_else(|| self.elapsed_ms());

        let updated = {
            let Ok(mut t) = self.trace.lock() else {
                return false;
            };
            let mut changed = false;
            if t.observed_fabric_loading_mods_ms.is_none()
                && line.contains("Loading ")
                && line.contains(" mods:")
            {
                t.observed_fabric_loading_mods_ms = Some(since_spawn);
                changed = true;
            }
            if t.observed_mixin_init_ms.is_none()
                && (line.contains("SpongePowered MIXIN Subsystem") || line.contains("Initializing Mixin"))
            {
                t.observed_mixin_init_ms = Some(since_spawn);
                changed = true;
            }
            if t.observed_game_init_ms.is_none()
                && (line.contains("Setting user:") || line.contains("Backend library: LWJGL"))
            {
                t.observed_game_init_ms = Some(since_spawn);
                changed = true;
            }
            if t.observed_window_stage_ms.is_none()
                && (line.contains("Using GPU:")
                    || line.contains("Created: ")
                    || line.contains("Reloading ResourceManager"))
            {
                t.observed_window_stage_ms = Some(since_spawn);
                changed = true;
            }
            if t.observed_sound_ready_ms.is_none()
                && (line.contains("Sound engine started") || line.contains("OpenAL initialized"))
            {
                t.observed_sound_ready_ms = Some(since_spawn);
                changed = true;
            }
            if changed {
                Some(t.clone())
            } else {
                None
            }
        };

        if let Some(snapshot) = updated {
            let _ = app.emit("launch-timing", &snapshot);
            persist_snapshot(&snapshot);
            true
        } else {
            false
        }
    }
}

fn diagnostics_dir() -> PathBuf {
    get_app_dir().join("diagnostics")
}

fn persist_snapshot(trace: &LaunchTrace) {
    let dir = diagnostics_dir();
    if let Ok(json) = serde_json::to_vec_pretty(trace) {
        let _ = atomic_write(&dir.join("last-launch.json"), &json);
    }
    let history_path = dir.join("launch-history.json");
    let mut history: Vec<LaunchTrace> = std::fs::read_to_string(&history_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if let Some(pos) = history
        .iter()
        .position(|h| h.instance_id == trace.instance_id && h.timestamp_utc == trace.timestamp_utc)
    {
        history[pos] = trace.clone();
    } else {
        history.push(trace.clone());
        if history.len() > MAX_HISTORY_ENTRIES {
            let excess = history.len() - MAX_HISTORY_ENTRIES;
            history.drain(0..excess);
        }
    }
    if let Ok(json) = serde_json::to_vec_pretty(&history) {
        let _ = atomic_write(&history_path, &json);
    }
}

pub fn load_last_launch() -> Option<LaunchTrace> {
    let path = diagnostics_dir().join("last-launch.json");
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn load_launch_history() -> Vec<LaunchTrace> {
    let path = diagnostics_dir().join("launch-history.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_records_elapsed_and_preserves_privacy() {
        let tracker = LaunchTracker::new("inst-1", "java", "fabric", "1.21.1", true);
        tracker.update(|t| {
            t.java_major = Some(21);
            t.loader_cache_hit = true;
            t.install_validate_ms = Some(12);
        });
        let json = serde_json::to_string(&*tracker.trace.lock().unwrap()).unwrap();
        assert!(json.contains("\"loader\":\"fabric\""));
        assert!(json.contains("\"loader_cache_hit\":true"));
        assert!(!json.contains("access_token"));
        assert!(!json.contains("refresh_token"));
    }
}
