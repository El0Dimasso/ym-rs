//! Offline end-to-end checks: snapshot restore, likes cache, wave and exit save.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// The single-instance mutex is process-wide, so the tests must not overlap.
static SERIAL: Mutex<()> = Mutex::new(());

fn profile(name: &str) -> (PathBuf, PathBuf) {
    let d = std::env::temp_dir().join(format!("ymrs-offline-{}-{name}", std::process::id()));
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

fn playlist_json(uid: &str, kind: u64, title: &str, count: u64) -> serde_json::Value {
    serde_json::json!({
        "uid": uid,
        "kind": kind,
        "title": title,
        "count": count,
        "cover_uri": "",
        "owner_login": "me"
    })
}

/// Profile fixture: two playlists, three cached likes, last view = playlist
/// 1001/1002 with scroll 30 and two remembered tracks.
fn seeded_profile(name: &str) -> (PathBuf, PathBuf) {
    let (r, l) = profile(name);
    let snap = serde_json::json!({
        "v": 1,
        "account": {"uid": "1001", "login": "me"},
        "playlists": [
            playlist_json("1001", 1002, "Спящая Мета", 2),
            playlist_json("1001", 1003, "Второй плейлист", 0)
        ],
        "liked_count": 3,
        "last_view": {"type": "playlist", "uid": "1001", "kind": 1002, "scroll": 30},
        "last_tracks": {
            "uid": "1001",
            "kind": 1002,
            "tracks": [track_json("p1", "Первый"), track_json("p2", "Второй")]
        },
        "window": {"x": 50, "y": 50, "w": 1000, "h": 700, "maximized": false}
    });
    write_json(&l.join("ym-rs").join("ui_snapshot.json"), &snap);
    let liked = serde_json::json!([
        track_json("l1", "Лайк 1"),
        track_json("l2", "Лайк 2"),
        track_json("l3", "Лайк 3")
    ]);
    write_json(&r.join("ym-rs").join("liked_tracks.json"), &liked);
    (r, l)
}

fn write_json(path: &Path, v: &serde_json::Value) {
    std::fs::write(path, serde_json::to_string(v).unwrap()).unwrap();
}

fn gui(r: &Path, l: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ym_rs_gui"));
    c.env("APPDATA", r)
        .env("LOCALAPPDATA", l)
        .env("YM_TOKEN", "dummy")
        .env("YM_RS_MUTEX", "Local\\ym-rs-test-offline")
        .env("YM_RS_OFFLINE", "1");
    c
}

#[test]
fn offline_restores_playlist_last_view() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = seeded_profile("playlist");
    let state = r.join("state.json");
    let out = gui(&r, &l)
        .args(["--exit-after-ms", "1100", "--dump-state", state.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "gui failed: {out:?}");
    let st: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(st["view"], "playlist");
    assert_eq!(st["tracks"], 2);
    assert_eq!(st["playlists"], 2);
    assert_eq!(st["offline"], true);
}

#[test]
fn offline_restores_liked_view_from_cache() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = seeded_profile("liked");
    let state = r.join("state.json");
    let out = gui(&r, &l)
        .args(["--view", "liked", "--exit-after-ms", "1100", "--dump-state", state.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "gui failed: {out:?}");
    let st: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(st["view"], "liked");
    assert_eq!(st["tracks"], 3);
    assert_eq!(st["offline"], true);
}

#[test]
fn exit_saves_snapshot_for_next_start() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = seeded_profile("exit-save");
    let out = gui(&r, &l)
        .args(["--view", "liked", "--exit-after-ms", "1000"])
        .output()
        .unwrap();
    assert!(out.status.success(), "gui failed: {out:?}");
    let raw = std::fs::read_to_string(l.join("ym-rs").join("ui_snapshot.json")).unwrap();
    let snap: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(snap["last_view"]["type"], "liked");
    assert_eq!(snap["liked_count"], 3);
    assert_eq!(snap["playlists"].as_array().map(|a| a.len()), Some(2));
    assert_eq!(snap["v"], 1);
}
