use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// The single-instance mutex is process-wide, so the tests must not overlap.
static SERIAL: Mutex<()> = Mutex::new(());

fn profile(name: &str) -> (PathBuf, PathBuf) {
    let d = std::env::temp_dir().join(format!("ymrs-snap-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let (r, l) = (d.join("roaming"), d.join("local"));
    std::fs::create_dir_all(r.join("ym-rs")).unwrap();
    std::fs::create_dir_all(l.join("ym-rs")).unwrap();
    (r, l)
}

fn track_json(id: &str, title: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "title": title,
        "artist": "Исполнитель",
        "album": "Альбом",
        "duration_ms": 180000,
        "album_id": "",
        "artist_id": "",
        "cover_uri": "",
        "lyrics_available": false
    })
}

fn base_snapshot() -> serde_json::Value {
    serde_json::json!({
        "v": 1,
        "account": {"uid": "1001", "login": "me"},
        "playlists": [{"uid": "1001", "kind": 1002, "title": "Спящая Мита", "count": 2, "cover_uri": "", "owner_login": "me"}],
        "liked_count": 2,
        "last_view": {"type": "home"},
        "window": {"x": 50, "y": 50, "w": 1000, "h": 700, "maximized": false}
    })
}

fn write_json(path: &Path, v: &serde_json::Value) {
    std::fs::write(path, serde_json::to_string(v).unwrap()).unwrap();
}

fn gui(r: &Path, l: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ym_rs_gui"));
    c.env("APPDATA", r)
        .env("LOCALAPPDATA", l)
        .env("YM_TOKEN", "dummy")
        .env("YM_RS_MUTEX", "Local\\ym-rs-test-snapshots")
        .env("YM_RS_OFFLINE", "1");
    c
}

fn run_state(r: &Path, l: &Path, view_args: &[&str], tag: &str) -> serde_json::Value {
    let state = r.join(format!("state-{tag}.json"));
    let mut c = gui(r, l);
    c.args(view_args);
    c.args(["--exit-after-ms", "900", "--dump-state", state.to_str().unwrap()]);
    let out = c.output().unwrap();
    assert!(out.status.success(), "gui failed: {out:?}");
    serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap()
}

#[test]
fn home_view_loads_playlists_from_snapshot() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = profile("home");
    write_json(&l.join("ym-rs").join("ui_snapshot.json"), &base_snapshot());
    let st = run_state(&r, &l, &["--view", "home"], "home");
    assert_eq!(st["view"], "home");
    assert_eq!(st["playlists"], 1);
    assert_eq!(st["tracks"], 0);
}

#[test]
fn liked_view_restores_tracks_from_likes_cache() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = profile("liked");
    write_json(&l.join("ym-rs").join("ui_snapshot.json"), &base_snapshot());
    let liked = serde_json::json!([track_json("t1", "Первый"), track_json("t2", "Второй")]);
    write_json(&r.join("ym-rs").join("liked_tracks.json"), &liked);
    let st = run_state(&r, &l, &["--view", "liked"], "liked");
    assert_eq!(st["view"], "liked");
    assert_eq!(st["tracks"], 2);
}

#[test]
fn playlist_view_offline_without_snapshot_tracks_is_empty() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = profile("playlist-offline");
    write_json(&l.join("ym-rs").join("ui_snapshot.json"), &base_snapshot());
    let st = run_state(&r, &l, &["--view", "playlist:1001:1002"], "pl");
    assert_eq!(st["view"], "playlist");
    assert_eq!(st["tracks"], 0);
    assert_eq!(st["offline"], true);
}

#[test]
fn last_view_playlist_restores_last_tracks() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = profile("restore-playlist");
    let mut snap = base_snapshot();
    snap["last_view"] = serde_json::json!({"type": "playlist", "uid": "1001", "kind": 1002, "scroll": 0});
    snap["last_tracks"] = serde_json::json!({
        "uid": "1001",
        "kind": 1002,
        "tracks": [track_json("t1", "Первый"), track_json("t2", "Второй")]
    });
    write_json(&l.join("ym-rs").join("ui_snapshot.json"), &snap);
    let st = run_state(&r, &l, &[], "restore");
    assert_eq!(st["view"], "playlist");
    assert_eq!(st["tracks"], 2);
}

#[test]
fn queue_panel_opens_with_snapshot() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = profile("queue-open");
    write_json(&l.join("ym-rs").join("ui_snapshot.json"), &base_snapshot());
    let liked = serde_json::json!([track_json("t1", "Первый"), track_json("t2", "Второй")]);
    write_json(&r.join("ym-rs").join("liked_tracks.json"), &liked);
    let st = run_state(&r, &l, &["--view", "liked", "--queue"], "queue");
    assert_eq!(st["queue_open"], true);
}

#[test]
fn offline_mode_sets_offline_flag() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = profile("offline-flag");
    let exit = r.join("state-offline-flag.json");
    let out = gui(&r, &l)
        .args(["--exit-after-ms", "1200", "--dump-state", exit.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "gui failed: {out:?}");
    let st: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&exit).unwrap()).unwrap();
    assert_eq!(st["offline"], true);
}
