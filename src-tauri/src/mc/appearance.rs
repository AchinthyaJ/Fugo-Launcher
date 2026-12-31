//! Puts the player's skin and cape where the in-game death-client mod reads them: the instance's
//! `config/death-client` folder, with a `death-client.json` that says which files to use.

use base64::Engine;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The skin service (Yggdrasil-compatible): skins are uploaded here and the game reads them via authlib-injector.
pub const SKIN_SERVER: &str = "https://aether.aetherservers.workers.dev/";
const AUTHLIB_URL: &str =
    "https://github.com/yushijinhun/authlib-injector/releases/download/v1.2.8/authlib-injector-1.2.8.jar";

/// Downloads authlib-injector once and returns its path.
pub async fn authlib_injector(client: &reqwest::Client) -> Result<PathBuf, String> {
    let dest = crate::settings::get_app_dir().join("authlib-injector-1.2.8.jar");
    super::install::download(client, AUTHLIB_URL, &dest, None).await?;
    Ok(dest)
}

/// A PNG from a data URL, or fetched from a web URL.
async fn load_png(client: &reqwest::Client, source: &str) -> Result<Vec<u8>, String> {
    if source.starts_with("data:") {
        return decode_png(source);
    }
    if source.starts_with("https://") || source.starts_with("http://") {
        let bytes = client
            .get(source)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.to_string())?
            .bytes()
            .await
            .map_err(|e| e.to_string())?;
        return Ok(bytes.to_vec());
    }
    Err("Skins and capes must be PNG images".to_string())
}

/// Sends a PNG to the skin service as a multipart upload.
async fn put_png(client: &reqwest::Client, url: String, field: &str, png: Vec<u8>, extra: &[(&str, &str)]) -> Result<(), String> {
    let boundary = "fugoSkinBoundary";
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{field}.png\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(&png);
    for (name, value) in extra {
        body.extend_from_slice(
            format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}").as_bytes(),
        );
    }
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    client
        .put(url)
        .header("Content-Type", format!("multipart/form-data; boundary={boundary}"))
        .body(body)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Writes the account's skin and cape where the Horizon Rust game reads them, and returns the
/// environment variables that point at them. The game draws them on the local player.
pub async fn horizon_env(client: &reqwest::Client, account: &crate::models::Account) -> Vec<(&'static str, String)> {
    let dir = crate::settings::get_app_dir().join("skins");
    if std::fs::create_dir_all(&dir).is_err() {
        return Vec::new();
    }
    let safe_name = crate::platform::sanitize_filename(
        &account.username.to_ascii_lowercase(),
        "player",
        32,
    );
    let mut env = Vec::new();
    if let Some(skin) = account.skin_url.as_deref()
        && let Ok(png) = load_png(client, skin).await
    {
        let path = dir.join(format!("{safe_name}.png"));
        if crate::platform::atomic_write(&path, &png).is_ok() {
            env.push(("HORIZON_OFFLINE_SKIN", path.to_string_lossy().into_owned()));
            let model = if account.skin_slim { "slim" } else { "classic" };
            env.push(("HORIZON_OFFLINE_SKIN_MODEL", model.to_string()));
        }
    }
    if let Some(cape) = account.cape_data.as_deref()
        && let Ok(png) = load_png(client, cape).await
    {
        let path = dir.join(format!("{safe_name}.cape.png"));
        if crate::platform::atomic_write(&path, &png).is_ok() {
            env.push(("HORIZON_OFFLINE_CAPE", path.to_string_lossy().into_owned()));
        }
    }
    env
}

/// Returns cached Base64-encoded Yggdrasil metadata from `SKIN_SERVER` (refreshed at most daily)
/// so `authlib-injector` does not need to fetch root metadata on every game launch.
pub async fn prefetched_metadata(client: &reqwest::Client) -> Option<String> {
    let cache = crate::settings::get_app_dir().join("skin-server-meta.json");
    let fresh = fs::metadata(&cache)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < Duration::from_secs(86_400));
    if fresh && let Ok(bytes) = fs::read(&cache) {
        return Some(base64::engine::general_purpose::STANDARD.encode(bytes));
    }

    if let Ok(resp) = client.get(SKIN_SERVER).timeout(Duration::from_secs(4)).send().await
        && let Ok(ok) = resp.error_for_status()
        && let Ok(bytes) = ok.bytes().await
    {
        let _ = crate::platform::atomic_write(&cache, &bytes);
        return Some(base64::engine::general_purpose::STANDARD.encode(bytes));
    }

    fs::read(&cache)
        .ok()
        .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn upload_cache_path() -> PathBuf {
    crate::settings::get_app_dir().join("appearance-upload-cache.json")
}

fn read_upload_cache(path: &Path) -> HashMap<String, String> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn should_skip_upload(path: &Path, key: &str, signature: &str) -> bool {
    read_upload_cache(path).get(key).map(String::as_str) == Some(signature)
}

fn record_upload(path: &Path, key: String, signature: String) {
    let mut map = read_upload_cache(path);
    map.insert(key, signature);
    if let Ok(json) = serde_json::to_vec_pretty(&map) {
        let _ = crate::platform::atomic_write(path, &json);
    }
}

fn digest_signature(prefix: &str, bytes: &[u8]) -> String {
    let hex = format!("{:x}", Sha256::digest(bytes));
    format!("{prefix}:{hex}")
}

/// Uploads a skin only when the username, model, or PNG bytes changed since the last upload.
pub async fn upload_skin(client: &reqwest::Client, username: &str, source: &str, model: &str) -> Result<(), String> {
    let png = load_png(client, source).await?;
    let cache = upload_cache_path();
    let key = format!("skin:{}", username.to_ascii_lowercase());
    let sig = digest_signature(model, &png);
    if should_skip_upload(&cache, &key, &sig) {
        return Ok(());
    }
    let url = format!("{SKIN_SERVER}api/skins/{}", urlencoding::encode(username));
    put_png(client, url, "skin", png, &[("model", model)]).await?;
    record_upload(&cache, key, sig);
    Ok(())
}

/// Uploads a cape only when the username or PNG bytes changed since the last upload.
pub async fn upload_cape(client: &reqwest::Client, username: &str, source: &str) -> Result<(), String> {
    let png = load_png(client, source).await?;
    let cache = upload_cache_path();
    let key = format!("cape:{}", username.to_ascii_lowercase());
    let sig = digest_signature("cape", &png);
    if should_skip_upload(&cache, &key, &sig) {
        return Ok(());
    }
    let url = format!("{SKIN_SERVER}api/capes/{}", urlencoding::encode(username));
    put_png(client, url, "cape", png, &[]).await?;
    record_upload(&cache, key, sig);
    Ok(())
}

const PNG_PREFIX: &str = "data:image/png;base64,";

fn decode_png(data: &str) -> Result<Vec<u8>, String> {
    let body = data
        .strip_prefix(PNG_PREFIX)
        .ok_or("Skins and capes must be PNG images")?;
    base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|e| e.to_string())
}

/// Writes the skin and cape (or removes them when absent) and the config the mod reads.
pub fn deploy(game_dir: &Path, skin: Option<&str>, cape: Option<&str>) -> Result<(), String> {
    let config = game_dir.join("config").join("death-client");
    let skins = config.join("skins");
    let capes = config.join("capes");
    fs::create_dir_all(&skins).map_err(|e| e.to_string())?;
    fs::create_dir_all(&capes).map_err(|e| e.to_string())?;

    let skin_enabled = place(skin, &skins.join("skin.png"))?;
    let cape_enabled = place(cape, &capes.join("cape.png"))?;

    let text = serde_json::to_vec_pretty(&json!({
        "skinFile": "skin.png",
        "capeFile": "cape.png",
        "skinEnabled": skin_enabled,
        "capeEnabled": cape_enabled,
    }))
    .map_err(|e| e.to_string())?;
    crate::platform::atomic_write(&config.join("death-client.json"), &text)
}

/// Writes `data` to `path` when there is one; otherwise removes any old copy. Returns whether it's in use.
fn place(data: Option<&str>, path: &Path) -> Result<bool, String> {
    match data {
        Some(d) => {
            let bytes = decode_png(d)?;
            crate::platform::atomic_write(path, &bytes)?;
            Ok(true)
        }
        None => {
            let _ = crate::platform::remove_file_retry(path);
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{deploy, digest_signature, record_upload, should_skip_upload};
    use base64::Engine;
    use std::fs;

    #[test]
    fn skin_and_cape_are_written_with_their_config() {
        let dir = std::env::temp_dir().join(format!("fugo-appearance-{}", uuid::Uuid::new_v4()));
        let png = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b"\x89PNG-test"));
        deploy(&dir, Some(&png), None).unwrap();
        let config = dir.join("config/death-client");
        assert_eq!(fs::read(config.join("skins/skin.png")).unwrap(), b"\x89PNG-test");
        assert!(!config.join("capes/cape.png").exists());
        let json: serde_json::Value = serde_json::from_str(&fs::read_to_string(config.join("death-client.json")).unwrap()).unwrap();
        assert_eq!(json["skinEnabled"], true);
        assert_eq!(json["capeEnabled"], false);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn skips_repeat_upload_when_skin_signature_matches() {
        let dir = std::env::temp_dir().join(format!("fugo-upload-cache-{}", uuid::Uuid::new_v4()));
        let cache = dir.join("appearance-upload-cache.json");
        let sig1 = digest_signature("classic", b"png-bytes-1");
        let sig2 = digest_signature("slim", b"png-bytes-1");

        assert!(!should_skip_upload(&cache, "skin:steve", &sig1));
        record_upload(&cache, "skin:steve".into(), sig1.clone());
        assert!(should_skip_upload(&cache, "skin:steve", &sig1));
        assert!(!should_skip_upload(&cache, "skin:steve", &sig2));

        let _ = fs::remove_dir_all(&dir);
    }
}
