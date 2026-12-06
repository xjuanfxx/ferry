//! The browser extension travels inside ferry.exe. Settings → Browser writes
//! it to a folder next to Ferry's settings and opens the browser's extensions
//! page, so the user only has to load that folder (until it is in the stores).

use std::path::PathBuf;

const SHARED: &[(&str, &[u8])] = &[
    ("background.js", include_bytes!("../extension/background.js")),
    ("popup.html", include_bytes!("../extension/popup.html")),
    ("popup.js", include_bytes!("../extension/popup.js")),
    ("icons/16.png", include_bytes!("../extension/icons/16.png")),
    ("icons/32.png", include_bytes!("../extension/icons/32.png")),
    ("icons/48.png", include_bytes!("../extension/icons/48.png")),
    ("icons/128.png", include_bytes!("../extension/icons/128.png")),
];
const CHROME_MANIFEST: &[u8] = include_bytes!("../extension/manifest.json");
const FIREFOX_MANIFEST: &[u8] = include_bytes!("../extension/manifest.firefox.json");

/// 0 Chrome · 1 Edge · 2 Brave / Vivaldi · 3 Firefox
pub fn is_firefox(browser: i32) -> bool {
    browser == 3
}

/// Writes the extension for that browser family and returns its folder.
pub fn unpack(data_dir: &std::path::Path, browser: i32) -> Result<PathBuf, String> {
    let ff = is_firefox(browser);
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
    for (folder, manifest, browser) in [("extension-chrome", CHROME_MANIFEST, 0), ("extension-firefox", FIREFOX_MANIFEST, 3)] {
        let dir = data_dir.join(folder);
        let Ok(old) = std::fs::read(dir.join("manifest.json")) else { continue };
        let stale = old != manifest || SHARED.iter().any(|(name, data)| std::fs::read(dir.join(name)).ok().as_deref() != Some(*data));
        if stale {
            let _ = unpack(data_dir, browser);
        }
    }
}

/// Opens the browser on its extensions page (or Firefox's debugging page).
pub fn open_browser(browser: i32) {
    let (exe, page) = match browser {
        1 => ("msedge", "edge://extensions"),
        2 => ("brave", "brave://extensions"),
        3 => ("firefox", "about:debugging#/runtime/this-firefox"),
        _ => ("chrome", "chrome://extensions"),
    };
    // `start` finds the browser through Windows' App Paths.
    let mut cmd = std::process::Command::new("cmd");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(format!("/c start \"\" {exe} \"{page}\""));
        cmd.creation_flags(0x0800_0000);
    }
    let _ = cmd.spawn();
}
