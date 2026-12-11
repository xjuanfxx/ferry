//! Small HTTPS client on WinHTTP (Windows' own TLS), so Ferry still bundles
//! no TLS library. Used for the debrid services and the in-place update.

pub struct Response {
    pub status: u32,
    pub body: Vec<u8>,
    /// The response headers, one per line ("Name: value").
    pub headers: String,
}

impl Response {
    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.body).ok()
    }
}

/// Percent-encodes a form value (application/x-www-form-urlencoded).
pub fn enc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// `a=1&b=2` from pairs.
pub fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

/// How a request is sent beyond the basics.
struct Opts<'a> {
    accept: &'a str,
    /// Largest body accepted; 0 = don't read the body at all.
    max: usize,
    /// More request headers, each ending in CRLF.
    headers: String,
    /// User agent instead of "Ferry/x.y.z".
    agent: Option<&'a str>,
    /// Timeouts in milliseconds: (resolve, connect and send; receive).
    timeouts: (i32, i32),
}

impl Default for Opts<'_> {
    fn default() -> Self {
        Opts { accept: "application/json", max: 16 << 20, headers: String::new(), agent: None, timeouts: (15000, 30000) }
    }
}

/// One request. `body` is sent as a form when it is `Some`.
/// `url` is `https://host[:port]/path?query` (plain `http://` only for tests).
pub fn request(method: &str, url: &str, bearer: Option<&str>, body: Option<&str>) -> Result<Response, String> {
    send(method, url, bearer, body, &Opts::default(), None)
}

/// Asks for the first byte of a download the way the browser would (its
/// cookies, page and user agent), to see whether the link works for someone
/// other than the browser. Only the status and the headers are read.
pub fn probe(url: &str, cookie: &str, referer: &str, agent: &str) -> Result<Response, String> {
    let clean = |v: &str| !v.is_empty() && !v.contains(['\r', '\n']);
    let mut headers = String::from("Range: bytes=0-0\r\n");
    for (k, v) in [("Cookie", cookie), ("Referer", referer)] {
        if clean(v) {
            headers.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    let agent = clean(agent).then_some(agent);
    send("GET", url, None, None, &Opts { accept: "*/*", max: 0, headers, agent, timeouts: (3000, 4000) }, None)
}

/// Downloads a file of up to `max` bytes (redirects are followed).
pub fn fetch(url: &str, max: usize) -> Result<Vec<u8>, String> {
    let r = send("GET", url, None, None, &Opts { accept: "*/*", max, ..Default::default() }, None)?;
    if r.status != 200 {
        return Err(format!("HTTP {}", r.status));
    }
    Ok(r.body)
}

/// Downloads a big file straight to disk, telling how far it got (0…1).
pub fn download_to(url: &str, path: &std::path::Path, mut progress: impl FnMut(f32)) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut got = 0u64;
    let mut sink = |chunk: &[u8], total: u64| -> Result<(), String> {
        f.write_all(chunk).map_err(|e| e.to_string())?;
        got += chunk.len() as u64;
        if total > 0 {
            progress(got as f32 / total as f32);
        }
        Ok(())
    };
    let r = send("GET", url, None, None, &Opts { accept: "*/*", max: usize::MAX, ..Default::default() }, Some(&mut sink))?;
    if r.status != 200 {
        return Err(format!("HTTP {}", r.status));
    }
    Ok(())
}

#[cfg(windows)]
/// `sink`: the body goes there in pieces (with the full size, 0 = unknown)
/// instead of into the response.
#[allow(clippy::type_complexity)]
fn send(method: &str, url: &str, bearer: Option<&str>, body: Option<&str>, o: &Opts, mut sink: Option<&mut dyn FnMut(&[u8], u64) -> Result<(), String>>) -> Result<Response, String> {
    use windows_sys::Win32::Networking::WinHttp::*;
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("bad url".into());
    };
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "bad port")?),
        None => (hostport, if secure { 443 } else { 80 }),
    };
    let err = |what: &str| format!("{what} failed ({})", unsafe { windows_sys::Win32::Foundation::GetLastError() });
    unsafe {
        // One session for the whole app: it keeps the proxy settings Windows
        // found and open connections, so a request (the browser's /probe
        // above all) doesn't look for the proxy and connect from scratch.
        static SESSION: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let session = *SESSION.get_or_init(|| {
            let agent = wide(concat!("Ferry/", env!("CARGO_PKG_VERSION")));
            WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0) as usize
        }) as *mut core::ffi::c_void;
        if session.is_null() {
            return Err(err("WinHttpOpen"));
        }
        let (t, rt) = o.timeouts;
        let conn = H(WinHttpConnect(session, wide(host).as_ptr(), port, 0));
        if conn.0.is_null() {
            return Err(err("connect"));
        }
        let verb = wide(method);
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let req = H(WinHttpOpenRequest(conn.0, verb.as_ptr(), wide(path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), flags));
        if req.0.is_null() {
            return Err(err("request"));
        }
        WinHttpSetTimeouts(req.0, t.min(8000), t.min(8000), t, rt);
        let mut headers = format!("Accept: {}\r\n{}", o.accept, o.headers);
        if let Some(a) = o.agent {
            headers.push_str(&format!("User-Agent: {a}\r\n"));
        }
        if let Some(t) = bearer {
            headers.push_str(&format!("Authorization: Bearer {t}\r\n"));
        }
        if body.is_some() {
            headers.push_str("Content-Type: application/x-www-form-urlencoded\r\n");
        }
        let h = wide(&headers);
        let data = body.unwrap_or("").as_bytes();
        let ok = WinHttpSendRequest(req.0, h.as_ptr(), u32::MAX, data.as_ptr() as *const _, data.len() as u32, data.len() as u32, 0);
        if ok == 0 {
            return Err(match windows_sys::Win32::Foundation::GetLastError() {
                12007 => "server not found (no internet?)".into(),
                12002 => "timed out".into(),
                12029 => "could not connect".into(),
                e => format!("network error {e}"),
            });
        }
        if WinHttpReceiveResponse(req.0, std::ptr::null_mut()) == 0 {
            return Err(err("response"));
        }
        let mut status: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut u32 as *mut _,
            &mut size,
            std::ptr::null_mut(),
        );
        // All the response headers, as text.
        let mut hlen: u32 = 0;
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, std::ptr::null(), std::ptr::null_mut(), &mut hlen, std::ptr::null_mut());
        let mut hbuf = vec![0u16; (hlen as usize).div_ceil(2) + 1];
        let resp_headers = if hlen > 0
            && WinHttpQueryHeaders(req.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, std::ptr::null(), hbuf.as_mut_ptr() as *mut _, &mut hlen, std::ptr::null_mut()) != 0
        {
            String::from_utf16_lossy(&hbuf[..(hlen as usize / 2)])
        } else {
            String::new()
        };
        let length: u64 = resp_headers
            .lines()
            .find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse().ok()))
            .unwrap_or(0);
        let mut body = Vec::new();
        let max = o.max;
        while max > 0 {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req.0, &mut avail) == 0 || avail == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + avail as usize, 0);
            let mut read: u32 = 0;
            if WinHttpReadData(req.0, body[start..].as_mut_ptr() as *mut _, avail, &mut read) == 0 {
                return Err(err("read"));
            }
            body.truncate(start + read as usize);
            if let Some(f) = sink.as_mut() {
                if status == 200 {
                    f(&body, length)?;
                }
                body.clear();
                continue;
            }
            if body.len() > max {
                return Err("response too large".into());
            }
        }
        Ok(Response { status, body, headers: resp_headers })
    }
}

#[cfg(not(windows))]
#[allow(clippy::type_complexity)]
fn send(_method: &str, _url: &str, _bearer: Option<&str>, _body: Option<&str>, _o: &Opts, _sink: Option<&mut dyn FnMut(&[u8], u64) -> Result<(), String>>) -> Result<Response, String> {
    Err("not supported on this platform".into())
}

/// Encrypts a secret for the current Windows user (DPAPI), as base64.
#[cfg(windows)]
pub fn protect(s: &str) -> String {
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    if s.is_empty() {
        return String::new();
    }
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: s.len() as u32, pbData: s.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out) == 0 {
            return String::new();
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        windows_sys::Win32::Foundation::LocalFree(out.pbData as _);
        b64(&bytes)
    }
}

/// The other way round; empty if it can't be read (other user or PC).
#[cfg(windows)]
pub fn unprotect(s: &str) -> String {
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    let Some(bytes) = unb64(s) else { return String::new() };
    if bytes.is_empty() {
        return String::new();
    }
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out) == 0 {
            return String::new();
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        windows_sys::Win32::Foundation::LocalFree(out.pbData as _);
        String::from_utf8(v).unwrap_or_default()
    }
}

#[cfg(not(windows))]
pub fn protect(s: &str) -> String {
    b64(s.as_bytes())
}

#[cfg(not(windows))]
pub fn unprotect(s: &str) -> String {
    unb64(s).and_then(|v| String::from_utf8(v).ok()).unwrap_or_default()
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64(data: &[u8]) -> String {
    let mut o = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                o.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                o.push('=');
            }
        }
    }
    o
}

fn unb64(s: &str) -> Option<Vec<u8>> {
    let mut o = vec![];
    let (mut acc, mut bits) = (0u32, 0);
    for ch in s.bytes().filter(|&b| b != b'=' && !b.is_ascii_whitespace()) {
        let v = B64.iter().position(|&x| x == ch)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            o.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(o)
}
