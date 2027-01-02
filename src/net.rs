//! Network worker pool and typed commands/events.

use crate::api;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// Сквозной счётчик эпох: у каждого нового пула своя эпоха, поэтому
/// запоздавшие ответы старого пула (например, после смены аккаунта) не
/// совпадают с `profile_epoch` и отбрасываются.
static NEXT_POOL_EPOCH: AtomicU64 = AtomicU64::new(1);

pub type Sink<T> = Arc<dyn Fn(T) + Send + Sync>;

/// Fixed pool of worker threads. Dropping the pool closes the queue and joins workers.
pub struct WorkerPool<J: Send + 'static> {
    tx: Option<Sender<J>>,
    handles: Vec<JoinHandle<()>>,
}

impl<J: Send + 'static> WorkerPool<J> {
    pub fn new(workers: usize, work: Sink<J>) -> Self {
        let (tx, rx) = channel::<J>();
        let rx = Arc::new(Mutex::new(rx));
        let mut handles = Vec::new();
        for _ in 0..workers.max(1) {
            let rx = rx.clone();
            let work = work.clone();
            handles.push(std::thread::spawn(move || loop {
                let job = {
                    let guard = match rx.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    guard.recv()
                };
                match job {
                    Ok(j) => work(j),
                    Err(_) => break,
                }
            }));
        }
        WorkerPool { tx: Some(tx), handles }
    }

    pub fn submit(&self, job: J) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(job);
        }
    }
}

impl<J: Send + 'static> Drop for WorkerPool<J> {
    fn drop(&mut self) {
        self.tx.take();
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

pub enum NetCmd {
    RefreshAccount,
    RefreshPlaylists { uid: String },
    LoadPlaylist { owner_uid: String, kind: u64, gen: u64 },
    /// `sync = true` — тихая фоновая сверка лайков: её ошибки не переводят
    /// приложение в офлайн, а лишь откладывают следующую попытку.
    LikedIds { uid: String, reload_view: bool, sync: bool, seq: u64 },
    TracksByIds { ids: Vec<String> },
    ToggleLike { uid: String, track: api::Track, on: bool },
    /// Дизлайк трека из волны: добавляет трек в «Не нравится» профиля и
    /// (если есть rotor-сессия) шлёт событие `dislike` в её фидбэк.
    Dislike {
        uid: String,
        track: api::Track,
        session_id: Option<String>,
        batch_id: Option<String>,
        played_seconds: f64,
    },
    WaveBatch { station: String, queue_id: String, batch_id: Option<String>, gen: u64 },
    Landing,
    Feed,
    Search { query: String, gen: u64 },
    LikedAlbums { uid: String },
    LikedArtists { uid: String },
    LikedPlaylists { uid: String },
    LoadAlbum { album_id: String, gen: u64 },
    LoadArtist { artist_id: String, gen: u64 },
    LoadLyrics { track_id: String, gen: u64 },
    /// Optional LLM planner for «Волна по настроению» (runs on a worker).
    AiWavePlan { prompt: String, gen: u64, ai: crate::store::AiWave },
    /// Rotor session for «Волна по настроению» (seeds: stations + settings).
    VibeSessionNew { seeds: Vec<String>, gen: u64 },
    /// Next batch of an existing vibe rotor session (queue: trackId/albumId pairs).
    VibeSessionTracks { radio_session_id: String, queue: Vec<String>, gen: u64 },
    /// Builds personal sub-genre mixes («Мои миксы») on a worker thread.
    BuildMixes { gen: u64 },
    /// Собрать новое радио по треку-семени (id трека). `auto = true` — фоновое
    /// автообновление сохранённого радио, `false` — ручное создание/пересборка.
    RadioBuild { seed: String, gen: u64, auto: bool },
    /// Фоновое обновление недельных рекомендаций «Собираем для вас».
    WeeklyRefresh { gen: u64 },
}

pub enum NetEvent {
    Account(Result<(String, String), String>),
    Playlists(Result<Vec<api::Playlist>, String>),
    PlaylistTracks { owner_uid: String, kind: u64, gen: u64, result: Result<Vec<api::Track>, String> },
    LikedIds { result: Result<Vec<String>, String>, reload_view: bool, sync: bool, seq: u64 },
    Tracks { ids: Vec<String>, result: Result<Vec<api::Track>, String> },
    LikeToggled { track_id: String, on: bool, result: Result<(), String> },
    DislikeDone { track_id: String, result: Result<(), String> },
    WaveBatch { station: String, queue_id: String, gen: u64, batch_id_sent: Option<String>, result: Result<api::WaveBatch, String> },
    Landing(Result<Vec<api::Shelf>, String>),
    Feed(Result<Vec<api::Shelf>, String>),
    Search { query: String, gen: u64, result: Result<api::SearchResults, String> },
    LikedAlbums(Result<Vec<api::Album>, String>),
    LikedArtists(Result<Vec<api::Artist>, String>),
    LikedPlaylists(Result<Vec<api::Playlist>, String>),
    Album { album_id: String, gen: u64, result: Result<(api::Album, Vec<api::Track>), String> },
    Artist { artist_id: String, gen: u64, result: Result<api::ArtistPage, String> },
    Lyrics { track_id: String, gen: u64, result: Result<String, String> },
    AiWavePlan { gen: u64, result: Result<crate::wave_plan::WavePlan, String> },
    VibeSession { gen: u64, result: Result<api::SessionBatch, String> },
    MixesReady { gen: u64, result: Result<crate::mixes::MixesFile, String> },
    RadioBuilt { gen: u64, auto: bool, result: Result<Vec<api::Track>, String> },
    WeeklyRecs { gen: u64, result: Result<crate::weekly::WeeklyFile, String> },
}

fn offline() -> bool {
    std::env::var_os("YM_RS_OFFLINE").is_some()
}

const OFFLINE_MSG: &str = "офлайн (YM_RS_OFFLINE)";

fn offline_res<T>() -> Result<T, String> {
    Err(OFFLINE_MSG.to_string())
}

fn offline_event(cmd: &NetCmd) -> NetEvent {
    match cmd {
        NetCmd::RefreshAccount => NetEvent::Account(offline_res()),
        NetCmd::RefreshPlaylists { .. } => NetEvent::Playlists(offline_res()),
        NetCmd::LoadPlaylist { owner_uid, kind, gen } => NetEvent::PlaylistTracks {
            owner_uid: owner_uid.clone(),
            kind: *kind,
            gen: *gen,
            result: offline_res(),
        },
        NetCmd::LikedIds { reload_view, sync, seq, .. } => NetEvent::LikedIds {
            result: offline_res(),
            reload_view: *reload_view,
            sync: *sync,
            seq: *seq,
        },
        NetCmd::TracksByIds { ids } => NetEvent::Tracks { ids: ids.clone(), result: offline_res() },
        NetCmd::ToggleLike { track, on, .. } => NetEvent::LikeToggled {
            track_id: track.id.clone(),
            on: *on,
            result: offline_res(),
        },
        NetCmd::Dislike { track, .. } => NetEvent::DislikeDone {
            track_id: track.id.clone(),
            result: offline_res(),
        },
        NetCmd::WaveBatch { station, queue_id, batch_id, gen } => NetEvent::WaveBatch {
            station: station.clone(),
            queue_id: queue_id.clone(),
            gen: *gen,
            batch_id_sent: batch_id.clone(),
            result: offline_res(),
        },
        NetCmd::Landing => NetEvent::Landing(offline_res()),
        NetCmd::Feed => NetEvent::Feed(offline_res()),
        NetCmd::Search { query, gen } => NetEvent::Search { query: query.clone(), gen: *gen, result: offline_res() },
        NetCmd::LikedAlbums { .. } => NetEvent::LikedAlbums(offline_res()),
        NetCmd::LikedArtists { .. } => NetEvent::LikedArtists(offline_res()),
        NetCmd::LikedPlaylists { .. } => NetEvent::LikedPlaylists(offline_res()),
        NetCmd::LoadAlbum { album_id, gen } => NetEvent::Album {
            album_id: album_id.clone(),
            gen: *gen,
            result: offline_res(),
        },
        NetCmd::LoadArtist { artist_id, gen } => NetEvent::Artist {
            artist_id: artist_id.clone(),
            gen: *gen,
            result: offline_res(),
        },
        NetCmd::LoadLyrics { track_id, gen } => NetEvent::Lyrics {
            track_id: track_id.clone(),
            gen: *gen,
            result: offline_res(),
        },
        NetCmd::AiWavePlan { gen, .. } => NetEvent::AiWavePlan { gen: *gen, result: offline_res() },
        NetCmd::VibeSessionNew { gen, .. } => NetEvent::VibeSession { gen: *gen, result: offline_res() },
        NetCmd::VibeSessionTracks { gen, .. } => NetEvent::VibeSession { gen: *gen, result: offline_res() },
        NetCmd::BuildMixes { gen } => NetEvent::MixesReady { gen: *gen, result: offline_res() },
        NetCmd::RadioBuild { gen, auto, .. } => NetEvent::RadioBuilt { gen: *gen, auto: *auto, result: offline_res() },
        NetCmd::WeeklyRefresh { gen } => NetEvent::WeeklyRecs { gen: *gen, result: offline_res() },
    }
}

pub fn execute(token: &str, cmd: &NetCmd) -> Vec<NetEvent> {
    if offline() {
        return vec![offline_event(cmd)];
    }
    match cmd {
        NetCmd::RefreshAccount => vec![NetEvent::Account(api::account(token))],
        NetCmd::RefreshPlaylists { uid } => vec![NetEvent::Playlists(api::playlists(token, uid))],
        NetCmd::LoadPlaylist { owner_uid, kind, gen } => vec![NetEvent::PlaylistTracks {
            owner_uid: owner_uid.clone(),
            kind: *kind,
            gen: *gen,
            result: api::playlist_tracks(token, owner_uid, *kind),
        }],
        NetCmd::LikedIds { uid, reload_view, sync, seq } => vec![NetEvent::LikedIds {
            result: api::liked_ids(token, uid),
            reload_view: *reload_view,
            sync: *sync,
            seq: *seq,
        }],
        NetCmd::TracksByIds { ids } => vec![NetEvent::Tracks {
            ids: ids.clone(),
            result: api::tracks_by_ids(token, ids),
        }],
        NetCmd::ToggleLike { uid, track, on } => vec![NetEvent::LikeToggled {
            track_id: track.id.clone(),
            on: *on,
            result: if *on {
                api::like_track(token, uid, &track.id)
            } else {
                api::unlike_track(token, uid, &track.id)
            },
        }],
        NetCmd::Dislike { uid, track, session_id, batch_id, played_seconds } => {
            let dislike = api::dislike_track(token, uid, &track.id);
            let feedback = match (dislike.as_ref(), session_id.as_deref()) {
                (Ok(()), Some(sid)) if !sid.is_empty() => api::rotor_feedback_dislike(
                    token,
                    sid,
                    &track.id,
                    &track.album_id,
                    *played_seconds,
                    batch_id.as_deref(),
                ),
                _ => Ok(()),
            };
            let result = match (dislike, feedback) {
                (Err(e), _) => Err(e),
                (Ok(()), Err(e)) => Err(format!(
                    "трек убран из волны, но отметка «не нравится» не дошла до Яндекса: {e}"
                )),
                (Ok(()), Ok(())) => Ok(()),
            };
            vec![NetEvent::DislikeDone { track_id: track.id.clone(), result }]
        }
        NetCmd::WaveBatch { station, queue_id, batch_id, gen } => vec![NetEvent::WaveBatch {
            station: station.clone(),
            queue_id: queue_id.clone(),
            gen: *gen,
            batch_id_sent: batch_id.clone(),
            result: api::rotor_tracks(token, station, queue_id, batch_id.as_deref()),
        }],
        NetCmd::Landing => vec![NetEvent::Landing(api::landing(token))],
        NetCmd::Feed => vec![NetEvent::Feed(api::feed(token))],
        NetCmd::Search { query, gen } => vec![NetEvent::Search {
            query: query.clone(),
            gen: *gen,
            result: api::search_all(token, query),
        }],
        NetCmd::LikedAlbums { uid } => vec![NetEvent::LikedAlbums(api::liked_albums(token, uid))],
        NetCmd::LikedArtists { uid } => vec![NetEvent::LikedArtists(api::liked_artists(token, uid))],
        NetCmd::LikedPlaylists { uid } => vec![NetEvent::LikedPlaylists(api::liked_playlists(token, uid))],
        NetCmd::LoadAlbum { album_id, gen } => vec![NetEvent::Album {
            album_id: album_id.clone(),
            gen: *gen,
            result: api::album_with_tracks(token, album_id),
        }],
        NetCmd::LoadArtist { artist_id, gen } => vec![NetEvent::Artist {
            artist_id: artist_id.clone(),
            gen: *gen,
            result: api::artist_page(token, artist_id),
        }],
        NetCmd::LoadLyrics { track_id, gen } => vec![NetEvent::Lyrics {
            track_id: track_id.clone(),
            gen: *gen,
            result: api::lyrics(token, track_id),
        }],
        NetCmd::AiWavePlan { prompt, gen, ai } => vec![NetEvent::AiWavePlan {
            gen: *gen,
            result: crate::wave_plan::plan_with_ai(ai, prompt),
        }],
        NetCmd::VibeSessionNew { seeds, gen } => vec![NetEvent::VibeSession {
            gen: *gen,
            result: api::rotor_session_new(token, seeds),
        }],
        NetCmd::VibeSessionTracks { radio_session_id, queue, gen } => vec![NetEvent::VibeSession {
            gen: *gen,
            result: api::rotor_session_tracks(token, radio_session_id, queue),
        }],
        NetCmd::BuildMixes { gen } => vec![NetEvent::MixesReady {
            gen: *gen,
            result: crate::mixes::build(token),
        }],
        NetCmd::RadioBuild { seed, gen, auto } => vec![NetEvent::RadioBuilt {
            gen: *gen,
            auto: *auto,
            result: build_radio(token, seed),
        }],
        NetCmd::WeeklyRefresh { gen } => vec![NetEvent::WeeklyRecs {
            gen: *gen,
            result: crate::weekly::refresh(token),
        }],
    }
}

/// Собирает треки нового радио: rotor-сессия с семенем `track:{seed}`, затем
/// до 4 дозапросов с уже выданными id в `queue`, пока не наберётся
/// `RADIO_BUILD_TRACKS` треков.
fn build_radio(token: &str, seed: &str) -> Result<Vec<crate::api::Track>, String> {
    use std::collections::HashSet;
    let n = crate::radios::RADIO_BUILD_TRACKS;
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<crate::api::Track> = Vec::new();
    let mut batch = crate::api::rotor_session_new(token, &[format!("track:{seed}")])?;
    let mut sid = batch.radio_session_id.clone();
    for step in 0..5 {
        for t in batch.tracks {
            if !t.id.is_empty() && seen.insert(t.id.clone()) {
                out.push(t);
            }
        }
        if out.len() >= n || sid.is_empty() || step == 4 {
            break;
        }
        let queue: Vec<String> = out.iter().map(|t| t.id.clone()).collect();
        batch = crate::api::rotor_session_tracks(token, &sid, &queue)?;
        if !batch.radio_session_id.is_empty() {
            sid = batch.radio_session_id.clone();
        }
    }
    if out.is_empty() {
        return Err("Похожие треки не нашлись".to_string());
    }
    out.truncate(n);
    Ok(out)
}

/// Starts a 2-worker pool; every produced event is passed to `sink` from a worker thread.
pub fn start(token: String, sink: Sink<NetEvent>) -> WorkerPool<NetCmd> {
    WorkerPool::new(
        2,
        Arc::new(move |cmd: NetCmd| {
            for ev in execute(&token, &cmd) {
                sink(ev);
            }
        }),
    )
}

/// Epoch-tagged network pool: jobs carry the profile epoch at submit time and
/// responses carry the same epoch so stale profile responses can be ignored.
pub struct EpochPool {
    tx: Option<Sender<(u64, NetCmd)>>,
    epoch: Arc<std::sync::atomic::AtomicU64>,
    handles: Vec<JoinHandle<()>>,
}

impl EpochPool {
    pub fn submit(&self, job: NetCmd) {
        if let Some(tx) = &self.tx {
            let epoch = self.epoch.load(std::sync::atomic::Ordering::SeqCst);
            let _ = tx.send((epoch, job));
        }
    }

    pub fn bump_epoch(&self) -> u64 {
        self.epoch.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for EpochPool {
    fn drop(&mut self) {
        self.tx.take();
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

/// Starts a 2-worker epoch-tagged pool. Sink receives `(epoch, event)`.
pub fn start_epoch(token: String, sink: Sink<(u64, NetEvent)>) -> EpochPool {
    let (tx, rx) = channel::<(u64, NetCmd)>();
    let rx = Arc::new(Mutex::new(rx));
    let epoch = Arc::new(AtomicU64::new(NEXT_POOL_EPOCH.fetch_add(1, Ordering::SeqCst)));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let rx = rx.clone();
        let sink = sink.clone();
        let token = token.clone();
        handles.push(std::thread::spawn(move || loop {
            let job = {
                let guard = match rx.lock() {
                    Ok(g) => g,
                    Err(_) => break,
                };
                guard.recv()
            };
            match job {
                Ok((ep, cmd)) => {
                    for ev in execute(&token, &cmd) {
                        sink((ep, ev));
                    }
                }
                Err(_) => break,
            }
        }));
    }
    EpochPool { tx: Some(tx), epoch, handles }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_runs_all_jobs_and_drop_joins() {
        let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let g2 = got.clone();
        let pool = WorkerPool::new(2, std::sync::Arc::new(move |j: u32| g2.lock().unwrap().push(j)));
        for i in 0..30 { pool.submit(i); }
        drop(pool);
        let mut v = got.lock().unwrap().clone(); v.sort();
        assert_eq!(v, (0..30).collect::<Vec<u32>>());
    }

    #[test]
    fn offline_execute_returns_error_events() {
        std::env::set_var("YM_RS_OFFLINE", "1");
        let a = execute("tok", &NetCmd::RefreshAccount);
        let b = execute("tok", &NetCmd::LoadPlaylist { owner_uid: "1".into(), kind: 2, gen: 5 });
        let c = execute("tok", &NetCmd::WaveBatch { station: "user:onyourwave".into(), queue_id: "q".into(), batch_id: None, gen: 9 });
        let d = execute("tok", &NetCmd::Landing);
        let e = execute("tok", &NetCmd::Feed);
        let f = execute("tok", &NetCmd::Search { query: "daft".into(), gen: 4 });
        let g = execute("tok", &NetCmd::LikedAlbums { uid: "1".into() });
        let h = execute("tok", &NetCmd::LikedArtists { uid: "1".into() });
        let i = execute("tok", &NetCmd::LikedPlaylists { uid: "1".into() });
        let j = execute("tok", &NetCmd::LoadAlbum { album_id: "7".into(), gen: 3 });
        let k = execute("tok", &NetCmd::LoadArtist { artist_id: "8".into(), gen: 6 });
        let l = execute("tok", &NetCmd::AiWavePlan { prompt: "ночь".into(), gen: 11, ai: Default::default() });
        let m = execute("tok", &NetCmd::VibeSessionNew { seeds: vec!["user:onyourwave".into()], gen: 12 });
        let n = execute("tok", &NetCmd::VibeSessionTracks { radio_session_id: "s".into(), queue: vec![], gen: 13 });
        let o = execute("tok", &NetCmd::BuildMixes { gen: 14 });
        let p = execute("tok", &NetCmd::Dislike {
            uid: "1".into(),
            track: api::Track { id: "t1".into(), ..Default::default() },
            session_id: Some("s".into()),
            batch_id: Some("b".into()),
            played_seconds: 12.5,
        });
        std::env::remove_var("YM_RS_OFFLINE");
        assert!(matches!(p.as_slice(), [NetEvent::DislikeDone { track_id, result: Err(m) }] if track_id == "t1" && m.contains("офлайн")));
        assert!(matches!(o.as_slice(), [NetEvent::MixesReady { gen: 14, result: Err(m) }] if m.contains("офлайн")));
        assert!(matches!(m.as_slice(), [NetEvent::VibeSession { gen: 12, result: Err(_) }]));
        assert!(matches!(n.as_slice(), [NetEvent::VibeSession { gen: 13, result: Err(_) }]));
        assert!(matches!(a.as_slice(), [NetEvent::Account(Err(m))] if m.contains("офлайн")));
        assert!(matches!(b.as_slice(), [NetEvent::PlaylistTracks { gen: 5, result: Err(_), .. }]));
        assert!(matches!(c.as_slice(), [NetEvent::WaveBatch { gen: 9, result: Err(_), .. }]));
        assert!(matches!(d.as_slice(), [NetEvent::Landing(Err(m))] if m.contains("офлайн")));
        assert!(matches!(e.as_slice(), [NetEvent::Feed(Err(m))] if m.contains("офлайн")));
        assert!(matches!(f.as_slice(), [NetEvent::Search { query, gen: 4, result: Err(_) }] if query == "daft"));
        assert!(matches!(g.as_slice(), [NetEvent::LikedAlbums(Err(_))]));
        assert!(matches!(h.as_slice(), [NetEvent::LikedArtists(Err(_))]));
        assert!(matches!(i.as_slice(), [NetEvent::LikedPlaylists(Err(_))]));
        assert!(matches!(j.as_slice(), [NetEvent::Album { album_id, gen: 3, result: Err(_) }] if album_id == "7"));
        assert!(matches!(k.as_slice(), [NetEvent::Artist { artist_id, gen: 6, result: Err(_) }] if artist_id == "8"));
        assert!(matches!(l.as_slice(), [NetEvent::AiWavePlan { gen: 11, result: Err(m) }] if m.contains("офлайн")));
    }
}
