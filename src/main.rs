#![allow(dead_code)]
mod api;
mod mci;
mod oauth;
#[allow(dead_code)]
mod sha256;
mod winhttp;

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Track ids that are being downloaded right now. A second caller for the same
/// id waits for the first download instead of racing on the same `.part` file.
fn inflight_downloads() -> &'static Mutex<HashSet<String>> {
    static S: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Removes the id from the in-flight set when the download finishes or fails.
struct InflightGuard(String);

impl Drop for InflightGuard {
    fn drop(&mut self) {
        if let Ok(mut s) = inflight_downloads().lock() {
            s.remove(&self.0);
        }
    }
}

fn config_dir() -> PathBuf {
    let base = env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(base).join("ym-rs")
}

fn cache_dir() -> PathBuf {
    let base = env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    let d = PathBuf::from(base).join("ym-rs").join("cache");
    let _ = fs::create_dir_all(&d);
    d
}

fn token_file() -> PathBuf {
    config_dir().join("token.txt")
}

pub fn load_token() -> Result<String, String> {
    if let Ok(t) = env::var("YM_TOKEN") {
        if !t.trim().is_empty() {
            return Ok(t.trim().to_string());
        }
    }
    fs::read_to_string(token_file())
        .map(|s| s.trim().to_string())
        .map_err(|_| "токен не найден: запусти `ym_rs login <token>` или задай YM_TOKEN".to_string())
}

fn save_token(token: &str) -> Result<(), String> {
    let dir = config_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    fs::write(token_file(), token.trim()).map_err(|e| e.to_string())
}

fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Download the track stream into the cache (if not cached yet) and return the local file path.
/// A cached file is trusted only if its `.size` sidecar matches its actual length
/// (older builds could leave truncated files in the cache when the connection dropped).
pub fn prepare_track(token: &str, track: &api::Track) -> Result<String, String> {
    let file = cache_dir().join(format!("{}.mp3", track.id));
    let sidecar = cache_dir().join(format!("{}.size", track.id));
    let path = file.to_string_lossy().to_string();
    let cached_ok = match (fs::metadata(&file), fs::read_to_string(&sidecar)) {
        (Ok(m), Ok(s)) => s.trim().parse::<u64>().ok() == Some(m.len()) && m.len() > 0,
        _ => false,
    };
    // Fast path: reuse the cache without any network request.
    if cached_ok {
        return Ok(path);
    }
    // Another thread (prefetch or play) is already downloading this track:
    // wait for it instead of downloading the same file twice.
    let _guard = loop {
        if let Ok(mut s) = inflight_downloads().lock() {
            if s.insert(track.id.clone()) {
                break InflightGuard(track.id.clone());
            }
        }
        std::thread::sleep(Duration::from_millis(120));
        if cached_track_path(&track.id).is_some() {
            return Ok(path);
        }
    };
    if cached_track_path(&track.id).is_some() {
        return Ok(path);
    }
    let url = api::stream_url(token, &track.id)?;
    let _ = fs::remove_file(&file);
    let _ = fs::remove_file(&sidecar);
    eprintln!("Загрузка: {} …", track.label());
    let n = winhttp::download(&url, &[("User-Agent", "Yandex-Music-API")], &path, 60000)?;
    let _ = fs::write(&sidecar, n.to_string());
    Ok(path)
}

pub fn cached_track_path(track_id: &str) -> Option<String> {
    let file = cache_dir().join(format!("{track_id}.mp3"));
    let sidecar = cache_dir().join(format!("{track_id}.size"));
    let ok = match (fs::metadata(&file), fs::read_to_string(&sidecar)) {
        (Ok(m), Ok(s)) => s.trim().parse::<u64>().ok() == Some(m.len()) && m.len() > 0,
        _ => false,
    };
    if ok {
        Some(file.to_string_lossy().to_string())
    } else {
        None
    }
}

/// Download the track stream into the cache and start playback. Returns the local file path.
pub fn start_track(token: &str, track: &api::Track) -> Result<String, String> {
    let path = prepare_track(token, track)?;
    mci::play_file(&path)?;
    Ok(path)
}

fn volume_file() -> PathBuf {
    config_dir().join("volume.txt")
}

pub fn likes_cache_file() -> PathBuf {
    // CLI always works with the active profile (Yandex by default).
    ym_rs::likes_cache_file()
}

fn wave_seen_file() -> PathBuf {
    ym_rs::wave_seen_file()
}

pub fn load_volume() -> u16 {
    fs::read_to_string(volume_file())
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(70)
        .min(100)
}

pub fn save_volume(v: u16) -> u16 {
    let v = v.min(100);
    let dir = config_dir();
    let _ = fs::create_dir_all(&dir);
    let _ = fs::write(volume_file(), v.to_string());
    v
}

/// Wait until the track finishes (or `max_secs` passes), printing a progress line.
fn wait_playing(max_secs: u64) {
    let start = Instant::now();
    let mut last = String::new();
    loop {
        let mode = mci::mode();
        if mode != "playing" && mode != "paused" {
            break;
        }
        let pos = mci::position_ms();
        let len = mci::length_ms();
        let line = format!("▶ {} / {}", fmt_time(pos), fmt_time(len));
        if line != last {
            print!("\r{line}   ");
            use std::io::Write;
            let _ = std::io::stdout().flush();
            last = line;
        }
        if start.elapsed() > Duration::from_secs(max_secs) {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    println!();
}

fn cmd_login(args: &[String]) -> Result<(), String> {
    if let Some(token) = args
        .first()
        .cloned()
        .or_else(|| env::var("YM_TOKEN").ok().filter(|t| !t.trim().is_empty()))
    {
        let (uid, login) = api::account(&token)?;
        save_token(&token)?;
        println!("Токен сохранён: {login} (uid {uid})");
        return Ok(());
    }
    // Без аргумента — вход через Яндекс OAuth (device flow): код вводится
    // на любом устройстве в браузере, токен сохраняется в token.txt.
    let device_id = oauth::random_device_id();
    let code = oauth::request_device_code(&device_id, oauth::DEVICE_NAME)?;
    println!("Откройте страницу: {}", code.verification_url);
    println!("И введите код: {}", code.user_code);
    println!("Жду подтверждения входа… (Ctrl+C — отмена)");
    let deadline = Instant::now() + Duration::from_secs(code.expires_in.clamp(30, 3600) as u64);
    let mut interval = Duration::from_secs(code.interval.clamp(1, 30) as u64);
    loop {
        if Instant::now() >= deadline {
            return Err("код истёк — запустите `ym_rs login` ещё раз".to_string());
        }
        std::thread::sleep(interval);
        match oauth::poll_token(&code.device_code)? {
            oauth::PollStatus::Token(tok) => {
                let (uid, login) = api::account(&tok.access_token)?;
                save_token(&tok.access_token)?;
                println!("Токен сохранён: {login} (uid {uid})");
                return Ok(());
            }
            oauth::PollStatus::Pending => {
                use std::io::Write;
                print!(".");
                let _ = std::io::stdout().flush();
            }
            oauth::PollStatus::SlowDown => {
                interval = (interval + Duration::from_secs(5)).min(Duration::from_secs(30));
            }
        }
    }
}

fn cmd_playlists(token: &str) -> Result<(), String> {
    let (uid, _) = api::account(token)?;
    let pls = api::playlists(token, &uid)?;
    println!("Плейлисты ({uid}):");
    for p in pls {
        println!("  {:>5}  {:<40} {} тр.", p.kind, p.title, p.count);
    }
    println!("Слушать: ym_rs playlist <kind>");
    Ok(())
}

fn cmd_playlist(token: &str, args: &[String]) -> Result<(), String> {
    let kind: u64 = args
        .first()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "использование: ym_rs playlist <kind> [номер_старта]".to_string())?;
    let start_idx: usize = args
        .get(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let play = args.len() >= 2;
    let (uid, _) = api::account(token)?;
    let tracks = api::playlist_tracks(token, &uid, kind)?;
    println!("Треков: {}", tracks.len());
    for (i, t) in tracks.iter().enumerate() {
        println!("{:>3}. {}", i + 1, t.label());
    }
    if play {
        for t in tracks.iter().skip(start_idx) {
            play_and_wait(token, t, 15 * 60)?;
        }
    }
    Ok(())
}

fn play_and_wait(token: &str, t: &api::Track, max_secs: u64) -> Result<(), String> {
    println!("\n▶ {} — {}", t.artist, t.title);
    start_track(token, t)?;
    wait_playing(max_secs);
    Ok(())
}

fn cmd_likes(token: &str, args: &[String]) -> Result<(), String> {
    let (uid, _) = api::account(token)?;
    let ids = api::liked_ids(token, &uid)?;
    println!("Лайков: {}", ids.len());
    let limit: usize = args
        .first()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let some: Vec<String> = ids.iter().take(limit).cloned().collect();
    let tracks = api::tracks_by_ids(token, &some)?;
    for (i, t) in tracks.iter().enumerate() {
        println!("{:>3}. {}", i + 1, t.label());
    }
    if args.iter().any(|s| s == "--play") {
        for t in &tracks {
            play_and_wait(token, t, 15 * 60)?;
        }
    }
    Ok(())
}

fn cmd_search(token: &str, args: &[String]) -> Result<(), String> {
    let q = args.join(" ");
    if q.is_empty() {
        return Err("использование: ym_rs search <запрос>".to_string());
    }
    let tracks = api::search(token, &q)?;
    for (i, t) in tracks.iter().enumerate() {
        println!("{:>3}. {}", i + 1, t.label());
    }
    Ok(())
}

fn cmd_play(token: &str, args: &[String]) -> Result<(), String> {
    let q = args.join(" ");
    if q.is_empty() {
        return Err("использование: ym_rs play <id|запрос>".to_string());
    }
    let track = if q.chars().all(|c| c.is_ascii_digit()) {
        let mut v = api::tracks_by_ids(token, &[q.clone()])?;
        v.pop().ok_or_else(|| "трек не найден".to_string())?
    } else {
        let mut res = api::search(token, &q)?;
        if res.is_empty() {
            return Err("ничего не найдено".to_string());
        }
        res.remove(0)
    };
    play_and_wait(token, &track, 15 * 60)
}

/// «Моя волна»: infinite radio. Uses fresh queueIds per batch and a persistent
/// "already offered" journal so the wave never repeats the same tracks.
fn cmd_wave(token: &str) -> Result<(), String> {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    if let Ok(text) = fs::read_to_string(wave_seen_file()) {
        if let Ok(arr) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(a) = arr.as_array() {
                for x in a {
                    if let Some(s) = x.as_str() {
                        seen.insert(s.to_string());
                    }
                }
            }
        }
    }
    let mut rounds = 0;
    loop {
        let mut fresh: Vec<api::Track> = Vec::new();
        for attempt in 0..8 {
            if fresh.len() >= 5 {
                break;
            }
            let qid = format!(
                "ymrs{}-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0),
                attempt
            );
            let batch = api::wave_tracks(token, &qid, None)?;
            for t in batch.tracks {
                if seen.insert(t.id.clone()) {
                    fresh.push(t);
                }
            }
        }
        if fresh.is_empty() {
            rounds += 1;
            if rounds > 3 {
                // Journal exhausted the rotor supply: start over.
                seen.clear();
                rounds = 0;
            }
            continue;
        }
        let ids: Vec<String> = seen.iter().cloned().collect();
        if let Ok(s) = serde_json::to_string(&ids) {
            let _ = fs::write(wave_seen_file(), s);
        }
        for t in &fresh {
            // stop between tracks if the user hits Ctrl+C — play_and_wait returns after the track
            play_and_wait(token, t, 15 * 60)?;
        }
    }
}

/// Громкость: без аргумента — показать, с аргументом 0..100 — установить и сохранить.
fn cmd_volume(args: &[String]) -> Result<(), String> {
    match args.first() {
        None => {
            let v = load_volume();
            mci::set_volume(v);
            println!("Громкость: {v}%");
        }
        Some(a) => {
            let v: u16 = a
                .parse()
                .map_err(|_| "использование: ym_rs volume <0..100>".to_string())?;
            if v > 100 {
                return Err("громкость в диапазоне 0..100".to_string());
            }
            let v = save_volume(v);
            mci::set_volume(v);
            println!("Громкость: {v}% (сохранено)");
        }
    }
    Ok(())
}

/// Поставить/снять лайк у трека по id или по поисковому запросу.
fn cmd_like(token: &str, args: &[String]) -> Result<(), String> {
    let q = args.join(" ");
    if q.is_empty() {
        return Err("использование: ym_rs like <id|запрос>".to_string());
    }
    let (uid, _) = api::account(token)?;
    let track = if q.chars().all(|c| c.is_ascii_digit()) {
        let mut v = api::tracks_by_ids(token, &[q.clone()])?;
        v.pop().ok_or_else(|| "трек не найден".to_string())?
    } else {
        let mut res = api::search(token, &q)?;
        if res.is_empty() {
            return Err("ничего не найдено".to_string());
        }
        res.remove(0)
    };
    api::like_track(token, &uid, &track.id)?;
    println!("♥ В лайках: {} — {}", track.artist, track.title);
    Ok(())
}

/// Убрать лайк у трека по id или по поисковому запросу.
fn cmd_unlike(token: &str, args: &[String]) -> Result<(), String> {
    let q = args.join(" ");
    if q.is_empty() {
        return Err("использование: ym_rs unlike <id|запрос>".to_string());
    }
    let (uid, _) = api::account(token)?;
    let track = if q.chars().all(|c| c.is_ascii_digit()) {
        let mut v = api::tracks_by_ids(token, &[q.clone()])?;
        v.pop().ok_or_else(|| "трек не найден".to_string())?
    } else {
        let mut res = api::search(token, &q)?;
        if res.is_empty() {
            return Err("ничего не найдено".to_string());
        }
        res.remove(0)
    };
    api::unlike_track(token, &uid, &track.id)?;
    println!("Убрано из лайков: {} — {}", track.artist, track.title);
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("");
    let rest: Vec<String> = args.iter().skip(1).cloned().collect();

    // CLI по умолчанию работает с профилем Яндекс: переносим старые файлы
    // из корня конфига в profiles/yandex, если GUI ещё не запускался.
    ym_rs::migrate_profiles();

    // применяем сохранённую громкость
    mci::set_volume(load_volume());

    let result = match cmd {
        "" | "help" | "--help" | "-h" => {
            println!(
                "ym_rs — лёгкий клиент Яндекс Музыки\n\
                 \n\
                 Команды:\n\
                 \x20 login [token]          вход через Яндекс (без аргумента — код в браузере)\n\
                 \x20 playlists              список твоих плейлистов\n\
                 \x20 playlist <kind> [N]    треки плейлиста; с N — играть с номера N (с 0)\n\
                 \x20 likes [N] [--play]     последние N лайков (по умолчанию 20)\n\
                 \x20 like <id|запрос>       поставить лайк треку\n\
                 \x20 unlike <id|запрос>     убрать лайк у трека\n\
                 \x20 search <запрос>        поиск треков\n\
                 \x20 play <id|запрос>       играть трек по id или по поиску\n\
                 \x20 wave                   «Моя волна» — бесконечное радио (Ctrl+C — стоп)\n\
                 \x20 volume [0..100]        громкость (сохраняется в конфиг)\n\
                 \x20 gui                    окно (можно и без консоли: ym_rs_gui.exe)\n"
            );
            Ok(())
        }
        "login" => cmd_login(&rest),
        "playlists" => load_token().and_then(|t| cmd_playlists(&t)),
        "playlist" => load_token().and_then(|t| cmd_playlist(&t, &rest)),
        "likes" => load_token().and_then(|t| cmd_likes(&t, &rest)),
        "like" => load_token().and_then(|t| cmd_like(&t, &rest)),
        "unlike" => load_token().and_then(|t| cmd_unlike(&t, &rest)),
        "search" => load_token().and_then(|t| cmd_search(&t, &rest)),
        "play" => load_token().and_then(|t| cmd_play(&t, &rest)),
        "wave" => load_token().and_then(|t| cmd_wave(&t)),
        "volume" => cmd_volume(&rest),
        "gui" => {
            if ym_rs::updater::resume_pending_at_start() {
                Ok(())
            } else {
                ym_rs::ui::run(&load_token().unwrap_or_default())
            }
        }
        other => Err(format!("неизвестная команда: {other}")),
    };

    if let Err(e) = result {
        eprintln!("ошибка: {e}");
        std::process::exit(1);
    }
}
