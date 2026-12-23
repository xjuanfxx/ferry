//! Small HTTPS client on the system's own (WinHTTP on Windows), so Ferry
//! still bundles no TLS library. Used for the debrid services and the
//! in-place update.

use crate::sys::{self, send};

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
pub struct Opts<'a> {
    pub accept: &'a str,
    /// Largest body accepted; 0 = don't read the body at all.
    pub max: usize,
    /// More request headers, each ending in CRLF.
    pub headers: String,
    /// User agent instead of "Ferry/x.y.z".
    pub agent: Option<&'a str>,
    /// Timeouts in milliseconds: (resolve, connect and send; receive).
    pub timeouts: (i32, i32),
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

/// Encrypts a secret for the current user, as base64.
pub fn protect(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    sys::protect(s.as_bytes()).map(|v| b64(&v)).unwrap_or_default()
}

/// The other way round; empty if it can't be read (other user or PC).
pub fn unprotect(s: &str) -> String {
    unb64(s).filter(|v| !v.is_empty()).and_then(|v| sys::unprotect(&v)).and_then(|v| String::from_utf8(v).ok()).unwrap_or_default()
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
