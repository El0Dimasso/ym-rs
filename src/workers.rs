//! Background workers: audio playback (MCI / MFPlay thread) and track
//! preparation (download into the cache, plus prefetch of upcoming tracks).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

use crate::api;
use crate::audio_fx::FxSettings;
use crate::audio_out::{url_from_path, FxPlayer};
use crate::mfplay::{self, MfPlayer};
use crate::net::Sink;
use crate::{mci, prepare_track};

#[derive(Clone, Debug)]
pub enum AudioCmd {
    Play(String),
    /// Stream a remote URL directly through MFPlay (no full download first).
    PlayUrl(String),
    Pause,
    Resume,
    Seek(u64),
    SetVolume(u16),
    Stop,
    Query,
    /// Главное окно скрыто и мини-плеер закрыт: реже будить аудиопоток.
    SetBackground(bool),
    /// Новые настройки собственного звукового тракта (DSP).
    SetFx(FxSettings),
}

#[derive(Clone, Debug, Default)]
pub struct AudioState {
    pub pos_ms: u64,
    pub len_ms: u64,
    pub mode: String,
}

enum Active {
    None,
    Mci,
    Mf(MfPlayer),
    Fx(FxPlayer),
}

fn shutdown_active(active: &mut Active) {
    match std::mem::replace(active, Active::None) {
        Active::Mf(mut p) => p.shutdown(),
        Active::Fx(p) => p.shutdown(),
        Active::Mci | Active::None => {}
    }
}

/// Пишет причину отката на MFPlay/MCI в startup.log (без секретов).
fn log_fx_fallback(reason: &str) {
    let path = crate::store::startup_log_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = writeln!(f, "fx fallback: {reason}");
    }
}

/// Whether the streaming player has finished the track. MFPlay can briefly
/// report STOPPED while seeking/rebuffering, so a bare STOPPED state only
/// counts as the end when the playback-ended event arrived or the reported
/// position is already at the very end of the track.
fn stream_ended(event_ended: bool, started: bool, state: i32, pos_ms: Option<u64>, len_ms: u64) -> bool {
    if event_ended {
        return true;
    }
    let near_end = len_ms > 0 && pos_ms.map(|pos| pos + 700 >= len_ms).unwrap_or(false);
    started && state == mfplay::STATE_STOPPED && near_end
}

/// Current state of the streaming player; updates cached duration/started.
fn stream_state(
    p: &MfPlayer,
    len_ms: &mut u64,
    started: &mut bool,
) -> AudioState {
    use mfplay::{STATE_EMPTY, STATE_PAUSED, STATE_PLAYING, STATE_STOPPED};
    let st = p.state();
    if st == STATE_PLAYING {
        *started = true;
    }
    if let Some(d) = p.duration_ms() {
        if d > 0 {
            *len_ms = d;
        }
    }
    let err = p.error_hr();
    if err != 0 {
        return AudioState {
            pos_ms: 0,
            len_ms: *len_ms,
            mode: format!("error: MFPlay {}", hex_hr(err)),
        };
    }
    let raw_pos = p.position_ms();
    let ended = stream_ended(p.ended(), *started, st, raw_pos, *len_ms);
    let mode = if ended {
        "stopped"
    } else {
        match st {
            STATE_PLAYING => "playing",
            STATE_PAUSED => "paused",
            // A transient STOPPED without the end-of-track signal means
            // seek/rebuffer, never playback finished.
            STATE_EMPTY | STATE_STOPPED => "loading",
            _ => "loading",
        }
    }
    .to_string();
    let pos = if ended { *len_ms } else { raw_pos.unwrap_or(0) };
    AudioState { pos_ms: pos, len_ms: *len_ms, mode }
}

fn hex_hr(hr: i32) -> String {
    format!("0x{:08X}", hr as u32)
}

/// Starts the audio thread and returns the command sender.
pub fn spawn_audio(sink: Sink<AudioState>) -> Sender<AudioCmd> {
    let (tx, rx) = mpsc::channel::<AudioCmd>();
    std::thread::Builder::new()
        .name("ymrs-audio".into())
        .spawn(move || {
            let mut active = Active::None;
            let mut volume: u16 = crate::load_volume().min(100);
            let mut stream_len_ms: u64 = 0;
            let mut stream_started = false;
            let mut background = false;
            let mut fx = FxSettings::default();
            loop {
                // В фоне события MFPlay вычитываются по таймеру UI (Query раз в
                // 250 мс), поэтому нет смысла просыпаться каждые 10 мс.
                let idle_wait = if background { 200 } else { 10 };
                let cmd = match rx.recv_timeout(Duration::from_millis(idle_wait)) {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => {
                        if !background && matches!(active, Active::Mf(_)) {
                            mfplay::pump_events();
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                if matches!(active, Active::Mf(_)) {
                    mfplay::pump_events();
                }
                let mut report = true;
                match cmd {
                    AudioCmd::Play(path) => {
                        shutdown_active(&mut active);
                        let _ = mci::stop();
                        // Сначала пробуем собственный тракт с DSP; при любой
                        // ошибке тихо откатываемся на MCI.
                        match FxPlayer::new(&url_from_path(&path), fx.clone(), volume) {
                            Ok(p) => active = Active::Fx(p),
                            Err(e) => {
                                log_fx_fallback(&e);
                                if let Err(e) = mci::play_file(&path) {
                                    sink(AudioState { pos_ms: 0, len_ms: 0, mode: format!("error: {e}") });
                                    continue;
                                }
                                active = Active::Mci;
                            }
                        }
                    }
                    AudioCmd::PlayUrl(url) => {
                        shutdown_active(&mut active);
                        let _ = mci::stop();
                        stream_len_ms = 0;
                        stream_started = false;
                        match FxPlayer::new(&url, fx.clone(), volume) {
                            Ok(p) => active = Active::Fx(p),
                            Err(fx_err) => {
                                log_fx_fallback(&fx_err);
                                match MfPlayer::new(&url) {
                                    Ok(p) => {
                                        p.set_volume(volume);
                                        mfplay::pump_events();
                                        active = Active::Mf(p);
                                    }
                                    Err(e) => {
                                        sink(AudioState {
                                            pos_ms: 0,
                                            len_ms: 0,
                                            mode: format!("error: {e}"),
                                        });
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    AudioCmd::Pause => match &active {
                        Active::Mf(p) => {
                            let _ = p.pause();
                        }
                        Active::Fx(p) => {
                            let _ = p.pause();
                        }
                        Active::Mci => {
                            let _ = mci::pause();
                        }
                        Active::None => {}
                    },
                    AudioCmd::Resume => match &active {
                        Active::Mf(p) => {
                            let _ = p.play();
                        }
                        Active::Fx(p) => {
                            let _ = p.resume();
                        }
                        Active::Mci => {
                            let _ = mci::resume();
                        }
                        Active::None => {}
                    },
                    AudioCmd::Seek(ms) => match &active {
                        Active::Mf(p) => {
                            p.clear_ended();
                            if let Err(e) = p.set_position_ms(ms) {
                                sink(AudioState { pos_ms: 0, len_ms: 0, mode: format!("error: {e}") });
                                continue;
                            }
                            // While MFPlay seeks it may report STOPPED for a moment;
                            // do not mistake that for the end of the track.
                            let was_playing = stream_started;
                            stream_started = false;
                            if was_playing && p.state() == 1 {
                                let _ = p.play();
                            }
                        }
                        Active::Fx(p) => {
                            if let Err(e) = p.seek_ms(ms) {
                                sink(AudioState { pos_ms: 0, len_ms: 0, mode: format!("error: {e}") });
                                continue;
                            }
                        }
                        Active::Mci => {
                            if let Err(e) = mci::seek_to(ms) {
                                sink(AudioState { pos_ms: 0, len_ms: 0, mode: format!("error: {e}") });
                                continue;
                            }
                        }
                        Active::None => {}
                    },
                    AudioCmd::SetVolume(v) => {
                        volume = v.min(100);
                        mci::set_volume(volume);
                        match &active {
                            Active::Mf(p) => p.set_volume(volume),
                            Active::Fx(p) => p.set_volume(volume),
                            _ => {}
                        }
                        report = false;
                    }
                    AudioCmd::Stop => {
                        if matches!(active, Active::Mci | Active::None) {
                            let _ = mci::stop();
                        } else {
                            shutdown_active(&mut active);
                            let _ = mci::stop();
                        }
                        report = false;
                    }
                    AudioCmd::Query => {}
                    AudioCmd::SetBackground(on) => {
                        background = on;
                        report = false;
                    }
                    AudioCmd::SetFx(s) => {
                        fx = s;
                        if let Active::Fx(p) = &active {
                            p.set_fx(fx.clone());
                        }
                        report = false;
                    }
                }
                if report {
                    if matches!(active, Active::Mf(_)) {
                        mfplay::pump_events();
                    }
                    let state = match &active {
                        Active::Mf(p) => stream_state(p, &mut stream_len_ms, &mut stream_started),
                        Active::Fx(p) => AudioState {
                            pos_ms: p.position_ms(),
                            len_ms: p.duration_ms(),
                            mode: p.mode(),
                        },
                        _ => AudioState {
                            pos_ms: mci::position_ms(),
                            len_ms: mci::length_ms(),
                            mode: mci::mode(),
                        },
                    };
                    sink(state);
                }
            }
        })
        .ok();
    tx
}

#[derive(Clone, Debug)]
pub enum PrepareCmd {
    Play { gen: u64, token: String, track: api::Track },
    Prefetch { token: String, tracks: Vec<api::Track> },
    /// Enforce the mp3 cache limit (LRU) or clear it (keeping `keep` ids).
    CleanCache { limit_mb: u64, keep: Vec<String>, clear_all: bool },
}

#[derive(Clone, Debug)]
pub struct Prepared {
    pub gen: u64,
    pub track_id: String,
    pub result: Result<String, String>,
    pub play: bool,
    /// Set when a `CleanCache` command finished: bytes freed by the cleanup.
    pub cache_freed: Option<u64>,
    /// Remote stream URL for an uncached online track: play it through MFPlay
    /// right away while the cache download runs in the background.
    pub stream_url: Option<String>,
}

fn offline() -> bool {
    std::env::var("YM_RS_OFFLINE").map(|v| v == "1").unwrap_or(false)
}

/// Фоновый режим: префетч следующих треков не качает сеть, пока окно скрыто.
static PREPARE_BG: AtomicBool = AtomicBool::new(false);

/// Переключает паузу фонового префетча (вызывается из UI при уходе в фон).
pub fn set_prepare_background(on: bool) {
    PREPARE_BG.store(on, Ordering::SeqCst);
}

fn prepare_background() -> bool {
    PREPARE_BG.load(Ordering::SeqCst)
}

/// Handles commands for playback preparation and background maintenance.
fn run_prepare_cmd(cmd: PrepareCmd, sink: &Sink<Prepared>) {
    match cmd {
        PrepareCmd::Play { gen, token, track } => {
            // Cached file: play locally. Online uncached: resolve the stream
            // URL quickly and let MFPlay start streaming without waiting for
            // the full mp3 download. Offline uncached: report the offline error.
            if crate::cached_track_path(&track.id).is_some() {
                let result = prepare_track(&token, &track);
                sink(Prepared {
                    gen,
                    track_id: track.id,
                    result,
                    play: true,
                    cache_freed: None,
                    stream_url: None,
                });
            } else if offline() {
                sink(Prepared {
                    gen,
                    track_id: track.id,
                    result: Err("офлайн (YM_RS_OFFLINE)".to_string()),
                    play: true,
                    cache_freed: None,
                    stream_url: None,
                });
            } else {
                match api::stream_url(&token, &track.id) {
                    Ok(url) => sink(Prepared {
                        gen,
                        track_id: track.id,
                        result: Ok(String::new()),
                        play: true,
                        cache_freed: None,
                        stream_url: Some(url),
                    }),
                    Err(e) => sink(Prepared {
                        gen,
                        track_id: track.id,
                        result: Err(e),
                        play: true,
                        cache_freed: None,
                        stream_url: None,
                    }),
                }
            }
        }
        PrepareCmd::Prefetch { token, tracks } => {
            for t in tracks {
                // В фоне не тратим CPU/сеть на загрузку следующих треков.
                if prepare_background() {
                    break;
                }
                if offline() && crate::cached_track_path(&t.id).is_none() {
                    continue;
                }
                let _ = prepare_track(&token, &t);
            }
        }
        PrepareCmd::CleanCache { limit_mb, keep, clear_all } => {
            let set: std::collections::HashSet<String> = keep.into_iter().collect();
            let freed = if clear_all {
                crate::clear_cache(&set)
            } else {
                crate::enforce_cache_limit(limit_mb, &set)
            };
            sink(Prepared {
                gen: 0,
                track_id: String::new(),
                result: Ok(String::new()),
                play: false,
                cache_freed: Some(freed),
                stream_url: None,
            });
        }
    }
}

/// Split preparation channel: `Play` runs on its own thread (`ymrs-play`) so
/// starting a track never waits behind background prefetch or cache cleanup,
/// which live on a separate thread (`ymrs-prepare`).
#[derive(Clone)]
pub struct PrepareTx {
    play: Sender<PrepareCmd>,
    bg: Sender<PrepareCmd>,
}

impl PrepareTx {
    pub fn play(&self, gen: u64, token: String, track: api::Track) {
        let _ = self.play.send(PrepareCmd::Play { gen, token, track });
    }

    pub fn prefetch(&self, token: String, tracks: Vec<api::Track>) {
        if prepare_background() {
            return;
        }
        let _ = self.bg.send(PrepareCmd::Prefetch { token, tracks });
    }

    pub fn clean_cache(&self, limit_mb: u64, keep: Vec<String>, clear_all: bool) {
        let _ = self.bg.send(PrepareCmd::CleanCache { limit_mb, keep, clear_all });
    }
}

/// Starts the playback-preparation thread and the background thread, returning
/// their senders.
pub fn spawn_prepare(sink: Sink<Prepared>) -> PrepareTx {
    let (play_tx, play_rx) = mpsc::channel::<PrepareCmd>();
    let (bg_tx, bg_rx) = mpsc::channel::<PrepareCmd>();
    let sink_play = sink.clone();
    std::thread::Builder::new()
        .name("ymrs-play".into())
        .spawn(move || {
            while let Ok(cmd) = play_rx.recv() {
                if matches!(cmd, PrepareCmd::Play { .. }) {
                    run_prepare_cmd(cmd, &sink_play);
                }
            }
        })
        .ok();
    std::thread::Builder::new()
        .name("ymrs-prepare".into())
        .spawn(move || {
            while let Ok(cmd) = bg_rx.recv() {
                if !matches!(cmd, PrepareCmd::Play { .. }) {
                    run_prepare_cmd(cmd, &sink);
                }
            }
        })
        .ok();
    PrepareTx { play: play_tx, bg: bg_tx }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn prepare_background_flag_roundtrip() {
        // Сериализовано с остальными тестами через --test-threads=1.
        assert!(!prepare_background());
        set_prepare_background(true);
        assert!(prepare_background());
        set_prepare_background(false);
        assert!(!prepare_background());
    }

    #[test]
    fn prepare_tx_routes_play_and_maintenance() {
        std::env::set_var("YM_RS_OFFLINE", "1");
        let got: Arc<Mutex<Vec<Prepared>>> = Arc::new(Mutex::new(Vec::new()));
        let g2 = got.clone();
        let tx = spawn_prepare(Arc::new(move |p: Prepared| {
            g2.lock().unwrap().push(p);
        }));
        tx.play(7, "t".into(), api::Track { id: "nope-not-cached".into(), ..Default::default() });
        tx.clean_cache(0, Vec::new(), false);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let v = got.lock().unwrap();
            if v.len() >= 2 {
                assert!(v.iter().any(|p| p.play && p.gen == 7 && p.result.is_err()));
                assert!(v.iter().any(|p| p.cache_freed.is_some() && !p.play));
                break;
            }
            drop(v);
            assert!(Instant::now() < deadline, "timed out waiting for Prepared events");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::env::remove_var("YM_RS_OFFLINE");
    }

    #[test]
    fn stream_stopped_mid_track_is_not_treated_as_ended() {
        use mfplay::{STATE_PAUSED, STATE_PLAYING, STATE_STOPPED};
        // Transient STOPPED during a seek/rebuffer in the middle of the track.
        assert!(!stream_ended(false, true, STATE_STOPPED, Some(50_000), 149_000));
        assert!(!stream_ended(false, true, STATE_STOPPED, None, 149_000));
        assert!(!stream_ended(false, false, STATE_STOPPED, Some(149_000), 149_000));
        // Real end of track: event, or STOPPED right at the end.
        assert!(stream_ended(true, true, STATE_STOPPED, Some(50_000), 149_000));
        assert!(stream_ended(false, true, STATE_STOPPED, Some(148_800), 149_000));
        assert!(!stream_ended(false, true, STATE_PLAYING, Some(148_900), 149_000));
        assert!(!stream_ended(false, true, STATE_PAUSED, Some(148_900), 149_000));
    }

    #[test]
    fn prepare_offline_returns_error_without_network() {
        std::env::set_var("YM_RS_OFFLINE", "1");
        let got: Arc<Mutex<Vec<Prepared>>> = Arc::new(Mutex::new(Vec::new()));
        let g2 = got.clone();
        let tx = spawn_prepare(Arc::new(move |p: Prepared| {
            g2.lock().unwrap().push(p);
        }));
        tx.play(1, "t".into(), api::Track { id: "nope-not-cached".into(), ..Default::default() });
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(p) = got.lock().unwrap().first() {
                assert_eq!(p.gen, 1);
                assert!(p.play);
                assert_eq!(p.track_id, "nope-not-cached");
                assert!(p.result.is_err());
                break;
            }
            assert!(Instant::now() < deadline, "timed out waiting for Prepared");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::env::remove_var("YM_RS_OFFLINE");
    }
}
