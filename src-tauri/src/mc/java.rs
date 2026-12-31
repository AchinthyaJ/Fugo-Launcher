//! Finds a Java runtime matching a Minecraft version: explicit choice, Fugo-managed runtimes,
//! official Minecraft launcher runtimes, `JAVA_HOME`, system `PATH`, and standard Windows JDK
//! installation directories. Downloads an Adoptium Temurin JDK via streaming if none fits.

use super::install::Progress;
use super::{err, runtimes_dir};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

type ProbeEntry = (Option<SystemTime>, u64, u32);

fn probe_cache() -> &'static Mutex<HashMap<PathBuf, ProbeEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, ProbeEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The major version from `java -version` output, such as `openjdk version "25.0.5"` or
/// `java version "1.8.0_392"` (which is Java 8).
pub fn parse_java_major(output: &str) -> Option<u32> {
    let start = output.find('"')? + 1;
    let version = output[start..].split('"').next()?;
    let mut parts = version.split(['.', '_', '-', '+']);
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}

fn java_exe_name() -> &'static str {
    if cfg!(windows) { "java.exe" } else { "java" }
}

/// Probes a Java executable for its major version, caching results by mtime+size so repeated
/// launches never re-spawn `java.exe -version` unnecessarily. Always suppresses console windows.
fn major_of(java: &Path) -> Option<u32> {
    let meta = std::fs::metadata(java).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok());
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    if size > 0
        && let Ok(cache) = probe_cache().lock()
        && let Some((cm, cs, major)) = cache.get(java)
        && *cm == mtime
        && *cs == size
    {
        return Some(*major);
    }

    let mut cmd = Command::new(java);
    cmd.arg("-version");
    crate::platform::no_window(&mut cmd);
    let out = cmd.output().ok()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    let major = parse_java_major(&text)?;
    if size > 0
        && let Ok(mut cache) = probe_cache().lock()
    {
        cache.insert(java.to_path_buf(), (mtime, size, major));
    }
    Some(major)
}

/// Returns whether `found` major version is a safe match for `required`.
/// Exact matches are always preferred; for legacy Java 8/11/16/17 Minecraft versions (especially
/// modded Fabric/Forge), jumping straight to Java 21/25 frequently breaks ASM/Mixin classloading.
pub fn is_compatible_major(found: u32, required: u32) -> bool {
    if found == required {
        return true;
    }
    // Java 17..=21 can usually satisfy >=17 requirements, and newer Java satisfies >=21.
    // For Java 8 (legacy 1.12/1.16.5), require exact 8 unless user explicitly overrides.
    if required <= 8 {
        return false;
    }
    found >= required && found <= required.saturating_add(4)
}

/// `bin/java` inside an extracted JDK, which may sit one folder down (Temurin archives do).
fn find_java_in(dir: &Path) -> Option<PathBuf> {
    let exe = java_exe_name();
    let direct = dir.join("bin").join(exe);
    if direct.is_file() {
        return Some(direct);
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    entries.sort();
    for entry in entries {
        if !entry.is_dir() {
            continue;
        }
        for candidate in [
            entry.join("bin").join(exe),
            entry.join("Contents").join("Home").join("bin").join(exe),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Collects candidate Java executable paths from standard OS installation locations.
fn discover_candidates() -> Vec<PathBuf> {
    let exe = java_exe_name();
    let mut found = Vec::new();

    // 1. JAVA_HOME
    if let Some(java_home) = std::env::var_os("JAVA_HOME") {
        let p = PathBuf::from(java_home).join("bin").join(exe);
        if p.is_file() && !found.contains(&p) {
            found.push(p);
        }
    }

    let mut push_from_dir = |dir: &Path| {
        if let Some(bin) = find_java_in(dir)
            && !found.contains(&bin)
        {
            found.push(bin);
        }
    };

    // 2. Legacy death-client runtimes directory
    let death_client_runtimes = dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".minecraft")
        .join("death-client")
        .join("runtimes");
    if let Ok(entries) = std::fs::read_dir(&death_client_runtimes) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                push_from_dir(&entry.path());
            }
        }
    }

    // 3. Windows standard JDK & official Minecraft launcher runtime directories
    #[cfg(windows)]
    {
        let mut roots: Vec<PathBuf> = Vec::new();
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(var).map(PathBuf::from) {
                for vendor in [
                    "Eclipse Adoptium",
                    "Java",
                    "Microsoft",
                    "Zulu",
                    "BellSoft",
                    "Amazon Corretto",
                    "Semeru",
                ] {
                    roots.push(base.join(vendor));
                }
            }
        }
        // Official Minecraft Launcher runtime cache (Store and standalone installers)
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            roots.push(
                local
                    .join("Packages")
                    .join("Microsoft.4297127D64EC6_8wekyb3d8bbwe")
                    .join("LocalCache")
                    .join("Local")
                    .join("runtime"),
            );
        }
        if let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) {
            roots.push(roaming.join(".minecraft").join("runtime"));
        }
        if let Some(home) = dirs::home_dir() {
            roots.push(home.join(".minecraft").join("runtime"));
        }

        for root in roots {
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !p.is_dir() {
                        continue;
                    }
                    push_from_dir(&p);
                    // Official launcher nests runtimes two levels deep (e.g. java-runtime-delta/windows-x64/java-runtime-delta)
                    if let Ok(sub_entries) = std::fs::read_dir(&p) {
                        for sub in sub_entries.flatten() {
                            if sub.path().is_dir() {
                                push_from_dir(&sub.path());
                            }
                        }
                    }
                }
            }
        }
    }

    // 4. Linux standard JVM directories
    #[cfg(target_os = "linux")]
    {
        for root in ["/usr/lib/jvm", "/usr/java", "/opt/java"] {
            if let Ok(entries) = std::fs::read_dir(root) {
                for entry in entries.flatten() {
                    if entry.path().is_dir() {
                        push_from_dir(&entry.path());
                    }
                }
            }
        }
    }

    // 5. System PATH entries
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe);
            if candidate.is_file() && !found.contains(&candidate) {
                found.push(candidate);
            }
        }
    }

    found
}

/// Lists human-readable discovered Java installations for `get_system_info`.
pub fn list_installed_javas() -> Vec<String> {
    let mut labels = Vec::new();
    let mut seen = Vec::new();
    // Include Fugo-managed runtimes first
    if let Ok(entries) = std::fs::read_dir(runtimes_dir()) {
        for entry in entries.flatten() {
            if let Some(bin) = find_java_in(&entry.path())
                && let Some(major) = major_of(&bin)
                && !seen.contains(&major)
            {
                seen.push(major);
                labels.push(format!("Java {major} (Managed)"));
            }
        }
    }
    for bin in discover_candidates() {
        if let Some(major) = major_of(&bin)
            && !seen.contains(&major)
        {
            seen.push(major);
            labels.push(format!("Java {major}"));
        }
    }
    labels.sort_by(|a, b| b.cmp(a));
    labels
}

fn adoptium_target() -> (&'static str, &'static str) {
    let os = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    let arch = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x64" };
    (os, arch)
}

fn unzip_into(archive: &Path, dest: &Path) -> Result<(), String> {
    let name = archive.to_string_lossy();
    let partial = crate::platform::temp_sibling(dest, "jdk");
    let _ = crate::platform::remove_dir_all_retry(&partial);
    std::fs::create_dir_all(&partial).map_err(err)?;
    let extract_res = if name.ends_with(".zip") {
        std::fs::File::open(archive)
            .map_err(err)
            .and_then(|file| zip::ZipArchive::new(file).map_err(err))
            .and_then(|mut zip| zip.extract(&partial).map_err(err))
    } else {
        std::fs::File::open(archive)
            .map_err(err)
            .and_then(|file| {
                let decoder = flate2::read::GzDecoder::new(file);
                tar::Archive::new(decoder).unpack(&partial).map_err(err)
            })
    };
    if let Err(e) = extract_res {
        let _ = crate::platform::remove_dir_all_retry(&partial);
        return Err(e);
    }
    let _ = crate::platform::remove_dir_all_retry(dest);
    crate::platform::rename_retry(&partial, dest).map_err(err)
}

/// Streams a JDK archive directly to disk (avoids buffering ~200 MB into RAM on 4 GB Windows PCs).
async fn download_stream(client: &reqwest::Client, url: &str, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(err)?;
    }
    let response = client
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not download Java: {e}"))?;

    let tmp = crate::platform::temp_sibling(dest, "jdkdl");
    let mut file = std::fs::File::create(&tmp).map_err(err)?;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("Java download interrupted: {e}"));
            }
        };
        if let Err(e) = file.write_all(&chunk) {
            drop(file);
            let _ = std::fs::remove_file(&tmp);
            return Err(err(e));
        }
    }
    if let Err(e) = file.sync_data() {
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(err(e));
    }
    drop(file);
    if let Err(e) = crate::platform::rename_retry(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err(e));
    }
    Ok(())
}

/// Finds or installs a Java runtime compatible with `required` major version.
/// Returns `(java_executable_path, cache_hit)`.
pub async fn ensure_java_cached(
    client: &reqwest::Client,
    required: u32,
    chosen: Option<&str>,
    progress: &Progress,
) -> Result<(PathBuf, bool), String> {
    if let Some(path) = chosen.map(str::trim).filter(|p| !p.is_empty()) {
        let expanded = super::expand_home(path);
        if !expanded.is_file() {
            return Err(format!("Configured Java executable was not found: {}", expanded.display()));
        }
        return Ok((expanded, true));
    }

    // Check Fugo-managed runtime first (fast, predictable, exact major version).
    let dir = runtimes_dir().join(format!("temurin-{required}"));
    if let Some(found) = find_java_in(&dir) {
        return Ok((found, true));
    }

    // Probe discovered system/official-launcher runtimes off the async thread.
    let best_local = tokio::task::spawn_blocking(move || {
        let mut fallback: Option<(u32, PathBuf)> = None;
        for candidate in discover_candidates() {
            let Some(major) = major_of(&candidate) else {
                continue;
            };
            if major == required {
                return Some(candidate);
            }
            if is_compatible_major(major, required) {
                match &fallback {
                    Some((best, _)) if major >= *best => {}
                    _ => fallback = Some((major, candidate)),
                }
            }
        }
        fallback.map(|(_, p)| p)
    })
    .await
    .map_err(err)?;

    if let Some(found) = best_local {
        return Ok((found, true));
    }

    let java = ensure_managed_java(client, required, progress).await?;
    Ok((java, false))
}

/// Ensures Fugo's own managed Adoptium Temurin JDK `{required}` is installed under `runtimes/`
/// and returns its `java` executable path. Used directly when a system Java shim lacks `lib/`
/// (e.g. Windows `Oracle\Java\javapath\java.exe`) so callers always get a real `JAVA_HOME`.
pub async fn ensure_managed_java(
    client: &reqwest::Client,
    required: u32,
    progress: &Progress,
) -> Result<PathBuf, String> {
    let dir = runtimes_dir().join(format!("temurin-{required}"));
    if let Some(found) = find_java_in(&dir) {
        return Ok(found);
    }

    let (os, arch) = adoptium_target();
    let url = format!(
        "https://api.adoptium.net/v3/binary/latest/{required}/ga/{os}/{arch}/jdk/hotspot/normal/eclipse"
    );
    let extension = if cfg!(windows) { "zip" } else { "tar.gz" };
    let parent_runtimes = runtimes_dir();
    tokio::fs::create_dir_all(&parent_runtimes).await.map_err(err)?;
    let archive = parent_runtimes.join(format!("temurin-{required}.{extension}"));

    progress(&format!("Downloading Java {required}"), 0, 1);
    download_stream(client, &url, &archive).await?;

    progress(&format!("Unpacking Java {required}"), 0, 1);
    let (archive_for_task, dir_for_task) = (archive.clone(), dir.clone());
    tokio::task::spawn_blocking(move || unzip_into(&archive_for_task, &dir_for_task))
        .await
        .map_err(err)??;
    let _ = crate::platform::remove_file_retry(&archive);

    let java = find_java_in(&dir).ok_or_else(|| format!("Java {required} did not unpack correctly"))?;
    progress(&format!("Java {required} ready"), 1, 1);
    Ok(java)
}

/// Convenience wrapper returning just the Java executable path.
pub async fn ensure_java(
    client: &reqwest::Client,
    required: u32,
    chosen: Option<&str>,
    progress: &Progress,
) -> Result<PathBuf, String> {
    ensure_java_cached(client, required, chosen, progress)
        .await
        .map(|(path, _)| path)
}

#[cfg(test)]
mod tests {
    use super::{is_compatible_major, parse_java_major};

    #[test]
    fn reads_the_major_version_from_java_output() {
        assert_eq!(parse_java_major("openjdk version \"25.0.5\" 2026-07-21"), Some(25));
        assert_eq!(parse_java_major("java version \"1.8.0_392\""), Some(8));
        assert_eq!(parse_java_major("openjdk version \"21.0.12\" 2026-07-21 LTS"), Some(21));
        assert_eq!(parse_java_major("no version here"), None);
    }

    #[test]
    fn matches_java_major_versions_safely() {
        assert!(is_compatible_major(8, 8));
        assert!(!is_compatible_major(17, 8));
        assert!(!is_compatible_major(21, 8));
        assert!(is_compatible_major(17, 17));
        assert!(is_compatible_major(21, 17));
        assert!(is_compatible_major(21, 21));
        assert!(is_compatible_major(25, 21));
        assert!(!is_compatible_major(17, 21));
    }
}
