//! Keeps aria2-next (the download engine next to ferry.exe) up to date from
//! its own GitHub releases.
//!
//! Only releases with the same major version are taken (a new major could
//! change what Ferry relies on). The new exe is checked against the
//! release's checksums file, tried once with `--version`, and then swapped
//! in: Windows lets a running exe be renamed, so the old one moves to
//! `aria2-next.exe.old` and the worker restarts the engine once nothing is
//! downloading (see `Cmd::RestartEngine` in aria2.rs).

use std::path::{Path, PathBuf};
use std::process::Command;

pub const REPO: &str = "AnInsomniacy/aria2-next";

#[cfg(target_arch = "aarch64")]
const ARCH: &str = "windows-arm64";
#[cfg(not(target_arch = "aarch64"))]
const ARCH: &str = "windows-x86_64";

#[derive(Clone)]
pub struct Release {
    pub version: String,
    exe_url: String,
    sums_url: String,
    asset: String,
}

fn quiet(bin: &Path) -> Command {
    let mut c = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// "aria2-next version 3.1.3" -> "3.1.3"
pub fn version_of(bin: &Path) -> Option<String> {
    let out = quiet(bin).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let first = text.lines().next()?;
    let v = first.split("version").nth(1)?.trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// The aria2-next.exe Ferry runs, if it is aria2-next and not a plain aria2c.
pub fn binary() -> Option<PathBuf> {
    crate::aria2::find_binary().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with("aria2-next")))
}

fn major(v: &str) -> Option<u64> {
    v.trim().trim_start_matches(['v', 'V']).split('.').next()?.parse().ok()
}

/// The latest aria2-next if it is newer than `current` and has the same major version.
pub fn check(current: &str) -> Result<Option<Release>, String> {
    let r = crate::net::request("GET", &format!("https://api.github.com/repos/{REPO}/releases/latest"), None, None)?;
    if r.status != 200 {
        return Err(format!("HTTP {}", r.status));
    }
    let v = r.json().ok_or("bad answer")?;
    let tag = v.get("tag_name").and_then(|t| t.as_str()).ok_or("no version")?;
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if !crate::update::is_newer(&version, current) || major(&version) != major(current) {
        return Ok(None);
    }
    let asset = |name: &str| -> Option<String> {
        v.get("assets")?
            .as_array()?
            .iter()
            .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))?
            .get("browser_download_url")?
            .as_str()
            .map(str::to_string)
    };
    let exe = format!("aria2-next-{version}-{ARCH}.exe");
    let (Some(exe_url), Some(sums_url)) = (asset(&exe), asset(&format!("aria2-next-{version}-checksums.sha256"))) else {
        return Ok(None); // no Windows build in this release (yet)
    };
    Ok(Some(Release { version, exe_url, sums_url, asset: exe }))
}

/// Downloads, checks and swaps in the new engine. The running one keeps
/// going until the worker restarts it.
pub fn install(rel: &Release, bin: &Path) -> Result<(), String> {
    if !crate::update::from_github(&rel.exe_url) || !crate::update::from_github(&rel.sums_url) {
        return Err("unexpected download address".into());
    }
    let sums = crate::net::fetch(&rel.sums_url, 64 << 10)?;
    let want = crate::update::checksum_for(&String::from_utf8_lossy(&sums), &rel.asset).ok_or("no checksum for the engine")?;
    let data = crate::net::fetch(&rel.exe_url, 100 << 20)?;
    if crate::update::sha256_hex(&data).as_deref() != Some(want.as_str()) {
        return Err("the download is damaged (checksum mismatch)".into());
    }
    let dir = bin.parent().ok_or("no folder")?;
    let new = dir.join("aria2-next.exe.new");
    let old = dir.join("aria2-next.exe.old");
    std::fs::write(&new, &data).map_err(|e| e.to_string())?;
    if version_of(&new).as_deref() != Some(rel.version.as_str()) {
        let _ = std::fs::remove_file(&new);
        return Err("the new engine does not start".into());
    }
    let _ = std::fs::remove_file(&old);
    std::fs::rename(bin, &old).map_err(|e| {
        let _ = std::fs::remove_file(&new);
        e.to_string()
    })?;
    if let Err(e) = std::fs::rename(&new, bin) {
        let _ = std::fs::rename(&old, bin);
        return Err(e.to_string());
    }
    Ok(())
}

/// Puts the previous engine back (the new one did not start).
pub fn roll_back(bin: &Path) -> bool {
    let old = bin.with_file_name("aria2-next.exe.old");
    old.is_file() && std::fs::remove_file(bin).is_ok() && std::fs::rename(&old, bin).is_ok()
}

/// Leftovers of an earlier swap, once nothing runs them.
pub fn clean_up(bin: &Path) {
    for n in ["aria2-next.exe.old", "aria2-next.exe.new"] {
        let _ = std::fs::remove_file(bin.with_file_name(n));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn majors() {
        assert_eq!(super::major("3.1.3"), Some(3));
        assert_eq!(super::major("v4.0"), Some(4));
    }
}
