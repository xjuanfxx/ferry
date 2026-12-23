//! Starting with the system (Settings → General), and the system's proxy.
//! On Windows the installer writes the same Run value, so both switches agree.

pub use crate::sys::{autostart as enabled, set_autostart as set};

/// The proxy set by hand in the system's settings, as a proxy URL.
pub fn system_proxy() -> Option<String> {
    parse_proxy(&crate::sys::proxy_setting()?)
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
