use std::process::Command;
use std::sync::Mutex;

/// The single-instance mutex is process-wide, so the two tests must not overlap.
static SERIAL: Mutex<()> = Mutex::new(());

fn profile(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let d = std::env::temp_dir().join(format!("ymrs-it-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let (r, l) = (d.join("roaming"), d.join("local"));
    std::fs::create_dir_all(&r).unwrap();
    std::fs::create_dir_all(&l).unwrap();
    (r, l)
}

fn gui(r: &std::path::Path, l: &std::path::Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ym_rs_gui"));
    c.env("APPDATA", r)
        .env("LOCALAPPDATA", l)
        .env("YM_TOKEN", "dummy")
        .env("YM_RS_MUTEX", "Local\\ym-rs-test-startup")
        .env("YM_RS_OFFLINE", "1");
    c
}

#[test]
fn fresh_profile_starts_with_empty_state() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = profile("fresh");
    let state = r.join("state.json");
    let out = gui(&r, &l)
        .args(["--exit-after-ms", "900", "--dump-state", state.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success());
    let log = std::fs::read_to_string(l.join("ym-rs").join("startup.log")).unwrap();
    for ev in ["start", "snapshot_loaded", "window_created", "first_paint"] {
        assert!(log.contains(ev), "нет {ev}:\n{log}");
    }
    let st: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(st["view"], "home");
    assert_eq!(st["playlists"], 0);
    assert_eq!(st["tracks"], 0);
    assert!(st["first_paint_ms"].is_number());
}

#[test]
fn second_instance_exits_and_signals_first() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, l) = profile("single");
    let s1 = r.join("s1.json");
    let mut first = gui(&r, &l)
        .args(["--exit-after-ms", "2500", "--dump-state", s1.to_str().unwrap()])
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700));
    let s2 = r.join("s2.json");
    let second = gui(&r, &l)
        .args(["--exit-after-ms", "3000", "--dump-state", s2.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(second.status.success());
    assert!(!s2.exists(), "второй экземпляр не должен открывать своё окно");
    assert!(first.wait().unwrap().success());
    assert!(s1.exists());
}
