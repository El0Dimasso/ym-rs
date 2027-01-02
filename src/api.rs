//! Yandex Music API calls via WinHTTP (no external crates besides serde_json).

use crate::winhttp;
use serde_json::Value;

pub const BASE: &str = "https://api.music.yandex.net";

/// Исполнитель трека: имя для показа и id для перехода на страницу артиста.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TrackArtist {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    pub album_id: String,
    pub artist_id: String,
    pub cover_uri: String,
    pub lyrics_available: bool,
    /// Все исполнители трека по порядку; `artist`/`artist_id` остаются
    /// строкой для показа и id первого артиста для совместимости.
    pub artists: Vec<TrackArtist>,
}

impl Track {
    pub fn label(&self) -> String {
        let secs = self.duration_ms / 1000;
        format!(
            "{} — {}  [{}:{:02}]",
            self.artist,
            self.title,
            secs / 60,
            secs % 60
        )
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Playlist {
    pub uid: String,
    pub kind: u64,
    pub title: String,
    pub count: u64,
    pub cover_uri: String,
    pub owner_login: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Album {
    pub id: String,
    pub title: String,
    pub artists: String,
    pub artist_id: String,
    pub year: u32,
    pub cover_uri: String,
    pub track_count: u32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub cover_uri: String,
    pub genres: Vec<String>,
}

/// Универсальная карточка для полок, поиска и сеток.
#[derive(Clone, Debug, PartialEq)]
pub enum Card {
    Playlist(Playlist),
    Album(Album),
    Artist(Artist),
    Track(Track),
}

/// Полка Главного (заголовок + карточки).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Shelf {
    pub title: String,
    pub items: Vec<Card>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SearchResults {
    pub best: Option<Card>,
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub playlists: Vec<Playlist>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ArtistPage {
    pub artist: Artist,
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub similar: Vec<Artist>,
}

fn str_of(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn u64_of(v: &Value, key: &str) -> u64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn non_empty(a: String, b: String) -> String {
    if a.is_empty() { b } else { a }
}

fn parse_track(v: &Value) -> Track {
    let artist_list: Vec<TrackArtist> = v
        .get("artists")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    let name = str_of(a, "name");
                    if name.is_empty() {
                        None
                    } else {
                        Some(TrackArtist { id: str_of(a, "id"), name })
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let artists: Vec<String> = artist_list.iter().map(|a| a.name.clone()).collect();
    let first_artist = v
        .get("artists")
        .and_then(|a| a.as_array())
        .and_then(|arr| arr.first());
    let artist_id = first_artist.map(|a| str_of(a, "id")).unwrap_or_default();
    let first_album = v
        .get("albums")
        .and_then(|a| a.as_array())
        .and_then(|arr| arr.first());
    let album = first_album.map(|a| str_of(a, "title")).unwrap_or_default();
    let album_id = first_album.map(|a| str_of(a, "id")).unwrap_or_default();
    let cover_uri = first_album
        .map(|a| {
            let uri = str_of(a, "coverUri");
            if uri.is_empty() { str_of(a, "ogImage") } else { uri }
        })
        .unwrap_or_default();
    let cover_uri = non_empty(cover_uri, str_of(v, "coverUri"));
    let lyrics_available = v
        .get("lyricsAvailable")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    Track {
        id: str_of(v, "id"),
        title: str_of(v, "title"),
        artist: artists.join(", "),
        album,
        duration_ms: u64_of(v, "durationMs"),
        album_id,
        artist_id,
        cover_uri,
        lyrics_available,
        artists: artist_list,
    }
}

pub(crate) fn parse_playlist(v: &Value) -> Playlist {
    let mut uid = str_of(v, "uid");
    if uid.is_empty() {
        uid = v.pointer("/owner/uid").map(|x| str_of(&serde_json::json!({"x": x}), "x")).unwrap_or_default();
    }
    let cover_uri = {
        let uri = v.pointer("/cover/uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if uri.is_empty() {
            non_empty(str_of(v, "ogImage"), str_of(v, "coverUri"))
        } else {
            uri
        }
    };
    let owner_login = v
        .pointer("/owner/login")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    Playlist {
        uid,
        kind: u64_of(v, "kind"),
        title: str_of(v, "title"),
        count: u64_of(v, "trackCount"),
        cover_uri,
        owner_login,
    }
}

fn album_cover(v: &Value) -> String {
    let a = str_of(v, "coverUri");
    if !a.is_empty() {
        return a;
    }
    let b = str_of(v, "ogImage");
    if !b.is_empty() {
        return b;
    }
    v.pointer("/cover/uri").and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn artist_cover(v: &Value) -> String {
    let a = v.pointer("/cover/uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
    non_empty(a, str_of(v, "ogImage"))
}

fn names_of(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(|a| a.as_array())
        .map(|arr| arr.iter().map(|a| str_of(a, "name")).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

fn first_id_of(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|a| a.as_array())
        .and_then(|arr| arr.first())
        .map(|a| str_of(a, "id"))
        .unwrap_or_default()
}

pub(crate) fn parse_album(v: &Value) -> Album {
    Album {
        id: str_of(v, "id"),
        title: str_of(v, "title"),
        artists: names_of(v, "artists").join(", "),
        artist_id: first_id_of(v, "artists"),
        year: u64_of(v, "year") as u32,
        cover_uri: album_cover(v),
        track_count: u64_of(v, "trackCount") as u32,
    }
}

pub(crate) fn parse_artist(v: &Value) -> Artist {
    let genres = v
        .get("genres")
        .and_then(|g| g.as_array())
        .map(|arr| arr.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    Artist { id: str_of(v, "id"), name: str_of(v, "name"), cover_uri: artist_cover(v), genres }
}

/// Заголовок события ленты: rich-text массив `{text}` или просто строка.
fn rich_title(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr.iter().map(|x| str_of(x, "text")).collect::<Vec<_>>().join(""),
        _ => String::new(),
    }
}

fn card_from_best(v: &Value) -> Option<Card> {
    let ty = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    let r = v.get("result")?;
    match ty {
        "track" => Some(Card::Track(parse_track(r))),
        "album" => Some(Card::Album(parse_album(r))),
        "artist" => Some(Card::Artist(parse_artist(r))),
        "playlist" => Some(Card::Playlist(parse_playlist(r))),
        _ => None,
    }
}

pub(crate) fn parse_landing(j: &Value) -> Vec<Shelf> {
    let mut out = Vec::new();
    let blocks = match j.pointer("/result/blocks").and_then(|b| b.as_array()) {
        Some(b) => b,
        None => return out,
    };
    for b in blocks {
        let btype = b.get("type").and_then(|x| x.as_str()).unwrap_or("");
        let mut title = b.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if title.is_empty() {
            title = match btype {
                "personal-playlists" => "Собираем для вас",
                "new-releases" => "Новые релизы",
                "new-playlists" => "Популярные плейлисты",
                "charts" => "Чарты",
                _ => "",
            }
            .to_string();
        }
        let mut items = Vec::new();
        let ents = b.get("entities").and_then(|x| x.as_array()).map(|a| a.as_slice()).unwrap_or(&[]);
        for e in ents {
            let etype = e.get("type").and_then(|x| x.as_str()).unwrap_or("");
            let data = e.get("data").unwrap_or(&Value::Null);
            match etype {
                "personal-playlist" => {
                    let d = data.get("data").unwrap_or(data);
                    let pl = parse_playlist(d);
                    if pl.kind > 0 && !pl.title.is_empty() {
                        items.push(Card::Playlist(pl));
                    }
                }
                "playlist" => {
                    let pl = parse_playlist(data);
                    if pl.kind > 0 && !pl.title.is_empty() {
                        items.push(Card::Playlist(pl));
                    }
                }
                "album" => {
                    let a = parse_album(data);
                    if !a.id.is_empty() {
                        items.push(Card::Album(a));
                    }
                }
                _ => {}
            }
        }
        if !items.is_empty() {
            out.push(Shelf { title, items });
        }
    }
    out
}

pub(crate) fn parse_feed(j: &Value) -> Vec<Shelf> {
    let mut out = Vec::new();
    let days = match j.pointer("/result/days").and_then(|d| d.as_array()) {
        Some(d) => d,
        None => return out,
    };
    for day in days {
        for ev in day.get("events").and_then(|e| e.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
            let title = rich_title(ev.get("title").unwrap_or(&Value::Null));
            let mut items = Vec::new();
            if let Some(tracks) = ev.get("tracks").and_then(|t| t.as_array()) {
                for t in tracks {
                    let tr = parse_track(t);
                    if !tr.id.is_empty() {
                        items.push(Card::Track(tr));
                    }
                }
            }
            for key in ["similarArtists", "artistsWithArtistsFromHistory"] {
                if let Some(arr) = ev.get(key).and_then(|t| t.as_array()) {
                    for x in arr {
                        let a = x.get("artist").unwrap_or(x);
                        let ar = parse_artist(a);
                        if !ar.id.is_empty() {
                            items.push(Card::Artist(ar));
                        }
                    }
                }
            }
            if !items.is_empty() {
                out.push(Shelf { title, items });
            }
        }
    }
    out
}

pub(crate) fn parse_search_all(j: &Value) -> SearchResults {
    let mut r = SearchResults::default();
    let res = match j.get("result") {
        Some(r) => r,
        None => return r,
    };
    if let Some(best) = res.get("best") {
        r.best = card_from_best(best);
    }
    let list = |k: &str| -> Vec<Value> {
        res.pointer(&format!("/{k}/results"))
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default()
    };
    for t in list("tracks") {
        let tr = parse_track(&t);
        if !tr.id.is_empty() {
            r.tracks.push(tr);
        }
    }
    for a in list("albums") {
        let al = parse_album(&a);
        if !al.id.is_empty() {
            r.albums.push(al);
        }
    }
    for a in list("artists") {
        let ar = parse_artist(&a);
        if !ar.id.is_empty() {
            r.artists.push(ar);
        }
    }
    for p in list("playlists") {
        let pl = parse_playlist(&p);
        if pl.kind > 0 {
            r.playlists.push(pl);
        }
    }
    r
}

pub(crate) fn parse_liked_playlists(j: &Value) -> Vec<Playlist> {
    j.get("result")
        .and_then(|r| r.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| {
                    let p = x.get("playlist").unwrap_or(x);
                    let pl = parse_playlist(p);
                    if pl.kind > 0 && !pl.title.is_empty() { Some(pl) } else { None }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn parse_liked_artists(j: &Value) -> Vec<Artist> {
    j.get("result")
        .and_then(|r| r.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| {
                    let a = x.get("artist").unwrap_or(x);
                    let ar = parse_artist(a);
                    if !ar.id.is_empty() && !ar.name.is_empty() { Some(ar) } else { None }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn parse_album_with_tracks(j: &Value) -> (Album, Vec<Track>) {
    let r = j.get("result").unwrap_or(&Value::Null);
    let album = parse_album(r);
    let mut tracks = Vec::new();
    if let Some(vols) = r.get("volumes").and_then(|v| v.as_array()) {
        for vol in vols {
            if let Some(arr) = vol.as_array() {
                for t in arr {
                    let tr = parse_track(t);
                    if !tr.id.is_empty() {
                        tracks.push(tr);
                    }
                }
            }
        }
    }
    (album, tracks)
}

pub(crate) fn parse_artist_page(j: &Value) -> ArtistPage {
    let r = j.get("result").unwrap_or(&Value::Null);
    let mut p = ArtistPage { artist: parse_artist(r.get("artist").unwrap_or(&Value::Null)), ..Default::default() };
    if let Some(arr) = r.get("popularTracks").and_then(|x| x.as_array()) {
        for t in arr {
            let tr = parse_track(t);
            if !tr.id.is_empty() {
                p.tracks.push(tr);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    for key in ["albums", "alsoAlbums"] {
        if let Some(arr) = r.get(key).and_then(|x| x.as_array()) {
            for a in arr {
                let al = parse_album(a);
                if !al.id.is_empty() && seen.insert(al.id.clone()) {
                    p.albums.push(al);
                }
            }
        }
    }
    p.albums.truncate(20);
    if let Some(arr) = r.get("similarArtists").and_then(|x| x.as_array()) {
        for a in arr {
            let ar = parse_artist(a);
            if !ar.id.is_empty() && !ar.name.is_empty() {
                p.similar.push(ar);
            }
        }
    }
    p.similar.truncate(10);
    p
}

fn request(
    token: &str,
    url: &str,
) -> Result<Value, String> {
    let auth = format!("OAuth {token}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("User-Agent", "Yandex-Music-API"),
        ("X-Yandex-Music-Client", "YandexMusicDesktopAppWindows/6.0.0"),
    ];
    let resp = winhttp::get(url, &headers, 30000)?;
    let text = String::from_utf8_lossy(&resp.body);
    if resp.status != 200 {
        let msg = error_message(&text).unwrap_or_else(|| text.chars().take(200).collect());
        return Err(format!("HTTP {}: {}", resp.status, msg));
    }
    serde_json::from_str(&text).map_err(|e| format!("JSON: {e}"))
}

/// Check the token. Returns (uid, login).
pub fn account(token: &str) -> Result<(String, String), String> {
    let j = request(token, &format!("{BASE}/account/status"))?;
    let acct = j
        .pointer("/result/account")
        .ok_or_else(|| "нет account в ответе".to_string())?;
    Ok((str_of(acct, "uid"), str_of(acct, "login")))
}

pub fn playlists(token: &str, uid: &str) -> Result<Vec<Playlist>, String> {
    let j = request(
        token,
        &format!("{BASE}/users/{uid}/playlists/list"),
    )?;
    let arr = j
        .get("result")
        .and_then(|r| r.as_array())
        .ok_or_else(|| "нет result".to_string())?;
    Ok(arr
        .iter()
        .map(|p| {
            let mut pl = parse_playlist(p);
            if pl.uid.is_empty() {
                pl.uid = uid.to_string();
            }
            pl
        })
        .collect())
}

pub fn playlist_tracks(token: &str, uid: &str, kind: u64) -> Result<Vec<Track>, String> {
    let j = request(
        token,
        &format!("{BASE}/users/{uid}/playlists/{kind}"),
    )?;
    let tracks = j
        .pointer("/result/tracks")
        .and_then(|t| t.as_array())
        .ok_or_else(|| "нет tracks".to_string())?;
    let mut out = Vec::new();
    for item in tracks {
        if let Some(t) = item.get("track") {
            let t = normalize_track(parse_track(t), item);
            out.push(t);
        }
    }
    Ok(out)
}

/// playlists/tracks items may wrap the track; duration lives on the track itself,
/// but album id is in the track's albums. Keep as parsed.
fn normalize_track(t: Track, _item: &Value) -> Track {
    t
}

pub fn liked_ids(token: &str, uid: &str) -> Result<Vec<String>, String> {
    let j = request(token, &format!("{BASE}/users/{uid}/likes/tracks"))?;
    let arr = j
        .pointer("/result/library/tracks")
        .and_then(|t| t.as_array())
        .ok_or_else(|| "нет library.tracks".to_string())?;
    Ok(arr.iter().map(|t| str_of(t, "id")).collect())
}

fn post_form(token: &str, url: &str, body: &str) -> Result<Value, String> {
    let auth = format!("OAuth {token}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("User-Agent", "Yandex-Music-API"),
        ("X-Yandex-Music-Client", "YandexMusicDesktopAppWindows/6.0.0"),
        ("Content-Type", "application/x-www-form-urlencoded"),
    ];
    let resp = winhttp::post(url, &headers, body, 30000)?;
    let text = String::from_utf8_lossy(&resp.body);
    if resp.status != 200 {
        let msg = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|j| {
                j.get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|m| m.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| text.chars().take(200).collect());
        return Err(format!("HTTP {}: {}", resp.status, msg));
    }
    serde_json::from_str(&text).map_err(|e| format!("JSON: {e}"))
}

/// Add the track to the user's likes («Мне нравится»).
pub fn like_track(token: &str, uid: &str, track_id: &str) -> Result<(), String> {
    let body = format!("track-ids={}", percent_encode(track_id));
    post_form(
        token,
        &format!("{BASE}/users/{uid}/likes/tracks/add-multiple"),
        &body,
    )?;
    Ok(())
}

/// Remove the track from the user's likes.
pub fn unlike_track(token: &str, uid: &str, track_id: &str) -> Result<(), String> {
    let body = format!("track-ids={}", percent_encode(track_id));
    post_form(
        token,
        &format!("{BASE}/users/{uid}/likes/tracks/remove"),
        &body,
    )?;
    Ok(())
}

/// Добавляет трек в профиль пользователя «Не нравится».
pub fn dislike_track(token: &str, uid: &str, track_id: &str) -> Result<(), String> {
    let body = format!("track-ids={}", percent_encode(track_id));
    post_form(
        token,
        &format!("{BASE}/users/{uid}/dislikes/tracks/add-multiple"),
        &body,
    )?;
    Ok(())
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Unix-секунды → `YYYY-MM-DDTHH:MM:SS.mmmZ` (UTC).
pub fn iso8601_utc(ts: u64) -> String {
    let days = (ts / 86_400) as i64;
    let rem = ts % 86_400;
    // Howard Hinnant, civil_from_days.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 }.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.000Z")
}

/// Событие `dislike` в фидбэк rotor-сессии, чтобы волна не повторяла трек.
pub fn rotor_feedback_dislike(
    token: &str,
    radio_session_id: &str,
    track_id: &str,
    album_id: &str,
    total_played_seconds: f64,
    batch_id: Option<&str>,
) -> Result<(), String> {
    let track_key = if album_id.is_empty() {
        track_id.to_string()
    } else {
        format!("{track_id}:{album_id}")
    };
    let mut event = serde_json::Map::new();
    event.insert("type".into(), serde_json::json!("dislike"));
    event.insert(
        "timestamp".into(),
        serde_json::json!(iso8601_utc(now_unix_secs())),
    );
    event.insert("trackId".into(), serde_json::json!(track_key));
    event.insert(
        "totalPlayedSeconds".into(),
        serde_json::json!(total_played_seconds.max(0.0)),
    );
    let mut body = serde_json::Map::new();
    body.insert("event".into(), serde_json::Value::Object(event));
    if let Some(b) = batch_id.filter(|b| !b.is_empty()) {
        body.insert("batchId".into(), serde_json::json!(b));
    }
    let url = format!(
        "{BASE}/rotor/session/{}/feedback",
        percent_encode(radio_session_id)
    );
    post_json(token, &url, &serde_json::Value::Object(body).to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Публичное чтение чужой библиотеки (без токена) и перенос в свой аккаунт
// ---------------------------------------------------------------------------

/// Ключ трека для лайков и операций с плейлистами (`id` + `albumId`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TrackKey {
    pub id: String,
    pub album_id: String,
}

fn val_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// GET без авторизации: публичные профили, лайки и плейлисты по ссылке.
fn anon_get(url: &str) -> Result<Value, String> {
    let headers = [
        ("User-Agent", "Yandex-Music-API"),
        ("X-Yandex-Music-Client", "YandexMusicDesktopAppWindows/6.0.0"),
    ];
    let resp = winhttp::get(url, &headers, 30000)?;
    let text = String::from_utf8_lossy(&resp.body);
    if resp.status != 200 {
        let msg = error_message(&text).unwrap_or_else(|| text.chars().take(200).collect());
        return Err(format!("HTTP {}: {}", resp.status, msg));
    }
    serde_json::from_str(&text).map_err(|e| format!("JSON: {e}"))
}

fn track_key_from_short(v: &Value) -> Option<TrackKey> {
    let id = str_of(v, "id");
    if id.is_empty() {
        return None;
    }
    let mut album_id = str_of(v, "albumId");
    if album_id.is_empty() {
        album_id = v
            .pointer("/albums/0/id")
            .map(val_str)
            .unwrap_or_default();
    }
    Some(TrackKey { id, album_id })
}

fn playlist_track_keys(j: &Value) -> Result<Vec<TrackKey>, String> {
    let tracks = j
        .pointer("/result/tracks")
        .and_then(|t| t.as_array())
        .ok_or_else(|| "нет tracks".to_string())?;
    let mut out = Vec::new();
    for item in tracks {
        // An item is either {"track": {...}} or (rare) the track object itself.
        let t = item.get("track").unwrap_or(item);
        if let Some(k) = track_key_from_short(t) {
            out.push(k);
        }
    }
    Ok(out)
}

/// Публичные плейлисты профиля по логину (без токена).
pub fn public_playlists(login: &str) -> Result<Vec<Playlist>, String> {
    let j = anon_get(&format!(
        "{BASE}/users/{}/playlists/list",
        percent_encode(login)
    ))?;
    let arr = j
        .get("result")
        .and_then(|r| r.as_array())
        .ok_or_else(|| "нет result".to_string())?;
    Ok(arr.iter().map(parse_playlist).collect())
}

/// Публичные лайки профиля по логину (без токена): id трека и albumId.
pub fn public_likes(login: &str) -> Result<Vec<TrackKey>, String> {
    let j = anon_get(&format!(
        "{BASE}/users/{}/likes/tracks",
        percent_encode(login)
    ))?;
    let arr = j
        .pointer("/result/library/tracks")
        .and_then(|t| t.as_array())
        .ok_or_else(|| "нет library.tracks".to_string())?;
    Ok(arr.iter().filter_map(track_key_from_short).collect())
}

/// Публичный плейлист по логину владельца и kind (без токена): (название, треки).
pub fn public_playlist_tracks(owner_login: &str, kind: u64) -> Result<(String, Vec<TrackKey>), String> {
    let j = anon_get(&format!(
        "{BASE}/users/{}/playlists/{}",
        percent_encode(owner_login),
        kind
    ))?;
    let title = j
        .pointer("/result/title")
        .map(val_str)
        .unwrap_or_default();
    Ok((title, playlist_track_keys(&j)?))
}

/// Публичный плейлист по uuid (без токена): (название, треки).
pub fn public_playlist_tracks_by_uuid(uuid: &str) -> Result<(String, Vec<TrackKey>), String> {
    let j = anon_get(&format!("{BASE}/playlist/{}", percent_encode(uuid)))?;
    let title = j
        .pointer("/result/title")
        .map(val_str)
        .unwrap_or_default();
    Ok((title, playlist_track_keys(&j)?))
}

/// Плейлист текущего аккаунта (с токеном): revision и пары (id, albumId) —
/// чтобы дополнить уже существующий плейлист недостающими треками.
pub fn my_playlist_revision_keys(
    token: &str,
    uid: &str,
    kind: u64,
) -> Result<(u64, Vec<TrackKey>), String> {
    let j = request(token, &format!("{BASE}/users/{uid}/playlists/{kind}"))?;
    let rev = j
        .pointer("/result")
        .map(|r| u64_of(r, "revision"))
        .unwrap_or(0);
    Ok((rev, playlist_track_keys(&j)?))
}

/// Добавить несколько треков в «Мне нравится» одним запросом.
/// Формат как у MarshalX/yandex-music-api: повторяющиеся ключи `track-ids`.
pub fn likes_add_multiple(token: &str, uid: &str, ids: &[String]) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut body = String::new();
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            body.push('&');
        }
        body.push_str("track-ids=");
        body.push_str(&percent_encode(id));
    }
    post_form(
        token,
        &format!("{BASE}/users/{uid}/likes/tracks/add-multiple"),
        &body,
    )?;
    Ok(())
}

/// Созданный плейлист: kind и revision нужны для последующего change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistEdit {
    pub kind: u64,
    pub revision: u64,
}

/// Создать пустой публичный плейлист; вернуть его kind и revision.
pub fn create_playlist(token: &str, uid: &str, title: &str) -> Result<PlaylistEdit, String> {
    let body = format!("title={}&visibility=public", percent_encode(title));
    let j = post_form(token, &format!("{BASE}/users/{uid}/playlists/create"), &body)?;
    let res = j
        .get("result")
        .ok_or_else(|| "нет result в ответе создания плейлиста".to_string())?;
    let edit = PlaylistEdit {
        kind: u64_of(res, "kind"),
        revision: u64_of(res, "revision"),
    };
    if edit.kind == 0 {
        return Err("Яндекс не вернул номер созданного плейлиста".to_string());
    }
    Ok(edit)
}

/// Вставить треки в плейлист на позицию `at` (JSON-diff API) и вернуть новую revision.
/// Формат diff: `[{"op":"insert","at":N,"tracks":[{"id":"…","albumId":"…"}]}]`.
pub fn playlist_insert_tracks(
    token: &str,
    uid: &str,
    kind: u64,
    revision: u64,
    at: usize,
    keys: &[TrackKey],
) -> Result<u64, String> {
    if keys.is_empty() {
        return Ok(revision);
    }
    let tracks: Vec<Value> = keys
        .iter()
        .map(|k| serde_json::json!({ "id": k.id, "albumId": k.album_id }))
        .collect();
    let diff = serde_json::json!([{ "op": "insert", "at": at, "tracks": tracks }]).to_string();
    let body = format!(
        "kind={kind}&revision={revision}&diff={}",
        percent_encode(&diff)
    );
    let j = post_form(
        token,
        &format!("{BASE}/users/{uid}/playlists/{kind}/change"),
        &body,
    )?;
    let res = j
        .get("result")
        .ok_or_else(|| "нет result в ответе изменения плейлиста".to_string())?;
    let rev = u64_of(res, "revision");
    Ok(if rev == 0 { revision + 1 } else { rev })
}

fn fetch_tracks_chunk(token: &str, ids: &[String]) -> Result<Vec<Track>, String> {
    let url = format!("{BASE}/tracks?track-ids={}", ids.join(","));
    let j = request(token, &url)?;
    let arr = j
        .get("result")
        .and_then(|r| r.as_array())
        .ok_or_else(|| "нет result".to_string())?;
    Ok(arr.iter().map(parse_track).collect())
}

/// Fetch track metadata by ids. Chunks of 100 are requested in parallel.
pub fn tracks_by_ids(token: &str, ids: &[String]) -> Result<Vec<Track>, String> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let chunks: Vec<Vec<String>> = ids.chunks(100).map(|c| c.to_vec()).collect();
    if chunks.len() == 1 {
        return fetch_tracks_chunk(token, &chunks[0]);
    }
    let results: Vec<Result<Vec<Track>, String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = chunks
            .iter()
            .map(|chunk| {
                let token = token.to_string();
                let chunk = chunk.clone();
                scope.spawn(move || fetch_tracks_chunk(&token, &chunk))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| Err("поток загрузки упал".to_string())))
            .collect()
    });
    let mut out = Vec::new();
    for r in results {
        out.extend(r?);
    }
    Ok(out)
}

/// Serialize a track for the local likes cache.
pub fn track_to_json(t: &Track) -> Value {
    let artists: Vec<Value> = t
        .artists
        .iter()
        .map(|a| serde_json::json!({"id": a.id, "name": a.name}))
        .collect();
    serde_json::json!({
        "id": t.id,
        "title": t.title,
        "artist": t.artist,
        "album": t.album,
        "duration_ms": t.duration_ms,
        "album_id": t.album_id,
        "artist_id": t.artist_id,
        "cover_uri": t.cover_uri,
        "lyrics_available": t.lyrics_available,
        "artists": artists,
    })
}

/// Parse tracks saved by `track_to_json`. Старые кэши без `artists`
/// восстанавливают список из строки `artist` (id известен только первому).
pub fn tracks_from_json(v: &Value) -> Vec<Track> {
    v.as_array()
        .map(|arr| {
            arr.iter()
                .map(|x| {
                    let artist = str_of(x, "artist");
                    let artist_id = str_of(x, "artist_id");
                    let has_artists_key = x.get("artists").is_some();
                    let mut artists: Vec<TrackArtist> = x
                        .get("artists")
                        .and_then(|a| a.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|a| {
                                    let name = str_of(a, "name");
                                    if name.is_empty() {
                                        None
                                    } else {
                                        Some(TrackArtist { id: str_of(a, "id"), name })
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if artists.is_empty() && !has_artists_key && !artist.is_empty() {
                        artists = artist
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .enumerate()
                            .map(|(i, name)| TrackArtist {
                                id: if i == 0 { artist_id.clone() } else { String::new() },
                                name: name.to_string(),
                            })
                            .collect();
                    }
                    Track {
                        id: str_of(x, "id"),
                        title: str_of(x, "title"),
                        artist,
                        album: str_of(x, "album"),
                        duration_ms: u64_of(x, "duration_ms"),
                        album_id: str_of(x, "album_id"),
                        artist_id,
                        cover_uri: str_of(x, "cover_uri"),
                        lyrics_available: x
                            .get("lyrics_available")
                            .and_then(|b| b.as_bool())
                            .unwrap_or(false),
                        artists,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn playlist_to_json(p: &Playlist) -> Value {
    serde_json::json!({
        "uid": p.uid,
        "kind": p.kind,
        "title": p.title,
        "count": p.count,
        "cover_uri": p.cover_uri,
        "owner_login": p.owner_login,
    })
}

pub fn playlists_from_json(v: &Value) -> Vec<Playlist> {
    v.as_array()
        .map(|arr| {
            arr.iter()
                .map(|x| Playlist {
                    uid: str_of(x, "uid"),
                    kind: u64_of(x, "kind"),
                    title: str_of(x, "title"),
                    count: u64_of(x, "count"),
                    cover_uri: str_of(x, "cover_uri"),
                    owner_login: str_of(x, "owner_login"),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn search(token: &str, query: &str) -> Result<Vec<Track>, String> {
    let enc = percent_encode(query);
    let url = format!("{BASE}/search?text={enc}&type=track&page=0&page-size=20");
    let j = request(token, &url)?;
    let arr = j
        .pointer("/result/tracks/results")
        .and_then(|t| t.as_array())
        .ok_or_else(|| "нет tracks.results".to_string())?;
    Ok(arr.iter().map(parse_track).collect())
}

/// Полки Главного из `landing3`.
pub fn landing(token: &str) -> Result<Vec<Shelf>, String> {
    let j = request(
        token,
        &format!("{BASE}/landing3?blocks=personal-playlists,new-releases,new-playlists,charts"),
    )?;
    Ok(parse_landing(&j))
}

/// Лента рекомендаций (`feed`) → полки треков и исполнителей.
pub fn feed(token: &str) -> Result<Vec<Shelf>, String> {
    let j = request(token, &format!("{BASE}/feed"))?;
    Ok(parse_feed(&j))
}

/// Поиск по всем категориям (лучший результат + треки/альбомы/исполнители/плейлисты).
pub fn search_all(token: &str, query: &str) -> Result<SearchResults, String> {
    let enc = percent_encode(query);
    let j = request(token, &format!("{BASE}/search?text={enc}&type=all&page=0&page-size=20"))?;
    Ok(parse_search_all(&j))
}

/// Понравившиеся альбомы: API отдаёт только id+timestamp, метаданные догружаем по одному.
pub fn liked_albums(token: &str, uid: &str) -> Result<Vec<Album>, String> {
    let j = request(token, &format!("{BASE}/users/{uid}/likes/albums"))?;
    let arr = j
        .get("result")
        .and_then(|r| r.as_array())
        .ok_or_else(|| "нет result".to_string())?;
    let ids: Vec<String> = arr
        .iter()
        .map(|x| str_of(x.get("album").unwrap_or(x), "id"))
        .filter(|s| !s.is_empty())
        .take(30)
        .collect();
    let mut out = Vec::new();
    let mut last_err = None;
    for id in &ids {
        match request(token, &format!("{BASE}/albums/{id}")) {
            Ok(v) => {
                let a = parse_album(v.get("result").unwrap_or(&Value::Null));
                if !a.id.is_empty() {
                    out.push(a);
                }
            }
            Err(e) => last_err = Some(e),
        }
    }
    if out.is_empty() && !ids.is_empty() {
        return Err(last_err.unwrap_or_else(|| "не удалось загрузить альбомы".to_string()));
    }
    Ok(out)
}

pub fn liked_artists(token: &str, uid: &str) -> Result<Vec<Artist>, String> {
    let j = request(token, &format!("{BASE}/users/{uid}/likes/artists"))?;
    Ok(parse_liked_artists(&j))
}

pub fn liked_playlists(token: &str, uid: &str) -> Result<Vec<Playlist>, String> {
    let j = request(token, &format!("{BASE}/users/{uid}/likes/playlists"))?;
    Ok(parse_liked_playlists(&j))
}

pub fn album_with_tracks(token: &str, album_id: &str) -> Result<(Album, Vec<Track>), String> {
    let j = request(token, &format!("{BASE}/albums/{album_id}/with-tracks"))?;
    Ok(parse_album_with_tracks(&j))
}

pub fn artist_page(token: &str, artist_id: &str) -> Result<ArtistPage, String> {
    let j = request(token, &format!("{BASE}/artists/{artist_id}"))?;
    Ok(parse_artist_page(&j))
}

/// «Моя волна»: personal radio station user:onyourwave.
/// Returns the next batch of tracks and the batchId to request the following one.
pub struct WaveBatch {
    pub tracks: Vec<Track>,
    pub batch_id: String,
}

pub fn wave_tracks(
    token: &str,
    queue_id: &str,
    batch_id: Option<&str>,
) -> Result<WaveBatch, String> {
    rotor_tracks(token, "user:onyourwave", queue_id, batch_id)
}

/// Tracks of an arbitrary rotor station (wave is `user:onyourwave`).
pub fn rotor_tracks(
    token: &str,
    station: &str,
    queue_id: &str,
    batch_id: Option<&str>,
) -> Result<WaveBatch, String> {
    let mut url = format!(
        "{BASE}/rotor/station/{}/tracks?queueId={}",
        station,
        percent_encode(queue_id)
    );
    if let Some(b) = batch_id {
        url.push_str("&batchId=");
        url.push_str(&percent_encode(b));
    }
    let j = request(token, &url)?;
    let res = j
        .get("result")
        .ok_or_else(|| "нет result в ответе волны".to_string())?;
    let seq = res
        .get("sequence")
        .and_then(|s| s.as_array())
        .ok_or_else(|| "нет sequence в ответе волны".to_string())?;
    let mut tracks = Vec::new();
    for item in seq {
        if let Some(t) = item.get("track") {
            if t.is_object() {
                tracks.push(parse_track(t));
            }
        }
    }
    let batch_id = str_of(res, "batchId");
    Ok(WaveBatch { tracks, batch_id })
}

/// One batch returned by a rotor session (`/rotor/session/new` or
/// `/rotor/session/{id}/tracks`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SessionBatch {
    pub tracks: Vec<Track>,
    pub batch_id: String,
    /// Present in the `session/new` answer; later batches omit it.
    pub radio_session_id: String,
    pub unknown_session: bool,
}

fn post_json(token: &str, url: &str, body: &str) -> Result<Value, String> {
    let auth = format!("OAuth {token}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("User-Agent", "Yandex-Music-API"),
        ("X-Yandex-Music-Client", "YandexMusicAndroid/24023621"),
        ("Content-Type", "application/json"),
    ];
    let resp = winhttp::post(url, &headers, body, 30000)?;
    let text = String::from_utf8_lossy(&resp.body);
    if resp.status != 200 {
        let msg = error_message(&text).unwrap_or_else(|| text.chars().take(200).collect());
        return Err(format!("HTTP {}: {}", resp.status, msg));
    }
    serde_json::from_str(&text).map_err(|e| format!("JSON: {e}"))
}

/// Extracts the human-readable message from an API error body: either
/// `{"error":{"message":…}}` or `{"result":{"name":…,"message":…}}`
/// (rotor endpoints answer in the second shape).
fn error_message(text: &str) -> Option<String> {
    let j: Value = serde_json::from_str(text).ok()?;
    j.get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .or_else(|| {
            j.get("result")
                .and_then(|r| r.get("message"))
                .and_then(|m| m.as_str())
        })
        .map(|s| s.to_string())
}

pub fn parse_rotor_session(j: &Value) -> Result<SessionBatch, String> {
    let res = j
        .get("result")
        .ok_or_else(|| "нет result в ответе сессии".to_string())?;
    let unknown_session = res
        .get("unknownSession")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    let mut tracks = Vec::new();
    if let Some(seq) = res.get("sequence").and_then(|s| s.as_array()) {
        for item in seq {
            if let Some(t) = item.get("track") {
                if t.is_object() {
                    tracks.push(parse_track(t));
                }
            }
        }
    }
    Ok(SessionBatch {
        tracks,
        batch_id: str_of(res, "batchId"),
        radio_session_id: str_of(res, "radioSessionId"),
        unknown_session,
    })
}

/// Starts a rotor session for the given seeds (stations and settings like
/// `settingMoodEnergy:active`); returns the first batch and radioSessionId.
pub fn rotor_session_new(token: &str, seeds: &[String]) -> Result<SessionBatch, String> {
    let body = serde_json::json!({
        "seeds": seeds,
        "queue": [],
        "includeTracksInResponse": true,
        "includeWaveModel": true,
        "interactive": true,
    });
    let j = post_json(token, &format!("{BASE}/rotor/session/new"), &body.to_string())?;
    parse_rotor_session(&j)
}

/// Next batch of an existing rotor session. `queue` holds the ids of tracks
/// already handed out by the session: the server expects a JSON array of
/// strings (`{"queue":["trackId", …]}`), not `{trackId, albumId}` objects —
/// objects answer 400 «Cannot deserialize value of type java.lang.String».
pub fn rotor_session_tracks(
    token: &str,
    radio_session_id: &str,
    queue: &[String],
) -> Result<SessionBatch, String> {
    let body = session_tracks_body(queue);
    let url = format!(
        "{BASE}/rotor/session/{}/tracks",
        percent_encode(radio_session_id)
    );
    let j = post_json(token, &url, &body.to_string())?;
    parse_rotor_session(&j)
}

fn session_tracks_body(queue: &[String]) -> Value {
    serde_json::json!({ "queue": queue })
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        let c = *b;
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~') {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

fn xml_tag(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    match (xml.find(&open), xml.find(&close)) {
        (Some(a), Some(b)) if b > a => xml[a + open.len()..b].trim().to_string(),
        _ => String::new(),
    }
}

/// Resolve a playable MP3 stream URL for the track.
pub fn stream_url(token: &str, track_id: &str) -> Result<String, String> {
    let di = request(
        token,
        &format!("{BASE}/tracks/{track_id}/download-info"),
    )?;
    let arr = di
        .get("result")
        .and_then(|r| r.as_array())
        .ok_or_else(|| "нет download-info".to_string())?;
    let pick = arr
        .iter()
        .find(|x| str_of(x, "codec") == "mp3" && x.get("preview").and_then(|p| p.as_bool()) == Some(false))
        .or_else(|| arr.first())
        .ok_or_else(|| "нет вариантов загрузки".to_string())?;
    let info_url = str_of(pick, "downloadInfoUrl");
    if info_url.is_empty() {
        return Err("пустой downloadInfoUrl".to_string());
    }
    let auth = format!("OAuth {token}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("User-Agent", "Yandex-Music-API"),
        ("X-Yandex-Music-Client", "YandexMusicDesktopAppWindows/6.0.0"),
    ];
    let resp = winhttp::get(&info_url, &headers, 30000)?;
    if resp.status != 200 {
        return Err(format!("download-info HTTP {}", resp.status));
    }
    let xml = String::from_utf8_lossy(&resp.body);
    let host = xml_tag(&xml, "host");
    let path = xml_tag(&xml, "path");
    let ts = xml_tag(&xml, "ts");
    let s = xml_tag(&xml, "s");
    if host.is_empty() || path.is_empty() || ts.is_empty() || s.is_empty() {
        return Err("не удалось разобрать download-info".to_string());
    }
    Ok(format!("https://{host}/get-mp3/{s}/{ts}{path}?{ts}"))
}

/// Key used by the official clients to sign the lyrics request
/// (`base64(HMAC-SHA256(key, "{track_id}{timeStamp}"))`).
pub const LYRICS_SIGN_KEY: &str = "p93jhgh689SBReK6ghtw62";

/// Extracts `result.downloadUrl` from a lyrics API response.
pub fn parse_lyrics_download_url(v: &Value) -> Result<String, String> {
    let url = v
        .get("result")
        .and_then(|r| r.get("downloadUrl"))
        .and_then(|u| u.as_str())
        .unwrap_or("")
        .to_string();
    if url.is_empty() {
        // Some responses carry an explicit error instead.
        let msg = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .filter(|m| !m.is_empty())
            .unwrap_or("текст недоступен");
        return Err(msg.to_string());
    }
    Ok(url)
}

/// Fetches the plain-text lyrics of a track. The API requires a signed request
/// with the Android client header; the returned URL is a plain pre-signed S3 URL.
pub fn lyrics(token: &str, track_id: &str) -> Result<String, String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let sign = crate::sha256::url_encode(&crate::sha256::lyrics_sign(track_id, ts, LYRICS_SIGN_KEY));
    let url = format!("{BASE}/tracks/{track_id}/lyrics?format=TEXT&timeStamp={ts}&sign={sign}");
    let auth = format!("OAuth {token}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("User-Agent", "Yandex-Music-API"),
        ("X-Yandex-Music-Client", "YandexMusicAndroid/24023621"),
    ];
    let resp = winhttp::get(&url, &headers, 30000)?;
    let text = String::from_utf8_lossy(&resp.body);
    if resp.status != 200 {
        return Err(format!("HTTP {}: {}", resp.status, text.chars().take(160).collect::<String>()));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("JSON: {e}"))?;
    let dl = parse_lyrics_download_url(&v)?;
    let resp = winhttp::get(&dl, &[], 30000)?;
    if resp.status != 200 {
        return Err(format!("HTTP {} (файл текста)", resp.status));
    }
    let text = String::from_utf8_lossy(&resp.body).trim().to_string();
    if text.is_empty() {
        return Err("пустой текст".to_string());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lyrics_download_url_parse() {
        let ok = json!({"result": {"downloadUrl": "https://music-lyric.s3-private.mds.yandex.net/0.TEXT/0?X-Amz-Signature=x"}});
        assert_eq!(
            parse_lyrics_download_url(&ok).unwrap(),
            "https://music-lyric.s3-private.mds.yandex.net/0.TEXT/0?X-Amz-Signature=x"
        );
        let err = json!({"error": {"name": "Invalid Sign", "message": ""}});
        assert_eq!(parse_lyrics_download_url(&err), Err("текст недоступен".to_string()));
        let no_url = json!({"result": {}});
        assert!(parse_lyrics_download_url(&no_url).is_err());
    }

    #[test]
    fn track_parse_reads_new_fields() {
        let v = json!({
            "id": "123", "title": "Song", "durationMs": 215000, "lyricsAvailable": true,
            "artists": [{"id": "7", "name": "A"}, {"id": "8", "name": "B"}],
            "albums": [{"id": "55", "title": "Alb", "coverUri": "avatars.yandex.net/get-music-content/1/%%"}]
        });
        let t = parse_track(&v);
        assert_eq!((t.id.as_str(), t.title.as_str(), t.duration_ms), ("123", "Song", 215000));
        assert_eq!((t.artist.as_str(), t.artist_id.as_str()), ("A, B", "7"));
        assert_eq!(t.artists, vec![
            TrackArtist { id: "7".into(), name: "A".into() },
            TrackArtist { id: "8".into(), name: "B".into() },
        ]);
        assert_eq!((t.album.as_str(), t.album_id.as_str()), ("Alb", "55"));
        assert_eq!(t.cover_uri, "avatars.yandex.net/get-music-content/1/%%");
        assert!(t.lyrics_available);
    }

    #[test]
    fn track_json_roundtrip_and_old_format() {
        let t = Track { id: "1".into(), title: "T".into(), artist: "A, B".into(), album: "Al".into(),
            duration_ms: 1000, album_id: "9".into(), artist_id: "8".into(),
            cover_uri: "c/%%".into(), lyrics_available: true,
            artists: vec![
                TrackArtist { id: "8".into(), name: "A".into() },
                TrackArtist { id: "12".into(), name: "B".into() },
            ] };
        assert_eq!(tracks_from_json(&json!([track_to_json(&t)])), vec![t]);
        let old = json!([{"id":"2","title":"O","artist":"X","album":"Y","duration_ms":5}]);
        let o = &tracks_from_json(&old)[0];
        assert_eq!((o.id.as_str(), o.album_id.as_str(), o.cover_uri.as_str(), o.lyrics_available), ("2", "", "", false));
        assert_eq!(o.artists, vec![TrackArtist { id: String::new(), name: "X".into() }]);
        let legacy_multi = json!([{"id":"3","title":"M","artist":"First, Second","artist_id":"41"}]);
        let m = &tracks_from_json(&legacy_multi)[0];
        assert_eq!(m.artists, vec![
            TrackArtist { id: "41".into(), name: "First".into() },
            TrackArtist { id: String::new(), name: "Second".into() },
        ]);
    }

    #[test]
    fn playlist_parse_own_and_foreign() {
        let foreign = json!({"kind": 1003, "title": "Chill", "trackCount": 42, "uid": 777,
            "cover": {"uri": "avatars/%%"}, "owner": {"uid": 777, "login": "someone"}});
        let p = parse_playlist(&foreign);
        assert_eq!((p.uid.as_str(), p.kind, p.count, p.owner_login.as_str(), p.cover_uri.as_str()),
                   ("777", 1003, 42, "someone", "avatars/%%"));
        let own = json!({"kind": 1002, "title": "Sleep", "trackCount": 30});
        let p2 = parse_playlist(&own);
        assert_eq!((p2.uid.as_str(), p2.kind, p2.owner_login.as_str()), ("", 1002, ""));
        assert_eq!(playlists_from_json(&json!([playlist_to_json(&p)])), vec![p]);
    }

    #[test]
    fn album_parse() {
        let v = json!({"id": 2319819, "title": "Daft Punk", "year": 2014, "trackCount": 2,
            "coverUri": "avatars.yandex.net/get-music-content/42108/b293c478.a.2319819-1/%%",
            "artists": [{"id": 1528692, "name": "La-Le-Lu"}, {"id": 3, "name": "Guest"}]});
        let a = parse_album(&v);
        assert_eq!((a.id.as_str(), a.title.as_str(), a.year, a.track_count), ("2319819", "Daft Punk", 2014, 2));
        assert_eq!((a.artists.as_str(), a.artist_id.as_str()), ("La-Le-Lu, Guest", "1528692"));
        assert!(a.cover_uri.ends_with("/%%"));
        // fallback на ogImage / cover.uri
        let b = parse_album(&json!({"id": "5", "title": "X", "ogImage": "og/%%"}));
        assert_eq!(b.cover_uri, "og/%%");
    }

    #[test]
    fn artist_parse() {
        let v = json!({"id": "13905", "name": "Daft Punk",
            "cover": {"uri": "avatars.yandex.net/get-music-content/42108/cdb4013e.p.13905/%%"},
            "ogImage": "og/%%", "genres": ["house", "electronic"]});
        let a = parse_artist(&v);
        assert_eq!((a.id.as_str(), a.name.as_str()), ("13905", "Daft Punk"));
        assert_eq!(a.cover_uri, "avatars.yandex.net/get-music-content/42108/cdb4013e.p.13905/%%");
        assert_eq!(a.genres, vec!["house".to_string(), "electronic".to_string()]);
        let b = parse_artist(&json!({"id": 7, "name": "NoCover", "ogImage": "og/%%"}));
        assert_eq!((b.id.as_str(), b.cover_uri.as_str()), ("7", "og/%%"));
    }

    #[test]
    fn rich_title_concat() {
        let v = json!([{"type": "text", "text": "Нравится "},
            {"type": "genre", "text": "танцевальная музыка", "name": "dance"},
            {"type": "text", "text": "? А это слышали?"}]);
        assert_eq!(rich_title(&v), "Нравится танцевальная музыка? А это слышали?");
        assert_eq!(rich_title(&json!("просто строка")), "просто строка");
    }

    #[test]
    fn landing_parse_blocks_and_entities() {
        let j = json!({"result": {"blocks": [
            {"type": "personal-playlists", "title": "", "entities": [
                {"type": "personal-playlist", "data": {"type": "recentTracks", "data": {
                    "uid": 692529388, "kind": 188517674, "title": "Премьера",
                    "trackCount": 50, "cover": {"uri": "avatars/pp/%%"},
                    "owner": {"uid": 692529388, "login": "yandex"}}}},
                {"type": "personal-playlist", "data": {"type": "x", "data": {"title": "NoKind"}}}
            ]},
            {"type": "new-releases", "title": "Новые релизы", "entities": [
                {"type": "album", "data": {"id": 45614389, "title": "Lucerno", "year": 2026,
                    "trackCount": 4, "coverUri": "avatars/a/%%", "artists": [{"id": 1, "name": "A"}]}},
                {"type": "album", "data": {"title": "NoId"}}
            ]},
            {"type": "new-playlists", "title": "Популярные плейлисты", "entities": [
                {"type": "playlist", "data": {"uid": 103372440, "kind": 1565, "title": "Муза",
                    "trackCount": 100, "cover": {"uri": "avatars/pl/%%"}, "owner": {"login": "editors"}}}
            ]},
            {"type": "charts", "title": "Чарты", "entities": [
                {"type": "chart", "data": {"chartUrl": "russia", "title": "Чарт"}},
                {"type": "playlist", "data": {"uid": 139954184, "kind": 1029, "title": "Хиты FM", "trackCount": 50}}
            ]},
            {"type": "charts", "title": "Пустой", "entities": [{"type": "chart", "data": {}}]}
        ]}});
        let s = parse_landing(&j);
        assert_eq!(s.len(), 4);
        assert_eq!(s[0].title, "Собираем для вас");
        assert_eq!(s[0].items.len(), 1);
        match &s[0].items[0] {
            Card::Playlist(p) => assert_eq!((p.uid.as_str(), p.kind, p.owner_login.as_str(), p.cover_uri.as_str()),
                                            ("692529388", 188517674, "yandex", "avatars/pp/%%")),
            _ => panic!("playlist expected"),
        }
        assert_eq!(s[1].title, "Новые релизы");
        assert_eq!(s[1].items.len(), 1);
        match &s[1].items[0] { Card::Album(a) => assert_eq!((a.id.as_str(), a.title.as_str(), a.year), ("45614389", "Lucerno", 2026)), _ => panic!("album expected") }
        assert_eq!(s[2].title, "Популярные плейлисты");
        match &s[2].items[0] { Card::Playlist(p) => assert_eq!((p.kind, p.owner_login.as_str()), (1565, "editors")), _ => panic!() }
        assert_eq!(s[3].title, "Чарты");
        assert_eq!(s[3].items.len(), 1);
    }

    #[test]
    fn feed_parse_events() {
        let j = json!({"result": {"days": [{"events": [
            {"type": "new-tracks-of-favorite-genre",
             "title": [{"type": "text", "text": "Нравится "}, {"type": "genre", "text": "танцевальная музыка"}, {"type": "text", "text": "? А это слышали?"}],
             "tracks": [{"id": "148400806", "title": "Looping the Rooms", "durationMs": 134140,
                         "artists": [{"id": "5", "name": "X"}], "albums": [{"id": "9", "title": "Al", "coverUri": "c/%%"}]}]},
            {"type": "recommended-similar-artists",
             "title": [{"type": "text", "text": "Если вам нравится ..."}],
             "similarArtists": [{"artist": {"id": "3752728", "name": "FrankjavCee", "cover": {"uri": "a/%%"}, "genres": ["pop"]}, "subscribed": false}]},
            {"type": "promotion", "title": [{"type": "text", "text": ""}], "promo": {}},
            {"type": "recommended-artists-with-artists-from-history",
             "title": [{"type": "text", "text": "Это слушают люди"}],
             "artistsWithArtistsFromHistory": [{"artist": {"id": "2099064", "name": "Gareth Coker", "ogImage": "og/%%"}}]}
        ]}]}});
        let s = parse_feed(&j);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].title, "Нравится танцевальная музыка? А это слышали?");
        match &s[0].items[0] { Card::Track(t) => assert_eq!((t.id.as_str(), t.artist.as_str(), t.cover_uri.as_str()), ("148400806", "X", "c/%%")), _ => panic!() }
        match &s[1].items[0] { Card::Artist(a) => assert_eq!((a.id.as_str(), a.name.as_str(), a.genres.len()), ("3752728", "FrankjavCee", 1)), _ => panic!() }
        match &s[2].items[0] { Card::Artist(a) => assert_eq!((a.id.as_str(), a.name.as_str()), ("2099064", "Gareth Coker")), _ => panic!() }
    }

    #[test]
    fn search_all_parse() {
        let j = json!({"result": {
            "best": {"type": "artist", "result": {"id": 13905, "name": "Daft Punk", "cover": {"uri": "a/%%"}, "genres": ["house"]}},
            "tracks": {"total": 100, "results": [{"id": 113911861, "title": "Daft Punk", "durationMs": 1000,
                        "artists": [{"id": "7", "name": "A"}], "albums": [{"id": "55", "title": "Alb", "coverUri": "c/%%"}]}]},
            "albums": {"results": [{"id": 2319819, "title": "Daft Punk", "year": 2014, "trackCount": 2, "coverUri": "al/%%", "artists": [{"id": "1", "name": "B"}]}]},
            "artists": {"results": [{"id": "13905", "name": "Daft Punk", "cover": {"uri": "a/%%"}}]},
            "playlists": {"results": [{"uid": 457553308, "kind": 13905, "title": "Лучшее: Daft Punk", "trackCount": 1, "owner": {"login": "yamusic-bestsongs"}}]}
        }});
        let r = parse_search_all(&j);
        assert!(matches!(r.best, Some(Card::Artist(ref a)) if a.name == "Daft Punk"));
        assert_eq!(r.tracks.len(), 1);
        assert_eq!(r.tracks[0].id, "113911861");
        assert_eq!((r.albums.len(), r.albums[0].id.as_str()), (1, "2319819"));
        assert_eq!((r.artists.len(), r.artists[0].name.as_str()), (1, "Daft Punk"));
        assert_eq!((r.playlists.len(), r.playlists[0].owner_login.as_str()), (1, "yamusic-bestsongs"));
        // пустой/битый ответ не паникует
        let e = parse_search_all(&json!({"result": {"best": {"type": "video", "result": {}}}}));
        assert!(e.best.is_none() && e.tracks.is_empty());
    }

    #[test]
    fn collection_parse() {
        let lp = json!({"result": [
            {"playlist": {"uid": 2467942162u64, "kind": 51682282, "title": "Мой 2026", "trackCount": 5, "owner": {"login": "yamusic-my2026"}}},
            {"playlist": {"title": "NoKind"}}
        ]});
        let plays = parse_liked_playlists(&lp);
        assert_eq!(plays.len(), 1);
        assert_eq!((plays[0].kind, plays[0].owner_login.as_str()), (51682282, "yamusic-my2026"));
        let la = json!({"result": [{"artist": {"id": "5", "name": "A", "cover": {"uri": "c/%%"}}}, {"id": "6", "name": "B"}, {"name": "NoId"}]});
        let arts = parse_liked_artists(&la);
        assert_eq!(arts.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), vec!["5", "6"]);
        assert!(parse_liked_artists(&json!({"result": []})).is_empty());
    }

    #[test]
    fn album_and_artist_parse() {
        let alb = json!({"result": {"id": 2319819, "title": "Daft Punk", "year": 2014, "coverUri": "al/%%",
            "artists": [{"id": 1528692, "name": "La-Le-Lu"}],
            "volumes": [[{"id": "20392132", "title": "T", "durationMs": 250180, "artists": [{"id": "1528692", "name": "La-Le-Lu"}], "albums": [{"id": "2319819", "title": "Daft Punk", "coverUri": "al/%%"}]}, {"title": "skip"}]]}});
        let (a, ts) = parse_album_with_tracks(&alb);
        assert_eq!((a.id.as_str(), a.year, a.artist_id.as_str()), ("2319819", 2014, "1528692"));
        assert_eq!(ts.len(), 1);
        assert_eq!((ts[0].id.as_str(), ts[0].duration_ms), ("20392132", 250180));

        let art = json!({"result": {
            "artist": {"id": "13905", "name": "Daft Punk", "cover": {"uri": "ar/%%"}, "genres": ["house"]},
            "popularTracks": [{"id": "1", "title": "P1", "durationMs": 1000, "artists": [{"id": "13905", "name": "Daft Punk"}]}],
            "albums": [{"id": "100", "title": "Al1", "year": 2001, "coverUri": "c/%%", "artists": [{"id": "13905", "name": "Daft Punk"}]}],
            "alsoAlbums": [{"id": "100", "title": "Dup"}, {"id": "101", "title": "Al2", "year": 2005}],
            "similarArtists": [{"id": "2625", "name": "Pharrell Williams", "cover": {"uri": "s/%%"}}, {"name": "NoId"}]
        }});
        let p = parse_artist_page(&art);
        assert_eq!((p.artist.name.as_str(), p.tracks.len()), ("Daft Punk", 1));
        assert_eq!(p.albums.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), vec!["100", "101"]);
        assert_eq!(p.albums[1].title, "Al2");
        assert_eq!(p.similar.len(), 1);
        assert_eq!(p.similar[0].name, "Pharrell Williams");
    }

    #[test]
    fn rotor_session_parse() {
        let new = json!({"result": {
            "radioSessionId": "abc-123",
            "batchId": "batch-1",
            "sequence": [
                {"track": {"id": "10", "title": "T1", "durationMs": 1000, "artists": [{"id": "1", "name": "A"}], "albums": [{"id": "77", "title": "Al"}]}},
                {"track": {"id": "11", "title": "T2", "durationMs": 2000}},
                {"type": "ads"}
            ],
            "acceptedSeeds": ["user:onyourwave", "settingMoodEnergy:active"]
        }});
        let b = parse_rotor_session(&new).unwrap();
        assert_eq!(b.radio_session_id, "abc-123");
        assert_eq!(b.batch_id, "batch-1");
        assert_eq!(b.tracks.len(), 2);
        assert_eq!((b.tracks[0].id.as_str(), b.tracks[0].album_id.as_str()), ("10", "77"));
        assert!(!b.unknown_session);

        let next = json!({"result": {"batchId": "batch-2", "unknownSession": true, "sequence": []}});
        let b = parse_rotor_session(&next).unwrap();
        assert!(b.unknown_session);
        assert!(b.tracks.is_empty());
        assert!(b.radio_session_id.is_empty());
        assert!(parse_rotor_session(&json!({"error": "x"})).is_err());
    }

    #[test]
    fn session_tracks_queue_is_string_array() {
        // The rotor session expects `{"queue":["trackId", …]}`; objects in the
        // array make the server answer HTTP 400 (bad-request).
        let body = session_tracks_body(&["84000009".to_string(), "136141700".to_string()]);
        assert_eq!(body.to_string(), r#"{"queue":["84000009","136141700"]}"#);
        assert!(body["queue"].as_array().unwrap().iter().all(|v| v.is_string()));
        assert_eq!(session_tracks_body(&[]).to_string(), r#"{"queue":[]}"#);
    }

    #[test]
    fn error_message_reads_both_api_shapes() {
        assert_eq!(
            error_message(r#"{"error":{"message":"нет доступа"}}"#).as_deref(),
            Some("нет доступа")
        );
        let rotor = r#"{"result":{"name":"bad-request","message":"JSON parse error: Cannot deserialize value of type `java.lang.String` from Object value (token `JsonToken.START_OBJECT`)"},"invocationInfo":{}}"#;
        assert_eq!(
            error_message(rotor).as_deref(),
            Some("JSON parse error: Cannot deserialize value of type `java.lang.String` from Object value (token `JsonToken.START_OBJECT`)")
        );
        assert_eq!(error_message("<html>oops</html>"), None);
    }

    #[test]
    fn iso8601_utc_formats_timestamps() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso8601_utc(1_767_225_599), "2025-12-31T23:59:59.000Z");
        assert_eq!(iso8601_utc(1_767_225_600), "2026-01-01T00:00:00.000Z");
        assert_eq!(iso8601_utc(1_773_932_400), "2026-03-19T15:00:00.000Z");
        assert_eq!(iso8601_utc(1_709_164_800), "2024-02-29T00:00:00.000Z");
    }
}
