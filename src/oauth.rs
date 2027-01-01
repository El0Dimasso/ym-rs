//! Yandex OAuth device flow: sign in on any PC without typing a password
//! into the app (the user confirms the code in a browser on a phone or PC).
//!
//! The client id/secret are the public ones of the official Android
//! Yandex Music app (same flow as MarshalX/yandex-music-api).

use crate::winhttp;
use serde_json::Value;

pub const OAUTH_BASE: &str = "https://oauth.yandex.ru";
pub const CLIENT_ID: &str = "23cabbbdc6cd418abb4b39c32c41195d";
pub const CLIENT_SECRET: &str = "53bc75238f0c4d08a118e51fe9203300";
pub const DEVICE_NAME: &str = "YandexMusic(Rust)";
/// Shown when the server does not send `verification_url`.
pub const FALLBACK_URL: &str = "https://ya.ru/device";

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OAuthToken {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
}

/// Percent-encoding for `application/x-www-form-urlencoded` values.
pub fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        let ok = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~');
        if ok {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// 10 random lowercase alphanumeric characters as Yandex expects for `device_id`.
pub fn random_device_id() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x1234_5678_9abc_def0);
    let mut x = now ^ ((std::process::id() as u64) << 32) ^ 0x9E37_79B9_7F4A_7C15;
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut s = String::with_capacity(10);
    for _ in 0..10 {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        let v = x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32;
        s.push(ALPHABET[(v as usize) % ALPHABET.len()] as char);
    }
    s
}

fn json_error_text(status: u32, text: &str) -> String {
    if let Ok(j) = serde_json::from_str::<Value>(text) {
        let err = j.get("error").and_then(|v| v.as_str()).unwrap_or("");
        let desc = j
            .get("error_description")
            .and_then(|v| v.as_str())
            .or_else(|| j.get("message").and_then(|v| v.as_str()))
            .unwrap_or("");
        let detail = match (err.is_empty(), desc.is_empty()) {
            (false, false) => format!("{err}: {desc}"),
            (false, true) => err.to_string(),
            (true, false) => desc.to_string(),
            (true, true) => String::new(),
        };
        if !detail.is_empty() {
            return format!("Яндекс OAuth (HTTP {status}): {detail}");
        }
    }
    let snippet: String = text.chars().take(160).collect();
    format!("Яндекс OAuth (HTTP {status}): {snippet}")
}

/// Parses the JSON answer of `POST /device/code`.
pub fn parse_device_code(status: u32, text: &str) -> Result<DeviceCode, String> {
    if status != 200 {
        return Err(json_error_text(status, text));
    }
    let j: Value = serde_json::from_str(text).map_err(|e| format!("Яндекс OAuth: неожиданный ответ ({e})"))?;
    let device_code = j.get("device_code").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let user_code = j.get("user_code").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if device_code.is_empty() || user_code.is_empty() {
        return Err("Яндекс OAuth: сервер не выдал код устройства".to_string());
    }
    let verification_url = j
        .get("verification_url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(FALLBACK_URL)
        .to_string();
    Ok(DeviceCode {
        device_code,
        user_code,
        verification_url,
        expires_in: j.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(300),
        interval: j.get("interval").and_then(|v| v.as_u64()).unwrap_or(5),
    })
}

/// Result of one `POST /token` poll.
#[derive(Clone, Debug, PartialEq)]
pub enum PollStatus {
    /// The user has not confirmed the code yet.
    Pending,
    /// Polling is too frequent: the caller must increase the interval by 5 s.
    SlowDown,
    /// The flow is complete.
    Token(OAuthToken),
}

/// Parses one `POST /token` answer; `Err` is a final failure with a Russian
/// message. `user_code` is never modified here — the display layer must show
/// it exactly as the server sent it (Yandex sends it in lowercase).
pub fn parse_poll_response(status: u32, text: &str) -> Result<PollStatus, String> {
    let j: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => {
            if status == 200 {
                return Err("Яндекс OAuth: пустой ответ токена".to_string());
            }
            return Err(json_error_text(status, text));
        }
    };
    if status == 200 {
        let access_token = j.get("access_token").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if access_token.is_empty() {
            return Err("Яндекс OAuth: в ответе нет токена".to_string());
        }
        return Ok(PollStatus::Token(OAuthToken {
            access_token,
            refresh_token: j.get("refresh_token").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            expires_in: j.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(0),
        }));
    }
    let err = j.get("error").and_then(|v| v.as_str()).unwrap_or("");
    match err {
        "authorization_pending" => Ok(PollStatus::Pending),
        "slow_down" => Ok(PollStatus::SlowDown),
        "expired_token" => Err("Код истёк — нажмите «Войти» ещё раз".to_string()),
        "access_denied" => Err("Вход отменён в браузере".to_string()),
        "" => Err(json_error_text(status, text)),
        other => Err(format!("Яндекс отклонил вход: {other}")),
    }
}

/// Step 1: ask Yandex for a device code and the short user code to show.
pub fn request_device_code(device_id: &str, device_name: &str) -> Result<DeviceCode, String> {
    let body = format!(
        "client_id={}&device_id={}&device_name={}",
        form_encode(CLIENT_ID),
        form_encode(device_id),
        form_encode(device_name)
    );
    let headers = [("Content-Type", "application/x-www-form-urlencoded")];
    let resp = winhttp::post(&format!("{OAUTH_BASE}/device/code"), &headers, &body, 15000)
        .map_err(|e| format!("Нет связи с Яндекс OAuth: {e}"))?;
    parse_device_code(resp.status, &String::from_utf8_lossy(&resp.body))
}

/// Step 2 (one poll): exchange the device code for a token.
pub fn poll_token(device_code: &str) -> Result<PollStatus, String> {
    let body = format!(
        "grant_type=device_code&code={}&client_id={}&client_secret={}",
        form_encode(device_code),
        form_encode(CLIENT_ID),
        form_encode(CLIENT_SECRET)
    );
    let headers = [("Content-Type", "application/x-www-form-urlencoded")];
    let resp = winhttp::post(&format!("{OAUTH_BASE}/token"), &headers, &body, 15000)
        .map_err(|e| format!("Нет связи с Яндекс OAuth: {e}"))?;
    parse_poll_response(resp.status, &String::from_utf8_lossy(&resp.body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_encode_escapes_reserved_chars() {
        assert_eq!(form_encode("abc-1_2.3~"), "abc-1_2.3~");
        assert_eq!(form_encode("a b&c=d/е"), "a%20b%26c%3Dd%2F%D0%B5");
    }

    #[test]
    fn random_device_id_is_ten_lowercase_alnum() {
        let a = random_device_id();
        let b = random_device_id();
        assert_eq!(a.len(), 10);
        assert!(a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
        assert_ne!(a, b);
    }

    #[test]
    fn parse_device_code_reads_fields_and_fallback_url() {
        let body = r#"{"device_code":"dc","user_code":"abcd1234","expires_in":300,"interval":5,"verification_url":"https://ya.ru/device"}"#;
        let dc = parse_device_code(200, body).unwrap();
        assert_eq!(dc.device_code, "dc");
        assert_eq!(dc.user_code, "abcd1234");
        assert_eq!(dc.verification_url, "https://ya.ru/device");
        assert_eq!((dc.expires_in, dc.interval), (300, 5));
        let dc2 = parse_device_code(200, r#"{"device_code":"dc","user_code":"u"}"#).unwrap();
        assert_eq!(dc2.verification_url, FALLBACK_URL);
        assert!(parse_device_code(400, r#"{"error":"invalid_client","error_description":"Client not found"}"#)
            .unwrap_err()
            .contains("Client not found"));
        assert!(parse_device_code(200, r#"{"user_code":"u"}"#).is_err());
    }

    #[test]
    fn parse_poll_response_handles_pending_success_and_errors() {
        assert_eq!(parse_poll_response(400, r#"{"error":"authorization_pending"}"#).unwrap(), PollStatus::Pending);
        assert_eq!(parse_poll_response(400, r#"{"error":"slow_down"}"#).unwrap(), PollStatus::SlowDown);
        let PollStatus::Token(tok) =
            parse_poll_response(200, r#"{"access_token":"tok","refresh_token":"r","expires_in":100}"#).unwrap()
        else {
            panic!("expected token");
        };
        assert_eq!(tok.access_token, "tok");
        assert_eq!(tok.refresh_token, "r");
        assert_eq!(tok.expires_in, 100);
        assert!(parse_poll_response(400, r#"{"error":"expired_token"}"#).unwrap_err().contains("истёк"));
        assert!(parse_poll_response(400, r#"{"error":"access_denied"}"#).unwrap_err().contains("отменён"));
        assert!(parse_poll_response(400, r#"{"error":"invalid_client"}"#).unwrap_err().contains("отклонил"));
        assert!(parse_poll_response(200, "not json").is_err());
    }

    #[test]
    fn user_code_is_kept_verbatim() {
        // Yandex returns the user code in lowercase; it must reach the UI
        // unchanged, otherwise the confirmation page rejects it.
        let body = r#"{"device_code":"dc","user_code":"qnaqy2og","expires_in":300,"interval":5,"verification_url":"https://ya.ru/device"}"#;
        let dc = parse_device_code(200, body).unwrap();
        assert_eq!(dc.user_code, "qnaqy2og");
    }

    /// Live check of the OAuth endpoint (run manually: `cargo test oauth -- --ignored`).
    #[test]
    #[ignore]
    fn live_device_code_request() {
        let dc = request_device_code(&random_device_id(), DEVICE_NAME).unwrap();
        assert!(!dc.device_code.is_empty());
        assert!(!dc.user_code.is_empty());
        assert!(dc.interval >= 1);
        // The code is not confirmed → the first poll must report "pending".
        assert_eq!(poll_token(&dc.device_code).unwrap(), PollStatus::Pending);
    }
}
