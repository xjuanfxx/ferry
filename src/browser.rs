//! Local HTTP endpoint for the browser extension, and single instance.
//!
//! Ferry listens on 127.0.0.1:17860 (never on the network). The extension
//! sends the downloads it catches to `POST /add`; a second `ferry.exe` uses the
//! same endpoint to hand its links to the running one and then exits.
//!
//! Web pages cannot use it: every request must carry the `X-Ferry` header,
//! which makes browsers ask first with a CORS preflight (OPTIONS), and that is
//! always refused; requests whose `Origin` is a web page are refused too.
//! Extensions are not bound by CORS, so they get through.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const PORT: u16 = 17860;

/// The port in use: 17860, or FERRY_PORT for a second Ferry used in
/// development (it also gets its own single-instance lock).
pub fn port() -> u16 {
    std::env::var("FERRY_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT)
}

/// A download sent by the browser.
#[derive(Debug, Clone, Default)]
pub struct BrowserAdd {
    pub urls: Vec<String>,
    /// File name the browser chose (only used for a single link).
    pub filename: String,
    pub dir: String,
    /// Bring the window up and treat the links like typed ones (a second
    /// ferry.exe). Browser downloads start quietly with a progress popup.
    pub show: bool,
    /// Size the browser reported (0 = unknown).
    pub size: u64,
    /// "Download video with Ferry": the page's video, through yt-dlp.
    pub video: bool,
    /// The page's title (a name for a video started without asking yt-dlp).
    pub title: String,
    /// The extension asked for the video (false) or only its audio (true).
    pub audio: Option<bool>,
}

/// Request headers to send with a link (cookies, referrer, user agent), so
/// downloads that need the browser's session still work.
#[derive(Debug, Clone, Default)]
pub struct Extra {
    pub cookie: String,
    pub referer: String,
    pub user_agent: String,
    /// The page's cookies with their domains, as a Netscape cookies file
    /// (for yt-dlp, which needs them per domain; empty = not sent).
    pub jar: String,
}

fn extras() -> &'static Mutex<HashMap<String, Extra>> {
    static E: OnceLock<Mutex<HashMap<String, Extra>>> = OnceLock::new();
    E.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Downloads running and total speed (bytes/s), for the extension's popup.
pub static ACTIVE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static SPEED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Last time the extension talked to Ferry, and from which browser.
fn seen() -> &'static Mutex<Option<(std::time::Instant, String)>> {
    static S: OnceLock<Mutex<Option<(std::time::Instant, String)>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

/// (seconds since the extension last talked to Ferry, browser name).
pub fn extension_seen() -> Option<(u64, String)> {
    let g = seen().lock().ok()?;
    g.as_ref().map(|(t, b)| (t.elapsed().as_secs(), b.clone()))
}

fn browser_name(origin: &str, ua: &str) -> &'static str {
    if origin.starts_with("moz-extension:") || ua.contains("Firefox/") {
        "Firefox"
    } else if ua.contains("Edg/") {
        "Edge"
    } else if ua.contains("OPR/") {
        "Opera"
    } else {
        "Chrome"
    }
}

/// The extension's cookie list as a Netscape cookies file.
fn cookie_jar(v: Option<&Value>) -> String {
    let Some(list) = v.and_then(Value::as_array).filter(|l| !l.is_empty()) else { return String::new() };
    let clean = |x: &str| !x.contains(['\t', '\r', '\n']);
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    for c in list {
        let g = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (mut domain, name, value) = (g("domain"), g("name"), g("value"));
        let path = Some(g("path")).filter(|p| !p.is_empty()).unwrap_or_else(|| "/".into());
        if domain.is_empty() || name.is_empty() || ![&domain, &name, &value, &path].iter().all(|x| clean(x)) {
            continue;
        }
        let host_only = c.get("hostOnly").and_then(Value::as_bool).unwrap_or(false);
        if !host_only && !domain.starts_with('.') {
            domain.insert(0, '.');
        }
        let secure = c.get("secure").and_then(Value::as_bool).unwrap_or(false);
        let expiry = c.get("expirationDate").and_then(Value::as_f64).unwrap_or(0.0).max(0.0) as u64;
        let tf = |b: bool| if b { "TRUE" } else { "FALSE" };
        out.push_str(&format!("{domain}\t{}\t{path}\t{}\t{expiry}\t{name}\t{value}\n", tf(domain.starts_with('.')), tf(secure)));
    }
    if out.lines().count() > 1 { out } else { String::new() }
}

/// Headers the browser gave for this link, if any (used once, when it is added).
pub fn take_extra(url: &str) -> Option<Extra> {
    extras().lock().ok()?.remove(url)
}

/// Starts the endpoint in a background thread. `on_add` and `on_show` run on
/// the Slint event loop.
pub fn serve(on_add: fn(BrowserAdd), on_show: fn()) -> bool {
    let Ok(listener) = TcpListener::bind(("127.0.0.1", port())) else {
        eprintln!("Ferry: port {} is busy, the browser extension will not work", port());
        return false;
    };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || handle(stream, on_add, on_show));
        }
    });
    true
}

fn reply(mut s: TcpStream, status: &str, body: &Value) {
    let b = body.to_string();
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
        b.len()
    );
}

fn handle(stream: TcpStream, on_add: fn(BrowserAdd), on_show: fn()) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(clone) = stream.try_clone() else { return };
    let mut r = BufReader::new(clone);
    let mut line = String::new();
    if r.read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    let mut headers: HashMap<String, String> = HashMap::new();
    let mut total = 0;
    loop {
        let mut h = String::new();
        match r.read_line(&mut h) {
            Ok(0) | Err(_) => return,
            Ok(n) => total += n,
        }
        if total > 32 * 1024 {
            return;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let origin = headers.get("origin").map(String::as_str).unwrap_or("");
    // Only this PC by its own name: a web page that points its domain at
    // 127.0.0.1 (DNS rebinding) sends its own name here.
    let host = headers.get("host").map(|h| h.to_ascii_lowercase()).unwrap_or_default();
    let local = [format!("127.0.0.1:{}", port()), format!("localhost:{}", port())].contains(&host);
    // Chromium: only Ferry's extension (its id is fixed by the key in its
    // manifest), not any other extension the browser has.
    let other_ext = origin.starts_with("chrome-extension:") && origin.trim_end_matches('/') != format!("chrome-extension://{}", crate::host::CHROME_ID);
    if method == "OPTIONS" || !local || other_ext || origin.starts_with("http:") || origin.starts_with("https:") || origin == "null" || !headers.contains_key("x-ferry") {
        return reply(stream, "403 Forbidden", &json!({ "error": "forbidden" }));
    }
    if origin.starts_with("chrome-extension:") || origin.starts_with("moz-extension:") {
        let ua = headers.get("user-agent").map(String::as_str).unwrap_or("");
        if let Ok(mut g) = seen().lock() {
            *g = Some((std::time::Instant::now(), browser_name(origin, ua).to_string()));
        }
    }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if len > 1024 * 1024 {
        return reply(stream, "413 Payload Too Large", &json!({ "error": "too large" }));
    }
    let mut body = vec![0; len];
    if r.read_exact(&mut body).is_err() {
        return;
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    match (method.as_str(), path.as_str()) {
        ("GET", "/ping") | ("POST", "/ping") => reply(
            stream,
            "200 OK",
            &json!({
                "app": "ferry",
                "version": env!("CARGO_PKG_VERSION"),
                "active": ACTIVE.load(std::sync::atomic::Ordering::Relaxed),
                "speed": SPEED.load(std::sync::atomic::Ordering::Relaxed),
            }),
        ),
        ("POST", "/show") => {
            let _ = slint::invoke_from_event_loop(on_show);
            reply(stream, "200 OK", &json!({ "ok": true }))
        }
        ("POST", "/probe") => {
            let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
            // Settings → Browser: small files and some sites stay with the browser.
            let size = v.get("size").and_then(Value::as_f64).filter(|n| *n > 0.0).unwrap_or(0.0) as u64;
            if keep_in_browser(&s("url"), size) {
                return reply(stream, "200 OK", &json!({ "ok": false, "reason": "kept" }));
            }
            let why = probe(&s("url"), &s("cookies"), &s("referrer"), &s("userAgent"));
            reply(stream, "200 OK", &json!({ "ok": why.is_none(), "reason": why.unwrap_or_default() }))
        }
        // The pointer is on a video's button: Ferry asks yt-dlp already.
        ("POST", "/prefetch") => {
            if let Some(add) = parse_add(&v) {
                for u in &add.urls {
                    crate::video::prefetch(u);
                }
            }
            reply(stream, "200 OK", &json!({ "ok": true }))
        }
        ("POST", "/add") => {
            let Some(add) = parse_add(&v) else {
                return reply(stream, "400 Bad Request", &json!({ "error": "no links" }));
            };
            let _ = slint::invoke_from_event_loop(move || on_add(add));
            reply(stream, "200 OK", &json!({ "ok": true }))
        }
        _ => reply(stream, "404 Not Found", &json!({ "error": "not found" })),
    }
}

/// Settings → Browser: files under this size (0 = off) and these sites
/// stay with the browser.
static KEEP: Mutex<(u64, Vec<String>)> = Mutex::new((0, Vec::new()));

pub fn set_keep(small: u64, sites: &str) {
    if let Ok(mut k) = KEEP.lock() {
        *k = (small, crate::debrid::skip_list(sites));
    }
}

fn keep_in_browser(url: &str, size: u64) -> bool {
    KEEP.lock().is_ok_and(|k| (k.0 > 0 && size > 0 && size < k.0) || crate::debrid::on_sites(url, &k.1))
}

/// Before the extension takes a download away from the browser: does the
/// link still work when Ferry asks for it with the browser's cookies? Some
/// don't: links that work only once (the browser already used it, e.g. game
/// server panels) or sites behind a browser check (Cloudflare). Then the
/// browser keeps its download, which is already running. None = take it;
/// Some(reason) = leave it: "once" (gone), "check" (browser check),
/// "denied" or "busy". Anything unclear (no answer, a proxy set in Ferry
/// that this check wouldn't use) means take it, as before.
fn probe(url: &str, cookie: &str, referer: &str, agent: &str) -> Option<String> {
    let l = url.to_ascii_lowercase();
    if !(l.starts_with("http://") || l.starts_with("https://")) || crate::aria2::PROXY_SET.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let r = crate::net::probe(url, cookie, referer, agent).ok()?;
    let h = r.headers.to_ascii_lowercase();
    let challenge = h.contains("cf-mitigated: challenge");
    match r.status {
        _ if challenge => Some("check".into()),
        200..=299 => None,
        404 | 410 => Some("once".into()),
        401 | 403 => Some("denied".into()),
        429 => Some("busy".into()),
        _ => None,
    }
}

/// `{ urls: [..] | url, filename?, dir?, referrer?, cookies?, userAgent? }`
fn parse_add(v: &Value) -> Option<BrowserAdd> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let mut urls: Vec<String> = match v.get("urls") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => vec![s("url")],
    };
    urls.retain(|u| {
        let l = u.to_ascii_lowercase();
        l.starts_with("http://") || l.starts_with("https://") || l.starts_with("ftp://") || l.starts_with("magnet:") || crate::torrent::is_file(u)
    });
    if urls.is_empty() {
        return None;
    }
    let extra = Extra { cookie: s("cookies"), referer: s("referrer"), user_agent: s("userAgent"), jar: cookie_jar(v.get("cookieJar")) };
    if !extra.cookie.is_empty() || !extra.referer.is_empty() || !extra.user_agent.is_empty() || !extra.jar.is_empty() {
        if let Ok(mut m) = extras().lock() {
            if m.len() > 500 {
                m.clear();
            }
            for u in &urls {
                m.insert(u.clone(), extra.clone());
            }
        }
    }
    // Keep only a plain file name from the browser's suggestion.
    let filename = s("filename").rsplit(['/', '\\']).next().unwrap_or("").to_string();
    let show = v.get("show").and_then(Value::as_bool).unwrap_or(false);
    let size = v.get("size").and_then(Value::as_f64).filter(|n| *n > 0.0).unwrap_or(0.0) as u64;
    // A download the browser had already started (older extensions only
    // sent its size): it works as it is, so no debrid service for it.
    if v.get("caught").and_then(Value::as_bool).unwrap_or(size > 0) {
        for u in &urls {
            crate::debrid::mark_direct(u);
        }
    }
    let video = v.get("video").and_then(Value::as_bool).unwrap_or(false);
    // No folder from the request: anything on this PC that can reach the
    // port (another extension, a program) could otherwise have a file
    // saved anywhere, the Startup folder included.
    let title: String = s("title").chars().filter(|c| !c.is_control()).take(300).collect();
    let audio = match s("kind").as_str() {
        "audio" => Some(true),
        "video" => Some(false),
        _ => None,
    };
    Some(BrowserAdd { urls, filename, dir: String::new(), show, size, video, title: title.trim().to_string(), audio })
}

/// True when another Ferry is already running (for this user session).
#[cfg(windows)]
pub fn another_instance() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let lock = if port() == PORT { "Local\\Ferry.SingleInstance".to_string() } else { format!("Local\\Ferry.SingleInstance.{}", port()) };
    let name: Vec<u16> = lock.encode_utf16().chain(Some(0)).collect();
    unsafe {
        // The handle is kept for the life of the process on purpose.
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        !h.is_null() && GetLastError() == ERROR_ALREADY_EXISTS
    }
}

#[cfg(not(windows))]
pub fn another_instance() -> bool {
    false
}

/// True when Ferry is running, without claiming the single-instance mutex.
#[cfg(windows)]
pub fn is_running() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::OpenMutexW;
    let name: Vec<u16> = "Local\\Ferry.SingleInstance".encode_utf16().chain(Some(0)).collect();
    unsafe {
        let h = OpenMutexW(0x0010_0000 /* SYNCHRONIZE */, 0, name.as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

#[cfg(not(windows))]
pub fn is_running() -> bool {
    false
}

/// POST to the running Ferry. Returns the JSON answer.
pub fn post(path: &str, body: &Value, timeout: Duration) -> Option<Value> {
    let agent = ureq::AgentBuilder::new().timeout(timeout).build();
    agent
        .post(&format!("http://127.0.0.1:{}{path}", port()))
        .set("X-Ferry", "1")
        .send_json(body.clone())
        .ok()?
        .into_json()
        .ok()
}

/// Second instance: give the links (or just "show yourself") to the running one.
pub fn forward(urls: Vec<String>, dir: Option<String>) {
    let base = format!("http://127.0.0.1:{}", port());
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(3)).build();
    let res = if urls.is_empty() {
        agent.post(&format!("{base}/show")).set("X-Ferry", "1").send_string("")
    } else {
        let mut body = json!({ "urls": urls, "show": true });
        if let Some(d) = dir {
            body["dir"] = json!(d);
        }
        agent.post(&format!("{base}/add")).set("X-Ferry", "1").send_json(body)
    };
    if let Err(e) = res {
        eprintln!("Ferry: could not reach the running instance: {e}");
    }
}
