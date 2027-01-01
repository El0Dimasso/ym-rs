//! State and background worker for the in-window Yandex sign-in
//! (OAuth device flow, see `crate::oauth`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::oauth;

use super::{post_event, UiEvent};

pub const EXPIRED_MSG: &str = "Код истёк — нажмите «Попробовать снова»";

#[derive(Clone, Debug, PartialEq)]
pub struct LoginSuccess {
    pub token: String,
    pub uid: String,
    pub login: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LoginPhase {
    /// Offer the sign-in button.
    Idle,
    /// Asking Yandex for a device code.
    Requesting,
    /// Code is shown; waiting for the confirmation in the browser.
    Waiting { code: oauth::DeviceCode, expires_at: Instant },
    /// Final failure with a human-readable message.
    Error(String),
}

#[derive(Clone, Debug)]
pub struct LoginState {
    /// `true` when an existing signed-in account is being replaced
    /// (there is something to cancel back to).
    pub switching: bool,
    pub phase: LoginPhase,
    /// When the current request/attempt started (for the spinner).
    pub started_at: Instant,
    /// Brief «Код скопирован ✓» confirmation.
    pub copied_until: Option<Instant>,
    /// Shown when the browser could not be launched and the URL was copied.
    pub link_copied_until: Option<Instant>,
}

impl LoginState {
    pub fn new(switching: bool) -> Self {
        Self {
            switching,
            phase: LoginPhase::Idle,
            started_at: Instant::now(),
            copied_until: None,
            link_copied_until: None,
        }
    }

    pub fn begin_request(&mut self) {
        self.phase = LoginPhase::Requesting;
        self.started_at = Instant::now();
    }

    pub fn fail(&mut self, msg: String) {
        self.phase = LoginPhase::Error(msg);
        self.started_at = Instant::now();
    }

    /// Clamps the server lifetime so a bogus value cannot make us wait forever.
    pub fn accept_code(&mut self, code: oauth::DeviceCode) {
        let secs = code.expires_in.clamp(30, 3600);
        self.phase = LoginPhase::Waiting {
            expires_at: Instant::now() + Duration::from_secs(secs),
            code,
        };
        self.started_at = Instant::now();
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.phase, LoginPhase::Requesting | LoginPhase::Waiting { .. })
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        matches!(&self.phase, LoginPhase::Waiting { expires_at, .. } if now >= *expires_at)
    }

    pub fn mark_expired(&mut self) {
        if matches!(self.phase, LoginPhase::Waiting { .. }) {
            self.phase = LoginPhase::Error(EXPIRED_MSG.to_string());
        }
    }

    /// (device code, whole seconds left) while waiting for the browser.
    pub fn waiting(&self, now: Instant) -> Option<(&oauth::DeviceCode, u64)> {
        match &self.phase {
            LoginPhase::Waiting { code, expires_at } => {
                let left = expires_at.saturating_duration_since(now).as_secs();
                Some((code, left))
            }
            _ => None,
        }
    }

    pub fn copied_recently(&self, now: Instant) -> bool {
        self.copied_until.map(|t| now < t).unwrap_or(false)
    }

    pub fn link_copied_recently(&self, now: Instant) -> bool {
        self.link_copied_until.map(|t| now < t).unwrap_or(false)
    }
}

/// Runs the device flow on a background thread. Progress is reported to the
/// UI thread only through `UiEvent::LoginCode` / `UiEvent::LoginDone` tagged
/// with `gen` so stale attempts are ignored.
pub fn spawn_login(gen: u64, cancelled: Arc<AtomicBool>) {
    let _ = thread::Builder::new()
        .name("ym-login".into())
        .spawn(move || {
            let device_id = oauth::random_device_id();
            let code = match oauth::request_device_code(&device_id, oauth::DEVICE_NAME) {
                Ok(c) => c,
                Err(e) => {
                    if !cancelled.load(Ordering::SeqCst) {
                        post_event(UiEvent::LoginCode { gen, result: Err(e) });
                    }
                    return;
                }
            };
            if cancelled.load(Ordering::SeqCst) {
                return;
            }
            post_event(UiEvent::LoginCode { gen, result: Ok(code.clone()) });

            let mut interval = code.interval.max(1);
            let lifetime = if code.expires_in == 0 { 300 } else { code.expires_in };
            let deadline = Instant::now() + Duration::from_secs(lifetime);
            loop {
                // Sleep in short slices so cancellation is noticed quickly.
                let mut left = Duration::from_secs(interval);
                while !left.is_zero() {
                    if cancelled.load(Ordering::SeqCst) {
                        return;
                    }
                    let step = left.min(Duration::from_millis(200));
                    thread::sleep(step);
                    left = left.saturating_sub(step);
                }
                if cancelled.load(Ordering::SeqCst) {
                    return;
                }
                if Instant::now() >= deadline {
                    post_event(UiEvent::LoginDone { gen, result: Err(EXPIRED_MSG.to_string()) });
                    return;
                }
                match oauth::poll_token(&code.device_code) {
                    Ok(oauth::PollStatus::Token(tok)) => {
                        if cancelled.load(Ordering::SeqCst) {
                            return;
                        }
                        let result = match crate::api::account(&tok.access_token) {
                            Ok((uid, login)) if !uid.trim().is_empty() => Ok(LoginSuccess {
                                token: tok.access_token,
                                uid,
                                login,
                            }),
                            Ok(_) => Err("Вход выполнен, но Яндекс не вернул профиль".to_string()),
                            Err(e) => Err(format!("Вход выполнен, но профиль не загрузился: {e}")),
                        };
                        post_event(UiEvent::LoginDone { gen, result });
                        return;
                    }
                    Ok(oauth::PollStatus::Pending) => continue,
                    Ok(oauth::PollStatus::SlowDown) => {
                        // OAuth spec: on `slow_down` add 5 seconds to the interval.
                        interval = (interval + 5).min(30);
                        continue;
                    }
                    Err(e) => {
                        post_event(UiEvent::LoginDone { gen, result: Err(e) });
                        return;
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(expires_in: u64) -> oauth::DeviceCode {
        oauth::DeviceCode {
            device_code: "dc".into(),
            user_code: "ABCD1234".into(),
            verification_url: "https://ya.ru/device".into(),
            expires_in,
            interval: 5,
        }
    }

    #[test]
    fn state_machine_transitions() {
        let mut s = LoginState::new(true);
        assert!(s.switching);
        assert_eq!(s.phase, LoginPhase::Idle);
        assert!(!s.is_busy());
        assert!(s.waiting(Instant::now()).is_none());

        s.begin_request();
        assert!(s.is_busy());
        assert!(matches!(s.phase, LoginPhase::Requesting));

        s.accept_code(code(300));
        assert!(s.is_busy());
        let now = Instant::now();
        let (c, left) = s.waiting(now).unwrap();
        assert_eq!(c.user_code, "ABCD1234");
        assert!((299..=300).contains(&left), "left={left}");
        assert!(!s.is_expired(now));

        s.fail("boom".into());
        assert!(!s.is_busy());
        assert_eq!(s.phase, LoginPhase::Error("boom".into()));
        // Fail state is not treated as an expiring code.
        s.mark_expired();
        assert!(matches!(s.phase, LoginPhase::Error(_)));
    }

    #[test]
    fn expiry_clamps_and_marks_waiting_expired() {
        let mut s = LoginState::new(false);
        s.accept_code(code(1));
        // Lifetime is clamped up to 30 seconds, so a 1s value is not instant.
        assert!(!s.is_expired(Instant::now()));
        assert!(s.waiting(Instant::now()).unwrap().1 <= 30);
        s.phase = LoginPhase::Waiting {
            code: code(300),
            expires_at: Instant::now() - Duration::from_secs(1),
        };
        assert!(s.is_expired(Instant::now()));
        s.mark_expired();
        assert_eq!(s.phase, LoginPhase::Error(EXPIRED_MSG.to_string()));
    }

    #[test]
    fn copied_flag_is_brief() {
        let mut s = LoginState::new(false);
        let now = Instant::now();
        assert!(!s.copied_recently(now));
        s.copied_until = Some(now + Duration::from_millis(150));
        assert!(s.copied_recently(now));
        assert!(!s.copied_recently(now + Duration::from_secs(1)));
    }
}
