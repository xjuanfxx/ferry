//! What Ferry reads and writes in the Windows registry: starting with
//! Windows, its proxy and light or dark settings, and the browsers.

use super::{var_dir, wide};
use std::path::{Path, PathBuf};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NET: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

fn get_string(key: &str, name: &str) -> Option<String> {
    let (k, n) = (wide(key), wide(name));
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
    let (k, n) = (wide(key), wide(name));
    let mut v: u32 = 0;
    let mut size: u32 = 4;
    let st = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as *mut _, &mut size)
    };
    (st == 0).then_some(v)
}

/// Does Ferry start with Windows?
pub fn autostart() -> bool {
    get_string(RUN, "Ferry").is_some()
}

pub fn set_autostart(on: bool) {
    let (k, n) = (wide(RUN), wide("Ferry"));
    unsafe {
        if on {
            let Ok(exe) = std::env::current_exe() else { return };
            let v = wide(&format!("\"{}\" --background", exe.display()));
            RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), REG_SZ, v.as_ptr() as *const _, (v.len() * 2) as u32);
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr());
        }
    }
}

/// Nothing to do: the installer keeps the path right.
pub fn refresh_autostart() {}

/// The proxy set by hand in Windows (Settings → Network → Proxy), if on.
/// Automatic scripts (PAC) can't be used by aria2.
pub fn proxy_setting() -> Option<String> {
    if get_dword(NET, "ProxyEnable")? == 0 {
        return None;
    }
    get_string(NET, "ProxyServer")
}

/// Windows' "app mode" (Settings → Personalization → Colors).
pub fn light_mode() -> bool {
    get_dword("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "AppsUseLightTheme") == Some(1)
}

// ---------- browsers ----------

/// The first of `paths` that is installed: its usual folders, then
/// Windows' App Paths (installs on another drive or folder). An App Paths
/// entry counts only if it ends like one of its usual paths: Helium, for
/// one, registers itself as chrome.exe.
pub fn browser_exe(paths: &[&str]) -> Option<PathBuf> {
    let usual = ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|v| var_dir(v))
        .flat_map(|base| paths.iter().map(move |p| base.join(p)))
        .find(|p| p.is_file());
    usual.or_else(|| {
        paths.iter().find_map(|p| {
            let file = p.rsplit('\\').next()?;
            let found = app_path(file)?;
            let ok = found.to_lowercase().ends_with(&p.to_lowercase());
            Some(PathBuf::from(found)).filter(|f| ok && f.is_file())
        })
    })
}

/// The path Windows has registered for an exe name (App Paths), if any.
fn app_path(file: &str) -> Option<String> {
    let key: Vec<u16> = wide(&format!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{file}"));
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut buf = [0u16; 520];
        let mut len = (buf.len() * 2) as u32;
        let r = unsafe { RegGetValueW(root, key.as_ptr(), std::ptr::null(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut len) };
        if r == 0 {
            let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
            let v = String::from_utf16_lossy(&buf[..n]);
            return Some(v.trim_matches('"').to_string());
        }
    }
    None
}

/// Tells every browser of that family where the extension's helper is
/// (`manifest`, for the host called `name`).
pub fn point_browsers(name: &str, manifest: &Path, firefox: bool) {
    let vendors: &[&str] = if firefox {
        // Firefox forks read Mozilla's key unless they renamed it
        // (LibreWolf does on other systems): both, to be sure.
        &["Mozilla", "LibreWolf", "Zen", "Floorp", "Waterfox"]
    } else {
        // Opera reads Chrome's key, Helium and Thorium Chromium's.
        &["Google\\Chrome", "Microsoft\\Edge", "BraveSoftware\\Brave-Browser", "Chromium", "Vivaldi"]
    };
    let v = wide(&manifest.to_string_lossy());
    for vendor in vendors {
        let k = wide(&format!("Software\\{vendor}\\NativeMessagingHosts\\{name}"));
        unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), std::ptr::null(), REG_SZ, v.as_ptr() as *const _, (v.len() * 2) as u32);
        }
    }
}
