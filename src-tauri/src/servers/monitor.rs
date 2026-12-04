use super::{PerformanceSample, ResourceMode, ServerMetrics};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Tracks live process metrics, player join/leave parsing, TPS/MSPT parsing, and history.
pub struct MonitorState {
    pub started_at_unix: u64,
    pub last_proc_ticks: Option<u64>,
    pub last_total_ticks: Option<u64>,
    pub online_players: Vec<String>,
    pub tps: Option<f32>,
    pub mspt: Option<f32>,
    pub crash_restarts: u32,
    pub history: Vec<PerformanceSample>,
}

impl MonitorState {
    pub fn new(crash_restarts: u32) -> Self {
        Self {
            started_at_unix: now_unix(),
            last_proc_ticks: None,
            last_total_ticks: None,
            online_players: Vec::new(),
            tps: None,
            mspt: None,
            crash_restarts,
            history: Vec::new(),
        }
    }

    /// Parses real server console lines for player joins/leaves and TPS/MSPT reports.
    pub fn ingest_log_line(&mut self, line: &str) -> Option<(String, bool)> {
        // Standard MC / Paper / Fabric / Forge / Pumpkin log lines:
        // "PlayerName joined the game" / "PlayerName left the game"
        if let Some(idx) = line.find(" joined the game") {
            let prefix = &line[..idx];
            if let Some(name) = extract_player_name_tail(prefix) {
                if !self.online_players.contains(&name) {
                    self.online_players.push(name.clone());
                }
                return Some((name, true));
            }
        }
        if let Some(idx) = line.find(" left the game") {
            let prefix = &line[..idx];
            if let Some(name) = extract_player_name_tail(prefix) {
                self.online_players.retain(|p| p != &name);
                return Some((name, false));
            }
        }
        // Paper / Pufferfish / Spigot "TPS from last 1m, 5m, 15m: 20.0, 20.0, 20.0"
        if let Some(idx) = line.find("TPS from last") {
            let after = &line[idx..];
            if let Some(colon) = after.find(':') {
                let first = after[(colon + 1)..]
                    .split(',')
                    .next()
                    .map(|s| s.trim().trim_start_matches('*'))
                    .and_then(|s| s.parse::<f32>().ok());
                if let Some(t) = first {
                    self.tps = Some(t.clamp(0.0, 20.0));
                }
            }
        }
        // MSPT from Spark / Paper: e.g. "MSPT: 12.4"
        if let Some(idx) = line.find("MSPT") {
            let rest = &line[(idx + 4)..];
            for tok in rest.split_whitespace() {
                let clean = tok.trim_matches(|c: char| !c.is_ascii_digit() && c != '.');
                if let Ok(val) = clean.parse::<f32>()
                    && val > 0.0 && val < 5000.0
                {
                    self.mspt = Some(val);
                    break;
                }
            }
        }
        None
    }

    pub fn sample(
        &mut self,
        pid: Option<u32>,
        server_dir: &Path,
        memory_limit_mb: u64,
        max_players: u32,
    ) -> ServerMetrics {
        let now = now_unix();
        let uptime_secs = now.saturating_sub(self.started_at_unix);
        let (cpu_percent, memory_mb) = match pid {
            Some(p) => read_process_stats(p, &mut self.last_proc_ticks, &mut self.last_total_ticks),
            None => (0.0, 0),
        };
        let disk_mb = dir_size_bytes(server_dir) / (1024 * 1024);
        let player_count = self.online_players.len() as u32;

        let sample = PerformanceSample {
            timestamp: now,
            cpu_percent,
            memory_mb,
            tps: self.tps,
            mspt: self.mspt,
            players: player_count,
        };
        self.history.push(sample);
        if self.history.len() > 60 {
            self.history.remove(0);
        }

        ServerMetrics {
            uptime_secs,
            cpu_percent,
            memory_mb,
            memory_limit_mb,
            disk_mb,
            tps: self.tps,
            mspt: self.mspt,
            online_players: self.online_players.clone(),
            player_count,
            max_players,
            crash_restarts: self.crash_restarts,
            history: self.history.clone(),
        }
    }
}

fn extract_player_name_tail(prefix: &str) -> Option<String> {
    let raw = prefix.split_whitespace().last()?;
    let cleaned = raw.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    if (3..=16).contains(&cleaned.len()) {
        Some(cleaned.to_string())
    } else {
        None
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn dir_size_bytes(path: &Path) -> u64 {
    walkdir::WalkDir::new(path)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// Applies adaptive OS scheduling priority based on `ResourceMode` and whether a local client game is running.
pub fn apply_process_priority(pid: u32, mode: &ResourceMode, client_running: bool) {
    #[cfg(unix)]
    {
        let nice_val = match mode {
            ResourceMode::ClientPriority => {
                if client_running { "10" } else { "4" }
            }
            ResourceMode::Balanced => "0",
            ResourceMode::ServerPriority => "-2",
        };
        let _ = std::process::Command::new("renice")
            .args(["-n", nice_val, "-p", &pid.to_string()])
            .output();
    }
    #[cfg(windows)]
    {
        let _ = (pid, mode, client_running);
    }
}

fn read_process_stats(
    pid: u32,
    last_proc: &mut Option<u64>,
    last_total: &mut Option<u64>,
) -> (f32, u64) {
    #[cfg(target_os = "linux")]
    {
        let mem_mb = read_linux_rss_mb(pid).unwrap_or(0);
        let cpu = read_linux_cpu_pct(pid, last_proc, last_total).unwrap_or(0.0);
        return (cpu, mem_mb);
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (pid, last_proc, last_total);
        (0.0, 0)
    }
}

#[cfg(target_os = "linux")]
fn read_linux_rss_mb(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn read_linux_cpu_pct(
    pid: u32,
    last_proc: &mut Option<u64>,
    last_total: &mut Option<u64>,
) -> Option<f32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rparen = stat.rfind(')')?;
    let fields: Vec<&str> = stat[(rparen + 2)..].split_whitespace().collect();
    if fields.len() < 15 {
        return None;
    }
    let utime: u64 = fields[11].parse().ok()?;
    let stime: u64 = fields[12].parse().ok()?;
    let proc_ticks = utime + stime;

    let proc_stat = std::fs::read_to_string("/proc/stat").ok()?;
    let cpu_line = proc_stat.lines().next()?;
    let total_ticks: u64 = cpu_line
        .split_whitespace()
        .skip(1)
        .filter_map(|v| v.parse::<u64>().ok())
        .sum();

    let pct = match (*last_proc, *last_total) {
        (Some(lp), Some(lt)) if total_ticks > lt && proc_ticks >= lp => {
            let dp = (proc_ticks - lp) as f32;
            let dt = (total_ticks - lt) as f32;
            let cpus = std::thread::available_parallelism()
                .map(|n| n.get() as f32)
                .unwrap_or(1.0);
            ((dp / dt) * cpus * 100.0).clamp(0.0, 100.0 * cpus)
        }
        _ => 0.0,
    };

    *last_proc = Some(proc_ticks);
    *last_total = Some(total_ticks);
    Some((pct * 10.0).round() / 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_player_join_leave_and_tps() {
        let mut m = MonitorState::new(0);
        assert_eq!(
            m.ingest_log_line("[12:00:01 INFO]: Alex joined the game"),
            Some(("Alex".into(), true))
        );
        assert_eq!(m.online_players, vec!["Alex"]);
        m.ingest_log_line("[12:00:05 INFO]: TPS from last 1m, 5m, 15m: 19.95, 20.0, 20.0");
        assert!((m.tps.unwrap() - 19.95).abs() < 0.01);
        assert_eq!(
            m.ingest_log_line("[12:00:10 INFO]: Alex left the game"),
            Some(("Alex".into(), false))
        );
        assert!(m.online_players.is_empty());
    }
}
