//! HTTPS requests on WinHTTP (Windows' own TLS), see net.rs.

use super::wide;
use crate::net::{Opts, Response};

/// `sink`: the body goes there in pieces (with the full size, 0 = unknown)
/// instead of into the response.
#[allow(clippy::type_complexity)]
pub fn send(method: &str, url: &str, bearer: Option<&str>, body: Option<&str>, o: &Opts, mut sink: Option<&mut dyn FnMut(&[u8], u64) -> Result<(), String>>) -> Result<Response, String> {
    use windows_sys::Win32::Networking::WinHttp::*;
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
