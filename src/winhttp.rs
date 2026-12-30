//! Minimal HTTPS client on top of Windows WinHTTP (winhttp.dll).
//! No external TLS crates: Schannel is used by WinHTTP itself.

use std::ffi::c_void;
use std::io::Write;

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access_type: u32,
        proxy: *const u16,
        bypass: *const u16,
        flags: u32,
    ) -> *mut c_void;
    fn WinHttpConnect(
        session: *mut c_void,
        host: *const u16,
        port: u16,
        reserved: u32,
    ) -> *mut c_void;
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
    fn WinHttpReadData(
        req: *mut c_void,
        buffer: *mut c_void,
        to_read: u32,
        read: *mut u32,
    ) -> i32;
    fn WinHttpQueryHeaders(
        req: *mut c_void,
        info_level: u32,
        name: *const u16,
        buffer: *mut c_void,
        buffer_len: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpCloseHandle(h: *mut c_void) -> i32;
    fn WinHttpSetTimeouts(h: *mut c_void, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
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

fn split_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "only https:// URLs are supported".to_string())?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.find(':') {
        Some(i) => (
            &hostport[..i],
            hostport[i + 1..].parse::<u16>().unwrap_or(443),
        ),
        None => (hostport, 443u16),
    };
    Ok((host.to_string(), port, path.to_string()))
}

/// Open a request with the given HTTP method and optional body, send it and wait for response headers.
/// Returns (handles, http_status).
fn open_request_ex(
    url: &str,
    method: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    timeout_ms: i32,
) -> Result<(Handles, u32), String> {
    let (host, port, path) = split_url(url)?;
    unsafe {
        let session = WinHttpOpen(
            wide("ym-rs/0.1").as_ptr(),
            0,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let mut h = Handles {
            session,
            connect: std::ptr::null_mut(),
            req: std::ptr::null_mut(),
        };
        WinHttpSetTimeouts(session, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let host_w = wide(&host);
        h.connect = WinHttpConnect(session, host_w.as_ptr(), port, 0);
        if h.connect.is_null() {
            return Err("WinHttpConnect failed".into());
        }
        let path_w = wide(&path);
        let verb_w = wide(method);
        // WINHTTP_FLAG_SECURE = 0x00800000
        h.req = WinHttpOpenRequest(
            h.connect,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0x0080_0000,
        );
        if h.req.is_null() {
            return Err("WinHttpOpenRequest failed".into());
        }

        let mut hdr = String::new();
        for (k, v) in headers {
            hdr.push_str(k);
            hdr.push_str(": ");
            hdr.push_str(v);
            hdr.push_str("\r\n");
        }
        let hdr_w = wide(&hdr);
        let hdr_ptr = if hdr.is_empty() {
            std::ptr::null()
        } else {
            hdr_w.as_ptr()
        };
        let body_bytes = body.map(|b| b.as_bytes()).unwrap_or(&[]);
        let ok = WinHttpSendRequest(
            h.req,
            hdr_ptr,
            if hdr.is_empty() { 0 } else { -1 },
            if body_bytes.is_empty() {
                std::ptr::null()
            } else {
                body_bytes.as_ptr() as *const c_void
            },
            body_bytes.len() as u32,
            body_bytes.len() as u32,
            0,
        );
        if ok == 0 {
            return Err(format!("WinHttpSendRequest failed (err {})", GetLastError()));
        }
        let ok = WinHttpReceiveResponse(h.req, std::ptr::null_mut());
        if ok == 0 {
            return Err(format!(
                "WinHttpReceiveResponse failed (err {})",
                GetLastError()
            ));
        }
        // WINHTTP_QUERY_STATUS_CODE=19, WINHTTP_QUERY_FLAG_NUMBER=0x20000000
        let mut code: u32 = 0;
        let mut len: u32 = 4;
        WinHttpQueryHeaders(
            h.req,
            19 | 0x2000_0000,
            std::ptr::null(),
            &mut code as *mut u32 as *mut c_void,
            &mut len,
            std::ptr::null_mut(),
        );
        Ok((h, code))
    }
}

fn read_chunks(req: *mut c_void, mut sink: impl FnMut(&[u8]) -> Result<(), String>) -> Result<u64, String> {
    let mut buf = vec![0u8; 128 * 1024];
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
            return Err(format!("WinHttpReadData failed (err {})", unsafe { GetLastError() }));
        }
        if read == 0 {
            break;
        }
        sink(&buf[..read as usize])?;
        total += read as u64;
    }
    Ok(total)
}

fn open_request(
    url: &str,
    headers: &[(&str, &str)],
    timeout_ms: i32,
) -> Result<(Handles, u32), String> {
    open_request_ex(url, "GET", headers, None, timeout_ms)
}

pub struct Response {
    pub status: u32,
    pub body: Vec<u8>,
}

pub fn get(url: &str, headers: &[(&str, &str)], timeout_ms: i32) -> Result<Response, String> {
    let (h, status) = open_request(url, headers, timeout_ms)?;
    let mut body = Vec::new();
    read_chunks(h.req, |chunk| {
        body.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(Response { status, body })
}

pub fn post(
    url: &str,
    headers: &[(&str, &str)],
    body: &str,
    timeout_ms: i32,
) -> Result<Response, String> {
    let (h, status) = open_request_ex(url, "POST", headers, Some(body), timeout_ms)?;
    let mut resp_body = Vec::new();
    read_chunks(h.req, |chunk| {
        resp_body.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(Response {
        status,
        body: resp_body,
    })
}

/// Minimal PUT/DELETE helpers for Spotify library endpoints.
pub fn put(url: &str, headers: &[(&str, &str)], body: &str, timeout_ms: i32) -> Result<Response, String> {
    let (h, status) = open_request_ex(url, "PUT", headers, Some(body), timeout_ms)?;
    let mut resp_body = Vec::new();
    read_chunks(h.req, |chunk| {
        resp_body.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(Response { status, body: resp_body })
}

pub fn delete(url: &str, headers: &[(&str, &str)], timeout_ms: i32) -> Result<Response, String> {
    let (h, status) = open_request_ex(url, "DELETE", headers, None, timeout_ms)?;
    let mut resp_body = Vec::new();
    read_chunks(h.req, |chunk| {
        resp_body.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(Response { status, body: resp_body })
}

/// Content-Length of the response in bytes, if the server sent it.
fn content_length(req: *mut c_void) -> Option<u64> {
    let mut n: u64 = 0;
    let mut len: u32 = std::mem::size_of::<u64>() as u32;
    // WINHTTP_QUERY_CONTENT_LENGTH = 5, WINHTTP_QUERY_FLAG_NUMBER = 0x20000000
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            5 | 0x2000_0000,
            std::ptr::null(),
            &mut n as *mut u64 as *mut c_void,
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if ok != 0 {
        Some(n)
    } else {
        None
    }
}

/// Download a URL into `path`.
/// Writes into `path.part`, resumes an interrupted file with a Range request, verifies the
/// full Content-Length and only then moves the file into place. Retries a few times.
pub fn download(
    url: &str,
    headers: &[(&str, &str)],
    path: &str,
    timeout_ms: i32,
) -> Result<u64, String> {
    let part = format!("{path}.part");
    let mut last_err = String::from("нет попыток");
    for attempt in 1..=6 {
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let mut hdr: Vec<(String, String)> = headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        if have > 0 {
            hdr.push(("Range".to_string(), format!("bytes={have}-")));
        }
        let hdr_refs: Vec<(&str, &str)> = hdr.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let opened = open_request(url, &hdr_refs, timeout_ms);
        let (h, status) = match opened {
            Ok(x) => x,
            Err(e) => {
                last_err = e;
                std::thread::sleep(std::time::Duration::from_millis(600));
                continue;
            }
        };
        if status != 200 && status != 206 {
            return Err(format!("HTTP {status} при загрузке трека"));
        }
        let cl = content_length(h.req);
        // 206 = server honoured our Range header and sends only the tail
        let resume = status == 206 && have > 0;
        if !resume && have > 0 {
            let _ = std::fs::remove_file(&part);
        }
        let expected: Option<u64> = cl.map(|c| c + if resume { have } else { 0 });
        let mut f = match std::fs::OpenOptions::new().create(true).append(true).open(&part) {
            Ok(f) => f,
            Err(e) => return Err(format!("файл {part}: {e}")),
        };
        let got = read_chunks(h.req, |chunk| f.write_all(chunk).map_err(|e| e.to_string()));
        let _ = f.flush();
        drop(f);
        drop(h);
        let now = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        match got {
            Ok(_) => match expected {
                Some(exp) if now == exp => {
                    std::fs::rename(&part, path).map_err(|e| format!("переименовать {path}: {e}"))?;
                    return Ok(now);
                }
                Some(exp) if now > exp => {
                    let _ = std::fs::remove_file(&part);
                    last_err = format!("лишние байты: {now} > {exp}");
                }
                Some(exp) => {
                    last_err = format!("недокачано: {now} из {exp}");
                }
                None => {
                    if now > 0 {
                        std::fs::rename(&part, path).map_err(|e| format!("переименовать {path}: {e}"))?;
                        return Ok(now);
                    }
                    last_err = "пустой ответ".to_string();
                }
            },
            Err(e) => {
                last_err = e;
                // partial data stays in .part for the next attempt's Range request
            }
        }
        if attempt < 6 {
            std::thread::sleep(std::time::Duration::from_millis(600));
        }
    }
    Err(format!("не удалось скачать трек: {last_err}"))
}

/// Download a URL into `path` with progress callbacks `(done, total)`.
/// Used by the self-updater: writes `path.part`, checks the full Content-Length
/// and retries a few times from scratch on errors. No Range/resume here.
pub fn download_with_progress(
    url: &str,
    headers: &[(&str, &str)],
    path: &str,
    timeout_ms: i32,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<u64, String> {
    let part = format!("{path}.part");
    let mut last_err = String::from("нет попыток");
    for attempt in 1..=3 {
        let _ = std::fs::remove_file(&part);
        let (h, status) = match open_request(url, headers, timeout_ms) {
            Ok(x) => x,
            Err(e) => {
                last_err = e;
                std::thread::sleep(std::time::Duration::from_millis(600));
                continue;
            }
        };
        if status != 200 {
            return Err(format!("HTTP {status} при загрузке обновления"));
        }
        let expected = content_length(h.req);
        let mut f = match std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&part)
        {
            Ok(f) => f,
            Err(e) => return Err(format!("файл {part}: {e}")),
        };
        progress(0, expected);
        let mut done: u64 = 0;
        let got = read_chunks(h.req, |chunk| {
            f.write_all(chunk).map_err(|e| e.to_string())?;
            done += chunk.len() as u64;
            progress(done, expected);
            Ok(())
        });
        let _ = f.flush();
        drop(f);
        drop(h);
        let now = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        match got {
            Ok(_) => match expected {
                Some(exp) if now == exp => {
                    std::fs::rename(&part, path)
                        .map_err(|e| format!("переименовать {path}: {e}"))?;
                    return Ok(now);
                }
                Some(exp) => last_err = format!("недокачано: {now} из {exp}"),
                None if now > 0 => {
                    std::fs::rename(&part, path)
                        .map_err(|e| format!("переименовать {path}: {e}"))?;
                    return Ok(now);
                }
                None => last_err = "пустой ответ".to_string(),
            },
            Err(e) => last_err = e,
        }
        if attempt < 3 {
            std::thread::sleep(std::time::Duration::from_millis(600));
        }
    }
    let _ = std::fs::remove_file(&part);
    Err(format!("не удалось скачать обновление: {last_err}"))
}
