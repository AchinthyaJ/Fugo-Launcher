//! The Rust Edition: Horizon's latest release (game binary, preparer, lock file), the game files
//! prepared from the player's own Minecraft install, and where those live.
//!
//! Horizon ships no Minecraft files. The launcher installs Minecraft 26.3 from Mojang and runs the
//! release's `horizon-prepare` on it, the same steps the Horizon project documents.

use super::install::{self, Progress};
use super::{data_root, err, http, mc_root, version_json, versions_dir};
use crate::models::{EditionType, LauncherSettings};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter};

pub const REPO: &str = "horizon-rust/horizon";

/// The release the Rust Edition follows. Horizon ships only its Nightly now (docs/release-flow.md):
/// a pre-release under this one tag, so `releases/latest` would hand back an old release instead.
pub const CHANNEL: &str = "nightly";

/// How often the background updater checks for a new Nightly.
pub const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);

/// How long the launch waits for GitHub before it starts the Nightly already on this computer.
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// A line-by-line log sink, shareable with blocking threads.
pub type Log = Arc<dyn Fn(&str) + Send + Sync>;

fn archive_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("horizon-linux-x86_64.tar.gz"),
        ("windows", "x86_64") => Some("horizon-windows-x64.zip"),
        ("windows", "aarch64") => Some("horizon-windows-arm64.zip"),
        ("macos", "aarch64") => Some("horizon-macos-arm64.zip"),
        ("macos", "x86_64") => Some("horizon-macos-x64.zip"),
        _ => None,
    }
}

pub fn binary_name() -> &'static str {
    if cfg!(windows) { "horizon-client.exe" } else { "horizon-client" }
}

fn prepare_name() -> &'static str {
    if cfg!(windows) { "horizon-prepare.exe" } else { "horizon-prepare" }
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Lock {
    minecraft: LockMinecraft,
}

#[derive(Deserialize)]
struct LockMinecraft {
    version: String,
    java_major: u32,
    manifest_sha1: String,
}

/// Where a release is unpacked: `<data>/horizon/<tag>/`.
pub fn releases_dir() -> PathBuf {
    data_root().join("horizon")
}

/// Reads `minecraft.version` from `<release>/research-lock.json` when present.
fn lock_minecraft_version(release: &Path) -> Option<String> {
    let bytes = std::fs::read(release.join("research-lock.json")).ok()?;
    let lock: Lock = serde_json::from_slice(&bytes).ok()?;
    let v = lock.minecraft.version.trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// Prepared game files inside a release folder.
/// Uses the pinned Minecraft version from `research-lock.json` (e.g. `26.4.1`), otherwise scans
/// `.local/horizon-client/` for a prepared directory, falling back to `26.3` only for legacy layouts.
pub fn resources_in(release: &Path) -> PathBuf {
    let base = release.join(".local").join("horizon-client");
    if let Some(version) = lock_minecraft_version(release) {
        return base.join(version);
    }
    if let Ok(entries) = std::fs::read_dir(&base) {
        let mut prepared: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && is_prepared(p))
            .collect();
        prepared.sort();
        if let Some(found) = prepared.pop() {
            return found;
        }
    }
    base.join("26.3")
}

pub fn is_prepared(resources: &Path) -> bool {
    resources.join("horizon-resources.json").is_file()
}

/// Drops the archive's top folder and refuses paths that climb out of the destination.
fn stripped(path: &Path) -> Option<PathBuf> {
    let rest: PathBuf = path.components().skip(1).collect();
    if rest.as_os_str().is_empty() || rest.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir)) {
        return None;
    }
    Some(rest)
}

/// Detects whether `archive` is a ZIP file by extension or PK magic bytes so Windows/macOS
/// archives are never mistakenly fed to the gzip/tar extractor.
fn is_zip_archive(archive: &Path) -> bool {
    if archive
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        return true;
    }
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(archive) else {
        return false;
    };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && matches!(magic, [b'P', b'K', 3, 4] | [b'P', b'K', 5, 6] | [b'P', b'K', 7, 8])
}

fn extract_release(archive: &Path, dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(err)?;
    if is_zip_archive(archive) {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(archive).map_err(err)?).map_err(err)?;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).map_err(err)?;
            let Some(path) = entry.enclosed_name() else { continue };
            let Some(rest) = stripped(&path) else { continue };
            let out = dest.join(rest);
            if entry.is_dir() {
                std::fs::create_dir_all(&out).map_err(err)?;
                continue;
            }
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).map_err(err)?;
            }
            let mut writer = std::fs::File::create(&out).map_err(err)?;
            std::io::copy(&mut entry, &mut writer).map_err(err)?;
        }
    } else {
        let decoder = flate2::read::GzDecoder::new(std::fs::File::open(archive).map_err(err)?);
        for entry in tar::Archive::new(decoder).entries().map_err(err)? {
            let mut entry = entry.map_err(err)?;
            let path = entry.path().map_err(err)?.into_owned();
            let Some(rest) = stripped(&path) else { continue };
            entry.unpack(dest.join(rest)).map_err(err)?;
        }
    }
    Ok(())
}

/// The Nightly, downloaded, checked against its SHA256SUMS and unpacked into its own folder.
/// Each build is kept under its archive's digest, since every Nightly carries the same tag.
pub async fn ensure_release(client: &reqwest::Client, log: &Log) -> Result<PathBuf, String> {
    let archive = archive_name().ok_or("Horizon has no release for this platform yet")?;
    let release: Release = client
        .get(format!("https://api.github.com/repos/{REPO}/releases/tags/{CHANNEL}"))
        .header("Accept", "application/vnd.github+json")
        .timeout(CHECK_TIMEOUT)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not check the Horizon Nightly: {e}"))?
        .json()
        .await
        .map_err(err)?;
    let tag = release.tag_name.clone();

    let asset_url = |name: &str| {
        release
            .assets
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.browser_download_url.clone())
    };
    let sums_url = asset_url("SHA256SUMS").ok_or_else(|| format!("Horizon {tag} has no SHA256SUMS"))?;
    let sums = client
        .get(sums_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(err)?
        .text()
        .await
        .map_err(err)?;
    let expected = archive_digest(&sums, archive).ok_or_else(|| format!("SHA256SUMS does not list {archive}"))?;
    let dir = releases_dir().join(version_folder(&expected));
    let has_binary = dir.join(binary_name()).is_file();
    let has_prepare = dir.join(prepare_name()).is_file();
    let has_lock = dir.join("research-lock.json").is_file();
    let already_prepared = has_binary && is_prepared(&resources_in(&dir));
    // Ready if prepared already, or if binary + preparer + lockfile are all present.
    if already_prepared || (has_binary && has_prepare && has_lock) {
        return Ok(dir);
    }

    let url = asset_url(archive).ok_or_else(|| format!("Horizon {tag} has no {archive}"))?;
    log("Downloading the Horizon Nightly...");
    let root = releases_dir();
    tokio::fs::create_dir_all(&root).await.map_err(err)?;
    // Preserve the real archive filename/extension (`.zip` on Windows/macOS, `.tar.gz` on Linux).
    let archive_path = root.join(format!("{tag}-{archive}"));
    let partial = root.join(format!("{tag}.partial"));

    // Stream archive directly to disk while hashing to avoid buffering large releases in RAM.
    {
        use futures_util::StreamExt;
        use std::io::Write;
        let response = client
            .get(url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(err)?;
        let mut file = std::fs::File::create(&archive_path).map_err(err)?;
        let mut hasher = Sha256::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    drop(file);
                    let _ = crate::platform::remove_file_retry(&archive_path);
                    return Err(format!("Horizon download interrupted: {e}"));
                }
            };
            hasher.update(&chunk);
            if let Err(e) = file.write_all(&chunk) {
                drop(file);
                let _ = crate::platform::remove_file_retry(&archive_path);
                return Err(err(e));
            }
        }
        let _ = file.sync_data();
        drop(file);
        if !format!("{:x}", hasher.finalize()).eq_ignore_ascii_case(&expected) {
            let _ = crate::platform::remove_file_retry(&archive_path);
            return Err(format!("The Horizon {tag} download failed its checksum"));
        }
    }

    let _ = crate::platform::remove_dir_all_retry(&partial);
    let (from, to) = (archive_path.clone(), partial.clone());
    tokio::task::spawn_blocking(move || extract_release(&from, &to))
        .await
        .map_err(err)??;
    let _ = crate::platform::remove_file_retry(&archive_path);
    let _ = crate::platform::remove_dir_all_retry(&dir);
    crate::platform::rename_retry(&partial, &dir).map_err(err)?;
    Ok(dir)
}

/// The Minecraft server jar the preparer needs, downloaded from Mojang and checked.
async fn server_jar(client: &reqwest::Client, version: &str) -> Result<PathBuf, String> {
    let json = version_json(client, version).await?;
    let server = json
        .pointer("/downloads/server")
        .ok_or_else(|| format!("Minecraft {version} has no server download"))?;
    let dest = versions_dir().join(version).join("server.jar");
    install::download_verified(
        client,
        server.get("url").and_then(|u| u.as_str()).unwrap_or_default(),
        &dest,
        server.get("sha1").and_then(|s| s.as_str()),
    )
    .await?;
    Ok(dest)
}

/// Resolves a real `JAVA_HOME` directory from a `java` executable (handles symlinks, strips
/// Windows `\\?\` verbatim prefixes so `JAVA_HOME` works in Java/external tools, and skips
/// Windows shim folders like `Oracle\Java\javapath` that lack `lib/`).
fn resolve_java_home(java_bin: &Path) -> Option<PathBuf> {
    let resolved = std::fs::canonicalize(java_bin)
        .map(crate::platform::strip_windows_verbatim)
        .unwrap_or_else(|_| java_bin.to_path_buf());
    let home = resolved.parent()?.parent()?;
    if home.join("lib").is_dir() {
        Some(home.to_path_buf())
    } else {
        None
    }
}

/// Runs the release's preparer with explicit Minecraft/asset/Java paths so it succeeds even on a
/// completely clean machine with only Fugo Launcher installed (no official launcher, no system Java).
async fn run_prepare(
    release: &Path,
    version: &str,
    resources_out: &Path,
    java_home: &Path,
    server: &Path,
    log: &Log,
) -> Result<(), String> {
    let preparer = release.join(prepare_name());
    if !preparer.is_file() {
        return Err(format!("Preparer executable not found: {}", preparer.display()));
    }
    let version_dir = versions_dir().join(version);
    let version_json = version_dir.join(format!("{version}.json"));
    let client_jar = version_dir.join(format!("{version}.jar"));
    let libs_dir = super::libraries_dir();
    let assets_dir = super::assets_dir();

    let mut cmd = std::process::Command::new(&preparer);
    cmd.current_dir(release)
        .env("JAVA_HOME", java_home)
        .args(["--prepare", "--root"])
        .arg(release)
        .arg("--minecraft-dir")
        .arg(mc_root())
        .arg("--version-json")
        .arg(&version_json)
        .arg("--client-jar")
        .arg(&client_jar)
        .arg("--libraries-dir")
        .arg(&libs_dir)
        .arg("--assets-dir")
        .arg(&assets_dir)
        .arg("--server-jar")
        .arg(server)
        .arg("--java-home")
        .arg(java_home)
        .arg("--output")
        .arg(resources_out)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::platform::no_window(&mut cmd);
    let log = log.clone();
    let tail = tokio::task::spawn_blocking(move || -> Result<Option<String>, String> {
        let mut child = cmd.spawn().map_err(|e| format!("Could not start horizon-prepare: {e}"))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let err_log = log.clone();
        let err_lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let err_lines_bg = err_lines.clone();
        let errors = std::thread::spawn(move || {
            if let Some(stream) = stderr {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    err_log(&line);
                    if let Ok(mut buf) = err_lines_bg.lock() {
                        if buf.len() >= 12 {
                            buf.remove(0);
                        }
                        buf.push(line);
                    }
                }
            }
        });
        if let Some(stream) = stdout {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                log(&line);
            }
        }
        let _ = errors.join();
        let status = child.wait().map_err(err)?;
        if status.success() {
            Ok(None)
        } else {
            let captured = err_lines
                .lock()
                .map(|b| b.join("\n"))
                .unwrap_or_default();
            Ok(Some(captured))
        }
    })
    .await
    .map_err(err)??;
    match tail {
        None => Ok(()),
        Some(stderr) if !stderr.trim().is_empty() => {
            Err(format!("horizon-prepare failed:\n{stderr}"))
        }
        Some(_) => Err("horizon-prepare did not finish; see the log above".into()),
    }
}

/// Prepared game files for a release. Installs Minecraft and Java automatically when nothing but
/// Fugo Launcher is on the computer, then prepares the resources once.
pub async fn ensure_resources(
    client: &reqwest::Client,
    release: &Path,
    progress: &Progress,
    log: &Log,
) -> Result<PathBuf, String> {
    let resources = resources_in(release);
    if is_prepared(&resources) {
        return Ok(resources);
    }

    // Self-heal: if `horizon-prepare` or `research-lock.json` is missing from `release` (partial
    // extract, stripped folder, or antivirus removal), fetch a fresh Nightly release that has it.
    let work_release = if !release.join(prepare_name()).is_file() || !release.join("research-lock.json").is_file() {
        log("Horizon preparer not found; downloading the latest Horizon Nightly...");
        ensure_release(client, log).await?
    } else {
        release.to_path_buf()
    };
    let resources = resources_in(&work_release);
    if is_prepared(&resources) {
        return Ok(resources);
    }

    let lock: Lock = serde_json::from_slice(
        &tokio::fs::read(work_release.join("research-lock.json")).await.map_err(err)?,
    )
    .map_err(err)?;
    let version = lock.minecraft.version.clone();

    // The preparer accepts only the version file this release pins. Mojang's current one can
    // differ (its asset index), so verify SHA-1 and replace any stale copy first.
    let pinned_url = format!(
        "https://piston-meta.mojang.com/v1/packages/{}/{version}.json",
        lock.minecraft.manifest_sha1
    );
    let version_file = versions_dir().join(&version).join(format!("{version}.json"));
    install::download_verified(client, &pinned_url, &version_file, Some(&lock.minecraft.manifest_sha1)).await?;

    log(&format!("Installing Minecraft {version} from Mojang..."));
    install::install(client, &version, &work_release.join("game"), progress).await?;
    let server = server_jar(client, &version).await?;

    log(&format!("Finding Java {} for preparing...", lock.minecraft.java_major));
    let java = super::java::ensure_java(client, lock.minecraft.java_major, None, progress).await?;
    // If the discovered system Java is a shim lacking `lib/` (e.g. Windows Oracle javapath),
    // automatically install Fugo's own Temurin JDK so preparation works with zero manual setup.
    let java_home = match resolve_java_home(&java) {
        Some(home) => home,
        None => {
            log(&format!(
                "System Java at {} is missing JDK libs; downloading managed Temurin {}...",
                java.display(),
                lock.minecraft.java_major
            ));
            let managed = super::java::ensure_managed_java(client, lock.minecraft.java_major, progress).await?;
            resolve_java_home(&managed).ok_or_else(|| {
                format!("Managed Java runtime at {} does not look like a full JDK (missing lib/)", managed.display())
            })?
        }
    };

    log("Preparing the game files from your Minecraft (a minute or two)...");
    progress("Preparing game files", 0, 1);
    run_prepare(&work_release, &version, &resources, &java_home, &server, log).await?;
    if !is_prepared(&resources) {
        return Err(format!("Preparing finished, but {} is missing", resources.join("horizon-resources.json").display()));
    }
    progress("Preparing game files", 1, 1);
    Ok(resources)
}

/// The release, prepared, ready for a launch. Works from a completely fresh machine containing
/// only Fugo Launcher (auto-downloads Horizon, Minecraft, Java, and prepares resources).
/// If downloading or preparing a newer Nightly fails, falls back to any prepared Nightly on disk.
pub async fn ready(client: &reqwest::Client, progress: &Progress, log: &Log) -> Result<(PathBuf, PathBuf), String> {
    let _install = install_lock().lock().await;
    // A fresh install: the Nightly and its prepared files that came with Fugo are copied in and
    // used as they are, so nothing is downloaded or prepared on this computer.
    if newest_prepared_in(&releases_dir()).is_none()
        && let Some(bundled) = bundled_release()
    {
        let name = bundled.file_name().unwrap_or_default().to_os_string();
        let dest = releases_dir().join(name);
        log("Setting up Horizon from the files that came with Fugo...");
        let (from, to) = (bundled, dest.clone());
        tokio::task::spawn_blocking(move || install_bundled(&from, &to))
            .await
            .map_err(err)??;
        return Ok((dest.join(binary_name()), resources_in(&dest)));
    }
    let release = match ensure_release(client, log).await {
        Ok(release) => release,
        Err(reason) => match newest_prepared_in(&releases_dir()) {
            Some(release) => {
                log(&format!("{reason}. Starting the Horizon Nightly already on this computer."));
                release
            }
            None => return Err(reason),
        },
    };
    let resources = resources_in(&release);
    // Self-heal: if `horizon-prepare` or `research-lock.json` is missing from `release` (partial
    // extract, stripped folder, or antivirus removal), fetch a fresh Nightly release that has it.
    if !is_prepared(&resources)
        && (!release.join(prepare_name()).is_file() || !release.join("research-lock.json").is_file())
    {
        log("Horizon preparer not found; downloading the latest Horizon Nightly...");
        let fresh = ensure_release(client, log).await?;
        let fresh_res = ensure_resources(client, &fresh, progress, log).await?;
        return Ok((fresh.join(binary_name()), fresh_res));
    }
    let resources = match ensure_resources(client, &release, progress, log).await {
        Ok(resources) => resources,
        Err(reason) => match newest_prepared_in(&releases_dir()) {
            Some(fallback) => {
                log(&format!("{reason}. Starting the prepared Horizon Nightly already on this computer."));
                let fallback_res = resources_in(&fallback);
                return Ok((fallback.join(binary_name()), fallback_res));
            }
            None => return Err(reason),
        },
    };
    Ok((release.join(binary_name()), resources))
}

/// The Horizon folder that ships inside the installer (`<resources>/horizon`), set at startup.
static BUNDLED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn set_bundled_dir(dir: PathBuf) {
    let _ = BUNDLED.set(dir);
}

/// The Nightly that ships with Fugo, when this build has one.
fn bundled_release() -> Option<PathBuf> {
    newest_prepared_in(BUNDLED.get()?)
}

/// Copies every file under `from` into `to`, creating folders as needed.
fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    for entry in walkdir::WalkDir::new(from) {
        let entry = entry.map_err(err)?;
        let out = to.join(entry.path().strip_prefix(from).map_err(err)?);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&out).map_err(err)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).map_err(err)?;
            }
            std::fs::copy(entry.path(), &out).map_err(err)?;
        }
    }
    Ok(())
}

/// Copies a bundled Nightly into the launcher's folders. It's built under a partial name first,
/// so an interrupted copy is never mistaken for a finished one.
fn install_bundled(from: &Path, to: &Path) -> Result<(), String> {
    let partial = crate::platform::temp_sibling(to, "bundled");
    let _ = crate::platform::remove_dir_all_retry(&partial);
    copy_tree(from, &partial)?;
    let _ = crate::platform::remove_dir_all_retry(to);
    crate::platform::rename_retry(&partial, to).map_err(err)
}

/// The newest Nightly folder under `root` that has its game binary and prepared files.
pub fn newest_prepared_in(root: &Path) -> Option<PathBuf> {
    std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("nightly-"))
        .map(|e| e.path())
        .filter(|path| path.join(binary_name()).is_file() && is_prepared(&resources_in(path)))
        .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path)
}

/// The HTTP client the Rust Edition uses.
pub fn client() -> reqwest::Client {
    http()
}

/// One install at a time: the background update and a launch both fetch and prepare the same files.
fn install_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// The SHA-256 that a SHA256SUMS file lists for `archive`, lowercase, when it is well formed.
pub fn archive_digest(sums: &str, archive: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        let well_formed = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        (name == archive && well_formed).then(|| hash.to_ascii_lowercase())
    })
}

/// The folder a build is unpacked into: the channel and the first twelve digits of its archive.
pub fn version_folder(digest: &str) -> String {
    format!("{CHANNEL}-{}", &digest[..12])
}

/// The version folders to delete: every one except the `keep` newest by modification time.
pub fn stale_folders(mut folders: Vec<(String, SystemTime)>, keep: usize) -> Vec<String> {
    folders.sort_by(|a, b| b.1.cmp(&a.1));
    folders.into_iter().skip(keep).map(|(name, _)| name).collect()
}

/// Deletes the Nightly folders beyond the two newest. The one before the newest stays, so a launch
/// that has just picked it still finds its files.
fn prune_versions() {
    let Ok(entries) = std::fs::read_dir(releases_dir()) else { return };
    let folders = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("nightly-") && e.path().is_dir())
        .filter_map(|e| {
            let modified = e.metadata().ok()?.modified().ok()?;
            Some((e.file_name().to_string_lossy().into_owned(), modified))
        })
        .collect();
    for name in stale_folders(folders, 2) {
        let _ = std::fs::remove_dir_all(releases_dir().join(name));
    }
}

/// Whether the player has used the Rust Edition: an instance plays it, or a build is installed.
fn rust_edition_used() -> bool {
    crate::instance_manager::load_instances()
        .iter()
        .any(|i| matches!(i.edition, EditionType::Rust))
        || std::fs::read_dir(releases_dir())
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("nightly-"))
}

/// A Horizon the player set in Settings and that is prepared: the launch uses it, so no update runs.
fn custom_build_in_use(settings: &LauncherSettings) -> bool {
    !settings.horizon_binary_path.is_empty()
        && Path::new(&settings.horizon_binary_path).is_file()
        && is_prepared(Path::new(&settings.horizon_resources_path))
}

/// One pass of the background updater: fetches and prepares the Nightly when the player keeps
/// automatic updates on, has used the Rust Edition and runs no Horizon of their own. Reports
/// through the `horizon-update` event.
async fn check_once(app: &AppHandle) {
    let settings = crate::settings::load_settings();
    if !settings.horizon_auto_update || custom_build_in_use(&settings) || !rust_edition_used() {
        return;
    }
    let _ = app.emit("horizon-update", json!({ "stage": "checking" }));
    let client = http();
    let log: Log = Arc::new(|line: &str| eprintln!("horizon update: {line}"));
    let progress = |_: &str, _: usize, _: usize| {};
    match ready(&client, &progress, &log).await {
        Ok((binary, _)) => {
            if crate::launcher_engine::get_running_instances().is_empty() {
                prune_versions();
            }
            let version = binary
                .parent()
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let _ = app.emit("horizon-update", json!({ "stage": "ready", "version": version }));
        }
        Err(message) => {
            let _ = app.emit("horizon-update", json!({ "stage": "failed", "message": message }));
        }
    }
}

/// Starts the background updater on its own thread: waits briefly so it never competes with
/// launcher cold start, then checks once every [`CHECK_EVERY`].
pub fn spawn_updater(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(15));
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(e) => {
                eprintln!("horizon update: could not start its worker: {e}");
                return;
            }
        };
        loop {
            runtime.block_on(check_once(&app));
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

#[cfg(test)]
mod update_tests {
    use super::*;

    const SUMS: &str = "\
da05362420ce861af1cb641e013678e12cee6a97144224573950be6ef756b4e3  horizon-linux-x86_64.tar.gz
d4d3aba3e26fdb85a7b56c643f3cd2c3a4a198b0bd757e614f1efdf0654c75dc *horizon-server-linux-x86_64.tar.gz
";

    #[test]
    fn the_digest_of_each_archive_is_found_by_its_name() {
        assert_eq!(
            archive_digest(SUMS, "horizon-linux-x86_64.tar.gz").as_deref(),
            Some("da05362420ce861af1cb641e013678e12cee6a97144224573950be6ef756b4e3")
        );
        assert_eq!(
            archive_digest(SUMS, "horizon-server-linux-x86_64.tar.gz").as_deref(),
            Some("d4d3aba3e26fdb85a7b56c643f3cd2c3a4a198b0bd757e614f1efdf0654c75dc")
        );
        assert_eq!(archive_digest(SUMS, "horizon-windows-x64.zip"), None);
    }

    #[test]
    fn a_digest_that_is_not_sha256_is_refused() {
        assert_eq!(archive_digest("deadbeef  horizon-linux-x86_64.tar.gz\n", "horizon-linux-x86_64.tar.gz"), None);
    }

    #[test]
    fn each_nightly_gets_a_folder_of_its_own() {
        let digest = "da05362420ce861af1cb641e013678e12cee6a97144224573950be6ef756b4e3";
        assert_eq!(version_folder(digest), "nightly-da05362420ce");
    }

    #[test]
    fn only_the_two_newest_versions_are_kept() {
        let at = |secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        let folders = vec![
            ("nightly-old".to_string(), at(10)),
            ("nightly-new".to_string(), at(30)),
            ("nightly-middle".to_string(), at(20)),
        ];
        assert_eq!(stale_folders(folders, 2), vec!["nightly-old".to_string()]);
    }
}

#[cfg(test)]
mod offline_tests {
    use super::*;

    /// A fresh folder under the system temp dir, unique to this test run.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fugo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A Nightly folder with its game binary and, when `prepared`, its prepared resources.
    fn nightly(root: &Path, name: &str, prepared: bool) {
        let release = root.join(name);
        std::fs::create_dir_all(&release).unwrap();
        std::fs::write(release.join(binary_name()), b"").unwrap();
        if prepared {
            let resources = resources_in(&release);
            std::fs::create_dir_all(&resources).unwrap();
            std::fs::write(resources.join("horizon-resources.json"), b"{}").unwrap();
        }
    }

    #[test]
    fn a_nightly_that_is_not_prepared_is_not_used_offline() {
        let root = scratch("offline-unprepared");
        nightly(&root, "nightly-aaaaaaaaaaaa", false);
        assert_eq!(newest_prepared_in(&root), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_prepared_nightly_is_used_offline_and_the_unprepared_one_is_skipped() {
        let root = scratch("offline-pick");
        nightly(&root, "nightly-prepared000", true);
        std::thread::sleep(Duration::from_millis(20));
        nightly(&root, "nightly-newer00000", false);
        assert_eq!(newest_prepared_in(&root), Some(root.join("nightly-prepared000")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_bundled_nightly_is_copied_whole_into_the_launcher_folders() {
        let root = scratch("bundled-copy");
        let from = root.join("from/nightly-bundled0000");
        nightly(&root.join("from"), "nightly-bundled0000", true);
        std::fs::create_dir_all(from.join("deep")).unwrap();
        std::fs::write(from.join("deep/file.txt"), b"x").unwrap();
        let to = root.join("data/nightly-bundled0000");
        install_bundled(&from, &to).unwrap();
        assert!(to.join(binary_name()).is_file());
        assert!(is_prepared(&resources_in(&to)));
        assert!(to.join("deep/file.txt").is_file());
        assert!(!root.join("data/nightly-bundled0000.partial").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resources_in_reads_version_from_research_lock() {
        let root = scratch("lock-version");
        std::fs::write(
            root.join("research-lock.json"),
            r#"{"minecraft":{"version":"26.4.1","java_major":25,"manifest_sha1":"abc"}}"#,
        )
        .unwrap();
        assert_eq!(
            resources_in(&root),
            root.join(".local").join("horizon-client").join("26.4.1")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn zip_archive_extracts_even_without_zip_extension() {
        use std::io::Write;
        let root = scratch("zip-magic");
        let archive = root.join("nightly.archive");
        let dest = root.join("out");
        {
            let file = std::fs::File::create(&archive).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("horizon-windows-x64/horizon-client.exe", zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"mz-dummy").unwrap();
            zip.finish().unwrap();
        }
        extract_release(&archive, &dest).unwrap();
        assert_eq!(std::fs::read(dest.join("horizon-client.exe")).unwrap(), b"mz-dummy");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_java_home_rejects_shim_without_lib_dir() {
        let root = scratch("java-shim");
        let shim_bin = root.join("javapath");
        std::fs::create_dir_all(&shim_bin).unwrap();
        let shim_exe = shim_bin.join("java.exe");
        std::fs::write(&shim_exe, b"").unwrap();
        assert_eq!(resolve_java_home(&shim_exe), None);

        let jdk_bin = root.join("jdk-25").join("bin");
        let jdk_lib = root.join("jdk-25").join("lib");
        std::fs::create_dir_all(&jdk_bin).unwrap();
        std::fs::create_dir_all(&jdk_lib).unwrap();
        let jdk_exe = jdk_bin.join("java.exe");
        std::fs::write(&jdk_exe, b"").unwrap();
        let expected = std::fs::canonicalize(root.join("jdk-25"))
            .map(crate::platform::strip_windows_verbatim)
            .unwrap_or_else(|_| root.join("jdk-25"));
        assert_eq!(resolve_java_home(&jdk_exe), Some(expected));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Starts the Rust Edition with the network switched off: GitHub can't be reached, so the
    /// Nightly already in the launcher's folder is used. Run it with networking disabled:
    /// `unshare -rn cargo test -- --ignored launches_offline`.
    #[tokio::test]
    #[ignore]
    async fn launches_offline_from_the_installed_build() {
        let client = http();
        let log: Log = Arc::new(|m: &str| println!("log: {m}"));
        let progress = |stage: &str, done: usize, total: usize| println!("progress: {stage} {done}/{total}");
        let (binary, resources) = ready(&client, &progress, &log).await.unwrap();
        println!("binary: {}", binary.display());
        println!("resources: {}", resources.display());
        assert!(binary.is_file());
        assert!(is_prepared(&resources));
    }
}

#[cfg(test)]
mod pipeline_check {
    use super::*;

    /// Downloads the latest release and prepares its game files from Mojang's Minecraft.
    /// Ignored by default: it downloads the release, Minecraft and a JDK. Run with `--ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn prepares_the_latest_release() {
        let client = http();
        let log: Log = Arc::new(|m: &str| println!("log: {m}"));
        let progress = |stage: &str, done: usize, total: usize| println!("progress: {stage} {done}/{total}");
        let (binary, resources) = ready(&client, &progress, &log).await.unwrap();
        println!("binary: {}", binary.display());
        println!("resources: {}", resources.display());
        assert!(binary.is_file());
        assert!(is_prepared(&resources));
    }
}
