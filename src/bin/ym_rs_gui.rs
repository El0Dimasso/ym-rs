//! Console-free GUI build: `ym_rs_gui.exe`.
//!
//! Built as a Windows-subsystem binary, so launching it opens only the music
//! window — no cmd console behind it. Errors go to a message box instead of stderr.

#![windows_subsystem = "windows"]

use std::ffi::c_void;

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: *mut c_void, text: *const u16, caption: *const u16, utype: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn fail(msg: &str) {
    let text = wide(msg);
    let caption = wide("YandexMusic(Rust)");
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            0x0000_0010, // MB_ICONERROR
        );
    }
}

fn main() {
    // Self-updater: if a verified update is waiting, swap the exe, start the
    // new version and exit the old process before any window is created.
    if ym_rs::updater::resume_pending_at_start() {
        std::process::exit(0);
    }
    // No saved token is not an error: the window opens with the Yandex
    // sign-in overlay (OAuth device flow) and saves the token after login.
    let token = ym_rs::load_token().unwrap_or_default();
    ym_rs::mci::set_volume(ym_rs::load_volume());
    if let Err(e) = ym_rs::gui::run(&token) {
        fail(&e);
        std::process::exit(1);
    }
}
