//! «Мои миксы» — personal sub-genre mixes in the spirit of Spotify Daily Mix.
//!
//! Built locally from the user's taste profile (`liked_tracks.json` +
//! `listening_history.json`) and Yandex Music public data: artist profiles
//! (`/artists/{id}` -> genres / similar artists) are clustered into sub-genres
//! and each cluster becomes a rotor session seeded by up to three artists.
//!
//! IMPORTANT: mixes are deliberately isolated from «Моя волна»: they never
//! touch `wave_seen.json`, `vibe_seen.json` or `wave_plan.rs`, and playback of
//! a mix is an ordinary finite queue (`Source::Mix`). Likes and listening
//! history keep working the usual way — that is the natural taste signal,
//! not a direct injection into the wave.

use crate::api;
use crate::listen::ListenLog;
use crate::store;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const MIX_MAX: usize = 6;
pub const CANDIDATE_MAX: usize = 24;
pub const PROFILES_MAX: usize = 20;
pub const MIX_TARGET_TRACKS: usize = 30;
pub const MIX_MIN_TRACKS: usize = 5;
pub const MAX_BATCHES: usize = 6;
pub const CACHE_TTL_MS: u64 = 14 * 86_400_000;
pub const DAY_MS: u64 = 86_400_000;
pub const LISTEN_REBUILD_MS: u64 = 20 * 60_000;
pub const MIX_V: u32 = 1;
const NET_PAUSE_MS: u64 = 170;

/// Pleasant badge/stripe palette for mix cards.
pub const ACCENTS: [u32; 5] = [
    0xFF7C5CFF,
    0xFF3FBF8F,
    0xFFFF8A3D,
    0xFF3DA5FF,
    0xFFE85C8A,
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mix {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub accent: u32,
    pub seeds: Vec<String>,
    pub built_ms: u64,
    pub tracks: Vec<api::Track>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MixesFile {
    pub v: u32,
    pub built_ms: u64,
    pub likes_len: usize,
    pub listen_ms: u64,
    pub mixes: Vec<Mix>,
}

pub fn mixes_file() -> PathBuf {
    crate::profile_file("mixes.json")
}

pub fn artist_cache_file() -> PathBuf {
    crate::profile_file("artist_cache.json")
}

pub fn wall_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<serde_json::Value>(&text).ok()
}

fn json_str(v: &serde_json::Value, key: &str) -> String {
    match v.get(key) {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn json_u64(v: &serde_json::Value, key: &str) -> u64 {
    match v.get(key) {
        Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(serde_json::Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

// ---------------------------------------------------------------------------
// mixes.json
// ---------------------------------------------------------------------------

fn mix_to_json(m: &Mix) -> serde_json::Value {
    let tracks: Vec<serde_json::Value> = m.tracks.iter().map(api::track_to_json).collect();
    serde_json::json!({
        "id": m.id,
        "title": m.title,
        "subtitle": m.subtitle,
        "accent": m.accent,
        "seeds": m.seeds,
        "built_ms": m.built_ms,
        "tracks": tracks,
    })
}

pub fn mixes_file_to_json(file: &MixesFile) -> serde_json::Value {
    let mixes: Vec<serde_json::Value> = file.mixes.iter().map(mix_to_json).collect();
    serde_json::json!({
        "v": file.v,
        "built_ms": file.built_ms,
        "likes_len": file.likes_len,
        "listen_ms": file.listen_ms,
        "mixes": mixes,
    })
}

pub fn mixes_file_from_json(v: &serde_json::Value) -> Option<MixesFile> {
    if !v.is_object() {
        return None;
    }
    if json_u64(v, "v") != MIX_V as u64 {
        return None;
    }
    let arr = v.get("mixes")?.as_array()?;
    let mut mixes = Vec::new();
    for item in arr {
        if !item.is_object() {
            continue;
        }
        let id = json_str(item, "id");
        if id.is_empty() {
            continue;
        }
        let seeds = item
            .get("seeds")
            .and_then(|s| s.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let tracks = item
            .get("tracks")
            .map(api::tracks_from_json)
            .unwrap_or_default();
        mixes.push(Mix {
            id,
            title: json_str(item, "title"),
            subtitle: json_str(item, "subtitle"),
            accent: json_u64(item, "accent") as u32,
            seeds,
            built_ms: json_u64(item, "built_ms"),
            tracks,
        });
    }
    Some(MixesFile {
        v: MIX_V,
        built_ms: json_u64(v, "built_ms"),
        likes_len: json_u64(v, "likes_len") as usize,
        listen_ms: json_u64(v, "listen_ms"),
        mixes,
    })
}

pub fn load_mixes_from(path: &Path) -> Option<MixesFile> {
    mixes_file_from_json(&read_json(path)?)
}

pub fn save_mixes_to(path: &Path, file: &MixesFile) -> Result<(), String> {
    let text = serde_json::to_string(&mixes_file_to_json(file)).map_err(|e| e.to_string())?;
    store::write_atomic(path, text.as_bytes())
}

pub fn load_mixes() -> Option<MixesFile> {
    load_mixes_from(&mixes_file())
}

pub fn save_mixes(file: &MixesFile) -> Result<(), String> {
    save_mixes_to(&mixes_file(), file)
}

// ---------------------------------------------------------------------------
// Taste profile -> candidate artists
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub likes: u32,
    pub listen_ms: u64,
    pub weight: f32,
}

fn candidate_weight(likes: u32, listen_ms: u64) -> f32 {
    likes as f32 + (listen_ms / 60_000).min(120) as f32 * 0.15
}

/// Counts likes per `artist_id`, adds listening time from `hist` matched by
/// artist name (case-insensitive), and returns the 24 heaviest candidates.
pub fn candidates(
    order: &[String],
    liked: &HashMap<String, api::Track>,
    hist: &ListenLog,
) -> Vec<Candidate> {
    let mut counts: HashMap<String, u32> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();
    for id in order {
        let Some(t) = liked.get(id) else { continue };
        let aid = t.artist_id.trim();
        if aid.is_empty() {
            continue;
        }
        *counts.entry(aid.to_string()).or_insert(0) += 1;
        let name = t.artist.trim();
        if !name.is_empty() {
            names.entry(aid.to_string()).or_insert_with(|| name.to_string());
        }
    }

    // Name (lowercase) -> best liked artist id: the one with more likes.
    let mut name_to_id: HashMap<String, (String, u32)> = HashMap::new();
    for (aid, n) in &counts {
        let Some(name) = names.get(aid) else { continue };
        let key = name.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        let likes = *n;
        let replace = match name_to_id.get(&key) {
            Some((old_id, old_likes)) => {
                likes > *old_likes || (likes == *old_likes && aid.as_str() < old_id.as_str())
            }
            None => true,
        };
        if replace {
            name_to_id.insert(key, (aid.clone(), likes));
        }
    }

    // Listening time by artist name from all years (finalized years keep tracks).
    let mut hist_by_name: HashMap<String, u64> = HashMap::new();
    for year in hist.years.values() {
        for st in year.tracks.values() {
            let key = st.artist.trim().to_lowercase();
            if key.is_empty() || st.ms == 0 {
                continue;
            }
            *hist_by_name.entry(key).or_insert(0) += st.ms;
        }
    }

    let mut listen_by_id: HashMap<String, u64> = HashMap::new();
    for (key, ms) in hist_by_name {
        if let Some((id, _)) = name_to_id.get(&key) {
            *listen_by_id.entry(id.clone()).or_insert(0) += ms;
        }
    }

    let mut out: Vec<Candidate> = counts
        .iter()
        .map(|(id, likes)| {
            let listen_ms = *listen_by_id.get(id).unwrap_or(&0);
            let name = names.get(id).cloned().unwrap_or_else(|| id.clone());
            Candidate {
                id: id.clone(),
                name,
                likes: *likes,
                listen_ms,
                weight: candidate_weight(*likes, listen_ms),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.weight
            .partial_cmp(&a.weight)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    out.truncate(CANDIDATE_MAX);
    out
}

/// Adds Spotify top artists (matched to Yandex artist ids via
/// `artist_match.json`) to the taste candidates. Existing Yandex candidates
/// receive the Spotify `weight` as a boost; unmatched artists are skipped.
pub fn merge_spotify_taste(
    cands: &mut Vec<Candidate>,
    top: &[crate::spotify::SpArtist],
    artist_match: &HashMap<String, crate::spotify::SpArtistMatch>,
) {
    for sp in top {
        let Some(ya) = artist_match
            .get(&sp.id)
            .and_then(|m| m.yandex_artist_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let weight = sp.weight.max(0.0) as f32;
        let sp_name = if sp.name.trim().is_empty() {
            artist_match.get(&sp.id).map(|m| m.name.trim().to_string()).unwrap_or_default()
        } else {
            sp.name.trim().to_string()
        };
        if let Some(c) = cands.iter_mut().find(|c| c.id == ya) {
            c.weight += weight;
            if c.name.trim().is_empty() {
                c.name = sp_name;
            }
        } else {
            if sp_name.is_empty() {
                continue;
            }
            cands.push(Candidate {
                id: ya.to_string(),
                name: sp_name,
                likes: 1,
                listen_ms: 0,
                weight,
            });
        }
    }
    cands.sort_by(|a, b| {
        b.weight
            .partial_cmp(&a.weight)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    cands.truncate(CANDIDATE_MAX);
}

/// Merges Spotify genres of matched top artists into `cache` and links
/// matched artists that share a Spotify genre, so genre-only taste can form
/// clusters even when Yandex similar-artist data is missing.
pub fn apply_spotify_genres(
    cache: &mut ArtistCache,
    top: &[crate::spotify::SpArtist],
    artist_match: &HashMap<String, crate::spotify::SpArtistMatch>,
    cands: &[Candidate],
) -> usize {
    let mut matched: Vec<(String, Vec<String>, String)> = Vec::new();
    for sp in top {
        let Some(ya) = artist_match
            .get(&sp.id)
            .and_then(|m| m.yandex_artist_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if !cands.iter().any(|c| c.id == ya) {
            continue;
        }
        let genres: Vec<String> = sp
            .genres
            .iter()
            .map(|g| g.trim().to_lowercase())
            .filter(|g| !g.is_empty())
            .fold(Vec::new(), |mut acc, g| {
                if !acc.contains(&g) {
                    acc.push(g);
                }
                acc
            });
        if genres.is_empty() {
            continue;
        }
        let name = if sp.name.trim().is_empty() {
            artist_match.get(&sp.id).map(|m| m.name.trim().to_string()).unwrap_or_default()
        } else {
            sp.name.trim().to_string()
        };
        if let Some(slot) = matched.iter_mut().find(|(id, _, _)| id == ya) {
            for g in genres {
                if !slot.1.contains(&g) {
                    slot.1.push(g);
                }
            }
            if slot.2.is_empty() {
                slot.2 = name;
            }
        } else {
            matched.push((ya.to_string(), genres, name));
        }
    }
    if matched.is_empty() {
        return 0;
    }
    for (ya, genres, name) in &matched {
        let entry = cache.artists.entry(ya.clone()).or_insert_with(|| CachedArtist {
            name: name.clone(),
            genres: Vec::new(),
            similar: Vec::new(),
            fetched_ms: 0,
        });
        if entry.name.trim().is_empty() {
            entry.name = name.clone();
        }
        for g in genres {
            if !entry.genres.contains(g) {
                entry.genres.push(g.clone());
            }
        }
    }
    for i in 0..matched.len() {
        for j in (i + 1)..matched.len() {
            let (a_id, a_genres, _) = &matched[i];
            let (b_id, b_genres, _) = &matched[j];
            if !a_genres.iter().any(|g| b_genres.contains(g)) {
                continue;
            }
            let a_name = cache.artists.get(a_id).map(|a| a.name.clone()).unwrap_or_default();
            let b_name = cache.artists.get(b_id).map(|a| a.name.clone()).unwrap_or_default();
            if let Some(a) = cache.artists.get_mut(a_id) {
                if !a.similar.iter().any(|(sid, _)| sid == b_id) {
                    a.similar.push((b_id.clone(), b_name));
                }
            }
            if let Some(b) = cache.artists.get_mut(b_id) {
                if !b.similar.iter().any(|(sid, _)| sid == a_id) {
                    b.similar.push((a_id.clone(), a_name));
                }
            }
        }
    }
    matched.len()
}

// ---------------------------------------------------------------------------
// artist_cache.json
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct CachedArtist {
    pub name: String,
    pub genres: Vec<String>,
    pub similar: Vec<(String, String)>,
    pub fetched_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArtistCache {
    pub v: u32,
    pub artists: BTreeMap<String, CachedArtist>,
}

impl Default for ArtistCache {
    fn default() -> Self {
        ArtistCache {
            v: MIX_V,
            artists: BTreeMap::new(),
        }
    }
}

pub fn artist_cache_to_json(c: &ArtistCache) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (id, a) in &c.artists {
        let similar: Vec<serde_json::Value> = a
            .similar
            .iter()
            .map(|(sid, sname)| serde_json::json!([sid, sname]))
            .collect();
        map.insert(
            id.clone(),
            serde_json::json!({
                "name": a.name,
                "genres": a.genres,
                "similar": similar,
                "fetched_ms": a.fetched_ms,
            }),
        );
    }
    serde_json::json!({ "v": c.v, "artists": map })
}

pub fn artist_cache_from_json(v: &serde_json::Value) -> Option<ArtistCache> {
    if !v.is_object() || json_u64(v, "v") != MIX_V as u64 {
        return None;
    }
    let obj = v.get("artists")?.as_object()?;
    let mut artists = BTreeMap::new();
    for (id, raw) in obj {
        if id.is_empty() || !raw.is_object() {
            continue;
        }
        let genres = raw
            .get("genres")
            .and_then(|g| g.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let similar = raw
            .get("similar")
            .and_then(|s| s.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        let pair = x.as_array()?;
                        let sid = pair.first()?.as_str()?.trim();
                        if sid.is_empty() {
                            return None;
                        }
                        let name = pair.get(1).and_then(|n| n.as_str()).unwrap_or("").trim();
                        Some((sid.to_string(), name.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        artists.insert(
            id.clone(),
            CachedArtist {
                name: json_str(raw, "name"),
                genres,
                similar,
                fetched_ms: json_u64(raw, "fetched_ms"),
            },
        );
    }
    Some(ArtistCache {
        v: MIX_V,
        artists,
    })
}

pub fn load_artist_cache_from(path: &Path) -> ArtistCache {
    read_json(path)
        .and_then(|v| artist_cache_from_json(&v))
        .unwrap_or_default()
}

pub fn save_artist_cache_to(path: &Path, cache: &ArtistCache) -> Result<(), String> {
    let text = serde_json::to_string(&artist_cache_to_json(cache)).map_err(|e| e.to_string())?;
    store::write_atomic(path, text.as_bytes())
}

pub fn is_fresh(cached: &CachedArtist, now_ms: u64) -> bool {
    now_ms.saturating_sub(cached.fetched_ms) < CACHE_TTL_MS
}

// ---------------------------------------------------------------------------
// Clusters (sub-genres)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cluster {
    pub artists: Vec<Candidate>,
    pub tags: Vec<String>,
    /// Up to three artist names, heaviest first (for titles/subtitles).
    pub top_names: Vec<String>,
}

fn genres_set(a: &CachedArtist) -> HashSet<String> {
    a.genres
        .iter()
        .map(|g| g.trim().to_lowercase())
        .filter(|g| !g.is_empty())
        .collect()
}

fn similar_set(a: &CachedArtist) -> HashSet<&str> {
    a.similar
        .iter()
        .map(|(id, _)| id.trim())
        .filter(|id| !id.is_empty())
        .collect()
}

fn edge_weight(a_id: &str, a: &CachedArtist, b_id: &str, b: &CachedArtist) -> u32 {
    let sa = similar_set(a);
    let sb = similar_set(b);
    let direct = sb.contains(a_id) || sa.contains(b_id);
    let common = sa.intersection(&sb).count();
    let mut weight = if direct {
        3
    } else if common >= 4 {
        3
    } else if common >= 2 {
        2
    } else {
        0
    };
    let ga = genres_set(a);
    let gb = genres_set(b);
    if !ga.is_empty() && ga.iter().any(|g| gb.contains(g)) {
        weight += 1;
    }
    weight
}

/// Groups candidates into connected components of the similar-artist graph
/// (edges of weight >= 2), drops unliked singletons, sorts by total weight.
pub fn build_clusters(cands: &[Candidate], cache: &ArtistCache) -> Vec<Cluster> {
    let present: Vec<&Candidate> = cands
        .iter()
        .filter(|c| cache.artists.contains_key(&c.id))
        .collect();
    let n = present.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 0..n {
        let Some(pa) = cache.artists.get(&present[i].id) else { continue };
        for j in (i + 1)..n {
            let Some(pb) = cache.artists.get(&present[j].id) else { continue };
            if edge_weight(&present[i].id, pa, &present[j].id, pb) >= 2 {
                adj[i].push(j);
                adj[j].push(i);
            }
        }
    }
    let mut seen = vec![false; n];
    let mut clusters: Vec<Cluster> = Vec::new();
    for start in 0..n {
        if seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let mut members = Vec::new();
        while let Some(i) = stack.pop() {
            members.push(i);
            for &j in &adj[i] {
                if !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        if members.len() == 1 {
            let c = present[members[0]];
            let keep = c.likes > 0 || c.listen_ms >= 180_000;
            if !keep {
                continue;
            }
        }
        let mut artists: Vec<Candidate> = members.iter().map(|&i| present[i].clone()).collect();
        artists.sort_by(|a, b| {
            b.weight
                .partial_cmp(&a.weight)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut freq: HashMap<String, usize> = HashMap::new();
        for a in &artists {
            if let Some(p) = cache.artists.get(&a.id) {
                for g in genres_set(p) {
                    *freq.entry(g).or_insert(0) += 1;
                }
            }
        }
        let mut tags: Vec<(String, usize)> = freq.into_iter().collect();
        tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let tags: Vec<String> = tags.into_iter().map(|(t, _)| t).collect();
        let top_names: Vec<String> = artists.iter().take(3).map(|a| a.name.clone()).collect();
        clusters.push(Cluster {
            artists,
            tags,
            top_names,
        });
    }
    clusters.sort_by(|a, b| {
        let wa: f32 = a.artists.iter().map(|c| c.weight).sum();
        let wb: f32 = b.artists.iter().map(|c| c.weight).sum();
        wb.partial_cmp(&wa)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                let na = a.artists.first().map(|c| c.name.to_lowercase()).unwrap_or_default();
                let nb = b.artists.first().map(|c| c.name.to_lowercase()).unwrap_or_default();
                na.cmp(&nb)
            })
            .then_with(|| {
                let ia = a.artists.first().map(|c| c.id.as_str()).unwrap_or("");
                let ib = b.artists.first().map(|c| c.id.as_str()).unwrap_or("");
                ia.cmp(ib)
            })
    });
    clusters
}

// ---------------------------------------------------------------------------
// Sub-genre names
// ---------------------------------------------------------------------------

fn has_any(tags: &[String], set: &[&str]) -> bool {
    tags.iter().any(|t| set.iter().any(|s| s == t))
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in s.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            dash = false;
        } else if !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
        if out.len() >= 28 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "artist".to_string()
    } else {
        out
    }
}

/// Returns `(title, slug)` for a sub-genre cluster (rules 1–14 of the spec).
pub fn mix_title(tags: &[String], top_artists: &[String], cluster_len: usize) -> (String, String) {
    mix_title_with_id(tags, top_artists, cluster_len, None)
}

/// All titles matching the cluster tags, in rule priority order. The first
/// entry is exactly what [`mix_title`] returns; later entries let a build give
/// similar clusters distinct, still meaningful names instead of duplicates.
pub fn mix_title_candidates(
    tags: &[String],
    top_artists: &[String],
    cluster_len: usize,
    top_id: Option<&str>,
) -> Vec<(String, String)> {
    let tags: Vec<String> = tags
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut push = |t: &str, s: &str| {
        if !out.iter().any(|(title, _)| title == t) {
            out.push((t.to_string(), s.to_string()));
        }
    };

    // 1-13: genre rules.
    if has_any(&tags, &["classical"]) {
        push("Классика и неоклассика", "classical");
    }
    if has_any(&tags, &["videogame"]) {
        push("Музыка из игр", "videogame");
    }
    let rap = has_any(&tags, &["rap", "foreignrap", "rusrap", "phonkgenre"]);
    if rap && has_any(&tags, &["jazz", "lounge", "ambientgenre"]) {
        push("Lo-Fi и чиллбит", "lofi");
    }
    if rap {
        push("Рэп и хип-хоп", "rap");
    }
    if has_any(&tags, &["dnb", "dubstep", "breakbeatgenre"]) {
        push("Бас и брейкбит", "bass");
    }
    if has_any(
        &tags,
        &["rock", "hardrock", "stonerrock", "numetal", "punk"],
    ) {
        push("Рок и альтернатива", "rock");
    }
    if has_any(&tags, &["jazz", "conjazz", "soul", "funk", "blues"]) {
        push("Джаз и соул", "jazz");
    }
    let electronics = has_any(&tags, &["electronics"]);
    let indie_alt = has_any(&tags, &["indie", "alternative"]);
    let soundtrack = has_any(&tags, &["soundtrack", "films", "tvseries"]);
    let dance = has_any(&tags, &["dance"]);
    if has_any(&tags, &["ambientgenre", "newage", "meditation", "relax"])
        && !has_any(&tags, &["indie", "alternative", "dance", "soundtrack", "house"])
    {
        push("Эмбиент и космос", "ambient");
    }
    if electronics && (indie_alt || (soundtrack && dance)) {
        push("Синтвейв и ретровейв", "synthwave");
    }
    if has_any(
        &tags,
        &["house", "techno", "trance", "edmgenre", "disco"],
    ) || (dance && electronics)
    {
        push("Электроника и танцы", "electronic");
    }
    if has_any(&tags, &["pop", "ruspop", "kpop", "estrada"]) {
        push("Поп и танцы", "pop");
    }
    if has_any(
        &tags,
        &[
            "folk",
            "folkgenre",
            "country",
            "celtic",
            "eurofolk",
            "bard",
            "foreignbard",
        ],
    ) {
        push("Фолк и мир", "folk");
    }
    if soundtrack {
        push("Саундтреки", "soundtrack");
    }
    // 14: artist-based and generic fallbacks.
    if cluster_len <= 2 {
        if let Some(name) = top_artists.first().filter(|n| !n.trim().is_empty()) {
            let slug_tail = top_id
                .map(slugify)
                .filter(|s| s != "artist")
                .unwrap_or_else(|| slugify(name));
            push(&format!("Похожее на {}", name.trim()), &format!("like-{}", slug_tail));
        }
    }
    push("Микс для вас", "for-you");
    out
}

pub fn mix_title_with_id(
    tags: &[String],
    top_artists: &[String],
    cluster_len: usize,
    top_id: Option<&str>,
) -> (String, String) {
    mix_title_candidates(tags, top_artists, cluster_len, top_id)
        .into_iter()
        .next()
        .unwrap_or_else(|| ("Микс для вас".into(), "for-you".into()))
}

/// Picks the first candidate whose title is not used yet. If every candidate
/// is taken, adds a numeric suffix so card titles stay distinguishable.
pub fn pick_mix_title(
    candidates: Vec<(String, String)>,
    used_titles: &mut HashSet<String>,
) -> (String, String) {
    let (mut title, slug) = candidates
        .into_iter()
        .find(|(t, _)| !used_titles.contains(t))
        .unwrap_or_else(|| ("Микс для вас".into(), "for-you".into()));
    if used_titles.contains(&title) {
        let base = title.clone();
        let mut n = 2usize;
        loop {
            let cand = format!("{base} {n}");
            if !used_titles.contains(&cand) {
                title = cand;
                break;
            }
            n += 1;
        }
    }
    used_titles.insert(title.clone());
    (title, slug)
}

/// Makes a slug unique within one build: `base`, `base-2`, `base-3`, …
pub fn unique_slug(base: &str, used: &mut HashSet<String>) -> String {
    let base = if base.trim().is_empty() { "mix" } else { base.trim() };
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let mut n = 2usize;
    loop {
        let cand = format!("{base}-{n}");
        if used.insert(cand.clone()) {
            return cand;
        }
        n += 1;
    }
}

pub fn accent_for(slug: &str, index: usize) -> u32 {
    let mut h: u32 = 2_166_136_261;
    for b in slug.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(16_777_619);
    }
    ACCENTS[(h as usize).wrapping_add(index) % ACCENTS.len()]
}

fn plural_tracks(n: usize) -> String {
    let word = match (n % 10, n % 100) {
        (1, 11) | (2, 12) | (3, 13) | (4, 14) => "треков",
        (1, _) => "трек",
        (2, _) | (3, _) | (4, _) => "трека",
        _ => "треков",
    };
    format!("{n} {word}")
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub fn mix_subtitle(top_names: &[String], cluster_len: usize, track_count: usize) -> String {
    let raw = if cluster_len <= 1 {
        let name = top_names.first().map(|s| s.as_str()).unwrap_or("артист");
        format!("{} · {}", plural_tracks(track_count), name)
    } else {
        let shown: Vec<&str> = top_names
            .iter()
            .take(3)
            .map(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .collect();
        let mut s = shown.join(", ");
        if cluster_len > shown.len() {
            s.push_str(&format!(" и ещё {}", cluster_len - shown.len()));
        }
        s
    };
    truncate_chars(&raw, 40)
}

// ---------------------------------------------------------------------------
// Rotor tracks
// ---------------------------------------------------------------------------

/// Adds a track to `out` unless its id is empty, already globally used or
/// already present in `out`. Does not touch `used` — accepted mixes commit
/// their ids to the global set only once the mix is kept.
pub fn push_unique(
    used: &HashSet<String>,
    out: &mut Vec<api::Track>,
    t: api::Track,
) -> bool {
    if t.id.trim().is_empty() {
        return false;
    }
    if used.contains(&t.id) || out.iter().any(|x| x.id == t.id) {
        return false;
    }
    out.push(t);
    true
}

fn take_batch(
    batch: Vec<api::Track>,
    used: &HashSet<String>,
    out: &mut Vec<api::Track>,
    queue: &mut Vec<String>,
) {
    for t in batch {
        let id = t.id.trim().to_string();
        if id.is_empty() {
            continue;
        }
        if !queue.iter().any(|q| q == &id) {
            queue.push(id.clone());
        }
        if out.len() >= MIX_TARGET_TRACKS {
            continue;
        }
        push_unique(used, out, t);
    }
}

fn sleep_pause() {
    std::thread::sleep(Duration::from_millis(NET_PAUSE_MS));
}

/// Fetches up to 30 tracks for a mix from a rotor session seeded by `seeds`,
/// falling back to top-1 seed and then to the `artist:<id>` station.
fn fetch_mix_tracks(
    token: &str,
    seeds: &[String],
    used: &HashSet<String>,
) -> Result<Vec<api::Track>, String> {
    if seeds.is_empty() {
        return Err("нет сидов".to_string());
    }
    let mut out: Vec<api::Track> = Vec::new();
    let mut queue: Vec<String> = Vec::new();
    let mut requests = 0usize;
    let mut last_err = String::new();

    // 1. Session with up to 3 seeds.
    requests += 1;
    let mut session = match api::rotor_session_new(token, seeds) {
        Ok(b) => Some(b),
        Err(e) => {
            last_err = e;
            None
        }
    };
    if session.is_none() && seeds.len() > 1 && requests < MAX_BATCHES {
        sleep_pause();
        requests += 1;
        match api::rotor_session_new(token, &seeds[..1]) {
            Ok(b) => session = Some(b),
            Err(e) => last_err = e,
        }
    }
    if let Some(first) = session {
        let sid = first.radio_session_id.clone();
        take_batch(first.tracks, used, &mut out, &mut queue);
        if !sid.is_empty() {
            while out.len() < MIX_TARGET_TRACKS && requests < MAX_BATCHES {
                sleep_pause();
                requests += 1;
                match api::rotor_session_tracks(token, &sid, &queue) {
                    Ok(b) => {
                        if b.tracks.is_empty() {
                            break;
                        }
                        take_batch(b.tracks, used, &mut out, &mut queue);
                    }
                    Err(_) => break,
                }
            }
            return Ok(out);
        }
        if !out.is_empty() {
            return Ok(out);
        }
    }

    // 2. Station fallback: rotor/station/artist:<id>/tracks.
    if requests < MAX_BATCHES {
        let station = seeds[0].as_str();
        let queue_id = seeds[0].as_str();
        sleep_pause();
        requests += 1;
        match api::rotor_tracks(token, station, queue_id, None) {
            Ok(wb) => {
                let mut batch_id = wb.batch_id;
                take_batch(wb.tracks, used, &mut out, &mut queue);
                while out.len() < MIX_TARGET_TRACKS
                    && requests < MAX_BATCHES
                    && !batch_id.is_empty()
                {
                    sleep_pause();
                    requests += 1;
                    match api::rotor_tracks(token, station, queue_id, Some(&batch_id)) {
                        Ok(next) => {
                            if next.tracks.is_empty() {
                                break;
                            }
                            batch_id = next.batch_id;
                            take_batch(next.tracks, used, &mut out, &mut queue);
                        }
                        Err(_) => break,
                    }
                }
                return Ok(out);
            }
            Err(e) => last_err = e,
        }
    }
    Err(if last_err.is_empty() {
        "не удалось получить треки".to_string()
    } else {
        last_err
    })
}

// ---------------------------------------------------------------------------
// Rebuild policy
// ---------------------------------------------------------------------------

pub fn needs_rebuild(
    saved: Option<&MixesFile>,
    now_ms: u64,
    likes_len: usize,
    listen_ms: u64,
) -> bool {
    let Some(saved) = saved else { return true };
    if saved.v != MIX_V || saved.mixes.is_empty() {
        return true;
    }
    if saved.built_ms / DAY_MS != now_ms / DAY_MS {
        return true;
    }
    if saved.likes_len != likes_len {
        return true;
    }
    if listen_ms.abs_diff(saved.listen_ms) >= LISTEN_REBUILD_MS {
        return true;
    }
    false
}

// ---------------------------------------------------------------------------
// Build
// ---------------------------------------------------------------------------

/// Builds the mixes on a network worker: loads the local taste profile,
/// refreshes stale artist profiles (with pauses), clusters them, asks rotor
/// for tracks and returns the complete `MixesFile`.
pub fn build(token: &str) -> Result<MixesFile, String> {
    let now = wall_now_ms();
    let (order, liked) = store::load_likes_cache();
    let hist = ListenLog::load_from(&store::listen_history_file());
    let listen_ms: u64 = hist.years.values().map(|y| y.total_ms).sum();
    let mut cands = candidates(&order, &liked, &hist);
    let spotify_taste = if crate::is_spotify_profile() {
        let (top_artists, _) = crate::spotify::load_top();
        let artist_match = crate::spotify::load_artist_match();
        merge_spotify_taste(&mut cands, &top_artists, &artist_match);
        Some((top_artists, artist_match))
    } else {
        None
    };

    let cache_path = artist_cache_file();
    let mut cache = load_artist_cache_from(&cache_path);
    let mut network_profiles = 0usize;
    let mut last_request_was_network = false;
    for c in &cands {
        let fresh = cache
            .artists
            .get(&c.id)
            .map(|a| is_fresh(a, now))
            .unwrap_or(false);
        if fresh || network_profiles >= PROFILES_MAX {
            continue;
        }
        if last_request_was_network {
            sleep_pause();
        }
        network_profiles += 1;
        last_request_was_network = true;
        if let Ok(page) = api::artist_page(token, &c.id) {
            let name = if page.artist.name.trim().is_empty() {
                c.name.clone()
            } else {
                page.artist.name.trim().to_string()
            };
            let mut genres: Vec<String> = Vec::new();
            for g in page.artist.genres {
                let g = g.trim().to_lowercase();
                if !g.is_empty() && !genres.contains(&g) {
                    genres.push(g);
                }
            }
            let mut similar: Vec<(String, String)> = Vec::new();
            for a in page.similar {
                let sid = a.id.trim().to_string();
                if sid.is_empty() || similar.iter().any(|(x, _)| x == &sid) {
                    continue;
                }
                similar.push((sid, a.name.trim().to_string()));
                if similar.len() >= 40 {
                    break;
                }
            }
            cache.artists.insert(
                c.id.clone(),
                CachedArtist {
                    name,
                    genres,
                    similar,
                    fetched_ms: now,
                },
            );
        }
    }
    if let Some((top_artists, artist_match)) = &spotify_taste {
        apply_spotify_genres(&mut cache, top_artists, artist_match, &cands);
    }
    let _ = save_artist_cache_to(&cache_path, &cache);

    let clusters = build_clusters(&cands, &cache);
    if clusters.is_empty() {
        return Ok(MixesFile {
            v: MIX_V,
            built_ms: now,
            likes_len: order.len(),
            listen_ms,
            mixes: Vec::new(),
        });
    }

    let mut mixes: Vec<Mix> = Vec::new();
    let mut used_slugs: HashSet<String> = HashSet::new();
    let mut used_titles: HashSet<String> = HashSet::new();
    let mut used_tracks: HashSet<String> = HashSet::new();
    // Keep a 150–200 ms pause between profile requests above and rotor
    // sessions below, and between successive mixes.
    let mut pause_before_fetch = last_request_was_network;
    for cluster in &clusters {
        if mixes.len() >= MIX_MAX {
            break;
        }
        let Some(top) = cluster.artists.first() else { continue };
        let seeds: Vec<String> = cluster
            .artists
            .iter()
            .take(3)
            .map(|a| format!("artist:{}", a.id))
            .collect();
        if pause_before_fetch {
            sleep_pause();
        }
        pause_before_fetch = true;
        let tracks = match fetch_mix_tracks(token, &seeds, &used_tracks) {
            Ok(t) => t,
            Err(_) => continue,
        };
        if tracks.len() < MIX_MIN_TRACKS {
            continue;
        }
        let candidates = mix_title_candidates(
            &cluster.tags,
            &cluster.top_names,
            cluster.artists.len(),
            Some(top.id.as_str()),
        );
        let (title, slug_base) = pick_mix_title(candidates, &mut used_titles);
        let slug = unique_slug(&slug_base, &mut used_slugs);
        let subtitle = mix_subtitle(&cluster.top_names, cluster.artists.len(), tracks.len());
        let accent = accent_for(&slug, mixes.len());
        for t in &tracks {
            if !t.id.trim().is_empty() {
                used_tracks.insert(t.id.clone());
            }
        }
        mixes.push(Mix {
            id: slug,
            title,
            subtitle,
            accent,
            seeds,
            built_ms: now,
            tracks,
        });
    }
    let _ = save_artist_cache_to(&cache_path, &cache);
    if mixes.is_empty() {
        return Err("не удалось собрать треки для миксов".to_string());
    }
    Ok(MixesFile {
        v: MIX_V,
        built_ms: now,
        likes_len: order.len(),
        listen_ms,
        mixes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listen::{TrackStat, YearStat};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn track(id: &str, artist: &str, artist_id: &str) -> api::Track {
        api::Track {
            id: id.to_string(),
            title: format!("Title {id}"),
            artist: artist.to_string(),
            artist_id: artist_id.to_string(),
            cover_uri: format!("cover/{id}"),
            ..Default::default()
        }
    }

    fn cached(name: &str, genres: &[&str], similar: &[&str], fetched_ms: u64) -> CachedArtist {
        CachedArtist {
            name: name.to_string(),
            genres: genres.iter().map(|g| g.to_string()).collect(),
            similar: similar.iter().map(|s| (s.to_string(), s.to_string())).collect(),
            fetched_ms,
        }
    }

    fn cand(id: &str, name: &str, likes: u32, listen_ms: u64) -> Candidate {
        Candidate {
            id: id.to_string(),
            name: name.to_string(),
            likes,
            listen_ms,
            weight: candidate_weight(likes, listen_ms),
        }
    }

    fn temp_path(tag: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "ymrs_mixes_{}_{}_{}.json",
            std::process::id(),
            tag,
            n
        ))
    }

    #[test]
    fn candidates_merges_likes_and_history_by_artist_name() {
        // Two liked tracks by artist_id "2" ("Home") and one by "1" ("HOME"):
        // history must go to the id with more likes. Finalized year keeps only
        // `tracks`, so history is read from track stats.
        let mut liked = HashMap::new();
        liked.insert("l1".to_string(), track("l1", "Home", "2"));
        liked.insert("l2".to_string(), track("l2", "Home", "2"));
        liked.insert("l3".to_string(), track("l3", "HOME", "1"));
        liked.insert("l4".to_string(), track("l4", "Classic", "3"));
        let order: Vec<String> = vec!["l1".into(), "l2".into(), "l3".into(), "l4".into()];

        let mut year = YearStat::default();
        year.finalized = true;
        year.total_ms = 600_000;
        year.tracks.insert(
            "x".into(),
            TrackStat {
                title: "x".into(),
                artist: " home ".into(),
                ms: 600_000,
                plays: 3,
                ..Default::default()
            },
        );
        year.tracks.insert(
            "y".into(),
            TrackStat {
                title: "y".into(),
                artist: "Nobody".into(),
                ms: 900_000,
                plays: 1,
                ..Default::default()
            },
        );
        let mut hist = ListenLog::default();
        hist.years.insert(2026, year);

        let c = candidates(&order, &liked, &hist);
        let home2 = c.iter().find(|x| x.id == "2").unwrap();
        assert_eq!(home2.likes, 2);
        assert_eq!(home2.listen_ms, 600_000);
        assert!((home2.weight - (2.0 + (600_000u64 / 60_000).min(120) as f32 * 0.15)).abs() < 1e-5);
        let home1 = c.iter().find(|x| x.id == "1").unwrap();
        assert_eq!(home1.listen_ms, 0);
        let classic = c.iter().find(|x| x.id == "3").unwrap();
        assert_eq!(classic.weight, 1.0);
        // Nobody is not in likes -> skipped.
        assert_eq!(c.len(), 3);
        // Home 2 is heavier than Classic/Home1.
        assert_eq!(c[0].id, "2");
    }

    #[test]
    fn candidates_caps_at_24_and_body_less_than_120_min_weight() {
        let mut liked = HashMap::new();
        let mut order = Vec::new();
        for i in 0..30 {
            let id = format!("t{i}");
            liked.insert(id.clone(), track(&id, &format!("Artist {i:02}"), &format!("a{i}")));
            order.push(id);
        }
        let hist = ListenLog::default();
        let c = candidates(&order, &liked, &hist);
        assert_eq!(c.len(), CANDIDATE_MAX);
        let max_weight = 1.0 + 120.0 * 0.15;
        assert!((candidate_weight(1, 10_000_000) - max_weight).abs() < 1e-4);
    }

    #[test]
    fn build_clusters_links_direct_common_and_drops_weak_singletons() {
        let mut cache = ArtistCache::default();
        cache.artists.insert("a".into(), cached("A", &["electronics", "indie"], &["b", "x"], 0));
        cache.artists.insert("b".into(), cached("B", &["electronics", "indie"], &["a", "x"], 0));
        cache.artists.insert("c".into(), cached("C", &["jazz"], &["x", "y"], 0));
        cache.artists.insert("d".into(), cached("D", &["jazz"], &["x", "y"], 0));
        // g and h share only one similar + a tag -> weight 1 -> not connected.
        cache.artists.insert("g".into(), cached("G", &["rock"], &["x"], 0));
        cache.artists.insert("h".into(), cached("H", &["rock"], &["x"], 0));
        // e is cached but unliked/zero history singleton -> dropped.
        cache.artists.insert("e".into(), cached("E", &["rock"], &[], 0));
        let cands = vec![
            cand("a", "A", 3, 0),
            cand("b", "B", 2, 0),
            cand("c", "C", 3, 0),
            cand("d", "D", 2, 0),
            cand("g", "G", 1, 0),
            cand("h", "H", 1, 0),
            cand("e", "E", 0, 0),
        ];
        let clusters = build_clusters(&cands, &cache);
        let find = |id: &str| clusters.iter().find(|cl| cl.artists.iter().any(|a| a.id == id));
        let ab = find("a").unwrap();
        assert_eq!(ab.artists.len(), 2);
        assert!(ab.artists.iter().any(|a| a.id == "b"));
        assert_eq!(ab.top_names[0], "A");
        assert!(ab.tags.contains(&"electronics".to_string()));
        let cd = find("c").unwrap();
        assert_eq!(cd.artists.len(), 2);
        assert!(find("e").is_none());
        // g and h are separate singletons (kept because they have likes > 0).
        assert_ne!(find("g").unwrap().artists[0].id, "h");
        assert!(find("h").is_some());
        // Heaviest cluster first: A+B weight > C+D.
        assert!(clusters[0].artists.iter().any(|a| a.id == "a"));
    }

    #[test]
    fn build_clusters_keeps_history_only_singleton_after_3_minutes() {
        let mut cache = ArtistCache::default();
        cache.artists.insert("q".into(), cached("Q", &["ambient"], &[], 0));
        let cands = vec![cand("q", "Q", 0, 180_000)];
        let clusters = build_clusters(&cands, &cache);
        assert_eq!(clusters.len(), 1);
        let weak = vec![cand("q", "Q", 0, 179_999)];
        assert!(build_clusters(&weak, &cache).is_empty());
    }

    #[test]
    fn mix_title_covers_all_rules() {
        let t = |s: &str| vec![s.to_string()];
        assert_eq!(mix_title(&t("classical"), &[], 1), ("Классика и неоклассика".into(), "classical".into()));
        assert_eq!(mix_title(&t("videogame"), &[], 1), ("Музыка из игр".into(), "videogame".into()));
        assert_eq!(
            mix_title(&["rap".into(), "jazz".into()], &[], 2),
            ("Lo-Fi и чиллбит".into(), "lofi".into())
        );
        assert_eq!(mix_title(&t("foreignrap"), &[], 2), ("Рэп и хип-хоп".into(), "rap".into()));
        assert_eq!(mix_title(&t("dnb"), &[], 2), ("Бас и брейкбит".into(), "bass".into()));
        assert_eq!(mix_title(&t("stonerrock"), &[], 2), ("Рок и альтернатива".into(), "rock".into()));
        assert_eq!(mix_title(&t("soul"), &[], 2), ("Джаз и соул".into(), "jazz".into()));
        assert_eq!(mix_title(&t("meditation"), &[], 2), ("Эмбиент и космос".into(), "ambient".into()));
        // ambient with blocked tag falls through (not ambient).
        assert_ne!(mix_title(&["ambientgenre".into(), "house".into()], &[], 2).1, "ambient");
        assert_eq!(
            mix_title(&["electronics".into(), "indie".into()], &[], 2),
            ("Синтвейв и ретровейв".into(), "synthwave".into())
        );
        assert_eq!(
            mix_title(&["electronics".into(), "soundtrack".into(), "dance".into()], &[], 2),
            ("Синтвейв и ретровейв".into(), "synthwave".into())
        );
        assert_eq!(mix_title(&t("techno"), &[], 2), ("Электроника и танцы".into(), "electronic".into()));
        assert_eq!(
            mix_title(&["dance".into(), "electronics".into()], &[], 2),
            ("Электроника и танцы".into(), "electronic".into())
        );
        assert_eq!(mix_title(&t("kpop"), &[], 2), ("Поп и танцы".into(), "pop".into()));
        assert_eq!(mix_title(&t("celtic"), &[], 2), ("Фолк и мир".into(), "folk".into()));
        assert_eq!(mix_title(&t("films"), &[], 2), ("Саундтреки".into(), "soundtrack".into()));
        // Fallback for 1–2 artists and for bigger unknown clusters.
        assert_eq!(
            mix_title(&[], &["The Hives".into()], 1),
            ("Похожее на The Hives".into(), "like-the-hives".into())
        );
        assert_eq!(
            mix_title_with_id(&[], &["Name".into()], 1, Some("art-77")),
            ("Похожее на Name".into(), "like-art-77".into())
        );
        assert_eq!(mix_title(&[], &["A".into(), "B".into(), "C".into()], 5), ("Микс для вас".into(), "for-you".into()));
        // Title rules are checked in order: classical wins over rock.
        assert_eq!(mix_title(&["rock".into(), "classical".into()], &[], 2).1, "classical");
    }

    #[test]
    fn unique_slug_numbers_duplicates() {
        let mut used = HashSet::new();
        assert_eq!(unique_slug("rock", &mut used), "rock");
        assert_eq!(unique_slug("rock", &mut used), "rock-2");
        assert_eq!(unique_slug("rock", &mut used), "rock-3");
        assert_eq!(unique_slug("jazz", &mut used), "jazz");
        assert_eq!(unique_slug("", &mut used), "mix");
    }

    #[test]
    fn mix_subtitle_and_accent_are_sane() {
        let names: Vec<String> = vec!["A".into(), "B".into(), "C".into()];
        assert_eq!(mix_subtitle(&names, 2, 30), "A, B, C");
        assert_eq!(mix_subtitle(&names, 5, 30), "A, B, C и ещё 2");
        assert_eq!(mix_subtitle(&["Solo".into()], 1, 30), "30 треков · Solo");
        assert_eq!(mix_subtitle(&["Solo".into()], 1, 1), "1 трек · Solo");
        assert!(mix_subtitle(&["Очень длинное имя артиста которое не влезет в строку".into()], 1, 25).chars().count() <= 40);
        for i in 0..5 {
            assert!(ACCENTS.contains(&accent_for("rock", i)));
        }
        assert!(ACCENTS.contains(&accent_for("synthwave", 0)));
    }

    #[test]
    fn needs_rebuild_checks_date_likes_and_history() {
        const BASE_LISTEN: u64 = 10_000_000;
        let file = MixesFile {
            v: MIX_V,
            built_ms: 100 * DAY_MS + 5000,
            likes_len: 10,
            listen_ms: BASE_LISTEN,
            mixes: vec![Mix {
                id: "rock".into(),
                title: "Рок".into(),
                ..Default::default()
            }],
        };
        let same_day = 100 * DAY_MS + 9000;
        assert!(!needs_rebuild(Some(&file), same_day, 10, BASE_LISTEN));
        assert!(!needs_rebuild(Some(&file), same_day, 10, BASE_LISTEN + LISTEN_REBUILD_MS - 1));
        assert!(needs_rebuild(Some(&file), same_day, 10, BASE_LISTEN + LISTEN_REBUILD_MS));
        assert!(needs_rebuild(Some(&file), same_day, 10, BASE_LISTEN - LISTEN_REBUILD_MS));
        assert!(needs_rebuild(Some(&file), same_day, 11, BASE_LISTEN));
        assert!(needs_rebuild(Some(&file), 101 * DAY_MS + 1, 10, BASE_LISTEN));
        assert!(needs_rebuild(None, same_day, 10, BASE_LISTEN));
        let mut empty = file.clone();
        empty.mixes.clear();
        assert!(needs_rebuild(Some(&empty), same_day, 10, BASE_LISTEN));
        let mut wrong_v = file.clone();
        wrong_v.v = 2;
        assert!(needs_rebuild(Some(&wrong_v), same_day, 10, BASE_LISTEN));
    }

    #[test]
    fn mixes_file_roundtrip_and_corrupt_inputs() {
        let t1 = track("t1", "Home", "1");
        let t2 = track("t2", "Home", "1");
        let file = MixesFile {
            v: MIX_V,
            built_ms: 123456,
            likes_len: 2,
            listen_ms: 777,
            mixes: vec![
                Mix {
                    id: "synthwave".into(),
                    title: "Синтвейв и ретровейв".into(),
                    subtitle: "Home, hotel Pools".into(),
                    accent: ACCENTS[0],
                    seeds: vec!["artist:1".into(), "artist:2".into()],
                    built_ms: 123456,
                    tracks: vec![t1.clone(), t2.clone()],
                },
                Mix {
                    id: "rock".into(),
                    title: "Рок и альтернатива".into(),
                    subtitle: "The Hives".into(),
                    accent: ACCENTS[1],
                    seeds: vec!["artist:3".into()],
                    built_ms: 123456,
                    tracks: vec![t1],
                },
            ],
        };
        let p = temp_path("roundtrip");
        save_mixes_to(&p, &file).unwrap();
        let loaded = load_mixes_from(&p).unwrap();
        assert_eq!(loaded, file);
        let _ = std::fs::remove_file(&p);

        let corrupt = temp_path("corrupt");
        std::fs::write(&corrupt, b"{not json").unwrap();
        assert!(load_mixes_from(&corrupt).is_none());
        let _ = std::fs::remove_file(&corrupt);

        let v2 = temp_path("v2");
        let mut val = mixes_file_to_json(&file);
        val["v"] = serde_json::json!(2);
        std::fs::write(&v2, val.to_string()).unwrap();
        assert!(load_mixes_from(&v2).is_none());
        let _ = std::fs::remove_file(&v2);

        assert!(load_mixes_from(&temp_path("missing")).is_none());
    }

    #[test]
    fn artist_cache_roundtrip_and_ttl() {
        let mut cache = ArtistCache::default();
        cache.artists.insert("1".into(), cached("Home", &["Electronic", " "], &["2"], 1000));
        let p = temp_path("cache");
        save_artist_cache_to(&p, &cache).unwrap();
        let loaded = load_artist_cache_from(&p);
        assert_eq!(loaded.artists["1"].genres, vec!["electronic".to_string()]);
        assert_eq!(loaded.artists["1"].similar, vec![("2".to_string(), "2".to_string())]);
        assert!(is_fresh(&loaded.artists["1"], 1000 + CACHE_TTL_MS - 1));
        assert!(!is_fresh(&loaded.artists["1"], 1000 + CACHE_TTL_MS));
        let _ = std::fs::remove_file(&p);
        let broken = temp_path("cache_v2");
        std::fs::write(&broken, r#"{"v":2,"artists":{}}"#).unwrap();
        assert!(load_artist_cache_from(&broken).artists.is_empty());
        let _ = std::fs::remove_file(&broken);
    }

    #[test]
    fn push_unique_skips_empty_used_and_local_duplicates() {
        let mut used = HashSet::new();
        used.insert("used".to_string());
        let mut out = Vec::new();
        assert!(!push_unique(&used, &mut out, track("used", "A", "1")));
        assert!(!push_unique(&used, &mut out, track("", "A", "1")));
        assert!(push_unique(&used, &mut out, track("fresh", "A", "1")));
        assert!(!push_unique(&used, &mut out, track("fresh", "A", "1")));
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn title_candidates_give_alternatives_and_stay_distinct() {
        let indie = vec!["electronics".to_string(), "techno".to_string(), "indie".to_string()];
        let cands = mix_title_candidates(&indie, &["Jasper Byrne".into()], 2, Some("827189"));
        let titles: Vec<&str> = cands.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(titles[0], "Синтвейв и ретровейв");
        assert!(titles.contains(&"Электроника и танцы"), "{titles:?}");
        assert!(titles.contains(&"Похожее на Jasper Byrne"), "{titles:?}");
        // The primary `mix_title` still returns the first rule.
        assert_eq!(mix_title(&indie, &["Jasper Byrne".into()], 2).0, titles[0]);

        let game = vec!["electronics".to_string(), "soundtrack".to_string(), "dance".to_string()];
        let gc = mix_title_candidates(&game, &["Waterflame".into()], 2, Some("3458707"));
        let gt: Vec<&str> = gc.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(gt[0], "Синтвейв и ретровейв");
        assert!(gt.contains(&"Электроника и танцы"));
        assert!(gt.contains(&"Саундтреки"));

        let mut used = HashSet::new();
        let (t1, _) = pick_mix_title(cands.clone(), &mut used);
        let (t2, _) = pick_mix_title(cands.clone(), &mut used);
        let (t3, _) = pick_mix_title(cands.clone(), &mut used);
        let (t4, _) = pick_mix_title(cands.clone(), &mut used);
        assert_eq!(t1, "Синтвейв и ретровейв");
        assert_eq!(t2, "Электроника и танцы");
        assert_eq!(t3, "Похожее на Jasper Byrne");
        assert!(t4.starts_with("Микс для вас"));
        assert_eq!(used.len(), 4);
    }

    #[test]
    fn merge_spotify_taste_boosts_matches_adds_new_and_skips_unmatched() {
        let mut cands = vec![cand("10", "Local Artist", 3, 0)];
        let top = vec![
            crate::spotify::SpArtist { id: "sp1".into(), name: "Local Artist".into(), genres: vec![], weight: 2.5 },
            crate::spotify::SpArtist { id: "sp2".into(), name: "Spotify Only".into(), genres: vec![], weight: 1.5 },
            crate::spotify::SpArtist { id: "sp3".into(), name: "Unmatched".into(), genres: vec![], weight: 9.0 },
        ];
        let mut am = HashMap::new();
        am.insert("sp1".into(), crate::spotify::SpArtistMatch { yandex_artist_id: Some("10".into()), name: "Local Artist".into() });
        am.insert("sp2".into(), crate::spotify::SpArtistMatch { yandex_artist_id: Some("20".into()), name: "Spotify Only".into() });
        am.insert("sp3".into(), crate::spotify::SpArtistMatch { yandex_artist_id: None, name: "Unmatched".into() });
        merge_spotify_taste(&mut cands, &top, &am);
        assert_eq!(cands.len(), 2);
        let local = cands.iter().find(|c| c.id == "10").unwrap();
        assert!((local.weight - 5.5).abs() < 1e-4);
        let new = cands.iter().find(|c| c.id == "20").unwrap();
        assert_eq!(new.name, "Spotify Only");
        assert!(new.likes > 0);
        assert!((new.weight - 1.5).abs() < 1e-4);
        assert!(cands.iter().all(|c| c.id != "sp3"));
    }

    #[test]
    fn apply_spotify_genres_merges_and_links_same_genre() {
        let mut cache = ArtistCache::default();
        cache.artists.insert("10".into(), cached("Local Artist", &["rock"], &[], 123));
        let cands = vec![cand("10", "Local Artist", 3, 0), cand("20", "Synth A", 1, 0), cand("30", "Synth B", 1, 0)];
        let top = vec![
            crate::spotify::SpArtist { id: "sp1".into(), name: "Local Artist".into(), genres: vec!["Synthwave".into(), " Indie ".into()], weight: 2.0 },
            crate::spotify::SpArtist { id: "sp2".into(), name: "Synth A".into(), genres: vec!["synthwave".into()], weight: 1.0 },
            crate::spotify::SpArtist { id: "sp3".into(), name: "Synth B".into(), genres: vec!["SYNTHWAVE".into(), "indie".into()], weight: 1.0 },
        ];
        let mut am = HashMap::new();
        for (sp, ya) in [("sp1", "10"), ("sp2", "20"), ("sp3", "30")] {
            am.insert(sp.into(), crate::spotify::SpArtistMatch { yandex_artist_id: Some(ya.into()), name: String::new() });
        }
        assert_eq!(apply_spotify_genres(&mut cache, &top, &am, &cands), 3);
        let a = &cache.artists["10"];
        assert!(a.genres.contains(&"rock".to_string()));
        assert!(a.genres.contains(&"synthwave".to_string()));
        assert!(a.genres.contains(&"indie".to_string()));
        assert_eq!(a.fetched_ms, 123, "existing cache freshness must stay intact");
        let b = &cache.artists["20"];
        assert_eq!(b.genres, vec!["synthwave".to_string()]);
        assert_eq!(b.fetched_ms, 0);
        assert!(a.similar.iter().any(|(id, _)| id == "30"), "shared genre links artists");
        assert!(cache.artists["20"].similar.iter().any(|(id, _)| id == "10"));
        assert!(cache.artists["30"].similar.iter().any(|(id, _)| id == "20"));
        // Genre-only cluster is built from Spotify data even without similar graph.
        let clusters = build_clusters(&cands, &cache);
        assert_eq!(clusters.len(), 1, "all three artists share synthwave");
        assert_eq!(clusters[0].artists.len(), 3);
    }
}
