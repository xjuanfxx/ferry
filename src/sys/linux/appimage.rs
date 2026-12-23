//! What Ferry does when it runs as an AppImage: one file the user keeps
//! wherever they like, mounted read-only while it's open.

use super::{data_dir, desktop, xdg, FOLDER};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The name it has in Ferry's releases.
pub const UPDATE_FILE: &str = "Ferry-x86_64.AppImage";

/// The AppImage this Ferry runs from. APPIMAGE alone won't do: a program
/// started from another AppImage (a terminal, an editor) gets that one's.
pub fn appimage() -> Option<PathBuf> {
    let mounted = PathBuf::from(std::env::var_os("APPDIR")?);
    let file = PathBuf::from(std::env::var_os("APPIMAGE")?);
    let ours = std::env::current_exe().ok()?.starts_with(mounted.canonicalize().ok()?);
    (ours && file.is_file()).then_some(file)
}

/// The program to start Ferry with: the one that stays when it closes.
pub fn own_exe() -> std::io::Result<PathBuf> {
    appimage().map_or_else(std::env::current_exe, Ok)
}

// ---------- libraries ----------

/// Loads what winit looks for by name and this system doesn't have; the
/// AppImage carries it. Only that: the system's own is always better.
pub fn load_missing() {
    use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_NOW};
    let Some(dir) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.parent()?.join("lib"))).filter(|d| d.is_dir()) else { return };
    let has = |name: &str| unsafe { Library::open(Some(name), RTLD_NOW) }.is_ok();
    // The last one of each list is the one that matters. The xkbcommon ones
    // share their insides: both from the same place.
    for list in [
        &["libxkbcommon.so.0", "libxcb-xkb.so.1", "libxkbcommon-x11.so.0"][..],
        &["libXrender.so.1", "libXfixes.so.3", "libXcursor.so.1"],
        &["libXext.so.6", "libXi.so.6"],
    ] {
        if list.last().is_some_and(|n| has(n)) {
            continue;
        }
        for name in list {
            if let Ok(l) = unsafe { Library::open(Some(dir.join(name)), RTLD_NOW | RTLD_GLOBAL) } {
                // Kept for the life of the process on purpose.
                std::mem::forget(l);
            }
        }
    }
}

// ---------- updates ----------

/// Can Ferry put a new version in its place?
pub fn can_update() -> bool {
    use rustix::fs::{access, Access};
    appimage().is_some_and(|f| f.parent().is_some_and(|d| access(d, Access::WRITE_OK).is_ok()))
}

/// Puts the new AppImage (already checked) where this one is and starts it;
/// it waits for this Ferry to close.
pub fn start_update(data: &[u8], version: &str) -> Result<(), String> {
    let file = appimage().ok_or("not an AppImage")?;
    replace(&file, data, version)?;
    Command::new(&file).arg("--after-update").stdin(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

fn replace(file: &Path, data: &[u8], version: &str) -> Result<(), String> {
    let mut new = file.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new);
    let put = || {
        std::fs::write(&new, data).map_err(|e| e.to_string())?;
        super::allow_run(&new);
        // Does it run on this system?
        let out = Command::new(&new).arg("--version").stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
        if String::from_utf8_lossy(&out.stdout).trim() != version {
            return Err("the new version does not start".to_string());
        }
        // Over the one in use: what is open keeps working until it closes.
        std::fs::rename(&new, file).map_err(|e| e.to_string())
    };
    put().inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

/// Where a newer aria2-next goes: the AppImage can't be written to.
pub fn engine_home() -> Option<PathBuf> {
    appimage()?;
    Some(data_dir()?.join("engine"))
}

// ---------- the desktop's menu ----------

fn menu_file() -> Option<PathBuf> {
    Some(xdg("XDG_DATA_HOME", ".local/share")?.join("applications").join(format!("{FOLDER}.desktop")))
}

/// Ferry in the desktop's menu, and offered for magnet links and .torrent
/// files (the desktop asks which program to use if there are more).
pub fn set_menu(on: bool) {
    // A test copy leaves the user's menu alone.
    if std::env::var_os("FERRY_PORT").is_some() {
        return;
    }
    let Some(p) = menu_file() else { return };
    if on {
        let Ok(exe) = own_exe() else { return };
        let text = desktop::entry(
            &exe,
            "%U",
            "GenericName=Download manager\nGenericName[es]=Gestor de descargas\nCategories=Network;FileTransfer;\nMimeType=x-scheme-handler/magnet;application/x-bittorrent;\n",
        );
        if std::fs::read_to_string(&p).is_ok_and(|t| t == text) {
            return;
        }
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if std::fs::write(&p, text).is_err() {
            return;
        }
    } else if std::fs::remove_file(&p).is_err() {
        return;
    }
    // So the magnet links find it (or stop finding it) now.
    if let Some(d) = p.parent() {
        let _ = Command::new("update-desktop-database").arg(d).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_itself() {
        let dir = std::env::temp_dir().join(format!("ferry-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Ferry.AppImage");
        std::fs::write(&file, "old").unwrap();
        let left = || std::fs::read_dir(&dir).unwrap().count();
        // One that doesn't run, or is another version: the old one stays.
        assert!(replace(&file, b"#!/bin/sh\nexit 1\n", "0.7.0").is_err());
        assert!(replace(&file, b"#!/bin/sh\necho 0.6.0\n", "0.7.0").is_err());
        assert_eq!((std::fs::read(&file).unwrap(), left()), (b"old".to_vec(), 1));
        let new = b"#!/bin/sh\necho 0.7.0\n";
        replace(&file, new, "0.7.0").unwrap();
        assert_eq!((std::fs::read(&file).unwrap(), left()), (new.to_vec(), 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_its_own_appimage() {
        // The tests don't run from one, whatever started them.
        assert_eq!(appimage(), None);
    }
}
