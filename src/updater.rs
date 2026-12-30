//! Self-updater: checks GitHub Releases, downloads `ym-rs.exe`, verifies its
//! SHA-256 against `SHA256SUMS.txt` and swaps the running executable on the
//! next start (or immediately when the user agrees to restart).
//!
//! No extra crates: WinHTTP from `crate::winhttp`, SHA-256 from `crate::sha256`
//! and `serde_json` for the GitHub API response.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const GITHUB_REPO: &str = "El0Dimasso/ym-rs";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_API: &str = "https://api.github.com/repos/El0Dimasso/ym-rs/releases/latest";
pub const APP_ASSET_NAME: &str = "ym-rs.exe";
pub const SUMS_ASSET_NAME: &str = "SHA256SUMS.txt";
/// How often the app quietly asks GitHub for a new release.
pub const CHECK_INTERVAL_MS: u64 = 24 * 60 * 60 * 1000;
/// Retry interval after a failed automatic check.
pub const CHECK_RETRY_MS: u64 = 30 * 60 * 1000;
const RELEASE_FALLBACK_PAGE: &str = "https://github.com/El0Dimasso/ym-rs/releases/latest";

#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseInfo {
    /// Version without the leading `v`, e.g. `0.2.0`.
    pub version: String,
    pub tag: String,
    pub notes: String,
    pub html_url: String,
    /// Direct download URL of `ym-rs.exe`.
    pub asset_url: String,
    pub asset_size: u64,
    pub sums_url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingUpdate {
    pub path: String,
    pub version: String,
    pub sha256: String,
}

/// What the update overlay in `views.rs` is currently doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdatePhase {
    Idle,
    Available,
    Downloading,
    Ready,
    Error,
}

/// Transient state of the self-updater inside `App`.
#[derive(Clone, Debug)]
pub struct UpdateUi {
    pub phase: UpdatePhase,
    pub info: Option<ReleaseInfo>,
    pub checking: bool,
    pub manual_check: bool,
    pub status: Option<String>,
    pub error: Option<String>,
    pub done: u64,
    pub total: u64,
    pub ready_path: Option<String>,
    pub ready_version: Option<String>,
}

impl Default for UpdateUi {
    fn default() -> Self {
        UpdateUi {
            phase: UpdatePhase::Idle,
            info: None,
            checking: false,
            manual_check: false,
            status: None,
            error: None,
            done: 0,
            total: 0,
            ready_path: None,
            ready_version: None,
        }
    }
}

impl UpdateUi {
    pub fn modal(&self) -> bool {
        !matches!(self.phase, UpdatePhase::Idle)
    }
}

/// Messages from the background update threads to the UI.
#[derive(Debug)]
pub enum UpdateEvent {
    CheckDone {
        manual: bool,
        result: Result<Option<ReleaseInfo>, String>,
    },
    DownloadProgress {
        done: u64,
        total: u64,
    },
    DownloadDone {
        version: String,
        result: Result<String, String>,
    },
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Parses `0.2.0`, `v0.2.0`, `0.2.0-rc1` (suffix ignored) into a numeric triple.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next().unwrap_or("");
    let mut it = core.split('.');
    let major = it.next()?.parse::<u64>().ok()?;
    let minor = it.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = it.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

/// True when `latest` is strictly newer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Finds `<sha256>  <name>` (sha256sum output, optional `*` before the name)
/// and returns the lowercase hex digest.
pub fn parse_sums(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(file) = parts.next() else { continue };
        let file = file.trim_start_matches('*');
        if file == name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Parses the GitHub `releases/latest` JSON into a `ReleaseInfo`.
pub fn parse_github_release(json_text: &str) -> Result<ReleaseInfo, String> {
    let v: serde_json::Value =
        serde_json::from_str(json_text).map_err(|e| format!("ответ GitHub не разобран: {e}"))?;
    if v.get("draft").and_then(|x| x.as_bool()).unwrap_or(false) {
        return Err("последний релиз — черновик".to_string());
    }
    if v.get("prerelease").and_then(|x| x.as_bool()).unwrap_or(false) {
        return Err("последний релиз — предварительный".to_string());
    }
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "в ответе GitHub нет tag_name".to_string())?
        .to_string();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if parse_version(&version).is_none() {
        return Err(format!("непонятная версия релиза «{tag}»"));
    }
    let notes = v.get("body").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let html_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .unwrap_or(RELEASE_FALLBACK_PAGE)
        .to_string();
    let asset_url = v
        .get("browser_download_url")
        .and_then(|x| x.as_str())
        .map(str::to_string);
    let assets = v.get("assets").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut app_url = None;
    let mut app_size = 0u64;
    let mut sums_url = None;
    for a in &assets {
        let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("");
        let url = a
            .get("browser_download_url")
            .and_then(|x| x.as_str())
            .unwrap_or("");
        if name == APP_ASSET_NAME && !url.is_empty() {
            app_url = Some(url.to_string());
            app_size = a.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
        } else if name == SUMS_ASSET_NAME && !url.is_empty() {
            sums_url = Some(url.to_string());
        }
    }
    let _ = asset_url;
    let asset_url = app_url.ok_or_else(|| format!("в релизе {tag} нет файла {APP_ASSET_NAME}"))?;
    let sums_url =
        sums_url.ok_or_else(|| format!("в релизе {tag} нет файла {SUMS_ASSET_NAME}"))?;
    Ok(ReleaseInfo {
        version,
        tag,
        notes,
        html_url,
        asset_url,
        asset_size: app_size,
        sums_url,
    })
}

/// The latest GitHub release, if it is newer than this build.
pub fn fetch_latest() -> Result<Option<ReleaseInfo>, String> {
    let resp = crate::winhttp::get(
        RELEASES_API,
        &[
            ("User-Agent", "ym-rs"),
            ("Accept", "application/vnd.github+json"),
        ],
        15000,
    )?;
    if resp.status != 200 {
        return Err(format!("GitHub ответил HTTP {}", resp.status));
    }
    let text = String::from_utf8_lossy(&resp.body);
    let info = parse_github_release(&text)?;
    if is_newer(&info.version, CURRENT_VERSION) {
        Ok(Some(info))
    } else {
        Ok(None)
    }
}

pub fn update_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(base).join("ym-rs").join("update")
}

pub fn pending_file() -> PathBuf {
    update_dir().join("pending.json")
}

pub fn saved_file(version: &str) -> PathBuf {
    update_dir().join(format!("ym-rs-{version}.exe"))
}

pub fn pending_to_json(p: &PendingUpdate) -> serde_json::Value {
    serde_json::json!({ "path": p.path, "version": p.version, "sha256": p.sha256 })
}

pub fn pending_from_json(v: &serde_json::Value) -> Option<PendingUpdate> {
    let path = v.get("path")?.as_str()?.to_string();
    let version = v.get("version")?.as_str()?.to_string();
    let sha256 = v.get("sha256")?.as_str()?.to_ascii_lowercase();
    if path.is_empty() || version.is_empty() || sha256.len() != 64 {
        return None;
    }
    Some(PendingUpdate { path, version, sha256 })
}

pub fn save_pending(p: &PendingUpdate) -> Result<(), String> {
    let dir = update_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string(&pending_to_json(p)).map_err(|e| e.to_string())?;
    crate::store::write_atomic(&pending_file(), text.as_bytes())
}

pub fn load_pending() -> Option<PendingUpdate> {
    let bytes = fs::read(pending_file()).ok()?;
    let v = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    pending_from_json(&v)
}

pub fn clear_pending() {
    let _ = fs::remove_file(pending_file());
}

/// Lowercase hex SHA-256 of a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    crate::sha256::sha256(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn sha256_hex_file(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("не удалось прочитать {}: {e}", path.display()))?;
    Ok(sha256_hex(&bytes))
}

/// Checks that the file digest matches the expected SHA-256 (hex, any case).
pub fn verify_checksum(path: &Path, expected_hex: &str) -> Result<(), String> {
    let actual = sha256_hex_file(path)?;
    if actual.eq_ignore_ascii_case(expected_hex.trim()) {
        Ok(())
    } else {
        Err(format!(
            "контрольная сумма не совпала (ожидалось {}, получено {})",
            expected_hex.trim().to_ascii_lowercase(),
            actual
        ))
    }
}

/// Downloads `ym-rs.exe` of `info`, verifies it against `SHA256SUMS.txt` and
/// stores the pending-update marker. Returns `(saved_path, sha256)`.
pub fn download_update(
    info: &ReleaseInfo,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(PathBuf, String), String> {
    let sums_resp = crate::winhttp::get(&info.sums_url, &[("User-Agent", "ym-rs")], 15000)?;
    if sums_resp.status != 200 {
        return Err(format!("SHA256SUMS.txt: HTTP {}", sums_resp.status));
    }
    let sums_text = String::from_utf8_lossy(&sums_resp.body);
    let expected = parse_sums(&sums_text, APP_ASSET_NAME)
        .ok_or_else(|| format!("в {SUMS_ASSET_NAME} нет строки для {APP_ASSET_NAME}"))?;
    let dir = update_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = saved_file(&info.version);
    let path_str = dest.to_string_lossy().to_string();
    let _ = fs::remove_file(&dest);
    crate::winhttp::download_with_progress(
        &info.asset_url,
        &[("User-Agent", "ym-rs")],
        &path_str,
        30000,
        progress,
    )?;
    let actual = sha256_hex_file(&dest)?;
    if !actual.eq_ignore_ascii_case(&expected) {
        let _ = fs::remove_file(&dest);
        return Err(format!(
            "контрольная сумма не совпала (ожидалось {expected}, получено {actual})"
        ));
    }
    save_pending(&PendingUpdate {
        path: path_str,
        version: info.version.clone(),
        sha256: actual.clone(),
    })?;
    Ok((dest, actual))
}

/// Path of the running executable.
pub fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ym-rs.exe"))
}

/// Best-effort cleanup of leftovers from previous updates (`*.old*.exe`, `*.part`).
pub fn cleanup_old_files() {
    let exe = current_exe();
    if let Some(dir) = exe.parent() {
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let low = name.to_ascii_lowercase();
                if low.contains(".old") && low.ends_with(".exe") {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
    }
    if let Ok(rd) = fs::read_dir(update_dir()) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.ends_with(".part") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

/// Replaces `current` with `new`: renames the running exe aside, copies the new
/// one into its place and removes the old file (best effort; rollback on error).
pub fn swap_executable(current: &Path, new: &Path) -> Result<(), String> {
    let stem = current
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("ym-rs");
    let dir = current.parent().unwrap_or_else(|| Path::new("."));
    let mut old = dir.join(format!("{stem}.old.exe"));
    if let Err(_) = fs::remove_file(&old) {
        if old.exists() {
            old = dir.join(format!("{stem}.old-{}.exe", now_ms()));
        }
    }
    fs::rename(current, &old)
        .map_err(|e| format!("не удалось переименовать {}: {e}", current.display()))?;
    match fs::copy(new, current) {
        Ok(_) => {
            let _ = fs::remove_file(&old);
            Ok(())
        }
        Err(e) => {
            let _ = fs::rename(&old, current);
            Err(format!("не удалось записать {}: {e}", current.display()))
        }
    }
}

/// Called at the very start of the GUI binary. Cleans old leftovers and, when
/// a verified pending update is waiting, swaps the exe, starts the new version
/// and returns `true` (the caller must exit the old process).
pub fn resume_pending_at_start() -> bool {
    cleanup_old_files();
    let Some(p) = load_pending() else {
        return false;
    };
    let new_path = PathBuf::from(&p.path);
    let valid_version = is_newer(&p.version, CURRENT_VERSION);
    if !new_path.is_file() || !valid_version {
        clear_pending();
        let _ = fs::remove_file(&new_path);
        return false;
    }
    if verify_checksum(&new_path, &p.sha256).is_err() {
        clear_pending();
        let _ = fs::remove_file(&new_path);
        return false;
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(&p.path));
    if swap_executable(&exe, &new_path).is_err() {
        return false;
    }
    clear_pending();
    let _ = fs::remove_file(&new_path);
    let _ = std::process::Command::new(&exe).arg("--after-update").spawn();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(parse_version("v0.2.1"), Some((0, 2, 1)));
        assert_eq!(parse_version("1.10.0-rc1"), Some((1, 10, 0)));
        assert_eq!(parse_version("0.3"), Some((0, 3, 0)));
        assert_eq!(parse_version("abc"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.1.10", "0.1.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }

    #[test]
    fn parses_sums_file() {
        let text = "B323B6371C239CE3A499C5AE5560005FC016075B47F1B8C8DB1BF3043FF58B14  ym-rs-setup.exe\n\
                    6d21a446657d7d70d88d613627946fb7c167a4358ca2d0e6d618bed882f695ce *ym-rs.exe\n";
        assert_eq!(
            parse_sums(text, "ym-rs.exe").as_deref(),
            Some("6d21a446657d7d70d88d613627946fb7c167a4358ca2d0e6d618bed882f695ce")
        );
        assert_eq!(parse_sums(text, "ym-rs-setup.exe").unwrap(), "b323b6371c239ce3a499c5ae5560005fc016075b47f1b8c8db1bf3043ff58b14");
        assert_eq!(parse_sums(text, "other.exe"), None);
        assert_eq!(parse_sums("", "ym-rs.exe"), None);
    }

    #[test]
    fn parses_github_release() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "name": "ym-rs 0.2.0",
            "body": "Что нового:\n- автообновление",
            "html_url": "https://github.com/El0Dimasso/ym-rs/releases/tag/v0.2.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {"name": "ym-rs.exe", "size": 3123456, "browser_download_url": "https://github.com/El0Dimasso/ym-rs/releases/download/v0.2.0/ym-rs.exe"},
                {"name": "SHA256SUMS.txt", "size": 158, "browser_download_url": "https://github.com/El0Dimasso/ym-rs/releases/download/v0.2.0/SHA256SUMS.txt"}
            ]
        }"#;
        let info = parse_github_release(json).unwrap();
        assert_eq!(info.version, "0.2.0");
        assert_eq!(info.tag, "v0.2.0");
        assert_eq!(info.asset_size, 3123456);
        assert!(info.asset_url.ends_with("/ym-rs.exe"));
        assert!(info.sums_url.ends_with("/SHA256SUMS.txt"));
        assert!(info.notes.contains("автообновление"));
        assert_eq!(parse_github_release("{}").is_err(), true);
    }

    #[test]
    fn pending_json_roundtrip() {
        let p = PendingUpdate {
            path: "C:\\tmp\\ym-rs-0.2.0.exe".into(),
            version: "0.2.0".into(),
            sha256: "a".repeat(64),
        };
        let v = pending_to_json(&p);
        assert_eq!(pending_from_json(&v), Some(p));
        assert_eq!(pending_from_json(&serde_json::json!({"path": "x"})), None);
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
