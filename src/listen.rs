//! Local listening statistics (`%APPDATA%\ym-rs\listening_history.json`).
//!
//! Yandex Music has no listening-time API, so the player keeps its own
//! per-year counters for the year-end «Итоги года» screen (spec 5.16).
//! The UI thread accrues actual playback time while audio is really playing
//! and calls [`ListenLog::finish_play`] when a play session ends.

use crate::api::Track;
use crate::store;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

pub const VERSION: u64 = 1;
/// A play counts for the «played» tallies once 30 s or half of the track was heard.
pub const PLAY_MIN_MS: u64 = 30_000;
/// Older years are collapsed to aggregates keeping this many top tracks.
pub const OLD_YEAR_TOP: usize = 50;

/// Local wall-clock stamp of a moment of listening.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stamp {
    pub year: i32,
    pub date: String,
    pub hour: usize,
    pub ts: u64,
}

#[cfg(windows)]
mod sys {
    #[repr(C)]
    #[derive(Default)]
    pub struct SystemTime {
        pub year: u16,
        pub month: u16,
        pub day_of_week: u16,
        pub day: u16,
        pub hour: u16,
        pub minute: u16,
        pub second: u16,
        pub milliseconds: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetLocalTime(st: *mut SystemTime);
    }
}

/// Local wall-clock stamp for `now`.
pub fn now_stamp() -> Stamp {
    #[cfg(windows)]
    unsafe {
        let mut st = sys::SystemTime::default();
        sys::GetLocalTime(&mut st);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Stamp {
            year: st.year as i32,
            date: format!("{:04}-{:02}-{:02}", st.year, st.month, st.day),
            hour: (st.hour as usize) % 24,
            ts,
        }
    }
    #[cfg(not(windows))]
    {
        Stamp::default()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackStat {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    pub ms: u64,
    pub plays: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistStat {
    pub ms: u64,
    pub plays: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub ts: u64,
}

impl Mark {
    fn to_json(&self) -> Value {
        json!({"id": self.id, "title": self.title, "artist": self.artist, "ts": self.ts})
    }
    fn from_json(v: &Value) -> Option<Mark> {
        v.as_object()?;
        Some(Mark {
            id: s_of(v, "id"),
            title: s_of(v, "title"),
            artist: s_of(v, "artist"),
            ts: u_of(v, "ts"),
        })
    }
}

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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct YearStat {
    pub total_ms: u64,
    pub tracks: BTreeMap<String, TrackStat>,
    pub artists: BTreeMap<String, ArtistStat>,
    pub days: BTreeMap<String, u64>,
    pub hours: [u64; 24],
    pub first: Option<Mark>,
    pub last: Option<Mark>,
    /// True for years older than the previous one: only `total_ms` + top tracks are kept.
    pub finalized: bool,
}

impl YearStat {
    fn to_json(&self) -> Value {
        let mut tracks = Map::new();
        for (id, t) in &self.tracks {
            tracks.insert(
                id.clone(),
                json!({
                    "title": t.title, "artist": t.artist, "album": t.album,
                    "duration_ms": t.duration_ms, "ms": t.ms, "plays": t.plays,
                }),
            );
        }
        if self.finalized {
            return json!({"finalized": true, "total_ms": self.total_ms, "tracks": Value::Object(tracks)});
        }
        let mut artists = Map::new();
        for (name, a) in &self.artists {
            artists.insert(name.clone(), json!({"ms": a.ms, "plays": a.plays}));
        }
        let mut days = Map::new();
        for (d, ms) in &self.days {
            days.insert(d.clone(), json!(ms));
        }
        json!({
            "total_ms": self.total_ms,
            "tracks": Value::Object(tracks),
            "artists": Value::Object(artists),
            "days": Value::Object(days),
            "hours": self.hours.to_vec(),
            "first": self.first.as_ref().map(|m| m.to_json()),
            "last": self.last.as_ref().map(|m| m.to_json()),
        })
    }

    fn from_json(v: &Value) -> YearStat {
        let mut ys = YearStat {
            total_ms: u_of(v, "total_ms"),
            finalized: v.get("finalized").and_then(|x| x.as_bool()).unwrap_or(false),
            ..Default::default()
        };
        if let Some(map) = v.get("tracks").and_then(|x| x.as_object()) {
            for (id, t) in map {
                ys.tracks.insert(
                    id.clone(),
                    TrackStat {
                        title: s_of(t, "title"),
                        artist: s_of(t, "artist"),
                        album: s_of(t, "album"),
                        duration_ms: u_of(t, "duration_ms"),
                        ms: u_of(t, "ms"),
                        plays: u_of(t, "plays"),
                    },
                );
            }
        }
        if let Some(map) = v.get("artists").and_then(|x| x.as_object()) {
            for (name, a) in map {
                ys.artists.insert(name.clone(), ArtistStat { ms: u_of(a, "ms"), plays: u_of(a, "plays") });
            }
        }
        if let Some(map) = v.get("days").and_then(|x| x.as_object()) {
            for (d, ms) in map {
                ys.days.insert(d.clone(), ms.as_u64().unwrap_or(0));
            }
        }
        if let Some(arr) = v.get("hours").and_then(|x| x.as_array()) {
            for (i, x) in arr.iter().take(24).enumerate() {
                ys.hours[i] = x.as_u64().unwrap_or(0);
            }
        }
        ys.first = v.get("first").and_then(Mark::from_json);
        ys.last = v.get("last").and_then(Mark::from_json);
        ys
    }
}

/// True when `played_ms` of a track with `duration_ms` counts as a play.
pub fn counts_as_play(duration_ms: u64, played_ms: u64) -> bool {
    played_ms >= PLAY_MIN_MS || (duration_ms > 0 && played_ms.saturating_mul(2) >= duration_ms)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListenLog {
    pub years: BTreeMap<i32, YearStat>,
}

impl ListenLog {
    pub fn load_from(path: &Path) -> ListenLog {
        let Ok(text) = std::fs::read_to_string(path) else {
            return ListenLog::default();
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            return ListenLog::default();
        };
        ListenLog::from_json(&v)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string(&self.to_json()).map_err(|e| e.to_string())?;
        store::write_atomic(path, text.as_bytes())
    }

    pub fn to_json(&self) -> Value {
        let mut years = Map::new();
        for (y, ys) in &self.years {
            years.insert(y.to_string(), ys.to_json());
        }
        json!({"v": VERSION, "years": Value::Object(years)})
    }

    pub fn from_json(v: &Value) -> ListenLog {
        let mut log = ListenLog::default();
        if u_of(v, "v") != VERSION {
            return log;
        }
        if let Some(map) = v.get("years").and_then(|x| x.as_object()) {
            for (k, ys) in map {
                if let Ok(year) = k.parse::<i32>() {
                    log.years.insert(year, YearStat::from_json(ys));
                }
            }
        }
        log
    }

    /// Adds `ms` of actual listening for `track` at `stamp`. Never bumps
    /// `plays`; call [`ListenLog::finish_play`] when a play session ends.
    pub fn accrue(&mut self, stamp: &Stamp, track: &Track, ms: u64) {
        if ms == 0 {
            return;
        }
        self.trim_before(stamp.year);
        let ys = self.years.entry(stamp.year).or_default();
        ys.finalized = false;
        ys.total_ms = ys.total_ms.saturating_add(ms);
        let te = ys.tracks.entry(track.id.clone()).or_default();
        fill_meta(te, track);
        te.ms = te.ms.saturating_add(ms);
        if !track.artist.is_empty() {
            ys.artists.entry(track.artist.clone()).or_default().ms += ms;
        }
        *ys.days.entry(stamp.date.clone()).or_insert(0) += ms;
        ys.hours[stamp.hour.min(23)] += ms;
        let mark = Mark {
            id: track.id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            ts: stamp.ts,
        };
        if ys.first.is_none() {
            ys.first = Some(mark.clone());
        }
        ys.last = Some(mark);
    }

    /// Counts one finished play when the threshold was reached: `plays += 1`
    /// for the track and its artist (30 s or half of the track, see
    /// [`counts_as_play`]).
    pub fn finish_play(&mut self, year: i32, track: &Track, played_ms: u64) {
        if !counts_as_play(track.duration_ms, played_ms) {
            return;
        }
        self.trim_before(year);
        let ys = self.years.entry(year).or_default();
        ys.finalized = false;
        let te = ys.tracks.entry(track.id.clone()).or_default();
        fill_meta(te, track);
        te.plays += 1;
        if !track.artist.is_empty() {
            ys.artists.entry(track.artist.clone()).or_default().plays += 1;
        }
    }

    /// Keeps full detail for the current and the previous year; older years
    /// collapse to aggregates (`total_ms` + top-50 tracks) so the file stays small.
    pub fn trim_before(&mut self, current_year: i32) {
        let cutoff = current_year - 1;
        let old: Vec<i32> = self.years.keys().copied().filter(|y| *y < cutoff).collect();
        for y in old {
            if let Some(ys) = self.years.get_mut(&y) {
                if !ys.finalized {
                    ys.finalized = true;
                    ys.artists.clear();
                    ys.days.clear();
                    ys.hours = [0; 24];
                    ys.first = None;
                    ys.last = None;
                    let mut list: Vec<(String, TrackStat)> =
                        ys.tracks.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                    list.sort_by(|a, b| b.1.ms.cmp(&a.1.ms).then_with(|| a.0.cmp(&b.0)));
                    list.truncate(OLD_YEAR_TOP);
                    ys.tracks = list.into_iter().collect();
                }
            }
        }
    }
}

/// Aggregated year-in-review numbers derived from `YearStat` (spec 5.16).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct YearSummary {
    pub year: i32,
    pub total_ms: u64,
    pub tracks_played: u64,
    pub unique_tracks: usize,
    pub artists: usize,
    pub top_tracks: Vec<(String, TrackStat)>,
    pub top_artists: Vec<(String, ArtistStat)>,
    pub best_day: Option<(String, u64)>,
    pub streak_days: u32,
    pub fav_hour: Option<(usize, u64)>,
    pub first: Option<Mark>,
    pub last: Option<Mark>,
    pub has_data: bool,
    /// Old years keep only the total and the top tracks (no days/hours/first/last).
    pub finalized: bool,
}

fn day_number(day: &str) -> Option<i64> {
    let mut it = day.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    let d: i64 = it.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Howard Hinnant's days-from-civil.
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

fn longest_streak(days: &BTreeMap<String, u64>) -> u32 {
    let mut nums: Vec<i64> = days.iter().filter(|(_, ms)| **ms > 0).filter_map(|(d, _)| day_number(d)).collect();
    nums.sort_unstable();
    nums.dedup();
    let mut best = 0u32;
    let mut cur = 0u32;
    let mut prev: Option<i64> = None;
    for n in nums {
        cur = match prev {
            Some(p) if n == p + 1 => cur + 1,
            _ => 1,
        };
        best = best.max(cur);
        prev = Some(n);
    }
    best
}

/// Builds the year-in-review summary for `year` (empty summary when no data).
pub fn summarize_year(year: i32, stat: Option<&YearStat>) -> YearSummary {
    let Some(ys) = stat else {
        return YearSummary { year, ..Default::default() };
    };
    let mut tracks: Vec<(String, TrackStat)> = ys.tracks.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    tracks.sort_by(|a, b| b.1.ms.cmp(&a.1.ms).then_with(|| a.0.cmp(&b.0)));
    let tracks_played: u64 = tracks.iter().map(|(_, t)| t.plays).sum();
    let top_tracks: Vec<(String, TrackStat)> = tracks.iter().take(5).cloned().collect();
    let mut artists: Vec<(String, ArtistStat)> = ys.artists.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    artists.sort_by(|a, b| b.1.ms.cmp(&a.1.ms).then_with(|| a.0.cmp(&b.0)));
    let top_artists: Vec<(String, ArtistStat)> = artists.iter().take(5).cloned().collect();
    let best_day = ys.days.iter().filter(|(_, ms)| **ms > 0).max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0))).map(|(d, ms)| (d.clone(), *ms));
    let fav_hour = ys
        .hours
        .iter()
        .enumerate()
        .filter(|(_, ms)| **ms > 0)
        .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(i, ms)| (i, *ms));
    let streak_days = longest_streak(&ys.days);
    let has_data = ys.total_ms > 0 || !ys.tracks.is_empty();
    if !has_data {
        return YearSummary { year, ..Default::default() };
    }
    YearSummary {
        year,
        total_ms: ys.total_ms,
        tracks_played,
        unique_tracks: ys.tracks.len(),
        artists: ys.artists.len(),
        top_tracks,
        top_artists,
        best_day,
        streak_days,
        fav_hour,
        first: ys.first.clone(),
        last: ys.last.clone(),
        has_data: true,
        finalized: ys.finalized,
    }
}

impl ListenLog {
    /// Summary of `year` from the stored listening history.
    pub fn summarize(&self, year: i32) -> YearSummary {
        summarize_year(year, self.years.get(&year))
    }
}

fn fill_meta(te: &mut TrackStat, track: &Track) {
    if !track.title.is_empty() {
        te.title = track.title.clone();
    }
    if !track.artist.is_empty() {
        te.artist = track.artist.clone();
    }
    if !track.album.is_empty() {
        te.album = track.album.clone();
    }
    if track.duration_ms > 0 {
        te.duration_ms = track.duration_ms;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, artist: &str, dur: u64) -> Track {
        Track {
            id: id.into(),
            title: format!("T{id}"),
            artist: artist.into(),
            album: "Al".into(),
            duration_ms: dur,
            ..Default::default()
        }
    }

    fn stamp(year: i32, date: &str, hour: usize) -> Stamp {
        Stamp { year, date: date.into(), hour, ts: 1000 + year as u64 }
    }

    #[test]
    fn accrue_accumulates_total_track_artist_day_hour() {
        let mut log = ListenLog::default();
        let t = track("1", "A", 200_000);
        let s = stamp(2026, "2026-12-23", 21);
        log.accrue(&s, &t, 12_000);
        log.accrue(&s, &t, 3_000);
        let y = &log.years[&2026];
        assert_eq!(y.total_ms, 15_000);
        assert_eq!(y.tracks["1"].ms, 15_000);
        assert_eq!(y.tracks["1"].plays, 0);
        assert_eq!((y.tracks["1"].title.as_str(), y.tracks["1"].duration_ms), ("T1", 200_000));
        assert_eq!(y.artists["A"].ms, 15_000);
        assert_eq!(y.days["2026-12-23"], 15_000);
        assert_eq!(y.hours[21], 15_000);
        assert_eq!(y.hours[20], 0);
        let first = y.first.as_ref().unwrap();
        assert_eq!((first.id.as_str(), first.ts), ("1", 3026));
        assert_eq!(y.last.as_ref().unwrap().id, "1");
        // A second track updates `last` but keeps `first`.
        log.accrue(&s, &track("2", "B", 100_000), 4_000);
        let y = &log.years[&2026];
        assert_eq!(y.first.as_ref().unwrap().id, "1");
        assert_eq!(y.last.as_ref().unwrap().id, "2");
        assert_eq!(y.total_ms, 19_000);
        assert_eq!(y.artists["B"].ms, 4_000);
        // Zero-length accrual is a no-op.
        log.accrue(&s, &t, 0);
        assert_eq!(log.years[&2026].total_ms, 19_000);
    }

    #[test]
    fn play_threshold_counts_plays() {
        assert!(!counts_as_play(200_000, 29_999));
        assert!(counts_as_play(200_000, 30_000));
        assert!(counts_as_play(40_000, 20_000));
        assert!(!counts_as_play(40_000, 19_999));
        assert!(counts_as_play(0, 30_000));
        assert!(!counts_as_play(0, 29_999));

        let mut log = ListenLog::default();
        let t = track("1", "A", 200_000);
        log.accrue(&stamp(2026, "2026-12-23", 10), &t, 29_000);
        log.finish_play(2026, &t, 29_000);
        assert_eq!(log.years[&2026].tracks["1"].plays, 0);
        assert_eq!(log.years[&2026].artists["A"].plays, 0);
        log.finish_play(2026, &t, 30_000);
        assert_eq!(log.years[&2026].tracks["1"].plays, 1);
        assert_eq!(log.years[&2026].artists["A"].plays, 1);
        // Half of a short track counts too.
        let short = track("s", "S", 50_000);
        log.finish_play(2026, &short, 25_000);
        assert_eq!(log.years[&2026].tracks["s"].plays, 1);
    }

    #[test]
    fn year_rollover_keeps_previous_and_trims_older() {
        let mut log = ListenLog::default();
        for i in 0..55 {
            let t = track(&format!("a{i}"), "X", 100_000);
            log.accrue(&stamp(2023, "2023-05-05", 5), &t, 1_000 + i as u64);
        }
        log.finish_play(2023, &track("a0", "X", 100_000), 31_000);
        log.accrue(&stamp(2024, "2024-06-06", 6), &track("p", "P", 100_000), 5_000);
        log.accrue(&stamp(2025, "2025-07-07", 7), &track("q", "Q", 100_000), 6_000);
        // While 2025 is the current year, 2024 (previous) is still full and 2023 (older) is collapsed.
        assert!(log.years[&2023].finalized);
        assert!(!log.years[&2024].finalized);
        assert_eq!(log.years[&2024].tracks["p"].ms, 5_000);
        assert_eq!(log.years[&2023].tracks.len(), OLD_YEAR_TOP);
        assert!(log.years[&2023].tracks.contains_key("a54")); // the longest track survives
        assert!(!log.years[&2023].tracks.contains_key("a0"));
        let total: u64 = (0..55).map(|i| 1_000 + i as u64).sum();
        assert_eq!(log.years[&2023].total_ms, total);

        log.accrue(&stamp(2026, "2026-01-01", 0), &track("r", "R", 100_000), 7_000);
        let old = &log.years[&2023];
        assert!(old.finalized);
        assert_eq!(old.tracks.len(), OLD_YEAR_TOP);
        assert!(old.artists.is_empty() && old.days.is_empty() && old.first.is_none() && old.last.is_none());
        assert_eq!(old.hours, [0; 24]);
        // 2024 is now "older" → aggregates; 2025 (previous) stays full; 2026 is live.
        assert!(log.years[&2024].finalized);
        assert_eq!(log.years[&2024].total_ms, 5_000);
        assert_eq!(log.years[&2024].tracks["p"].ms, 5_000);
        assert!(!log.years[&2025].finalized);
        assert_eq!(log.years[&2025].days["2025-07-07"], 6_000);
        assert_eq!(log.years[&2026].total_ms, 7_000);
        assert_eq!(log.years[&2026].first.as_ref().unwrap().id, "r");
    }

    #[test]
    fn json_roundtrip_tolerance_and_files() {
        let mut log = ListenLog::default();
        let t = track("1", "A", 200_000);
        log.accrue(&stamp(2025, "2025-12-31", 23), &t, 40_000);
        log.finish_play(2025, &t, 40_000);
        log.accrue(&stamp(2026, "2026-01-01", 0), &t, 5_000);
        let v = log.to_json();
        assert_eq!(v["v"], 1);
        assert_eq!(ListenLog::from_json(&v), log);
        // Wrong version or garbage → empty log, never a panic.
        assert_eq!(ListenLog::from_json(&json!({"v": 2, "years": {"2026": {"total_ms": 5}}})), ListenLog::default());
        assert_eq!(ListenLog::from_json(&json!("nope")), ListenLog::default());
        assert_eq!(ListenLog::load_from(Path::new("Z:/no/such/dir/listening_history.json")), ListenLog::default());

        let path = std::env::temp_dir().join(format!("ym_rs_listen_test_{}.json", std::process::id()));
        log.save_to(&path).unwrap();
        assert_eq!(ListenLog::load_from(&path), log);
        // Old-year aggregate serializes compactly.
        let old = &v["years"]["2023"];
        assert!(old.is_null());
        let v2 = log.to_json();
        assert!(v2["years"]["2025"]["tracks"]["1"]["plays"] == 1);
        std::fs::write(&path, "not json at all").unwrap();
        assert_eq!(ListenLog::load_from(&path), ListenLog::default());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn old_year_serializes_as_aggregate() {
        let mut log = ListenLog::default();
        log.accrue(&stamp(2022, "2022-01-01", 1), &track("o", "O", 100_000), 9_000);
        log.accrue(&stamp(2024, "2024-01-01", 1), &track("n", "N", 100_000), 3_000);
        let v = log.to_json();
        let old = &v["years"]["2022"];
        assert_eq!(old["finalized"], true);
        assert_eq!(old["total_ms"], 9_000);
        assert_eq!(old["tracks"]["o"]["ms"], 9_000);
        assert!(old.get("artists").is_none() && old.get("days").is_none() && old.get("hours").is_none());
        assert_eq!(ListenLog::from_json(&v), log);
    }

    #[test]
    fn summarize_year_ranks_tracks_artists_and_days() {
        let mut log = ListenLog::default();
        // Three tracks; "b" is the most played, "a" second.
        log.accrue(&stamp(2026, "2026-03-01", 9), &track("a", "A", 100_000), 40_000);
        log.accrue(&stamp(2026, "2026-03-02", 21), &track("b", "B", 100_000), 90_000);
        log.accrue(&stamp(2026, "2026-03-03", 21), &track("c", "B", 100_000), 10_000);
        log.finish_play(2026, &track("b", "B", 100_000), 90_000);
        log.finish_play(2026, &track("c", "B", 100_000), 35_000);
        let s = log.summarize(2026);
        assert!(s.has_data);
        assert_eq!(s.year, 2026);
        assert_eq!(s.total_ms, 140_000);
        assert_eq!(s.tracks_played, 2);
        assert_eq!(s.unique_tracks, 3);
        assert_eq!(s.artists, 2);
        assert_eq!(s.top_tracks[0].0, "b");
        assert_eq!(s.top_tracks[1].0, "a");
        assert_eq!(s.top_tracks[2].0, "c");
        assert_eq!(s.top_artists[0].0, "B");
        assert_eq!(s.top_artists[1].0, "A");
        assert_eq!(s.best_day, Some(("2026-03-02".to_string(), 90_000)));
        assert_eq!(s.streak_days, 3);
        assert_eq!(s.fav_hour, Some((21, 100_000)));
        assert_eq!(s.first.as_ref().unwrap().id, "a");
        assert_eq!(s.last.as_ref().unwrap().id, "c");
        // A year without data is empty.
        let empty = log.summarize(2025);
        assert!(!empty.has_data && empty.top_tracks.is_empty() && empty.year == 2025);
        assert!(!summarize_year(2026, None).has_data);
    }

    #[test]
    fn longest_streak_handles_gaps_and_month_bounds() {
        let mut days = BTreeMap::new();
        for d in ["2026-01-30", "2026-01-31", "2026-02-01", "2026-02-03", "2026-02-04"] {
            days.insert(d.to_string(), 1000);
        }
        days.insert("2026-02-05".to_string(), 0); // zero ms breaks nothing but does not count
        assert_eq!(longest_streak(&days), 3);
        assert_eq!(longest_streak(&BTreeMap::new()), 0);
    }
}
