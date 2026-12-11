//! Looks for a newer Ferry on GitHub Releases (through net.rs, on WinHTTP, so
//! no TLS library is bundled).
//!
//! An installed Ferry (one in %LOCALAPPDATA%\Programs\Ferry, put there by
//! Ferry-Setup.exe) updates itself in one click: it downloads the new
//! Ferry-Setup.exe, checks it against the release's SHA256SUMS.txt and runs it
//! with `--update`, which closes Ferry, installs and opens it again. A copy
//! run from a zip only gets a card that opens the release page.

pub const REPO: &str = "xjuanfxx/ferry";
const SETUP: &str = "Ferry-Setup.exe";

pub struct Release {
    pub version: String,
    pub url: String,
    /// Download links of Ferry-Setup.exe and SHA256SUMS.txt, when the release has them.
    pub setup: Option<(String, String)>,
    /// What's new: the first points of the release notes.
    pub notes: Vec<String>,
}

/// The bullet points of release notes (Markdown), as plain text: bold, code
/// and links stripped. At most `max`.
pub fn highlights(body: &str, max: usize) -> Vec<String> {
    body.lines()
        .filter_map(|l| l.trim().strip_prefix("- ").or_else(|| l.trim().strip_prefix("* ")))
        .map(|l| {
            // [text](url) -> text
            let mut out = String::new();
            let mut rest = l;
            while let Some(i) = rest.find('[') {
                out.push_str(&rest[..i]);
                let after = &rest[i + 1..];
                match (after.find("]("), after.find(')')) {
                    (Some(j), Some(k)) if k > j => {
                        out.push_str(&after[..j]);
                        rest = &after[k + 1..];
                    }
                    _ => {
                        out.push('[');
                        rest = after;
                    }
                }
            }
            out.push_str(rest);
            let out = out.replace("**", "").replace('`', "").replace('*', "");
            // Keep the first sentence: the lead of each point.
            match out.find(". ") {
                Some(i) if i > 20 => out[..=i].to_string(),
                _ => out,
            }
        })
        .filter(|l| !l.is_empty())
        .take(max)
        .collect()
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

/// The latest release if it is newer than this build (`Ok(None)`: up to date).
pub fn check() -> Result<Option<Release>, String> {
    let r = crate::net::request("GET", &format!("https://api.github.com/repos/{REPO}/releases/latest"), None, None)?;
    // No release published yet.
    if r.status == 404 {
        return Ok(None);
    }
    if r.status != 200 {
        return Err(format!("HTTP {}", r.status));
    }
    let v = r.json().ok_or("bad answer")?;
    let tag = v.get("tag_name").and_then(|t| t.as_str()).ok_or("no version")?.to_string();
    if !is_newer(&tag, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let url = v.get("html_url").and_then(|u| u.as_str()).map(str::to_string).unwrap_or_else(|| format!("https://github.com/{REPO}/releases/latest"));
    let asset = |name: &str| -> Option<String> {
        v.get("assets")?
            .as_array()?
            .iter()
            .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))?
            .get("browser_download_url")?
            .as_str()
            .map(str::to_string)
    };
    let setup = asset(SETUP).zip(asset("SHA256SUMS.txt"));
    let notes = highlights(v.get("body").and_then(|b| b.as_str()).unwrap_or(""), 4);
    Ok(Some(Release { version: tag, url, setup, notes }))
}

/// Is this ferry.exe the one Ferry-Setup.exe installed?
pub fn installed() -> bool {
    let (Ok(exe), Some(local)) = (std::env::current_exe(), std::env::var_os("LOCALAPPDATA")) else { return false };
    let dir = std::path::Path::new(&local).join("Programs").join("Ferry");
    let same = |a: &std::path::Path, b: &std::path::Path| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
    exe.parent().is_some_and(|p| same(p, &dir)) && dir.join(SETUP).is_file()
}

/// Downloads and checks the new installer, then starts it. The caller quits
/// Ferry right after, so the installer can replace it.
/// Only files from GitHub's own release downloads.
pub fn from_github(url: &str) -> bool {
    url.starts_with("https://github.com/") || url.starts_with("https://objects.githubusercontent.com/")
}

pub fn download_and_run(setup_url: &str, sums_url: &str, version: &str) -> Result<(), String> {
    if !from_github(setup_url) || !from_github(sums_url) {
        return Err("unexpected download address".into());
    }
    let sums = crate::net::fetch(sums_url, 64 << 10)?;
    let want = checksum_for(&String::from_utf8_lossy(&sums), SETUP).ok_or("no checksum for the installer")?;
    let data = crate::net::fetch(setup_url, 200 << 20)?;
    if sha256_hex(&data).as_deref() != Some(want.as_str()) {
        return Err("the download is damaged (checksum mismatch)".into());
    }
    // The version goes in a file name: digits and dots only.
    let version: String = version.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
    let path = std::env::temp_dir().join(format!("Ferry-Setup-{version}.exe"));
    std::fs::write(&path, &data).map_err(|e| e.to_string())?;
    std::process::Command::new(&path).arg("--update").spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// The hash for `file` in a `sha256sum`-style list ("<hash>  <name>").
pub fn checksum_for(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (h, name) = l.trim().split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file).then(|| h.to_lowercase())
    })
}

#[cfg(windows)]
pub fn sha256_hex(data: &[u8]) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut out = [0u8; 32];
    let st = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, data.as_ptr(), data.len() as u32, out.as_mut_ptr(), 32) };
    (st == 0).then(|| out.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(not(windows))]
pub fn sha256_hex(_: &[u8]) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes() {
        let body = "<p>img</p>
### New
- **Sounds.** A short tap when it starts.
- Minimize on the [*Add download*](x) window

| a | b |";
        assert_eq!(highlights(body, 4), vec!["Sounds. A short tap when it starts.", "Minimize on the Add download window"]);
    }

    #[test]
    fn versions() {
        assert!(is_newer("v0.3.0", "0.2.0"));
        assert!(is_newer("v0.10", "0.9.9"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("nightly", "0.2.0"));
        // A light fix release: tag v0.1.7.1, built as 0.1.7+1.
        assert!(is_newer("v0.1.7.1", "0.1.7"));
        assert!(!is_newer("v0.1.7.1", "0.1.7+1"));
        assert!(is_newer("v0.1.8", "0.1.7+1"));
    }

    #[test]
    fn sha256_of_abc() {
        assert_eq!(sha256_hex(b"abc").as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
    }
}
