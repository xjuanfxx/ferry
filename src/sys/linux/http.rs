//! HTTPS requests with ureq and rustls (built in, so Ferry doesn't depend
//! on the system's OpenSSL), trusting the system's certificates. See net.rs.

use crate::net::{Opts, Response};
use std::io::Read;
use std::sync::Mutex;
use std::time::Duration;

/// An agent for these timeouts; kept, so its open connections are used again.
fn agent(timeouts: (i32, i32), secure: bool) -> ureq::Agent {
    type Kept = Vec<((i32, i32, bool), ureq::Agent)>;
    static AGENTS: Mutex<Kept> = Mutex::new(Vec::new());
    let key = (timeouts.0, timeouts.1, secure);
    let ms = |n: i32| Duration::from_millis(n.max(1) as u64);
    let mut all = AGENTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, a)) = all.iter().find(|(k, _)| *k == key) {
        return a.clone();
    }
    let a = ureq::AgentBuilder::new()
        .timeout_connect(ms(timeouts.0.min(8000)))
        .timeout_write(ms(timeouts.0))
        .timeout_read(ms(timeouts.1))
        .redirects(10)
        // A redirect never goes from https to plain http.
        .https_only(secure)
        .try_proxy_from_env(true)
        .build();
    all.push((key, a.clone()));
    a
}

fn in_words(t: ureq::Transport) -> String {
    use ureq::ErrorKind::*;
    match t.kind() {
        InvalidUrl | UnknownScheme => "bad url".into(),
        Dns => "server not found (no internet?)".into(),
        _ if t.to_string().contains("timed out") => "timed out".into(),
        _ if t.to_string().contains("certificate") => "the server's certificate is not valid".into(),
        ConnectionFailed => "could not connect".into(),
        _ => format!("network error: {t}"),
    }
}

/// `sink`: the body goes there in pieces (with the full size, 0 = unknown)
/// instead of into the response.
#[allow(clippy::type_complexity)]
pub fn send(method: &str, url: &str, bearer: Option<&str>, body: Option<&str>, o: &Opts, mut sink: Option<&mut dyn FnMut(&[u8], u64) -> Result<(), String>>) -> Result<Response, String> {
    let secure = url.starts_with("https://");
    if !secure && !url.starts_with("http://") {
        return Err("bad url".into());
    }
    let mut req = agent(o.timeouts, secure).request(method, url).set("Accept", o.accept);
    for (k, v) in o.headers.lines().filter_map(|l| l.split_once(':')) {
        req = req.set(k.trim(), v.trim());
    }
    req = req.set("User-Agent", o.agent.unwrap_or(concat!("Ferry/", env!("CARGO_PKG_VERSION"))));
    if let Some(t) = bearer {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    let sent = match body {
        Some(b) => req.set("Content-Type", "application/x-www-form-urlencoded").send_string(b),
        None if method == "GET" => req.call(),
        None => req.send_bytes(&[]),
    };
    let r = match sent {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(t)) => return Err(in_words(t)),
    };
    let status = r.status() as u32;
    let mut names = r.headers_names();
    names.sort();
    names.dedup();
    let headers: String = names.iter().flat_map(|n| r.all(n).into_iter().map(move |v| format!("{n}: {v}\r\n"))).collect();
    let length: u64 = r.header("content-length").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    let mut out = Vec::new();
    if o.max > 0 {
        let mut from = r.into_reader();
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let n = from.read(&mut buf).map_err(|e| format!("read failed ({e})"))?;
            if n == 0 {
                break;
            }
            match sink.as_mut() {
                Some(f) if status == 200 => f(&buf[..n], length)?,
                Some(_) => {}
                None => out.extend_from_slice(&buf[..n]),
            }
            if out.len() > o.max {
                return Err("response too large".into());
            }
        }
    }
    Ok(Response { status, body: out, headers })
}

#[cfg(test)]
mod tests {
    use crate::net;

    /// Against real servers (run by hand: cargo test real_https -- --ignored).
    #[test]
    #[ignore]
    fn real_https() {
        let r = net::request("GET", "https://api.github.com/repos/AnInsomniacy/aria2-next/releases/latest", None, None).unwrap();
        assert_eq!(r.status, 200);
        let v = r.json().unwrap();
        let sums = v["assets"].as_array().unwrap().iter().find(|a| a["name"].as_str().unwrap().ends_with(".sha256")).unwrap();
        // Release files are behind a redirect.
        let text = net::fetch(sums["browser_download_url"].as_str().unwrap(), 64 << 10).unwrap();
        assert!(String::from_utf8_lossy(&text).contains("linux-x86_64"));
        assert_eq!(net::request("GET", "https://api.github.com/nothing-here", None, None).unwrap().status, 404);
        assert!(net::fetch("https://github.com/", 10).is_err_and(|e| e.contains("too large")));
        assert_eq!(net::request("GET", "https://sha256.badssl.com/", None, None).unwrap().status, 200);
        for bad in ["https://expired.badssl.com/", "https://self-signed.badssl.com/", "https://wrong.host.badssl.com/"] {
            let e = net::request("GET", bad, None, None).err();
            assert_eq!(e.as_deref(), Some("the server's certificate is not valid"), "{bad}");
        }
        let e = net::request("GET", "https://nothing.invalid/", None, None).err();
        assert_eq!(e.as_deref(), Some("server not found (no internet?)"));
    }
}
