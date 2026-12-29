//! Spotify profile: OAuth 2.0 PKCE, Web API import, matching to the Yandex
//! catalog and local per-profile persistence. No new crate dependencies.

use crate::api;
use crate::net::Sink;
use crate::oauth::form_encode;
use crate::sha256::{base64_encode, sha256, url_encode};
use crate::store;
use crate::winhttp;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const REDIRECT_PORT: u16 = 8888;
pub const REDIRECT_URI: &str = "http://127.0.0.1:8888/callback";
pub const SCOPES: &str = "user-library-read user-library-modify playlist-read-private playlist-read-collaborative user-follow-read user-top-read user-read-recently-played user-read-private";
pub const AUTHORIZE_URL: &str = "https://accounts.spotify.com/authorize";
pub const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
pub const API_BASE: &str = "https://api.spotify.com/v1";
pub const MATCH_MIN_SCORE: f64 = 0.70;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn sp_file(name: &str) -> PathBuf {
    let d = crate::spotify_dir();
    let _ = fs::create_dir_all(&d);
    d.join(name)
}

pub fn auth_file() -> PathBuf { sp_file("auth.json") }
pub fn liked_file() -> PathBuf { sp_file("liked.json") }
pub fn playlists_file() -> PathBuf { sp_file("playlists.json") }
pub fn top_file() -> PathBuf { sp_file("top.json") }
pub fn following_file() -> PathBuf { sp_file("following.json") }
pub fn recent_file() -> PathBuf { sp_file("recent.json") }
pub fn albums_file() -> PathBuf { sp_file("albums.json") }
pub fn match_cache_file() -> PathBuf { sp_file("match_cache.json") }
pub fn artist_match_file() -> PathBuf { sp_file("artist_match.json") }
pub fn liked_removed_file() -> PathBuf { sp_file("liked_removed.json") }
pub fn import_status_file() -> PathBuf { sp_file("import_status.json") }
pub fn liked_tracks_file() -> PathBuf { sp_file("liked_tracks.json") }

// ---------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpTrack {
    pub id: String,
    pub name: String,
    /// (Spotify artist id, artist name).
    pub artists: Vec<(String, String)>,
    pub album: String,
    pub duration_ms: u64,
    pub isrc: Option<String>,
}

impl SpTrack {
    pub fn artist_names(&self) -> String {
        self.artists
            .iter()
            .map(|(_, n)| n.as_str())
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }
    pub fn label(&self) -> String {
        format!("{} — {}", self.artist_names(), self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpPlaylist {
    pub id: String,
    pub name: String,
    pub owner_id: String,
    pub owner_name: String,
    pub owned: bool,
    pub total: u64,
    pub tracks: Vec<SpTrack>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpArtist {
    pub id: String,
    pub name: String,
    pub genres: Vec<String>,
    pub weight: f64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpAlbum {
    pub id: String,
    pub name: String,
    pub artists: Vec<String>,
    pub total: u64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpAuth {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_ms: u64,
    pub scope: String,
    pub user_id: String,
    pub display_name: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MatchEntry {
    pub yandex: Option<api::Track>,
    pub score: f32,
    pub ts_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpArtistMatch {
    pub yandex_artist_id: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ImportStatus {
    pub last_import_ms: u64,
    pub liked_total: usize,
    pub liked_matched: usize,
    pub playlists: usize,
    pub playlists_tracks: usize,
    pub matched_total: usize,
    pub unmatched_total: usize,
    pub user_id: String,
    pub display_name: String,
}

#[derive(Clone, Debug, Default)]
pub struct SpState {
    pub auth: Option<SpAuth>,
    pub liked: Vec<SpTrack>,
    pub playlists: Vec<SpPlaylist>,
    pub top_artists: Vec<SpArtist>,
    pub top_tracks: Vec<SpTrack>,
    pub following: Vec<SpArtist>,
    pub recent: Vec<SpTrack>,
    pub albums: Vec<SpAlbum>,
    pub match_cache: HashMap<String, MatchEntry>,
    pub artist_match: HashMap<String, SpArtistMatch>,
    pub liked_removed: Vec<String>,
    pub status: Option<ImportStatus>,
}

#[derive(Clone, Debug)]
pub enum SpotifyEvent {
    AuthUrl(String),
    AuthDone(Result<SpAuth, String>),
    Progress { phase: String, done: usize, total: usize },
    Done(ImportStatus),
    Error(String),
}

// ---------------------------------------------------------------------------
// JSON helpers
// ---------------------------------------------------------------------------

fn s_of(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn u_of(v: &Value, key: &str) -> u64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn write_json(path: &Path, v: &Value) {
    if let Ok(text) = serde_json::to_string(v) {
        let _ = store::write_atomic(path, text.as_bytes());
    }
}

fn read_json(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn sp_track_to_json(t: &SpTrack) -> Value {
    let artists: Vec<Value> = t.artists.iter().map(|(id, n)| json!({"id": id, "name": n})).collect();
    json!({
        "id": t.id,
        "name": t.name,
        "artists": artists,
        "album": t.album,
        "duration_ms": t.duration_ms,
        "isrc": t.isrc,
    })
}

pub fn sp_track_from_json(v: &Value) -> SpTrack {
    let artists = v
        .get("artists")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|a| (s_of(a, "id"), s_of(a, "name")))
                .filter(|(_, n)| !n.is_empty())
                .collect()
        })
        .unwrap_or_default();
    SpTrack {
        id: s_of(v, "id"),
        name: s_of(v, "name"),
        artists,
        album: s_of(v, "album"),
        duration_ms: u_of(v, "duration_ms"),
        isrc: v.get("isrc").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string),
    }
}

fn sp_tracks_from_json(v: Option<&Value>) -> Vec<SpTrack> {
    v.and_then(|x| x.as_array())
        .map(|arr| arr.iter().map(sp_track_from_json).collect())
        .unwrap_or_default()
}

fn sp_playlist_from_json(v: &Value) -> SpPlaylist {
    SpPlaylist {
        id: s_of(v, "id"),
        name: s_of(v, "name"),
        owner_id: s_of(v, "owner_id"),
        owner_name: s_of(v, "owner_name"),
        owned: v.get("owned").and_then(|x| x.as_bool()).unwrap_or(false),
        total: u_of(v, "total"),
        tracks: sp_tracks_from_json(v.get("tracks")),
        error: v.get("error").and_then(|x| x.as_str()).map(str::to_string),
    }
}

fn sp_playlist_to_json(p: &SpPlaylist) -> Value {
    json!({
        "id": p.id,
        "name": p.name,
        "owner_id": p.owner_id,
        "owner_name": p.owner_name,
        "owned": p.owned,
        "total": p.total,
        "tracks": p.tracks.iter().map(sp_track_to_json).collect::<Vec<_>>(),
        "error": p.error,
    })
}

fn sp_artist_from_json(v: &Value) -> SpArtist {
    SpArtist {
        id: s_of(v, "id"),
        name: s_of(v, "name"),
        genres: v
            .get("genres")
            .and_then(|g| g.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        weight: v.get("weight").and_then(|x| x.as_f64()).unwrap_or(0.0),
    }
}

fn sp_artist_to_json(a: &SpArtist) -> Value {
    json!({"id": a.id, "name": a.name, "genres": a.genres, "weight": a.weight})
}

fn sp_album_from_json(v: &Value) -> SpAlbum {
    SpAlbum {
        id: s_of(v, "id"),
        name: s_of(v, "name"),
        artists: v
            .get("artists")
            .and_then(|a| a.as_array())
            .map(|arr| arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        total: u_of(v, "total"),
    }
}

fn sp_album_to_json(a: &SpAlbum) -> Value {
    json!({"id": a.id, "name": a.name, "artists": a.artists, "total": a.total})
}

fn auth_from_json(v: &Value) -> SpAuth {
    SpAuth {
        access_token: s_of(v, "access_token"),
        refresh_token: s_of(v, "refresh_token"),
        expires_at_ms: u_of(v, "expires_at_ms"),
        scope: s_of(v, "scope"),
        user_id: s_of(v, "user_id"),
        display_name: s_of(v, "display_name"),
    }
}

fn auth_to_json(a: &SpAuth) -> Value {
    json!({
        "access_token": a.access_token,
        "refresh_token": a.refresh_token,
        "expires_at_ms": a.expires_at_ms,
        "scope": a.scope,
        "user_id": a.user_id,
        "display_name": a.display_name,
    })
}

pub fn load_auth() -> Option<SpAuth> {
    let v = read_json(&auth_file())?;
    let a = auth_from_json(&v);
    if a.refresh_token.is_empty() {
        None
    } else {
        Some(a)
    }
}

pub fn save_auth(a: &SpAuth) {
    write_json(&auth_file(), &auth_to_json(a));
}

pub fn clear_auth() {
    let _ = fs::remove_file(auth_file());
}

pub fn is_connected() -> bool {
    load_auth().is_some()
}

pub fn load_liked() -> Vec<SpTrack> {
    read_json(&liked_file())
        .map(|v| sp_tracks_from_json(v.get("tracks").or(Some(&v))))
        .unwrap_or_default()
}

pub fn load_playlists() -> Vec<SpPlaylist> {
    read_json(&playlists_file())
        .and_then(|v| v.get("playlists").cloned().or(Some(v)))
        .and_then(|v| v.as_array().cloned())
        .map(|arr| arr.iter().map(sp_playlist_from_json).collect())
        .unwrap_or_default()
}

pub fn load_top() -> (Vec<SpArtist>, Vec<SpTrack>) {
    let Some(v) = read_json(&top_file()) else { return (Vec::new(), Vec::new()) };
    let artists = v
        .get("artists")
        .and_then(|a| a.as_array())
        .map(|arr| arr.iter().map(sp_artist_from_json).collect())
        .unwrap_or_default();
    let tracks = sp_tracks_from_json(v.get("tracks"));
    (artists, tracks)
}

pub fn load_following() -> Vec<SpArtist> {
    read_json(&following_file())
        .map(|v| {
            v.get("artists")
                .or(Some(&v))
                .and_then(|a| a.as_array())
                .map(|arr| arr.iter().map(sp_artist_from_json).collect())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

pub fn load_recent() -> Vec<SpTrack> {
    read_json(&recent_file()).map(|v| sp_tracks_from_json(Some(&v))).unwrap_or_default()
}

pub fn load_albums() -> Vec<SpAlbum> {
    read_json(&albums_file())
        .map(|v| {
            v.get("albums")
                .or(Some(&v))
                .and_then(|a| a.as_array())
                .map(|arr| arr.iter().map(sp_album_from_json).collect())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

pub fn load_match_cache() -> HashMap<String, MatchEntry> {
    let mut out = HashMap::new();
    let Some(v) = read_json(&match_cache_file()) else { return out };
    let Some(obj) = v.as_object() else { return out };
    for (k, e) in obj {
        let yandex = e.get("yandex").filter(|x| x.is_object()).map(|x| api::tracks_from_json(&json!([x])).pop().unwrap_or_default());
        out.insert(
            k.clone(),
            MatchEntry {
                yandex,
                score: e.get("score").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32,
                ts_ms: u_of(e, "ts_ms"),
            },
        );
    }
    out
}

pub fn save_match_cache(cache: &HashMap<String, MatchEntry>) {
    let mut obj = serde_json::Map::new();
    for (k, e) in cache {
        obj.insert(
            k.clone(),
            json!({
                "yandex": e.yandex.as_ref().map(api::track_to_json),
                "score": e.score,
                "ts_ms": e.ts_ms,
            }),
        );
    }
    write_json(&match_cache_file(), &Value::Object(obj));
}

pub fn load_artist_match() -> HashMap<String, SpArtistMatch> {
    let mut out = HashMap::new();
    let Some(v) = read_json(&artist_match_file()) else { return out };
    let Some(obj) = v.as_object() else { return out };
    for (k, e) in obj {
        out.insert(
            k.clone(),
            SpArtistMatch {
                yandex_artist_id: e.get("yandex_artist_id").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string),
                name: s_of(e, "name"),
            },
        );
    }
    out
}

pub fn save_artist_match(m: &HashMap<String, SpArtistMatch>) {
    let mut obj = serde_json::Map::new();
    for (k, e) in m {
        obj.insert(k.clone(), json!({"yandex_artist_id": e.yandex_artist_id, "name": e.name}));
    }
    write_json(&artist_match_file(), &Value::Object(obj));
}

pub fn load_liked_removed() -> Vec<String> {
    read_json(&liked_removed_file())
        .and_then(|v| v.as_array().cloned())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

pub fn save_liked_removed(list: &[String]) {
    write_json(&liked_removed_file(), &json!(list));
}

pub fn status_from_json(v: &Value) -> ImportStatus {
    ImportStatus {
        last_import_ms: u_of(v, "last_import_ms"),
        liked_total: u_of(v, "liked_total") as usize,
        liked_matched: u_of(v, "liked_matched") as usize,
        playlists: u_of(v, "playlists") as usize,
        playlists_tracks: u_of(v, "playlists_tracks") as usize,
        matched_total: u_of(v, "matched_total") as usize,
        unmatched_total: u_of(v, "unmatched_total") as usize,
        user_id: s_of(v, "user_id"),
        display_name: s_of(v, "display_name"),
    }
}

pub fn status_to_json(s: &ImportStatus) -> Value {
    json!({
        "last_import_ms": s.last_import_ms,
        "liked_total": s.liked_total,
        "liked_matched": s.liked_matched,
        "playlists": s.playlists,
        "playlists_tracks": s.playlists_tracks,
        "matched_total": s.matched_total,
        "unmatched_total": s.unmatched_total,
        "user_id": s.user_id,
        "display_name": s.display_name,
    })
}

pub fn load_status() -> Option<ImportStatus> {
    read_json(&import_status_file()).map(|v| status_from_json(&v))
}

pub fn load_state() -> SpState {
    let auth = load_auth();
    let (top_artists, top_tracks) = load_top();
    SpState {
        auth,
        liked: load_liked(),
        playlists: load_playlists(),
        top_artists,
        top_tracks,
        following: load_following(),
        recent: load_recent(),
        albums: load_albums(),
        match_cache: load_match_cache(),
        artist_match: load_artist_match(),
        liked_removed: load_liked_removed(),
        status: load_status(),
    }
}

// ---------------------------------------------------------------------------
// PKCE & OAuth
// ---------------------------------------------------------------------------

pub fn random_string(len: usize) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15);
    let mut x = now
        ^ ((std::process::id() as u64) << 32)
        ^ (&now as *const u64 as u64)
        ^ (std::thread::current().id().hash_u64());
    let mut s = String::with_capacity(len);
    for _ in 0..len {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        let v = x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32;
        s.push(ALPHABET[(v as usize) % ALPHABET.len()] as char);
    }
    s
}

trait ThreadIdHash {
    fn hash_u64(&self) -> u64;
}

impl ThreadIdHash for std::thread::ThreadId {
    fn hash_u64(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }
}

pub fn code_challenge(verifier: &str) -> String {
    let digest = sha256(verifier.as_bytes());
    base64_encode(&digest)
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

pub fn authorize_url(client_id: &str, verifier: &str, state: &str) -> String {
    format!(
        "{AUTHORIZE_URL}?client_id={}&response_type=code&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256&show_dialog=false",
        url_encode(client_id),
        url_encode(REDIRECT_URI),
        url_encode(SCOPES),
        url_encode(state),
        url_encode(&code_challenge(verifier)),
    )
}

/// Extracts `(code, state)` from the request line of the local callback.
pub fn parse_callback_request(line: &str) -> Result<(String, String), String> {
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if method != "GET" {
        return Err("Ожидался GET-запрос от Spotify".to_string());
    }
    let path = target.split('?').nth(1).unwrap_or("");
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in path.split('&') {
        let (k, v) = match pair.split_once('=') {
            Some(kv) => kv,
            None => continue,
        };
        let val = percent_decode(v);
        match k {
            "code" => code = Some(val),
            "state" => state = Some(val),
            "error" => error = Some(val),
            _ => {}
        }
    }
    if let Some(e) = error {
        return Err(if e == "access_denied" {
            "Вход отменён в браузере".to_string()
        } else {
            format!("Spotify вернул ошибку: {e}")
        });
    }
    match (code.filter(|c| !c.is_empty()), state.filter(|s| !s.is_empty())) {
        (Some(c), Some(s)) => Ok((c, s)),
        _ => Err("В callback Spotify не хватает code или state".to_string()),
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn token_request(body: &str) -> Result<Value, String> {
    let headers = [("Content-Type", "application/x-www-form-urlencoded")];
    let resp = winhttp::post(TOKEN_URL, &headers, body, 20000)
        .map_err(|e| format!("Нет связи со Spotify OAuth: {e}"))?;
    let text = String::from_utf8_lossy(&resp.body);
    let j = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
    if resp.status != 200 {
        let err = j.get("error").and_then(|x| x.as_str()).unwrap_or("");
        let desc = j.get("error_description").and_then(|x| x.as_str()).unwrap_or("");
        let detail = if desc.is_empty() { err.to_string() } else { format!("{err}: {desc}") };
        return Err(format!("Spotify OAuth (HTTP {}): {}", resp.status, if detail.is_empty() { text.chars().take(160).collect::<String>() } else { detail }));
    }
    Ok(j)
}

fn exchange_code(client_id: &str, code: &str, verifier: &str) -> Result<SpAuth, String> {
    let body = format!(
        "client_id={}&grant_type=authorization_code&code={}&redirect_uri={}&code_verifier={}",
        form_encode(client_id),
        form_encode(code),
        form_encode(REDIRECT_URI),
        form_encode(verifier)
    );
    let j = token_request(&body)?;
    let access = s_of(&j, "access_token");
    let refresh = s_of(&j, "refresh_token");
    if access.is_empty() || refresh.is_empty() {
        return Err("Spotify не вернул токены".to_string());
    }
    let expires_in = j.get("expires_in").and_then(|x| x.as_u64()).unwrap_or(3600);
    Ok(SpAuth {
        access_token: access,
        refresh_token: refresh,
        expires_at_ms: now_ms() + expires_in * 1000,
        scope: s_of(&j, "scope"),
        user_id: String::new(),
        display_name: String::new(),
    })
}

pub fn refresh_token(client_id: &str, auth: &SpAuth) -> Result<SpAuth, String> {
    if auth.refresh_token.is_empty() {
        return Err("Нет refresh_token Spotify — войдите заново".to_string());
    }
    let body = format!(
        "grant_type=refresh_token&refresh_token={}&client_id={}",
        form_encode(&auth.refresh_token),
        form_encode(client_id)
    );
    let j = match token_request(&body) {
        Ok(j) => j,
        Err(e) => {
            if e.contains("invalid_grant") {
                clear_auth();
                return Err("Сессия Spotify истекла — войдите заново".to_string());
            }
            return Err(e);
        }
    };
    let mut next = auth.clone();
    next.access_token = s_of(&j, "access_token");
    if next.access_token.is_empty() {
        return Err("Spotify не вернул access_token".to_string());
    }
    let new_refresh = s_of(&j, "refresh_token");
    if !new_refresh.is_empty() {
        next.refresh_token = new_refresh;
    }
    let expires_in = j.get("expires_in").and_then(|x| x.as_u64()).unwrap_or(3600);
    next.expires_at_ms = now_ms() + expires_in * 1000;
    let scope = s_of(&j, "scope");
    if !scope.is_empty() {
        next.scope = scope;
    }
    save_auth(&next);
    Ok(next)
}

fn ensure_access_token(client_id: &str) -> Result<String, String> {
    let mut auth = load_auth().ok_or_else(|| "Spotify не подключён".to_string())?;
    if auth.expires_at_ms > now_ms() + 60_000 && !auth.access_token.is_empty() {
        return Ok(auth.access_token);
    }
    auth = refresh_token(client_id, &auth)?;
    Ok(auth.access_token)
}

fn api_get(client_id: &str, url: &str) -> Result<Value, String> {
    let mut token = ensure_access_token(client_id)?;
    let mut tried_refresh = false;
    for _ in 0..3 {
        let auth_hdr = format!("Bearer {token}");
        let headers = [("Authorization", auth_hdr.as_str())];
        let resp = winhttp::get(url, &headers, 30000).map_err(|e| format!("Нет связи со Spotify: {e}"))?;
        let text = String::from_utf8_lossy(&resp.body);
        if resp.status == 200 {
            return serde_json::from_str(&text).map_err(|e| format!("Spotify JSON: {e}"));
        }
        if resp.status == 401 && !tried_refresh {
            tried_refresh = true;
            let a = load_auth().ok_or_else(|| "Spotify не подключён".to_string())?;
            let next = refresh_token(client_id, &a)?;
            token = next.access_token;
            continue;
        }
        let j = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
        let msg = j
            .pointer("/error/message")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        return Err(match resp.status {
            403 => format!("Нет доступа Spotify (scope/Premium/allowlist): {msg}"),
            429 => format!("Spotify временно ограничил запросы (HTTP 429): {msg}"),
            _ => format!("Spotify HTTP {}: {}", resp.status, if msg.is_empty() { text.chars().take(160).collect::<String>() } else { msg }),
        });
    }
    Err("Spotify: не удалось обновить токен".to_string())
}

/// Runs the whole PKCE Authorization Code flow in the calling thread:
/// binds 127.0.0.1:8888, opens the browser, waits for one callback, exchanges
/// the code and saves auth.json.
pub fn run_auth_flow(client_id: &str, sink: &Sink<SpotifyEvent>) -> Result<SpAuth, String> {
    let client_id = client_id.trim();
    if client_id.is_empty() {
        return Err("Укажите Client ID приложения Spotify".to_string());
    }
    let listener = TcpListener::bind(("127.0.0.1", REDIRECT_PORT))
        .map_err(|_| "Порт 8888 занят другим приложением".to_string())?;
    let _ = listener.set_nonblocking(true);
    let verifier = random_string(64);
    let state = random_string(16);
    let url = authorize_url(client_id, &verifier, &state);
    sink(SpotifyEvent::AuthUrl(url.clone()));
    open_browser(&url);
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    let mut stream: Option<TcpStream> = None;
    while std::time::Instant::now() < deadline {
        match listener.accept() {
            Ok((s, _)) => {
                stream = Some(s);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("Ошибка локального сервера Spotify: {e}")),
        }
    }
    let Some(mut s) = stream else {
        return Err("Не дождались подтверждения входа Spotify (5 минут)".to_string());
    };
    let _ = s.set_nonblocking(false);
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    for _ in 0..8 {
        match s.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let line = String::from_utf8_lossy(&buf);
    let first = line.lines().next().unwrap_or("").to_string();
    let parsed = parse_callback_request(&first);
    let result = match parsed {
        Ok((code, got_state)) => {
            if got_state != state {
                Err("state не совпал — вход Spotify отклонён".to_string())
            } else {
                exchange_code(client_id, &code, &verifier)
            }
        }
        Err(e) => Err(e),
    };
    match result {
        Ok(mut auth) => {
            if let Ok(me) = api_get_with_token(&auth.access_token, &format!("{API_BASE}/me")) {
                auth.user_id = s_of(&me, "id");
                auth.display_name = s_of(&me, "display_name");
            }
            save_auth(&auth);
            let html = "<!doctype html><meta charset=utf-8><title>ym-rs</title><body style=\"font-family:sans-serif;padding:40px\"><h2>ym-rs: Spotify подключён</h2><p>Можно закрыть вкладку и вернуться в приложение.</p></body>";
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", html.len(), html);
            let _ = s.write_all(resp.as_bytes());
            let _ = s.flush();
            Ok(auth)
        }
        Err(e) => {
            let html = format!("<!doctype html><meta charset=utf-8><title>ym-rs</title><body style=\"font-family:sans-serif;padding:40px\"><h2>Не удалось подключить Spotify</h2><p>{e}</p></body>");
            let resp = format!("HTTP/1.1 400 Bad Request\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", html.len(), html);
            let _ = s.write_all(resp.as_bytes());
            let _ = s.flush();
            Err(e)
        }
    }
}

fn api_get_with_token(token: &str, url: &str) -> Result<Value, String> {
    let auth_hdr = format!("Bearer {token}");
    let headers = [("Authorization", auth_hdr.as_str())];
    let resp = winhttp::get(url, &headers, 20000).map_err(|e| e.to_string())?;
    if resp.status != 200 {
        return Err(format!("Spotify HTTP {}", resp.status));
    }
    serde_json::from_slice(&resp.body).map_err(|e| e.to_string())
}

pub fn spawn_auth(client_id: String, sink: Sink<SpotifyEvent>) {
    let _ = std::thread::Builder::new()
        .name("ymrs-spotify-auth".into())
        .spawn(move || {
            let result = run_auth_flow(&client_id, &sink);
            sink(SpotifyEvent::AuthDone(result));
        });
}

#[cfg(windows)]
fn open_browser(url: &str) {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            op: *const u16,
            file: *const u16,
            params: *const u16,
            dir: *const u16,
            show: i32,
        ) -> *mut std::ffi::c_void;
    }
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let op = wide("open");
    let file = wide(url);
    unsafe {
        let _ = ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), 1);
    }
}

#[cfg(not(windows))]
fn open_browser(_url: &str) {}

// ---------------------------------------------------------------------------
// Parsing Spotify API payloads
// ---------------------------------------------------------------------------

/// Parses one Spotify track object (from `/me/tracks` item.track/item,
/// playlist item.item/track, or top/recent). Returns None for local tracks,
/// episodes, missing ids and deleted placeholders.
pub fn parse_sp_track(v: &Value) -> Option<SpTrack> {
    if v.is_null() || !v.is_object() {
        return None;
    }
    if v.get("is_local").and_then(|x| x.as_bool()).unwrap_or(false) {
        return None;
    }
    let typ = s_of(v, "type");
    if !typ.is_empty() && typ != "track" {
        return None;
    }
    let id = s_of(v, "id");
    let name = s_of(v, "name");
    if id.is_empty() || name.is_empty() {
        return None;
    }
    let artists = v
        .get("artists")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|a| (s_of(a, "id"), s_of(a, "name")))
                .filter(|(_, n)| !n.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let album = v
        .pointer("/album/name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let duration_ms = u_of(v, "duration_ms");
    let isrc = v
        .pointer("/external_ids/isrc")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(SpTrack { id, name, artists, album, duration_ms, isrc })
}

/// Parses a paginated list of `/me/tracks` items (`{added_at, track|item}`).
pub fn parse_liked_page(v: &Value) -> (Vec<SpTrack>, Option<String>, u64) {
    let mut out = Vec::new();
    let items = v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    for item in &items {
        let holder = item.get("track").or_else(|| item.get("item")).unwrap_or(item);
        if let Some(t) = parse_sp_track(holder) {
            out.push(t);
        }
    }
    let next = v.get("next").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    let total = u64_of(v, "total");
    (out, next, total)
}

/// Parses a paginated `/playlists/{id}/items` page (2026 field `item`,
/// legacy fallback `track`; local tracks and episodes are skipped).
pub fn parse_playlist_items_page(v: &Value) -> (Vec<SpTrack>, Option<String>) {
    let mut out = Vec::new();
    let items = v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    for item in &items {
        if item.get("is_local").and_then(|x| x.as_bool()).unwrap_or(false) {
            continue;
        }
        let holder = item.get("item").or_else(|| item.get("track")).unwrap_or(item);
        if holder.get("is_local").and_then(|x| x.as_bool()).unwrap_or(false) {
            continue;
        }
        if let Some(t) = parse_sp_track(holder) {
            out.push(t);
        }
    }
    let next = v.get("next").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    (out, next)
}

fn parse_me_playlist(v: &Value, me_id: &str) -> Option<SpPlaylist> {
    let id = s_of(v, "id");
    if id.is_empty() {
        return None;
    }
    let owner_id = v.pointer("/owner/id").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let owner_name = v.pointer("/owner/display_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let total = v
        .pointer("/items/total")
        .or_else(|| v.pointer("/tracks/total"))
        .and_then(|x| x.as_u64())
        .unwrap_or(0);
    Some(SpPlaylist {
        id,
        name: s_of(v, "name"),
        owned: owner_id == me_id,
        owner_id,
        owner_name,
        total,
        tracks: Vec::new(),
        error: None,
    })
}

fn u64_of(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(|x| x.as_u64()).unwrap_or(0)
}

fn parse_sp_artist(v: &Value) -> Option<SpArtist> {
    let id = s_of(v, "id");
    let name = s_of(v, "name");
    if id.is_empty() || name.is_empty() {
        return None;
    }
    Some(SpArtist {
        id,
        name,
        genres: v
            .get("genres")
            .and_then(|g| g.as_array())
            .map(|arr| arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        weight: 0.0,
    })
}

fn parse_sp_album(v: &Value) -> Option<SpAlbum> {
    let id = s_of(v, "id");
    let name = s_of(v, "name");
    if id.is_empty() || name.is_empty() {
        return None;
    }
    let artists = v
        .get("artists")
        .and_then(|a| a.as_array())
        .map(|arr| arr.iter().map(|a| s_of(a, "name")).filter(|n| !n.is_empty()).collect())
        .unwrap_or_default();
    let total = v.get("total_tracks").and_then(|x| x.as_u64()).unwrap_or(0);
    Some(SpAlbum { id, name, artists, total })
}

// ---------------------------------------------------------------------------
// Title/artist normalization & matching score
// ---------------------------------------------------------------------------

/// Normalizes a track title for fuzzy matching: lowercase, drops bracketed
/// qualifiers, remaster/radio-edit suffixes, punctuation and extra spaces.
pub fn norm_title(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut no_brackets = String::with_capacity(lower.len());
    let mut depth = 0i32;
    for ch in lower.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth > 0 {
                    depth -= 1;
                }
            }
            _ if depth == 0 => no_brackets.push(ch),
            _ => {}
        }
    }
    let mut body = no_brackets.as_str();
    if let Some(pos) = body.rfind(" - ") {
        let tail = &body[pos + 3..];
        if ["remaster", "version", "radio edit", "mono", "stereo", "deluxe", "bonus"]
            .iter()
            .any(|w| tail.contains(w))
        {
            body = &body[..pos];
        }
    }
    let mut out = String::with_capacity(body.len());
    let mut prev_space = true;
    for ch in body.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn norm_artist(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

/// Similarity score 0..=1 between a Spotify track and a Yandex candidate.
pub fn score_match(sp: &SpTrack, cand: &api::Track) -> f64 {
    let st = norm_title(&sp.name);
    let ct = norm_title(&cand.title);
    let mut score = 0.0f64;
    if !st.is_empty() && st == ct {
        score += 0.50;
    } else if !st.is_empty() && (ct.starts_with(&st) || ct.contains(&st)) {
        score += 0.25;
    }
    let cand_artist = norm_artist(&cand.artist);
    let sp_artists: Vec<String> = sp
        .artists
        .iter()
        .map(|(_, n)| norm_artist(n))
        .filter(|n| !n.is_empty())
        .collect();
    let has_full = !cand_artist.is_empty()
        && sp_artists.iter().any(|a| cand_artist == *a || cand_artist.contains(a.as_str()));
    if has_full {
        score += 0.35;
    } else if !cand_artist.is_empty()
        && sp_artists.iter().any(|a| {
            let first = a.split(' ').next().unwrap_or("");
            !first.is_empty() && cand_artist.contains(first)
        })
    {
        score += 0.20;
    }
    if sp.duration_ms > 0 && cand.duration_ms > 0 {
        let diff = sp.duration_ms.abs_diff(cand.duration_ms);
        if diff <= 2000 {
            score += 0.15;
        } else if diff <= 5000 {
            score += 0.05;
        } else if diff > 20_000 {
            score -= 0.20;
        }
    }
    score.clamp(0.0, 1.0)
}

/// Picks the best Yandex candidate above `MATCH_MIN_SCORE`.
pub fn best_match(sp: &SpTrack, cands: &[api::Track]) -> Option<(api::Track, f32)> {
    let mut best: Option<(api::Track, f32)> = None;
    for c in cands {
        let sc = score_match(sp, c);
        if sc >= MATCH_MIN_SCORE && best.as_ref().map_or(true, |(_, b)| sc > *b as f64) {
            best = Some((c.clone(), sc as f32));
        }
    }
    best
}

fn match_against_yandex(token: &str, sp: &SpTrack) -> Option<(api::Track, f32)> {
    let first_artist = sp.artists.first().map(|(_, n)| n.as_str()).unwrap_or("");
    let q1 = format!("{first_artist} {}", sp.name);
    let mut cands = api::search(token, q1.trim()).unwrap_or_default();
    if cands.is_empty() && !first_artist.is_empty() {
        cands = api::search(token, format!("{} {first_artist}", sp.name).trim()).unwrap_or_default();
    }
    best_match(sp, &cands)
}

fn match_is_fresh(e: &MatchEntry, now: u64) -> bool {
    let max_age = if e.yandex.is_some() { 30 * 24 * 3600 * 1000 } else { 14 * 24 * 3600 * 1000 };
    now.saturating_sub(e.ts_ms) < max_age
}

// ---------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------

fn report(sink: &Sink<SpotifyEvent>, phase: &str, done: usize, total: usize) {
    sink(SpotifyEvent::Progress { phase: phase.to_string(), done, total });
}

fn fetch_all_pages(
    client_id: &str,
    first_url: &str,
    key: &str,
    limit: usize,
) -> Result<(Vec<Value>, u64), String> {
    let mut out = Vec::new();
    let mut url = first_url.to_string();
    let mut total = 0u64;
    let mut guard = 0;
    while guard < 500 {
        guard += 1;
        let v = api_get(client_id, &url)?;
        if let Some(items) = v.get("items").or_else(|| v.get(key)).and_then(|x| x.as_array()) {
            out.extend(items.iter().cloned());
            total = u64_of(&v, "total").max(total);
        }
        match v.get("next").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
            Some(next) => url = next.to_string(),
            None => break,
        }
        if limit > 0 && out.len() >= limit {
            break;
        }
    }
    Ok((out, total))
}

/// Imports the whole Spotify library and builds matched Yandex files.
pub fn import_all(yandex_token: &str, client_id: &str, sink: &Sink<SpotifyEvent>) -> Result<ImportStatus, String> {
    let auth = load_auth().ok_or_else(|| "Spotify не подключён".to_string())?;
    let _ = ensure_access_token(client_id)?;
    report(sink, "account", 0, 1);
    let me = api_get(client_id, &format!("{API_BASE}/me"))?;
    let me_id = s_of(&me, "id");
    let display = {
        let d = s_of(&me, "display_name");
        if d.is_empty() { me_id.clone() } else { d }
    };

    // 1. Liked tracks
    report(sink, "likes", 0, 1);
    let (liked_vals, liked_total) = fetch_all_pages(client_id, &format!("{API_BASE}/me/tracks?limit=50&offset=0"), "items", 0)?;
    let mut liked = Vec::new();
    for v in &liked_vals {
        let holder = v.get("track").or_else(|| v.get("item")).unwrap_or(v);
        if let Some(t) = parse_sp_track(holder) {
            liked.push(t);
        }
    }
    write_json(&liked_file(), &json!({"total": liked_total.max(liked.len() as u64), "tracks": liked.iter().map(sp_track_to_json).collect::<Vec<_>>()}));
    report(sink, "likes", liked.len(), liked.len().max(1));

    // 2. Playlists + items
    let (pl_vals, _) = fetch_all_pages(client_id, &format!("{API_BASE}/me/playlists?limit=50&offset=0"), "items", 0)?;
    let metas: Vec<SpPlaylist> = pl_vals.iter().filter_map(|v| parse_me_playlist(v, &me_id)).collect();
    let mut playlists: Vec<SpPlaylist> = Vec::new();
    let pl_n = metas.len();
    let mut pl_tracks_total = 0usize;
    for (i, mut pl) in metas.into_iter().enumerate() {
        report(sink, "playlists", i, pl_n);
        match fetch_all_pages(client_id, &format!("{API_BASE}/playlists/{}/items?limit=100&offset=0", url_encode(&pl.id)), "items", 0) {
            Ok((items, total)) => {
                let mut tracks = Vec::new();
                for item in &items {
                    if item.get("is_local").and_then(|x| x.as_bool()).unwrap_or(false) {
                        continue;
                    }
                    let holder = item.get("item").or_else(|| item.get("track")).unwrap_or(item);
                    if let Some(t) = parse_sp_track(holder) {
                        tracks.push(t);
                    }
                }
                if pl.total == 0 {
                    pl.total = total.max(tracks.len() as u64);
                }
                pl_tracks_total += tracks.len();
                pl.tracks = tracks;
            }
            Err(e) => pl.error = Some(e),
        }
        playlists.push(pl);
    }
    report(sink, "playlists", pl_n, pl_n.max(1));
    write_json(
        &playlists_file(),
        &json!({"playlists": playlists.iter().map(sp_playlist_to_json).collect::<Vec<_>>()}),
    );

    // 3. Taste: top artists/tracks, recently played, following, albums
    report(sink, "taste", 0, 6);
    let ranges = [("short_term", 1.0f64), ("medium_term", 1.2), ("long_term", 1.0)];
    let mut artist_map: HashMap<String, SpArtist> = HashMap::new();
    let mut top_tracks: Vec<SpTrack> = Vec::new();
    let mut top_track_ids: HashSet<String> = HashSet::new();
    for (range, weight) in ranges {
        if let Ok(v) = api_get(client_id, &format!("{API_BASE}/me/top/artists?limit=50&time_range={range}")) {
            if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
                for a in arr {
                    if let Some(sa) = parse_sp_artist(a) {
                        let e = artist_map.entry(sa.id.clone()).or_insert_with(|| SpArtist {
                            id: sa.id.clone(),
                            name: sa.name.clone(),
                            genres: sa.genres.clone(),
                            weight: 0.0,
                        });
                        e.weight += weight;
                        if e.genres.is_empty() && !sa.genres.is_empty() {
                            e.genres = sa.genres;
                        }
                    }
                }
            }
        }
        report(sink, "taste", 1, 6);
        if let Ok(v) = api_get(client_id, &format!("{API_BASE}/me/top/tracks?limit=50&time_range={range}")) {
            if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
                for t in arr {
                    if let Some(st) = parse_sp_track(t) {
                        if top_track_ids.insert(st.id.clone()) {
                            top_tracks.push(st);
                        }
                    }
                }
            }
        }
    }
    let mut recent = Vec::new();
    if let Ok(v) = api_get(client_id, &format!("{API_BASE}/me/player/recently-played?limit=50")) {
        if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
            for item in arr {
                let holder = item.get("track").or_else(|| item.get("item")).unwrap_or(item);
                if let Some(t) = parse_sp_track(holder) {
                    recent.push(t);
                }
            }
        }
    }
    report(sink, "taste", 3, 6);
    let mut following: Vec<SpArtist> = Vec::new();
    if let Ok(v) = api_get(client_id, &format!("{API_BASE}/me/following?type=artist&limit=50")) {
        if let Some(arr) = v.pointer("/artists/items").and_then(|x| x.as_array()) {
            for a in arr {
                if let Some(sa) = parse_sp_artist(a) {
                    following.push(sa);
                }
            }
        }
    }
    report(sink, "taste", 4, 6);
    let mut albums = Vec::new();
    if let Ok(v) = api_get(client_id, &format!("{API_BASE}/me/albums?limit=50")) {
        if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
            for item in arr {
                let holder = item.get("album").or_else(|| item.get("item")).unwrap_or(item);
                if let Some(a) = parse_sp_album(holder) {
                    albums.push(a);
                }
            }
        }
    }
    report(sink, "taste", 5, 6);
    // Genres for top artists (up to 60 requests).
    let mut genre_fetched = 0usize;
    let ids: Vec<String> = artist_map.keys().cloned().collect();
    for id in ids {
        if genre_fetched >= 60 {
            break;
        }
        if artist_map.get(&id).map_or(true, |a| !a.genres.is_empty()) {
            continue;
        }
        genre_fetched += 1;
        if let Ok(v) = api_get(client_id, &format!("{API_BASE}/artists/{id}")) {
            if let Some(a) = parse_sp_artist(&v) {
                if let Some(e) = artist_map.get_mut(&id) {
                    e.genres = a.genres;
                }
            }
        }
    }
    // Exposure bonus for artists appearing in liked/playlists/top-tracks/recent.
    let mut exposure: HashMap<String, f64> = HashMap::new();
    let bump = |m: &mut HashMap<String, f64>, t: &SpTrack| {
        for (aid, _) in &t.artists {
            if !aid.is_empty() {
                *m.entry(aid.clone()).or_insert(0.0) += 0.15;
            }
        }
    };
    for t in liked.iter().chain(playlists.iter().flat_map(|p| p.tracks.iter())).chain(top_tracks.iter()).chain(recent.iter()) {
        bump(&mut exposure, t);
    }
    for (id, w) in exposure {
        if let Some(a) = artist_map.get_mut(&id) {
            a.weight += w;
        }
    }
    let mut top_artists: Vec<SpArtist> = artist_map.into_values().collect();
    top_artists.sort_by(|a, b| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.name.cmp(&b.name)));
    write_json(
        &top_file(),
        &json!({
            "artists": top_artists.iter().map(sp_artist_to_json).collect::<Vec<_>>(),
            "tracks": top_tracks.iter().map(sp_track_to_json).collect::<Vec<_>>(),
        }),
    );
    write_json(&following_file(), &json!({"artists": following.iter().map(sp_artist_to_json).collect::<Vec<_>>()}));
    write_json(&recent_file(), &json!(recent.iter().map(sp_track_to_json).collect::<Vec<_>>()));
    write_json(&albums_file(), &json!({"albums": albums.iter().map(sp_album_to_json).collect::<Vec<_>>()}));
    report(sink, "taste", 6, 6);

    // 4. Matching
    let mut cache = load_match_cache();
    let now = now_ms();
    let removed: HashSet<String> = load_liked_removed().into_iter().collect();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut order: Vec<SpTrack> = Vec::new();
    for t in liked
        .iter()
        .chain(playlists.iter().flat_map(|p| p.tracks.iter()))
        .chain(top_tracks.iter())
        .chain(recent.iter())
    {
        if seen_ids.insert(t.id.clone()) {
            order.push(t.clone());
        }
    }
    let total = order.len();
    let mut matched = 0usize;
    let mut unmatched = 0usize;
    let mut new_since_save = 0usize;
    let mut artist_match = load_artist_match();
    for (i, t) in order.iter().enumerate() {
        if i % 10 == 0 || i + 1 == total {
            report(sink, "match", i, total);
        }
        let need = match cache.get(&t.id) {
            Some(e) => !match_is_fresh(e, now),
            None => true,
        };
        if need {
            let res = match_against_yandex(yandex_token, t);
            let entry = match res {
                Some((yt, sc)) => MatchEntry { yandex: Some(yt), score: sc, ts_ms: now },
                None => MatchEntry { yandex: None, score: 0.0, ts_ms: now },
            };
            cache.insert(t.id.clone(), entry);
            new_since_save += 1;
            if new_since_save >= 25 {
                save_match_cache(&cache);
                new_since_save = 0;
            }
            // Free API friendliness: avoid hammering Yandex search.
            std::thread::sleep(Duration::from_millis(60));
        }
        if let Some(e) = cache.get(&t.id) {
            if let Some(y) = &e.yandex {
                matched += 1;
                if !y.artist_id.is_empty() {
                    for (aid, aname) in &t.artists {
                        if aid.is_empty() {
                            continue;
                        }
                        let slot = artist_match.entry(aid.clone()).or_insert_with(|| SpArtistMatch { yandex_artist_id: None, name: aname.clone() });
                        if slot.yandex_artist_id.is_none() {
                            slot.yandex_artist_id = Some(y.artist_id.clone());
                        }
                        if slot.name.is_empty() {
                            slot.name = aname.clone();
                        }
                    }
                }
            } else {
                unmatched += 1;
            }
        }
    }
    save_match_cache(&cache);
    save_artist_match(&artist_match);
    report(sink, "match", total, total.max(1));

    // 5. Build profile liked_tracks.json from matched liked tracks.
    let mut liked_order: Vec<String> = Vec::new();
    let mut liked_map: HashMap<String, api::Track> = HashMap::new();
    let mut liked_matched = 0usize;
    for t in &liked {
        if removed.contains(&t.id) {
            continue;
        }
        let Some(e) = cache.get(&t.id) else { continue };
        let Some(y) = &e.yandex else { continue };
        if y.id.is_empty() {
            continue;
        }
        liked_matched += 1;
        if !liked_map.contains_key(&y.id) {
            liked_order.push(y.id.clone());
        }
        liked_map.insert(y.id.clone(), y.clone());
    }
    let _ = store::save_likes_cache_to(&liked_tracks_file(), &liked_order, &liked_map);

    let status = ImportStatus {
        last_import_ms: now,
        liked_total: liked_total.max(liked.len() as u64) as usize,
        liked_matched,
        playlists: playlists.len(),
        playlists_tracks: pl_tracks_total,
        matched_total: matched,
        unmatched_total: unmatched,
        user_id: me_id,
        display_name: display,
    };
    write_json(&import_status_file(), &status_to_json(&status));
    let _ = auth;
    sink(SpotifyEvent::Done(status.clone()));
    Ok(status)
}

pub fn spawn_import(yandex_token: String, client_id: String, sink: Sink<SpotifyEvent>) {
    let _ = std::thread::Builder::new()
        .name("ymrs-spotify".into())
        .spawn(move || {
            if let Err(e) = import_all(&yandex_token, &client_id, &sink) {
                sink(SpotifyEvent::Error(e));
            }
        });
}

// ---------------------------------------------------------------------------
// Resolving matched tracks for UI
// ---------------------------------------------------------------------------

pub fn resolve_track(state: &SpState, sp: &SpTrack) -> Option<api::Track> {
    state.match_cache.get(&sp.id).and_then(|e| e.yandex.clone())
}

pub fn resolve_playlist(state: &SpState, idx: usize) -> Vec<api::Track> {
    let Some(pl) = state.playlists.get(idx) else { return Vec::new() };
    let mut out = Vec::new();
    let mut last = String::new();
    for sp in &pl.tracks {
        if let Some(y) = resolve_track(state, sp) {
            if y.id != last {
                last = y.id.clone();
                out.push(y);
            }
        }
    }
    out
}

pub fn resolve_liked(state: &SpState) -> (Vec<String>, HashMap<String, api::Track>) {
    let removed: HashSet<&str> = state.liked_removed.iter().map(|s| s.as_str()).collect();
    let mut order = Vec::new();
    let mut map = HashMap::new();
    for sp in &state.liked {
        if removed.contains(sp.id.as_str()) {
            continue;
        }
        if let Some(y) = resolve_track(state, sp) {
            if y.id.is_empty() {
                continue;
            }
            if !map.contains_key(&y.id) {
                order.push(y.id.clone());
            }
            map.insert(y.id.clone(), y);
        }
    }
    (order, map)
}

/// Pure local like toggle used by the Spotify profile: updates the in-memory
/// order/map/set and returns the new state without touching the network.
pub fn apply_local_like(
    liked: &mut HashSet<String>,
    order: &mut Vec<String>,
    tracks: &mut HashMap<String, api::Track>,
    track: &api::Track,
) -> bool {
    if track.id.is_empty() {
        return false;
    }
    let on = !liked.contains(&track.id);
    if on {
        liked.insert(track.id.clone());
        order.retain(|id| id != &track.id);
        order.insert(0, track.id.clone());
        tracks.insert(track.id.clone(), track.clone());
    } else {
        liked.remove(&track.id);
        order.retain(|id| id != &track.id);
    }
    on
}

pub fn find_sp_id_for_yandex(state: &SpState, yandex_id: &str) -> Option<String> {
    for (sp_id, e) in &state.match_cache {
        if e.yandex.as_ref().map(|y| y.id == yandex_id).unwrap_or(false) {
            return Some(sp_id.clone());
        }
    }
    None
}

/// Tracks matching a Spotify top artist in the local match cache.
pub fn resolve_artist(state: &SpState, artist: &SpArtist) -> Vec<api::Track> {
    let norm_name = norm_artist(&artist.name);
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut groups: Vec<&SpTrack> = Vec::new();
    groups.extend(state.liked.iter());
    for p in &state.playlists {
        groups.extend(p.tracks.iter());
    }
    groups.extend(state.top_tracks.iter());
    groups.extend(state.recent.iter());
    for sp in groups {
        let ours = sp.artists.iter().any(|(id, name)| id == &artist.id || norm_artist(name) == norm_name);
        if !ours {
            continue;
        }
        if let Some(y) = resolve_track(state, sp) {
            if y.id.is_empty() || !seen.insert(y.id.clone()) {
                continue;
            }
            out.push(y);
        }
    }
    out
}

/// Toggles a local Spotify-like and updates liked_removed.json; best-effort
/// remote PUT/DELETE happens in a background thread.
pub fn update_liked_removed(sp_id: &str, on: bool) -> Vec<String> {
    let mut list = load_liked_removed();
    if on {
        list.retain(|x| x != sp_id);
    } else if !list.iter().any(|x| x == sp_id) {
        list.push(sp_id.to_string());
    }
    save_liked_removed(&list);
    list
}

pub fn spawn_set_liked_remote(sp_id: String, on: bool, client_id: String) {
    let _ = std::thread::Builder::new()
        .name("ymrs-sp-like".into())
        .spawn(move || {
            let Ok(token) = ensure_access_token(&client_id) else { return };
            let auth_hdr = format!("Bearer {token}");
            let url = format!("{API_BASE}/me/tracks?ids={}", url_encode(&sp_id));
            let headers = [("Authorization", auth_hdr.as_str())];
            if on {
                let _ = winhttp::put(&url, &headers, "", 15000);
            } else {
                let _ = winhttp::delete(&url, &headers, 15000);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_rfc7636_vector_and_authorize_url() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(code_challenge(verifier), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let v = random_string(64);
        let st = random_string(16);
        assert_eq!(v.len(), 64);
        assert_eq!(st.len(), 16);
        assert!(v.chars().all(|c| c.is_ascii_alphanumeric()));
        let url = authorize_url("client-1", verifier, &st);
        assert!(url.contains("client_id=client-1"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8888%2Fcallback"));
        assert!(url.contains(&format!("state={st}")));
        for s in SCOPES.split(' ') {
            assert!(url.contains(s), "missing scope {s}");
        }
        assert!(url.contains("code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
    }

    #[test]
    fn callback_parser_handles_code_state_and_errors() {
        let (code, state) = parse_callback_request("GET /callback?code=abc&state=xyz HTTP/1.1").unwrap();
        assert_eq!((code.as_str(), state.as_str()), ("abc", "xyz"));
        let (code, state) = parse_callback_request("GET /callback?state=xyz&code=a%2Fb%20c HTTP/1.1").unwrap();
        assert_eq!(code, "a/b c");
        assert_eq!(state, "xyz");
        assert!(parse_callback_request("GET /callback?error=access_denied HTTP/1.1").unwrap_err().contains("отменён"));
        assert!(parse_callback_request("GET /callback?code=abc HTTP/1.1").is_err());
        assert!(parse_callback_request("GET /callback?state=xyz HTTP/1.1").is_err());
        assert!(parse_callback_request("POST /callback?code=abc&state=xyz HTTP/1.1").is_err());
    }

    #[test]
    fn parse_liked_page_2026_and_local_episodes() {
        let body = json!({
            "next": "https://api.spotify.com/v1/me/tracks?offset=2&limit=2",
            "total": 4,
            "items": [
                {"added_at":"2026-01-01","track":{
                    "id":"t1","name":"Song One","type":"track","duration_ms":123000,
                    "artists":[{"id":"a1","name":"Artist A"}],
                    "album":{"name":"Album A"},
                    "external_ids":{"isrc":"US1234567890"}
                }},
                {"added_at":"2026-01-02","item":{
                    "id":"t2","name":"Song Two","type":"track","duration_ms":200000,
                    "artists":[{"id":"a2","name":"Artist B"}],"album":{"name":"Album B"}
                }},
                {"added_at":"x","track":{"id":"local","name":"Local","type":"track","is_local":true}},
                {"added_at":"x","track":{"id":"ep","name":"Episode","type":"episode"}},
                {"added_at":"x","track":null}
            ]
        });
        let (tracks, next, total) = parse_liked_page(&body);
        assert_eq!(total, 4);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].id, "t1");
        assert_eq!(tracks[0].artists, vec![("a1".into(), "Artist A".into())]);
        assert_eq!(tracks[0].album, "Album A");
        assert_eq!(tracks[0].isrc.as_deref(), Some("US1234567890"));
        assert_eq!(tracks[1].id, "t2");
        assert_eq!(next.as_deref(), Some("https://api.spotify.com/v1/me/tracks?offset=2&limit=2"));
        let (_, none_next, _) = parse_liked_page(&json!({"items":[],"next":null,"total":0}));
        assert_eq!(none_next, None);
    }

    #[test]
    fn parse_playlist_items_page_handles_item_and_track_and_skips_local() {
        let body = json!({
            "items": [
                {"is_local": false, "item": {"id":"p1","name":"New API","type":"track","duration_ms":1000,"artists":[{"id":"a","name":"A"}],"album":{"name":"Al"}}},
                {"is_local": false, "track": {"id":"p2","name":"Old API","type":"track","duration_ms":1000,"artists":[{"id":"b","name":"B"}],"album":{"name":"Al2"}}},
                {"is_local": true, "item": {"id":"p3","name":"Local","type":"track","is_local":true}},
                {"is_local": false, "item": {"id":"p4","name":"Ep","type":"episode"}},
                {"is_local": false, "item": null}
            ],
            "next": null
        });
        let (tracks, next) = parse_playlist_items_page(&body);
        assert_eq!(tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec!["p1", "p2"]);
        assert_eq!(next, None);
    }

    #[test]
    fn local_like_toggle_updates_cache_without_network() {
        let mut liked: HashSet<String> = HashSet::new();
        let mut order: Vec<String> = Vec::new();
        let mut tracks: HashMap<String, api::Track> = HashMap::new();
        let t1 = api::Track { id: "y1".into(), title: "One".into(), ..Default::default() };
        let t2 = api::Track { id: "y2".into(), title: "Two".into(), ..Default::default() };
        assert!(apply_local_like(&mut liked, &mut order, &mut tracks, &t1));
        assert!(apply_local_like(&mut liked, &mut order, &mut tracks, &t2));
        assert_eq!(order, vec!["y2".to_string(), "y1".to_string()]);
        assert_eq!(tracks.len(), 2);
        assert!(!apply_local_like(&mut liked, &mut order, &mut tracks, &t1));
        assert_eq!(order, vec!["y2".to_string()]);
        assert!(!liked.contains("y1"));
        assert_eq!(tracks.len(), 2, "cache map keeps last track data, order drives the list");
        assert!(!apply_local_like(&mut liked, &mut order, &mut tracks, &api::Track::default()));
    }

    #[test]
    fn norm_title_and_score_match_behave() {
        assert_eq!(norm_title("Song (feat. Guest) [Remastered 2011]"), "song");
        assert_eq!(norm_title("Song - 2011 Remaster"), "song");
        assert_eq!(norm_title("Song (Radio Edit)"), "song");
        assert_eq!(norm_title("  Hello,   WORLD!!! "), "hello world");
        let sp = SpTrack {
            id: "s".into(),
            name: "Song (feat. X)".into(),
            artists: vec![("a".into(), "Artist A".into())],
            album: String::new(),
            duration_ms: 200_000,
            isrc: None,
        };
        let cand = |title: &str, artist: &str, dur: u64| api::Track {
            id: "y".into(),
            title: title.into(),
            artist: artist.into(),
            duration_ms: dur,
            ..Default::default()
        };
        let exact = score_match(&sp, &cand("Song", "Artist A", 200_000));
        assert!(exact >= 0.9, "{exact}");
        let other_artist = score_match(&sp, &cand("Song", "Completely Different", 200_000));
        assert!(other_artist < MATCH_MIN_SCORE, "{other_artist}");
        let wrong_dur = score_match(&sp, &cand("Song", "Artist A", 230_000));
        assert!(wrong_dur < MATCH_MIN_SCORE, "{wrong_dur}");
        let remaster = score_match(&sp, &cand("Song - Remastered 2011", "Artist A", 201_000));
        assert!(remaster >= 0.9);
        let picked = best_match(&sp, &[cand("Other", "Artist A", 200_000), cand("Song", "Artist A", 200_000)]).unwrap();
        assert_eq!(picked.0.title, "Song");
        assert!(best_match(&sp, &[cand("Other", "Nobody", 100_000)]).is_none());
    }
}
