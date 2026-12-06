//! Start with Windows (Settings → General), and Windows' own proxy setting.
//! The installer writes the same Run value, so both switches agree.

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NET: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn get_string(key: &str, name: &str) -> Option<String> {
        let (k, n) = (w(key), w(name));
        let mut size: u32 = 0;
        let st = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) };
        if st != 0 || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let st = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut size)
        };
        if st != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    fn get_dword(key: &str, name: &str) -> Option<u32> {
        let (k, n) = (w(key), w(name));
        let mut v: u32 = 0;
        let mut size: u32 = 4;
        let st = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as *mut _, &mut size)
        };
        (st == 0).then_some(v)
    }

    pub fn enabled() -> bool {
        get_string(RUN, "Ferry").is_some()
    }

    pub fn set(on: bool) {
        let (k, n) = (w(RUN), w("Ferry"));
        unsafe {
            if on {
                let Ok(exe) = std::env::current_exe() else { return };
                let v = w(&format!("\"{}\" --background", exe.display()));
                RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), REG_SZ, v.as_ptr() as *const _, (v.len() * 2) as u32);
            } else {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr());
            }
        }
    }

    /// The proxy set by hand in Windows (Settings → Network → Proxy), if on.
    /// Automatic scripts (PAC) can't be used by aria2.
    pub fn system_proxy() -> Option<String> {
        if get_dword(NET, "ProxyEnable")? == 0 {
            return None;
        }
        super::parse_proxy(&get_string(NET, "ProxyServer")?)
    }
}

#[cfg(windows)]
pub use imp::{enabled, set, system_proxy};

#[cfg(not(windows))]
pub fn enabled() -> bool {
    false
}
#[cfg(not(windows))]
pub fn set(_: bool) {}
#[cfg(not(windows))]
pub fn system_proxy() -> Option<String> {
    None
}

/// Windows' ProxyServer value → a proxy URL for aria2. It is either
/// "host:port" for everything or "http=h:p;https=h:p;socks=h:p".
pub fn parse_proxy(v: &str) -> Option<String> {
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    if !v.contains('=') {
        return Some(if v.contains("://") { v.to_string() } else { format!("http://{v}") });
    }
    let entries: Vec<(String, String)> = v
        .split(';')
        .filter_map(|e| e.split_once('='))
        .map(|(k, a)| (k.trim().to_ascii_lowercase(), a.trim().to_string()))
        .filter(|(_, a)| !a.is_empty())
        .collect();
    for want in ["https", "http", "socks"] {
        if let Some((_, a)) = entries.iter().find(|(k, _)| k == want) {
            let a = a.split("://").last().unwrap_or(a);
            return Some(if want == "socks" { format!("socks5://{a}") } else { format!("http://{a}") });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxies() {
        assert_eq!(parse_proxy("10.0.0.1:8080").as_deref(), Some("http://10.0.0.1:8080"));
        assert_eq!(parse_proxy("http=a:1;https=b:2").as_deref(), Some("http://b:2"));
        assert_eq!(parse_proxy("socks=s:1080").as_deref(), Some("socks5://s:1080"));
        assert_eq!(parse_proxy("ftp=f:21").as_deref(), None);
        assert_eq!(parse_proxy(" ").as_deref(), None);
    }
}
