//! The browser extension travels inside ferry.exe. Settings → Browser writes
//! it to a folder next to Ferry's settings and opens the browser's extensions
//! page, so the user only has to load that folder (until it is in the stores).

use crate::sys::pick;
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

/// A browser Settings → Browser knows: where it usually is (on Windows,
/// under %LOCALAPPDATA%, %ProgramFiles% or %ProgramFiles(x86)%; on Linux, its
/// commands and its Flatpak) and the page to open in it.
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
    Browser { name: "Chrome", firefox: false, page: CHROME_PAGE, paths: pick(&["Google\\Chrome\\Application\\chrome.exe"], &["google-chrome-stable", "google-chrome", "com.google.Chrome"]) },
    Browser { name: "Edge", firefox: false, page: "edge://extensions", paths: pick(&["Microsoft\\Edge\\Application\\msedge.exe"], &["microsoft-edge-stable", "microsoft-edge", "com.microsoft.Edge"]) },
    Browser { name: "Firefox", firefox: true, page: FIREFOX_PAGE, paths: pick(&["Mozilla Firefox\\firefox.exe"], &["firefox", "firefox-esr", "org.mozilla.firefox"]) },
    Browser { name: "Brave", firefox: false, page: "brave://extensions", paths: pick(&["BraveSoftware\\Brave-Browser\\Application\\brave.exe"], &["brave-browser", "brave", "brave-browser-stable", "com.brave.Browser"]) },
    Browser { name: "Opera", firefox: false, page: "opera://extensions", paths: pick(&["Programs\\Opera\\opera.exe"], &["opera", "com.opera.Opera"]) },
    Browser { name: "Opera GX", firefox: false, page: "opera://extensions", paths: pick(&["Programs\\Opera GX\\opera.exe"], &["opera-gx"]) },
    Browser { name: "Vivaldi", firefox: false, page: "vivaldi://extensions", paths: pick(&["Vivaldi\\Application\\vivaldi.exe"], &["vivaldi-stable", "vivaldi", "com.vivaldi.Vivaldi"]) },
    Browser { name: "Zen", firefox: true, page: FIREFOX_PAGE, paths: pick(&["Zen Browser\\zen.exe"], &["zen-browser", "zen", "app.zen_browser.zen"]) },
    Browser { name: "Helium", firefox: false, page: "helium://extensions", paths: pick(&["imput\\Helium\\Application\\chrome.exe"], &["helium-browser", "helium"]) },
    Browser { name: "Chromium", firefox: false, page: CHROME_PAGE, paths: pick(&["Chromium\\Application\\chrome.exe"], &["chromium", "chromium-browser", "org.chromium.Chromium"]) },
    Browser { name: "LibreWolf", firefox: true, page: FIREFOX_PAGE, paths: pick(&["LibreWolf\\librewolf.exe"], &["librewolf", "io.gitlab.librewolf-community"]) },
    Browser { name: "Floorp", firefox: true, page: FIREFOX_PAGE, paths: pick(&["Ablaze Floorp\\floorp.exe", "Floorp\\floorp.exe"], &["floorp", "one.ablaze.floorp"]) },
    Browser { name: "Waterfox", firefox: true, page: FIREFOX_PAGE, paths: pick(&["Waterfox\\waterfox.exe"], &["waterfox", "net.waterfox.waterfox"]) },
    Browser { name: "Thorium", firefox: false, page: CHROME_PAGE, paths: pick(&["Thorium\\Application\\thorium.exe"], &["thorium-browser", "thorium"]) },
];

/// Where that browser is installed, if it is.
pub fn exe(b: &Browser) -> Option<PathBuf> {
    crate::sys::browser_exe(b.paths)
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
pub fn drag(path: &std::path::Path) {
    crate::drag::start(&[path.to_path_buf()]);
}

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
