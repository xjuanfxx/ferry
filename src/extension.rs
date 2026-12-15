//! The browser extension travels inside ferry.exe. Settings → Browser writes
//! it to a folder next to Ferry's settings and opens the browser's extensions
//! page, so the user only has to load that folder (until it is in the stores).

use std::path::PathBuf;

const SHARED: &[(&str, &[u8])] = &[
    ("background.js", include_bytes!("../extension/background.js")),
    ("popup.html", include_bytes!("../extension/popup.html")),
    ("popup.js", include_bytes!("../extension/popup.js")),
    ("content.js", include_bytes!("../extension/content.js")),
    ("icons/16.png", include_bytes!("../extension/icons/16.png")),
    ("icons/32.png", include_bytes!("../extension/icons/32.png")),
    ("icons/48.png", include_bytes!("../extension/icons/48.png")),
    ("icons/128.png", include_bytes!("../extension/icons/128.png")),
];
const CHROME_MANIFEST: &[u8] = include_bytes!("../extension/manifest.json");
const FIREFOX_MANIFEST: &[u8] = include_bytes!("../extension/manifest.firefox.json");

/// A browser Settings → Browser knows: where its exe usually is (under
/// %LOCALAPPDATA%, %ProgramFiles% or %ProgramFiles(x86)%) and the page to
/// open in it.
pub struct Browser {
    pub name: &'static str,
    pub firefox: bool,
    page: &'static str,
    paths: &'static [&'static str],
}

const CHROME_PAGE: &str = "chrome://extensions";
const FIREFOX_PAGE: &str = "about:debugging#/runtime/this-firefox";

/// In order of how common they are.
pub const ALL: &[Browser] = &[
    Browser { name: "Chrome", firefox: false, page: CHROME_PAGE, paths: &["Google\\Chrome\\Application\\chrome.exe"] },
    Browser { name: "Edge", firefox: false, page: "edge://extensions", paths: &["Microsoft\\Edge\\Application\\msedge.exe"] },
    Browser { name: "Firefox", firefox: true, page: FIREFOX_PAGE, paths: &["Mozilla Firefox\\firefox.exe"] },
    Browser { name: "Brave", firefox: false, page: "brave://extensions", paths: &["BraveSoftware\\Brave-Browser\\Application\\brave.exe"] },
    Browser { name: "Opera", firefox: false, page: "opera://extensions", paths: &["Programs\\Opera\\opera.exe"] },
    Browser { name: "Opera GX", firefox: false, page: "opera://extensions", paths: &["Programs\\Opera GX\\opera.exe"] },
    Browser { name: "Vivaldi", firefox: false, page: "vivaldi://extensions", paths: &["Vivaldi\\Application\\vivaldi.exe"] },
    Browser { name: "Zen", firefox: true, page: FIREFOX_PAGE, paths: &["Zen Browser\\zen.exe"] },
    Browser { name: "Helium", firefox: false, page: "helium://extensions", paths: &["imput\\Helium\\Application\\chrome.exe"] },
    Browser { name: "Chromium", firefox: false, page: CHROME_PAGE, paths: &["Chromium\\Application\\chrome.exe"] },
    Browser { name: "LibreWolf", firefox: true, page: FIREFOX_PAGE, paths: &["LibreWolf\\librewolf.exe"] },
    Browser { name: "Floorp", firefox: true, page: FIREFOX_PAGE, paths: &["Ablaze Floorp\\floorp.exe", "Floorp\\floorp.exe"] },
    Browser { name: "Waterfox", firefox: true, page: FIREFOX_PAGE, paths: &["Waterfox\\waterfox.exe"] },
    Browser { name: "Thorium", firefox: false, page: CHROME_PAGE, paths: &["Thorium\\Application\\thorium.exe"] },
];

/// Where that browser is installed, if it is: its usual folders, then
/// Windows' App Paths (installs on another drive or folder). An App Paths
/// entry counts only if it ends like one of its usual paths: Helium, for
/// one, registers itself as chrome.exe.
pub fn exe(b: &Browser) -> Option<PathBuf> {
    let usual = ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|v| std::env::var_os(v))
        .flat_map(|base| b.paths.iter().map(move |p| PathBuf::from(&base).join(p)))
        .find(|p| p.is_file());
    usual.or_else(|| {
        b.paths.iter().find_map(|p| {
            let file = p.rsplit('\\').next()?;
            let found = app_path(file)?;
            let ok = found.to_lowercase().ends_with(&p.to_lowercase());
            Some(PathBuf::from(found)).filter(|f| ok && f.is_file())
        })
    })
}

/// The path Windows has registered for an exe name (App Paths), if any.
#[cfg(windows)]
fn app_path(file: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let key: Vec<u16> = format!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{file}").encode_utf16().chain(Some(0)).collect();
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

#[cfg(not(windows))]
fn app_path(_: &str) -> Option<String> {
    None
}

/// The installed ones, as indexes into ALL.
pub fn installed() -> Vec<usize> {
    (0..ALL.len()).filter(|&i| exe(&ALL[i]).is_some()).collect()
}

/// Writes the extension for that browser family and returns its folder.
pub fn unpack(data_dir: &std::path::Path, ff: bool) -> Result<PathBuf, String> {
    let dir = data_dir.join(if ff { "extension-firefox" } else { "extension-chrome" });
    std::fs::create_dir_all(dir.join("icons")).map_err(|e| e.to_string())?;
    for (name, data) in SHARED {
        std::fs::write(dir.join(name), data).map_err(|e| e.to_string())?;
    }
    std::fs::write(dir.join("manifest.json"), if ff { FIREFOX_MANIFEST } else { CHROME_MANIFEST }).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// After an update: rewrite the extension folders written before, if this
/// Ferry carries a different extension. The browser loads the new files when
/// it restarts (or with Reload on its extensions page).
pub fn refresh(data_dir: &std::path::Path) {
    for (folder, manifest, ff) in [("extension-chrome", CHROME_MANIFEST, false), ("extension-firefox", FIREFOX_MANIFEST, true)] {
        let dir = data_dir.join(folder);
        let Ok(old) = std::fs::read(dir.join("manifest.json")) else { continue };
        let stale = old != manifest || SHARED.iter().any(|(name, data)| std::fs::read(dir.join(name)).ok().as_deref() != Some(*data));
        if stale {
            let _ = unpack(data_dir, ff);
        }
    }
}

/// Starts dragging the folder, as if from Explorer, so it can be dropped on
/// a Chromium browser's extensions page (with developer mode on, a dropped
/// folder loads as an unpacked extension). Returns when the drag ends.
#[cfg(windows)]
pub fn drag(path: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::core::GUID;
    use windows_sys::Win32::System::Ole::{OleInitialize, DROPEFFECT_COPY};
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFindLastID, ILFree, SHCreateDataObject, SHDoDragDrop};
    const IID_IDATAOBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);
    let wide = |p: &std::path::Path| p.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let Some(parent) = path.parent() else { return };
    unsafe {
        OleInitialize(std::ptr::null());
        let folder = ILCreateFromPathW(wide(parent).as_ptr());
        let full = ILCreateFromPathW(wide(path).as_ptr());
        if !folder.is_null() && !full.is_null() {
            let items = [ILFindLastID(full) as *const _];
            let mut obj: *mut std::ffi::c_void = std::ptr::null_mut();
            if SHCreateDataObject(folder, 1, items.as_ptr(), std::ptr::null_mut(), &IID_IDATAOBJECT, &mut obj) >= 0 && !obj.is_null() {
                let mut effect = 0;
                SHDoDragDrop(std::ptr::null_mut(), obj, std::ptr::null_mut(), DROPEFFECT_COPY, &mut effect);
                // IUnknown::Release, the third entry of the vtable.
                let vtbl = *(obj as *const *const usize);
                let release: extern "system" fn(*mut std::ffi::c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
                release(obj);
            }
        }
        ILFree(folder);
        ILFree(full);
    }
}

#[cfg(not(windows))]
pub fn drag(_: &std::path::Path) {}

/// Its extensions page (helium://, edge://, …; Firefox: the debugging page).
pub fn page(b: &Browser) -> &'static str {
    b.page
}

/// Ferry's page on addons.mozilla.org (the site picks the visitor's language).
pub const AMO: &str = "https://addons.mozilla.org/firefox/addon/ferry/";

/// The Firefox extension signed by Mozilla, from this version's release
/// (checked against its SHA256SUMS.txt), saved next to Ferry's settings.
/// Firefox keeps a signed extension installed; the unsigned folder only
/// loads until the browser closes.
pub fn signed_xpi(data_dir: &std::path::Path) -> Result<PathBuf, String> {
    const NAME: &str = "ferry-extension-firefox.xpi";
    let base = format!("https://github.com/{}/releases/download/v{}", crate::update::REPO, env!("CARGO_PKG_VERSION"));
    let path = data_dir.join(NAME);
    let part = data_dir.join(format!("{NAME}.part"));
    let sums = crate::net::fetch(&format!("{base}/SHA256SUMS.txt"), 256 << 10)?;
    let want = crate::update::checksum_for(&String::from_utf8_lossy(&sums), NAME).ok_or("no signed extension for this version")?;
    let ok = |p: &std::path::Path| std::fs::read(p).ok().and_then(|d| crate::update::sha256_hex(&d)).as_deref() == Some(want.as_str());
    if ok(&path) {
        return Ok(path);
    }
    crate::net::download_to(&format!("{base}/{NAME}"), &part, |_| {})?;
    if !ok(&part) {
        let _ = std::fs::remove_file(&part);
        return Err("the download is damaged (checksum mismatch)".into());
    }
    std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    Ok(path)
}
