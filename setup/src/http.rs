//! Минимальный HTTPS-клиент установщика на WinHTTP (без внешних крейтов).

use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::ptr;

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access_type: u32,
        proxy: *const u16,
        bypass: *const u16,
        flags: u32,
    ) -> *mut c_void;
    fn WinHttpConnect(session: *mut c_void, host: *const u16, port: u16, reserved: u32) -> *mut c_void;
    fn WinHttpOpenRequest(
        connect: *mut c_void,
        verb: *const u16,
        path: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept: *const *const u16,
        flags: u32,
    ) -> *mut c_void;
    fn WinHttpSendRequest(
        req: *mut c_void,
        headers: *const u16,
        headers_len: i32,
        optional: *const c_void,
        optional_len: u32,
        total_len: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(req: *mut c_void, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        req: *mut c_void,
        info_level: u32,
        name: *const u16,
        buffer: *mut c_void,
        buffer_len: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpReadData(req: *mut c_void, buffer: *mut c_void, to_read: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(h: *mut c_void) -> i32;
    fn WinHttpSetTimeouts(h: *mut c_void, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
}

const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
const WINHTTP_QUERY_LOCATION: u32 = 33;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn last_err() -> u32 {
    unsafe { GetLastError() }
}

struct Handles {
    session: *mut c_void,
    connect: *mut c_void,
    req: *mut c_void,
}

impl Drop for Handles {
    fn drop(&mut self) {
        unsafe {
            if !self.req.is_null() {
                WinHttpCloseHandle(self.req);
            }
            if !self.connect.is_null() {
                WinHttpCloseHandle(self.connect);
            }
            if !self.session.is_null() {
                WinHttpCloseHandle(self.session);
            }
        }
    }
}

fn split_url(url: &str) -> Result<(String, String, u16, String, bool), String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("Некорректный URL: {url}"))?;
    let scheme = scheme.to_ascii_lowercase();
    let secure = match scheme.as_str() {
        "https" => true,
        "http" => false,
        _ => return Err(format!("Неподдерживаемая схема URL: {scheme}")),
    };
    let (hostport, mut path) = match rest.find(|c| c == '/' || c == '?' || c == '#') {
        Some(i) => {
            let tail = rest[i..].split('#').next().unwrap_or("/");
            let p = if tail.starts_with('/') {
                tail.to_string()
            } else {
                format!("/{tail}")
            };
            (&rest[..i], p)
        }
        None => (rest, "/".to_string()),
    };
    if path.is_empty() {
        path = "/".into();
    }
    let (host, port) = match hostport.rfind(':') {
        Some(i) => {
            let p = hostport[i + 1..]
                .parse::<u16>()
                .map_err(|_| format!("Некорректный порт в URL: {url}"))?;
            (&hostport[..i], p)
        }
        None => (hostport, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err(format!("В URL не указан хост: {url}"));
    }
    Ok((scheme, host.to_string(), port, path, secure))
}

fn query_number(req: *mut c_void, level: u32) -> Option<u32> {
    let mut value: u32 = 0;
    let mut len: u32 = 4;
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            level | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            &mut value as *mut u32 as *mut c_void,
            &mut len,
            ptr::null_mut(),
        )
    };
    if ok != 0 {
        Some(value)
    } else {
        None
    }
}

fn query_string(req: *mut c_void, level: u32) -> String {
    let mut buf = vec![0u16; 4096];
    let mut len = (buf.len() * 2) as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            level,
            ptr::null(),
            buf.as_mut_ptr() as *mut c_void,
            &mut len,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return String::new();
    }
    let mut n = (len as usize / 2).min(buf.len());
    while n > 0 && buf[n - 1] == 0 {
        n -= 1;
    }
    String::from_utf16_lossy(&buf[..n])
}

fn open_once(url: &str, headers: &[(&str, &str)], timeout_ms: i32) -> Result<(Handles, u32), String> {
    let (_scheme, host, port, path, secure) = split_url(url)?;
    let agent = wide("ym-rs-setup/0.1");
    unsafe {
        let session = WinHttpOpen(agent.as_ptr(), 0, ptr::null(), ptr::null(), 0);
        if session.is_null() {
            return Err(format!("WinHttpOpen: ошибка {}", last_err()));
        }
        let mut h = Handles {
            session,
            connect: ptr::null_mut(),
            req: ptr::null_mut(),
        };
        WinHttpSetTimeouts(session, timeout_ms, timeout_ms, timeout_ms, timeout_ms);
        let host_w = wide(&host);
        h.connect = WinHttpConnect(session, host_w.as_ptr(), port, 0);
        if h.connect.is_null() {
            return Err(format!("WinHttpConnect: ошибка {}", last_err()));
        }
        let path_w = wide(&path);
        let verb_w = wide("GET");
        h.req = WinHttpOpenRequest(
            h.connect,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            if secure { WINHTTP_FLAG_SECURE } else { 0 },
        );
        if h.req.is_null() {
            return Err(format!("WinHttpOpenRequest: ошибка {}", last_err()));
        }
        let mut hdr = String::new();
        for (k, v) in headers {
            hdr.push_str(k);
            hdr.push_str(": ");
            hdr.push_str(v);
            hdr.push_str("\r\n");
        }
        let hdr_w = wide(&hdr);
        let ok = WinHttpSendRequest(
            h.req,
            if hdr.is_empty() { ptr::null() } else { hdr_w.as_ptr() },
            if hdr.is_empty() { 0 } else { -1 },
            ptr::null(),
            0,
            0,
            0,
        );
        if ok == 0 {
            return Err(format!("WinHttpSendRequest: ошибка {}", last_err()));
        }
        let ok = WinHttpReceiveResponse(h.req, ptr::null_mut());
        if ok == 0 {
            return Err(format!("WinHttpReceiveResponse: ошибка {}", last_err()));
        }
        let code = query_number(h.req, WINHTTP_QUERY_STATUS_CODE)
            .ok_or_else(|| format!("Не удалось получить HTTP-статус ({})", last_err()))?;
        Ok((h, code))
    }
}

fn resolve_url(base: &str, loc: &str) -> String {
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return loc.to_string();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    let host_end = rest.find(|c| c == '/' || c == '?' || c == '#').unwrap_or(rest.len());
    let host = &rest[..host_end];
    if loc.starts_with("//") {
        return format!("{scheme}:{loc}");
    }
    if loc.starts_with('/') {
        return format!("{scheme}://{host}{loc}");
    }
    let base_path = &rest[host_end..];
    let path_only = base_path.split('?').next().unwrap_or("/");
    let prefix = match path_only.rfind('/') {
        Some(i) => &path_only[..=i],
        None => "/",
    };
    format!("{scheme}://{host}{prefix}{loc}")
}

/// GET с ручным сопровождением редиректов GitHub (302 → CDN).
fn open_follow(url: &str, headers: &[(&str, &str)], timeout_ms: i32) -> Result<(Handles, u32), String> {
    let mut current = url.to_string();
    for _ in 0..10 {
        let (h, code) = open_once(&current, headers, timeout_ms)?;
        if matches!(code, 301 | 302 | 303 | 307 | 308) {
            let loc = query_string(h.req, WINHTTP_QUERY_LOCATION);
            drop(h);
            if loc.trim().is_empty() {
                return Err(format!("Редирект HTTP {code} без заголовка Location"));
            }
            current = resolve_url(&current, loc.trim());
            continue;
        }
        return Ok((h, code));
    }
    Err("Слишком много перенаправлений".into())
}

fn read_chunks(req: *mut c_void, mut sink: impl FnMut(&[u8]) -> Result<(), String>) -> Result<u64, String> {
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let mut read: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                req,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut read,
            )
        };
        if ok == 0 {
            return Err(format!("WinHttpReadData: ошибка {}", last_err()));
        }
        if read == 0 {
            break;
        }
        sink(&buf[..read as usize])?;
        total += read as u64;
    }
    Ok(total)
}

/// Возвращает (HTTP-статус, тело как UTF-8 строку).
pub fn get_text(url: &str, headers: &[(&str, &str)], timeout_ms: i32) -> Result<(u32, String), String> {
    let (h, status) = open_follow(url, headers, timeout_ms)?;
    let mut body = Vec::new();
    read_chunks(h.req, |chunk| {
        if body.len() + chunk.len() > 8 * 1024 * 1024 {
            return Err("Ответ сервера слишком большой".into());
        }
        body.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

fn kb(n: u64) -> u64 {
    (n / 1024).max(1)
}

/// Скачивает URL во временный файл dest с прогрессом. Проверяет HTTP 200.
pub fn download(
    url: &str,
    headers: &[(&str, &str)],
    dest: &Path,
    label: &str,
    timeout_ms: i32,
) -> Result<u64, String> {
    let (h, status) = open_follow(url, headers, timeout_ms).map_err(|e| {
        format!("Не удалось скачать {label}: {e}")
    })?;
    if status != 200 {
        return Err(format!(
            "Не удалось скачать {label} (HTTP {status}). Проверьте интернет и повторите."
        ));
    }
    let total = query_number(h.req, WINHTTP_QUERY_CONTENT_LENGTH).map(|v| v as u64).filter(|v| *v > 0);
    let mut file = File::create(dest).map_err(|e| format!("Не удалось создать {}: {e}", dest.display()))?;
    let mut downloaded: u64 = 0;
    let mut last_pct: u64 = 0;
    let mut last_print: u64 = 0;
    let mut printed = false;
    let res = read_chunks(h.req, |chunk| {
        file.write_all(chunk).map_err(|e| format!("Ошибка записи файла: {e}"))?;
        downloaded += chunk.len() as u64;
        if let Some(t) = total {
            let pct = (downloaded.saturating_mul(100) / t).min(100);
            if pct >= last_pct + 5 || (pct == 100 && last_pct != 100) {
                print!("\r{label}: {} КБ / {} КБ ({pct}%)", kb(downloaded), kb(t));
                let _ = io::stdout().flush();
                last_pct = pct;
                printed = true;
            }
        } else if downloaded >= last_print + 256 * 1024 {
            print!("\r{label}: {} КБ", kb(downloaded));
            let _ = io::stdout().flush();
            last_print = downloaded;
            printed = true;
        }
        Ok(())
    });
    if let Err(e) = res {
        drop(file);
        let _ = fs::remove_file(dest);
        return Err(format!("Ошибка загрузки {label}: {e}"));
    }
    if let Err(e) = file.flush() {
        drop(file);
        let _ = fs::remove_file(dest);
        return Err(format!("Ошибка записи {label}: {e}"));
    }
    if printed {
        println!();
    } else {
        println!("{label}: скачано {} КБ", kb(downloaded));
    }
    Ok(downloaded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_url_parses_https_and_port() {
        let (s, host, port, path, secure) = split_url("https://github.com:8443/a/b?c=1").unwrap();
        assert_eq!(s, "https");
        assert_eq!(host, "github.com");
        assert_eq!(port, 8443);
        assert_eq!(path, "/a/b?c=1");
        assert!(secure);
        let (_, host, port, path, secure) = split_url("http://example.com").unwrap();
        assert_eq!((host.as_str(), port, path.as_str(), secure), ("example.com", 80, "/", false));
    }

    #[test]
    fn resolve_url_handles_absolute_and_relative() {
        let base = "https://github.com/a/b/c?x=1";
        assert_eq!(resolve_url(base, "https://cdn.example/xyz"), "https://cdn.example/xyz");
        assert_eq!(resolve_url(base, "//cdn.example/xyz"), "https://cdn.example/xyz");
        assert_eq!(resolve_url(base, "/rel/path"), "https://github.com/rel/path");
        assert_eq!(resolve_url(base, "next.exe"), "https://github.com/a/b/next.exe");
    }
}
