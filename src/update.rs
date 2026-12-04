//! Looks for a newer Ferry on GitHub Releases (WinHTTP, so no TLS library is
//! bundled). Nothing is downloaded: the user gets a card that opens the page.

pub const REPO: &str = "xjuanfxx/ferry";

pub struct Release {
    pub version: String,
    pub url: String,
}

/// "v1.2.3" or "1.2" -> [1, 2, 3]
fn parse(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).map_while(|p| p.parse().ok()).collect()
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    let (a, b) = (parse(latest), parse(current));
    if a.is_empty() {
        return false;
    }
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// The latest release if it is newer than this build.
pub fn check() -> Option<Release> {
    let body = get("api.github.com", &format!("/repos/{REPO}/releases/latest"))?;
    let v: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let tag = v.get("tag_name")?.as_str()?.to_string();
    let url = v.get("html_url").and_then(|u| u.as_str()).map(str::to_string).unwrap_or_else(|| format!("https://github.com/{REPO}/releases/latest"));
    if is_newer(&tag, env!("CARGO_PKG_VERSION")) {
        Some(Release { version: tag, url })
    } else {
        None
    }
}

#[cfg(windows)]
fn get(host: &str, path: &str) -> Option<Vec<u8>> {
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
    unsafe {
        let agent = wide(concat!("Ferry/", env!("CARGO_PKG_VERSION")));
        let session = H(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0));
        if session.0.is_null() {
            return None;
        }
        WinHttpSetTimeouts(session.0, 5000, 5000, 8000, 8000);
        let conn = H(WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0));
        if conn.0.is_null() {
            return None;
        }
        let verb = wide("GET");
        let req = H(WinHttpOpenRequest(conn.0, verb.as_ptr(), wide(path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if req.0.is_null() {
            return None;
        }
        let headers = wide("Accept: application/vnd.github+json\r\n");
        if WinHttpSendRequest(req.0, headers.as_ptr(), u32::MAX, std::ptr::null(), 0, 0, 0) == 0 {
            return None;
        }
        if WinHttpReceiveResponse(req.0, std::ptr::null_mut()) == 0 {
            return None;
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
        if status != 200 {
            return None;
        }
        let mut body = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req.0, &mut avail) == 0 || avail == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + avail as usize, 0);
            let mut read: u32 = 0;
            if WinHttpReadData(req.0, body[start..].as_mut_ptr() as *mut _, avail, &mut read) == 0 {
                return None;
            }
            body.truncate(start + read as usize);
            if body.len() > 4 << 20 {
                return None;
            }
        }
        Some(body)
    }
}

#[cfg(not(windows))]
fn get(_host: &str, _path: &str) -> Option<Vec<u8>> {
    None
}
