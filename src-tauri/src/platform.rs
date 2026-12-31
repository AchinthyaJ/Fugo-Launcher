//! Platform-specific correctness primitives for Windows (primary) and Linux.
//! Zero extra crate dependencies: uses `std`, `tokio`, and a minimal Win32 FFI call
//! for system memory detection on Windows.

use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Win32 `CREATE_NO_WINDOW` process creation flag: prevents console flashes when spawning
/// helper executables (`java.exe -version`, `taskkill`, processors, tunnelers, etc.).
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Suppresses console window creation for a synchronous `std::process::Command` on Windows.
pub fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Suppresses console window creation for an async `tokio::process::Command` on Windows.
pub fn no_window_tokio(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Returns `true` if `raw_error` represents a transient Windows NTFS sharing/locking error
/// commonly caused by antivirus scanning or file indexers touching a freshly written file.
pub fn is_transient_lock_error(err: &io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(err.raw_os_error(), Some(5 | 32 | 33))
    }
    #[cfg(not(windows))]
    {
        let _ = err;
        false
    }
}

/// Renames `from` to `to`, retrying briefly on Windows transient file-locking errors.
pub fn rename_retry(from: &Path, to: &Path) -> io::Result<()> {
    let delays_ms: &[u64] = if cfg!(windows) { &[20, 50, 100, 200, 400] } else { &[] };
    let mut last_err = None;
    for attempt in 0..=delays_ms.len() {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if attempt < delays_ms.len() && is_transient_lock_error(&e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(delays_ms[attempt]));
            }
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::other("rename failed")))
}

/// Removes a file, retrying briefly on Windows transient file-locking errors.
pub fn remove_file_retry(path: &Path) -> io::Result<()> {
    let delays_ms: &[u64] = if cfg!(windows) { &[20, 50, 100, 200] } else { &[] };
    for attempt in 0..=delays_ms.len() {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) if attempt < delays_ms.len() && is_transient_lock_error(&e) => {
                std::thread::sleep(Duration::from_millis(delays_ms[attempt]));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Removes a directory tree, retrying briefly on Windows transient file-locking errors.
pub fn remove_dir_all_retry(path: &Path) -> io::Result<()> {
    let delays_ms: &[u64] = if cfg!(windows) { &[40, 100, 200, 400] } else { &[] };
    for attempt in 0..=delays_ms.len() {
        match std::fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) if attempt < delays_ms.len() && is_transient_lock_error(&e) => {
                std::thread::sleep(Duration::from_millis(delays_ms[attempt]));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Constructs a unique sibling temporary path next to `dest` without string-concatenating
/// `dest.display()` (safe for Unicode, spaces, drive letters, and UNC paths).
pub fn temp_sibling(dest: &Path, tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let temp_name = format!(".{name}.{pid}.{nanos}.{tag}.tmp");
    match dest.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(temp_name),
        _ => PathBuf::from(temp_name),
    }
}

/// Strips the Windows extended-length verbatim prefix (`\\?\` or `\\?\UNC\`) returned by
/// `std::fs::canonicalize()`, because Java (`JAVA_HOME`) and many Windows tools reject it.
pub fn strip_windows_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

/// Atomically writes `bytes` to `dest` by writing a sibling temp file, syncing, closing the
/// handle before rename (required on Windows), and retrying transient NTFS locks.
pub fn atomic_write(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = temp_sibling(dest, "atomic");
    let write_res = (|| -> io::Result<()> {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_data()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    if let Err(e) = rename_retry(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

/// Async wrapper around [`atomic_write`] that runs file sync and NTFS retry off the async runtime.
pub async fn atomic_write_async(dest: PathBuf, bytes: Vec<u8>) -> Result<(), String> {
    tokio::task::spawn_blocking(move || atomic_write(&dest, &bytes))
        .await
        .map_err(|e| e.to_string())?
}

/// Returns `true` if `name` matches a Windows reserved device filename (case-insensitive,
/// ignoring any extension after the first dot, e.g. `CON`, `nul.txt`, `COM1`, `lpt9.png`).
pub fn is_windows_reserved_name(name: &str) -> bool {
    let trimmed = name.trim_end_matches([' ', '.']);
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Produces a safe single path component (folder or file slug) valid on both Windows and Linux:
/// strips illegal characters, trailing dots/spaces, Windows reserved names, and caps length.
pub fn sanitize_filename(raw: &str, fallback: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let mut trimmed = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        trimmed = fallback.to_string();
    }
    if trimmed.chars().count() > max_chars {
        trimmed = trimmed.chars().take(max_chars).collect();
        trimmed = trimmed.trim_end_matches(['.', ' ', '-']).to_string();
        if trimmed.is_empty() {
            trimmed = fallback.to_string();
        }
    }
    if is_windows_reserved_name(&trimmed) {
        trimmed = format!("{trimmed}-fugo");
    }
    trimmed
}

/// Joins a single untrusted filename onto `base`, rejecting traversal (`..`), absolute paths,
/// Windows drive prefixes (`C:`), and path separators (`/` or `\`).
pub fn safe_join_single(base: &Path, entry: &str) -> Result<PathBuf, String> {
    if entry.is_empty()
        || entry == "."
        || entry == ".."
        || entry.contains('/')
        || entry.contains('\\')
        || entry.contains('\0')
        || entry.contains(':')
    {
        return Err(format!("Invalid filename: {entry}"));
    }
    let path = Path::new(entry);
    let mut components = path.components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(c)), None) => Ok(base.join(c)),
        _ => Err(format!("Invalid filename: {entry}")),
    }
}

/// Validates a relative multi-segment path (e.g. from modpack archives) ensuring it stays
/// strictly inside its base directory on both Windows and Linux.
pub fn safe_relative_path(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    // Reject Windows drive prefixes like `C:...` and UNC paths even when running on Linux.
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in raw.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') || part.ends_with(['.', ' ']) {
            return None;
        }
        if is_windows_reserved_name(part) {
            return None;
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Splits a command/argument string honoring single and double quotes while keeping Windows
/// backslashes inside paths intact (unlike POSIX shell escaping).
pub fn split_command_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();
    let mut in_token = false;

    while let Some(ch) = chars.next() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
                in_token = true;
            }
            Some(q) if ch == '\\' && chars.peek() == Some(&q) => {
                if let Some(escaped) = chars.next() {
                    current.push(escaped);
                    in_token = true;
                }
            }
            Some(_) => {
                current.push(ch);
                in_token = true;
            }
            None => match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    in_token = true;
                }
                c if c.is_whitespace() => {
                    if in_token {
                        args.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                }
                _ => {
                    current.push(ch);
                    in_token = true;
                }
            },
        }
    }
    if in_token {
        args.push(current);
    }
    args
}

/// Formats arguments into a Java `@argfile` (supported by Java 9+), quoting any token with
/// whitespace, quotes, `#`, or backslashes.
pub fn build_java_argfile(args: &[String]) -> String {
    let mut out = String::new();
    for arg in args {
        let needs_quote = arg.is_empty()
            || arg
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\' | '#'));
        if needs_quote {
            out.push('"');
            for ch in arg.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    _ => out.push(ch),
                }
            }
            out.push('"');
        } else {
            out.push_str(arg);
        }
        out.push('\n');
    }
    out
}

/// Returns total physical system RAM in MiB, or `None` if unavailable.
pub fn total_system_memory_mb() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
                return Some(kb / 1024);
            }
        }
        None
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        struct MemoryStatusEx {
            dw_length: u32,
            dw_memory_load: u32,
            ull_total_phys: u64,
            ull_avail_phys: u64,
            ull_total_page_file: u64,
            ull_avail_page_file: u64,
            ull_total_virtual: u64,
            ull_avail_virtual: u64,
            ull_avail_extended_virtual: u64,
        }
        unsafe extern "system" {
            fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut status = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        if ok != 0 && status.ull_total_phys > 0 {
            Some(status.ull_total_phys / (1024 * 1024))
        } else {
            None
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

/// Fast, non-spawning check for NVIDIA graphics driver presence.
pub fn has_nvidia_gpu() -> bool {
    #[cfg(target_os = "linux")]
    {
        Path::new("/proc/driver/nvidia").exists()
    }
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let sys32 = root.join("System32");
        sys32.join("nvapi64.dll").is_file() || sys32.join("nvcuda.dll").is_file()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        false
    }
}

/// Adaptive bounded concurrency for parallel downloads, tuned so dual-core CPUs and
/// mechanical hard drives aren't overwhelmed by excessive socket/file contention.
pub fn adaptive_download_concurrency() -> usize {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    if cpus <= 2 {
        4
    } else if cpus <= 4 {
        8
    } else {
        12
    }
}

/// Terminates a process (and on Windows, its entire child tree) without flashing a console.
pub fn kill_process_tree(pid: u32) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-15", &pid.to_string()])
            .status();
    }
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"]);
        no_window(&mut cmd);
        let _ = cmd.output();
    }
}

/// Async version of [`kill_process_tree`] (graceful SIGTERM then SIGKILL on Unix; tree kill on Windows).
pub async fn kill_process_tree_async(pid: u32) {
    #[cfg(unix)]
    {
        let _ = tokio::process::Command::new("kill")
            .args(["-15", &pid.to_string()])
            .status()
            .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let _ = tokio::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status()
            .await;
    }
    #[cfg(windows)]
    {
        let mut cmd = tokio::process::Command::new("taskkill");
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"]);
        no_window_tokio(&mut cmd);
        let _ = cmd.output().await;
    }
}

/// Returns a sensible initial heap (`-Xms`) so low-RAM machines don't commit 2 GB upfront.
pub fn default_min_memory_mb(max_mb: u32) -> u32 {
    let total = total_system_memory_mb().unwrap_or(8192);
    let suggested = if total <= 4096 { 256 } else { 512 };
    suggested.min(max_mb.max(256))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_windows_reserved_names() {
        assert!(is_windows_reserved_name("CON"));
        assert!(is_windows_reserved_name("con.png"));
        assert!(is_windows_reserved_name("NUL.txt"));
        assert!(is_windows_reserved_name("com1"));
        assert!(is_windows_reserved_name("LPT9.jar"));
        assert!(!is_windows_reserved_name("console"));
        assert!(!is_windows_reserved_name("com10"));
        assert!(!is_windows_reserved_name("vanilla-1.21.1"));
    }

    #[test]
    fn sanitizes_filenames_for_windows_and_linux() {
        assert_eq!(sanitize_filename("CON", "profile", 64), "CON-fugo");
        assert_eq!(sanitize_filename("a/b\\c:d*e?f\"g<h>i|j.", "profile", 64), "a-b-c-d-e-f-g-h-i-j");
        assert_eq!(sanitize_filename("   ...  ", "profile", 64), "profile");
        assert_eq!(sanitize_filename("日本語インスタンス", "profile", 64), "日本語インスタンス");
    }

    #[test]
    fn safe_join_rejects_traversal_and_drive_prefixes() {
        let base = Path::new("/instances/test");
        assert!(safe_join_single(base, "sodium.jar").is_ok());
        assert!(safe_join_single(base, "../evil.jar").is_err());
        assert!(safe_join_single(base, "sub/evil.jar").is_err());
        assert!(safe_join_single(base, "sub\\evil.jar").is_err());
        assert!(safe_join_single(base, "C:evil.jar").is_err());
        assert!(safe_join_single(base, "").is_err());
    }

    #[test]
    fn safe_relative_rejects_windows_attacks() {
        assert_eq!(safe_relative_path("mods/sodium.jar"), Some(PathBuf::from("mods/sodium.jar")));
        assert_eq!(safe_relative_path("config\\sub\\a.toml"), Some(PathBuf::from("config/sub/a.toml")));
        assert_eq!(safe_relative_path("../../etc/passwd"), None);
        assert_eq!(safe_relative_path("C:\\Windows\\System32\\x.dll"), None);
        assert_eq!(safe_relative_path("\\\\server\\share\\x"), None);
        assert_eq!(safe_relative_path("mods/CON.jar"), None);
        assert_eq!(safe_relative_path("mods/trailing. "), None);
        assert_eq!(safe_relative_path(""), None);
    }

    #[test]
    fn splits_args_preserving_quotes_and_windows_backslashes() {
        let raw = r#"-XX:+UseG1GC -Djava.io.tmpdir="C:\Users\My Name\Temp" '-Dfoo=bar baz'"#;
        assert_eq!(
            split_command_args(raw),
            vec![
                "-XX:+UseG1GC",
                r#"-Djava.io.tmpdir=C:\Users\My Name\Temp"#,
                "-Dfoo=bar baz"
            ]
        );
    }

    #[test]
    fn formats_java_argfile_safely() {
        let args = vec![
            "-cp".to_string(),
            r#"C:\Users\Alice Bob\lib\a.jar;C:\Users\Alice Bob\lib\b.jar"#.to_string(),
            "-XX:+UseG1GC".to_string(),
        ];
        let content = build_java_argfile(&args);
        assert!(content.contains("-cp\n"));
        assert!(content.contains("\"C:\\\\Users\\\\Alice Bob\\\\lib\\\\a.jar;C:\\\\Users\\\\Alice Bob\\\\lib\\\\b.jar\"\n"));
        assert!(content.contains("-XX:+UseG1GC\n"));
    }

    #[test]
    fn atomic_write_replaces_existing_file_cleanly() {
        let dir = std::env::temp_dir().join(format!("fugo-atomic-{}", uuid::Uuid::new_v4()));
        let target = dir.join("nested").join("config.json");
        atomic_write(&target, b"{\"v\":1}").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"{\"v\":1}");
        atomic_write(&target, b"{\"v\":2}").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"{\"v\":2}");
        let leftovers: Vec<_> = std::fs::read_dir(dir.join("nested"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(leftovers.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adaptive_concurrency_is_bounded() {
        let c = adaptive_download_concurrency();
        assert!((4..=12).contains(&c));
    }
}
