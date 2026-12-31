//! Installs one Minecraft version: its client jar, libraries (with cached native extraction),
//! asset objects and logging config. Uses streaming downloads, bounded adaptive concurrency,
//! atomic NTFS-safe replacement, and incremental validation stamps.

use super::{ASSET_BASE, LIBRARY_BASE, assets_dir, err, libraries_dir, version_json, versions_dir};
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Reports `(stage, done, total)`.
pub type Progress = dyn Fn(&str, usize, usize) + Send + Sync;

const NATIVES_STAMP_FILE: &str = ".fugo-natives-stamp.json";

/// What a launch needs from the installed version.
pub struct Installed {
    pub version_json: Value,
    pub client_jar: PathBuf,
    /// Library jars, without the client jar (deduplicated).
    pub classpath: Vec<PathBuf>,
    pub natives_dir: PathBuf,
    /// Value for `${assets_root}`.
    pub assets_root: PathBuf,
    pub asset_index: String,
    /// The logging argument (`-Dlog4j...=${path}`) and its config file.
    pub log_config: Option<(String, PathBuf)>,
    pub java_major: u32,
    pub cache_hit: bool,
    pub natives_cache_hit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct NativeStampEntry {
    path: String,
    size: u64,
    modified_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct NativesStamp {
    os: String,
    arch: String,
    entries: Vec<NativeStampEntry>,
}

/// Mojang's OS names for the running platform.
pub fn os_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}

pub fn arch_bits() -> &'static str {
    if cfg!(target_pointer_width = "64") { "64" } else { "32" }
}

fn rule_arch_matches(arch: &str) -> bool {
    match arch.to_ascii_lowercase().as_str() {
        "x86" => cfg!(target_pointer_width = "32"),
        "x86_64" | "amd64" => cfg!(target_arch = "x86_64"),
        "arm64" | "aarch64" => cfg!(target_arch = "aarch64"),
        _ => true,
    }
}

/// Mojang's rule list: the last matching rule decides, and no match means not allowed.
/// Feature flags (demo, custom resolution, quick play) are all off here.
pub fn rules_allow(rules: Option<&Value>) -> bool {
    let Some(rules) = rules.and_then(Value::as_array) else {
        return true;
    };
    let mut allowed = false;
    for rule in rules {
        let os_ok = match rule.get("os") {
            None => true,
            Some(os) => {
                let name_ok = os
                    .get("name")
                    .and_then(Value::as_str)
                    .is_none_or(|n| n == os_name());
                let arch_ok = os
                    .get("arch")
                    .and_then(Value::as_str)
                    .is_none_or(rule_arch_matches);
                name_ok && arch_ok
            }
        };
        let features_ok = rule
            .get("features")
            .and_then(Value::as_object)
            .is_none_or(|f| f.values().all(|v| v.as_bool() == Some(false)));
        if os_ok && features_ok {
            allowed = rule.get("action").and_then(Value::as_str) == Some("allow");
        }
    }
    allowed
}

/// `group:artifact:version[:classifier]` as a path under the libraries folder.
pub fn maven_path(name: &str, classifier: Option<&str>) -> Option<String> {
    let mut parts = name.split(':');
    let group = parts.next()?.replace('.', "/");
    let artifact = parts.next()?;
    let version = parts.next()?;
    let suffix = match classifier {
        Some(c) => format!("-{c}"),
        None => match parts.next() {
            Some(c) => format!("-{c}"),
            None => String::new(),
        },
    };
    Some(format!("{group}/{artifact}/{version}/{artifact}-{version}{suffix}.jar"))
}

fn sha1_file(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(format!("{:x}", hasher.finalize()))
}

fn file_non_empty(path: &Path) -> bool {
    std::fs::metadata(path).map(|m| m.is_file() && m.len() > 0).unwrap_or(false)
}

async fn has_good_copy(path: &Path, sha1: Option<&str>, verify_hash: bool) -> bool {
    let path_owned = path.to_path_buf();
    let sha1_owned = sha1.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        if !file_non_empty(&path_owned) {
            return false;
        }
        if verify_hash
            && let Some(expected) = sha1_owned
        {
            return sha1_file(&path_owned).is_some_and(|got| got.eq_ignore_ascii_case(&expected));
        }
        true
    })
    .await
    .unwrap_or(false)
}

/// Streams `url` to `dest` (computing SHA-1 on the fly without buffering whole files in RAM)
/// unless a non-empty copy is already present.
pub async fn download(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha1: Option<&str>,
) -> Result<(), String> {
    // Fast skip when a non-empty file is already on disk.
    if has_good_copy(dest, sha1, false).await {
        return Ok(());
    }
    download_streaming(client, url, dest, sha1).await
}

/// Always downloads (or verifies if `sha1` matches) using chunked streaming writes and atomic rename.
pub async fn download_verified(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha1: Option<&str>,
) -> Result<(), String> {
    if has_good_copy(dest, sha1, sha1.is_some()).await {
        return Ok(());
    }
    download_streaming(client, url, dest, sha1).await
}

async fn download_streaming(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha1: Option<&str>,
) -> Result<(), String> {
    if let Some(dir) = dest.parent()
        && !dir.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(dir).await.map_err(err)?;
    }

    let response = client
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Download failed for {url}: {e}"))?;

    let tmp = crate::platform::temp_sibling(dest, "dl");
    let mut file = std::fs::File::create(&tmp).map_err(err)?;
    let mut hasher = Sha1::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = crate::platform::remove_file_retry(&tmp);
                return Err(format!("Download interrupted for {url}: {e}"));
            }
        };
        if sha1.is_some() {
            hasher.update(&chunk);
        }
        if let Err(e) = file.write_all(&chunk) {
            drop(file);
            let _ = crate::platform::remove_file_retry(&tmp);
            return Err(err(e));
        }
    }
    if let Err(e) = file.sync_data() {
        drop(file);
        let _ = crate::platform::remove_file_retry(&tmp);
        return Err(err(e));
    }
    drop(file);

    if let Some(expected) = sha1 {
        let digest = format!("{:x}", hasher.finalize());
        if !digest.eq_ignore_ascii_case(expected) {
            let _ = crate::platform::remove_file_retry(&tmp);
            return Err(format!("Checksum mismatch for {url}"));
        }
    }

    if let Err(e) = crate::platform::rename_retry(&tmp, dest) {
        let _ = crate::platform::remove_file_retry(&tmp);
        return Err(err(e));
    }
    Ok(())
}

struct Job {
    url: String,
    dest: PathBuf,
    sha1: Option<String>,
}

async fn download_all(
    client: &reqwest::Client,
    jobs: Vec<Job>,
    stage: &str,
    progress: &Progress,
) -> Result<(), String> {
    // Check file existence in a blocking thread so thousands of NTFS stat calls don't stall async workers.
    let needed: Vec<Job> = tokio::task::spawn_blocking(move || {
        jobs.into_iter()
            .filter(|j| !file_non_empty(&j.dest))
            .collect()
    })
    .await
    .map_err(err)?;

    if needed.is_empty() {
        return Ok(());
    }

    let total = needed.len();
    let concurrency = crate::platform::adaptive_download_concurrency();
    progress(stage, 0, total);
    let mut downloads = stream::iter(needed.into_iter().map(|job| {
        let client = client.clone();
        async move { download_streaming(&client, &job.url, &job.dest, job.sha1.as_deref()).await }
    }))
    .buffer_unordered(concurrency);
    let mut done = 0usize;
    let step = concurrency.max(4);
    while let Some(result) = downloads.next().await {
        result?;
        done += 1;
        if done.is_multiple_of(step) || done == total {
            progress(stage, done, total);
        }
    }
    Ok(())
}

fn build_natives_stamp(natives: &[(PathBuf, Vec<String>)]) -> NativesStamp {
    let mut entries = Vec::with_capacity(natives.len());
    for (jar, _) in natives {
        let meta = std::fs::metadata(jar).ok();
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified_secs = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        entries.push(NativeStampEntry {
            path: jar.to_string_lossy().into_owned(),
            size,
            modified_secs,
        });
    }
    NativesStamp {
        os: os_name().to_string(),
        arch: std::env::consts::ARCH.to_string(),
        entries,
    }
}

fn natives_cache_valid(natives_dir: &Path, expected: &NativesStamp) -> bool {
    if expected.entries.is_empty() {
        return true;
    }
    let stamp_path = natives_dir.join(NATIVES_STAMP_FILE);
    let Ok(text) = std::fs::read_to_string(&stamp_path) else {
        return false;
    };
    let Ok(saved) = serde_json::from_str::<NativesStamp>(&text) else {
        return false;
    };
    if &saved != expected {
        return false;
    }
    // Verify natives_dir has at least one extracted file besides the stamp.
    std::fs::read_dir(natives_dir)
        .ok()
        .is_some_and(|entries| {
            entries.flatten().any(|e| e.file_name() != NATIVES_STAMP_FILE)
        })
}

/// Extracts a native library jar, skipping `META-INF` and the entries it excludes.
/// Skips rewriting identical files if a file with the same size is already extracted and locked on Windows.
fn extract_natives(jar: &Path, dest: &Path, exclude: &[String]) -> Result<(), String> {
    let file = std::fs::File::open(jar).map_err(err)?;
    let mut archive = zip::ZipArchive::new(file).map_err(err)?;
    std::fs::create_dir_all(dest).map_err(err)?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(err)?;
        let name = entry.name().to_string();
        if entry.is_dir() || name.starts_with("META-INF") || exclude.iter().any(|e| name.starts_with(e.as_str())) {
            continue;
        }
        let Some(relative) = entry.enclosed_name() else {
            continue;
        };
        let out = dest.join(relative);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(err)?;
        }
        // Avoid overwriting an identical DLL that may be mapped by another running instance.
        if let Ok(meta) = std::fs::metadata(&out)
            && meta.is_file()
            && meta.len() == entry.size()
            && meta.len() > 0
        {
            continue;
        }
        let tmp = crate::platform::temp_sibling(&out, "native");
        let copy_res = (|| -> std::io::Result<()> {
            let mut writer = std::fs::File::create(&tmp)?;
            std::io::copy(&mut entry, &mut writer)?;
            Ok(())
        })();
        if let Err(e) = copy_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(err(e));
        }
        if let Err(e) = crate::platform::rename_retry(&tmp, &out) {
            let _ = std::fs::remove_file(&tmp);
            // On Windows, if another running MC instance holds the DLL open with matching size we already skipped above;
            // otherwise surface the real error.
            return Err(err(e));
        }
    }
    Ok(())
}

fn ensure_natives_extracted(natives_dir: &Path, natives: &[(PathBuf, Vec<String>)]) -> Result<bool, String> {
    std::fs::create_dir_all(natives_dir).map_err(err)?;
    if natives.is_empty() {
        return Ok(true);
    }
    let stamp = build_natives_stamp(natives);
    if natives_cache_valid(natives_dir, &stamp) {
        return Ok(true);
    }
    for (jar, exclude) in natives {
        extract_natives(jar, natives_dir, exclude)?;
    }
    if let Ok(json) = serde_json::to_vec(&stamp) {
        let _ = crate::platform::atomic_write(&natives_dir.join(NATIVES_STAMP_FILE), &json);
    }
    Ok(false)
}

/// Collects resolved classpath libraries and native jars for the current OS & architecture.
fn collect_libraries(
    json: &Value,
    libraries: &Path,
) -> (Vec<PathBuf>, Vec<Job>, Vec<(PathBuf, Vec<String>)>) {
    let os = os_name();
    let mut seen_cp = HashSet::new();
    let mut classpath = Vec::new();
    let mut jobs = Vec::new();
    let mut natives = Vec::new();
    let library_list = json
        .get("libraries")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    for lib in library_list {
        if !rules_allow(lib.get("rules")) {
            continue;
        }
        let name = lib.get("name").and_then(Value::as_str).unwrap_or_default();

        // Main artifact goes on the classpath (deduplicated).
        let artifact = lib.pointer("/downloads/artifact").cloned().or_else(|| {
            let path = maven_path(name, None)?;
            let base = lib.get("url").and_then(Value::as_str).unwrap_or(LIBRARY_BASE);
            Some(serde_json::json!({ "path": path, "url": format!("{base}{path}") }))
        });
        if let Some(artifact) = artifact
            && let (Some(path), Some(url)) = (
                artifact.get("path").and_then(Value::as_str),
                artifact.get("url").and_then(Value::as_str),
            )
        {
            let dest = libraries.join(path);
            if seen_cp.insert(dest.clone()) {
                jobs.push(Job {
                    url: url.to_string(),
                    dest: dest.clone(),
                    sha1: artifact.get("sha1").and_then(Value::as_str).map(String::from),
                });
                classpath.push(dest);
            }
        }

        // Older libraries ship natives as a classifier jar, which is extracted and cached.
        let classifier = lib
            .get("natives")
            .and_then(|n| n.get(os))
            .and_then(Value::as_str)
            .map(|c| c.replace("${arch}", arch_bits()));
        if let Some(classifier) = classifier {
            let native = lib
                .pointer(&format!("/downloads/classifiers/{classifier}"))
                .cloned()
                .or_else(|| {
                    let path = maven_path(name, Some(&classifier))?;
                    let base = lib.get("url").and_then(Value::as_str).unwrap_or(LIBRARY_BASE);
                    Some(serde_json::json!({ "path": path, "url": format!("{base}{path}") }))
                });
            if let Some(native) = native
                && let (Some(path), Some(url)) = (
                    native.get("path").and_then(Value::as_str),
                    native.get("url").and_then(Value::as_str),
                )
            {
                let dest = libraries.join(path);
                jobs.push(Job {
                    url: url.to_string(),
                    dest: dest.clone(),
                    sha1: native.get("sha1").and_then(Value::as_str).map(String::from),
                });
                let exclude: Vec<String> = lib
                    .pointer("/extract/exclude")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();
                natives.push((dest, exclude));
            }
        }
    }

    (classpath, jobs, natives)
}

fn resolve_assets_root(json: &Value, assets: &Path, game_dir: &Path, asset_index: &str) -> PathBuf {
    let maps_to_resources = json.pointer("/assetIndex/map_to_resources").and_then(Value::as_bool) == Some(true);
    let is_virtual = json.pointer("/assetIndex/virtual").and_then(Value::as_bool) == Some(true);
    if maps_to_resources {
        game_dir.join("resources")
    } else if is_virtual {
        assets.join("virtual").join(asset_index)
    } else {
        assets.to_path_buf()
    }
}

fn resolve_log_config(json: &Value, assets: &Path) -> Option<(String, PathBuf, String, Option<String>)> {
    let logging = json.pointer("/logging/client")?;
    let file = logging.get("file")?;
    let file_id = file.get("id").and_then(Value::as_str).unwrap_or("client.xml");
    let dest = assets.join("log_configs").join(file_id);
    let argument = logging
        .get("argument")
        .and_then(Value::as_str)
        .unwrap_or("-Dlog4j.configurationFile=${path}")
        .to_string();
    let url = file.get("url").and_then(Value::as_str).unwrap_or_default().to_string();
    let sha1 = file.get("sha1").and_then(Value::as_str).map(String::from);
    Some((argument, dest, url, sha1))
}

/// Fast-path verification run on a blocking thread: checks client jar, classpath jars,
/// native jars, asset index JSON, and log config file without touching the network.
fn fast_path_ready(
    client_jar: &Path,
    lib_jobs: &[Job],
    asset_index_path: &Path,
    log_config_path: Option<&Path>,
) -> bool {
    if !file_non_empty(client_jar) {
        return false;
    }
    if !file_non_empty(asset_index_path) {
        return false;
    }
    if let Some(log_path) = log_config_path
        && !file_non_empty(log_path)
    {
        return false;
    }
    lib_jobs.iter().all(|j| file_non_empty(&j.dest))
}

pub async fn install(
    client: &reqwest::Client,
    id: &str,
    game_dir: &Path,
    progress: &Progress,
) -> Result<Installed, String> {
    let version_dir = versions_dir().join(id);
    let client_jar = version_dir.join(format!("{id}.jar"));
    let version_json_file = version_dir.join(format!("{id}.json"));
    let natives_dir = version_dir.join("natives");
    let libraries = libraries_dir();
    let assets = assets_dir();

    // Fast path: if version JSON, client jar, all libraries, asset index, and log config exist on disk,
    // verify/reuse cached natives and skip scanning/downloading thousands of asset objects.
    if file_non_empty(&client_jar)
        && file_non_empty(&version_json_file)
        && let Ok(bytes) = tokio::fs::read(&version_json_file).await
        && let Ok(json) = serde_json::from_slice::<Value>(&bytes)
    {
        let (classpath, lib_jobs, natives) = collect_libraries(&json, &libraries);
        let asset_index = json
            .pointer("/assetIndex/id")
            .and_then(Value::as_str)
            .unwrap_or("legacy")
            .to_string();
        let index_path = assets.join("indexes").join(format!("{asset_index}.json"));
        let log_cfg = resolve_log_config(&json, &assets);
        let log_path = log_cfg.as_ref().map(|(_, p, _, _)| p.clone());
        let client_jar_check = client_jar.clone();
        let index_check = index_path.clone();

        let ready = tokio::task::spawn_blocking(move || {
            fast_path_ready(&client_jar_check, &lib_jobs, &index_check, log_path.as_deref())
        })
        .await
        .unwrap_or(false);

        if ready {
            let natives_dir_clone = natives_dir.clone();
            let natives_cache_hit =
                tokio::task::spawn_blocking(move || ensure_natives_extracted(&natives_dir_clone, &natives))
                    .await
                    .map_err(err)??;
            let assets_root = resolve_assets_root(&json, &assets, game_dir, &asset_index);
            let java_major = json
                .pointer("/javaVersion/majorVersion")
                .and_then(Value::as_u64)
                .unwrap_or(8) as u32;
            let log_config = log_cfg.map(|(arg, dest, _, _)| (arg, dest));
            progress("Ready", 1, 1);
            return Ok(Installed {
                version_json: json,
                client_jar,
                classpath,
                natives_dir,
                assets_root,
                asset_index,
                log_config,
                java_major,
                cache_hit: true,
                natives_cache_hit,
            });
        }
    }

    let json = version_json(client, id).await?;

    // Client jar.
    let client_info = json
        .pointer("/downloads/client")
        .ok_or_else(|| format!("Version {id} has no client download"))?;
    download(
        client,
        client_info.get("url").and_then(Value::as_str).unwrap_or_default(),
        &client_jar,
        client_info.get("sha1").and_then(Value::as_str),
    )
    .await?;

    // Libraries + native jars.
    let (classpath, jobs, natives) = collect_libraries(&json, &libraries);
    download_all(client, jobs, "Libraries", progress).await?;

    let natives_dir_clone = natives_dir.clone();
    let natives_cache_hit =
        tokio::task::spawn_blocking(move || ensure_natives_extracted(&natives_dir_clone, &natives))
            .await
            .map_err(err)??;

    // Asset index and objects (deduplicated by hash).
    let index_info = json
        .get("assetIndex")
        .ok_or_else(|| format!("Version {id} has no asset index"))?;
    let asset_index = index_info
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("legacy")
        .to_string();
    let index_path = assets.join("indexes").join(format!("{asset_index}.json"));
    download(
        client,
        index_info.get("url").and_then(Value::as_str).unwrap_or_default(),
        &index_path,
        index_info.get("sha1").and_then(Value::as_str),
    )
    .await?;
    let index: Value =
        serde_json::from_slice(&tokio::fs::read(&index_path).await.map_err(err)?).map_err(err)?;
    let objects = index
        .get("objects")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut seen_hashes = HashSet::with_capacity(objects.len());
    let mut asset_jobs = Vec::with_capacity(objects.len());
    for o in objects.values() {
        let Some(hash) = o.get("hash").and_then(Value::as_str) else {
            continue;
        };
        if hash.len() >= 2 && seen_hashes.insert(hash) {
            asset_jobs.push(Job {
                url: format!("{ASSET_BASE}/{}/{hash}", &hash[..2]),
                dest: assets.join("objects").join(&hash[..2]).join(hash),
                sha1: Some(hash.to_string()),
            });
        }
    }
    download_all(client, asset_jobs, "Assets", progress).await?;

    // Pre-1.6 versions read their sounds from folders: copy the objects by name.
    let maps_to_resources = index.get("map_to_resources").and_then(Value::as_bool) == Some(true);
    let is_virtual = index.get("virtual").and_then(Value::as_bool) == Some(true);
    let assets_root = if maps_to_resources {
        game_dir.join("resources")
    } else if is_virtual {
        assets.join("virtual").join(&asset_index)
    } else {
        assets.clone()
    };
    if maps_to_resources || is_virtual {
        let objects_root = assets.join("objects");
        let root_clone = assets_root.clone();
        tokio::task::spawn_blocking(move || -> Result<(), String> {
            for (name, object) in &objects {
                let Some(hash) = object.get("hash").and_then(Value::as_str) else {
                    continue;
                };
                if hash.len() < 2 {
                    continue;
                }
                let Some(rel) = crate::platform::safe_relative_path(name) else {
                    continue;
                };
                let target = root_clone.join(rel);
                if file_non_empty(&target) {
                    continue;
                }
                if let Some(dir) = target.parent() {
                    std::fs::create_dir_all(dir).map_err(err)?;
                }
                let source = objects_root.join(&hash[..2]).join(hash);
                std::fs::copy(&source, &target).map_err(err)?;
            }
            Ok(())
        })
        .await
        .map_err(err)??;
    }

    // Logging config (log4j), referenced by the version's JVM arguments.
    let log_config = match resolve_log_config(&json, &assets) {
        Some((argument, dest, url, sha1)) => {
            download(client, &url, &dest, sha1.as_deref()).await?;
            Some((argument, dest))
        }
        None => None,
    };

    let java_major = json
        .pointer("/javaVersion/majorVersion")
        .and_then(Value::as_u64)
        .unwrap_or(8) as u32;

    progress("Ready", 1, 1);
    Ok(Installed {
        version_json: json,
        client_jar,
        classpath,
        natives_dir,
        assets_root,
        asset_index,
        log_config,
        java_major,
        cache_hit: false,
        natives_cache_hit,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        NativesStamp, build_natives_stamp, ensure_natives_extracted, maven_path,
        natives_cache_valid, rules_allow,
    };
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn maven_names_become_library_paths() {
        assert_eq!(
            maven_path("org.lwjgl:lwjgl:3.3.1", None).as_deref(),
            Some("org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar")
        );
        assert_eq!(
            maven_path("org.lwjgl:lwjgl:3.3.1", Some("natives-linux")).as_deref(),
            Some("org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-linux.jar")
        );
    }

    #[test]
    fn rules_pick_the_last_match_and_default_to_disallow() {
        let other_os = if cfg!(windows) { "linux" } else { "windows" };
        let only_other = json!([{ "action": "allow", "os": { "name": other_os } }]);
        assert!(!rules_allow(Some(&only_other)));

        let allow_then_block = json!([
            { "action": "allow" },
            { "action": "disallow", "os": { "name": other_os } }
        ]);
        assert!(rules_allow(Some(&allow_then_block)));

        let demo_only = json!([{ "action": "allow", "features": { "is_demo_user": true } }]);
        assert!(!rules_allow(Some(&demo_only)));
        assert!(rules_allow(None));
    }

    #[test]
    fn natives_extraction_is_cached_until_jar_changes() {
        let dir = std::env::temp_dir().join(format!("fugo-natives-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let jar = dir.join("test-natives.jar");
        let natives_dir = dir.join("natives");

        {
            let file = std::fs::File::create(&jar).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("META-INF/MANIFEST.MF", zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"Manifest-Version: 1.0\n").unwrap();
            zip.start_file("lwjgl.dll", zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"dummy-dll-bytes").unwrap();
            zip.finish().unwrap();
        }

        let natives = vec![(jar.clone(), vec![])];
        let first_hit = ensure_natives_extracted(&natives_dir, &natives).unwrap();
        assert!(!first_hit);
        assert!(natives_dir.join("lwjgl.dll").is_file());
        assert!(!natives_dir.join("META-INF/MANIFEST.MF").exists());

        let stamp: NativesStamp = build_natives_stamp(&natives);
        assert!(natives_cache_valid(&natives_dir, &stamp));

        let second_hit = ensure_natives_extracted(&natives_dir, &natives).unwrap();
        assert!(second_hit);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
