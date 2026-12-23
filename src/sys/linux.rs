//! Linux. Folders, opening things and the names of each program's build are
//! real; what still does nothing says so, and Ferry works without it (see
//! ROADMAP.md).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::checksum::Alg;
use crate::net::{Opts, Response};

/// Ferry's folder name: another program called "ferry" exists on Linux.
const FOLDER: &str = "io.github.xjuanfxx.Ferry";

// ---------- names and folders ----------

/// Between the folders of a path.
pub const SEP: &str = "/";

/// A path the way the system writes it.
pub fn native(path: &str) -> String {
    path.to_string()
}

/// A program's file name.
pub fn exe(name: &str) -> String {
    name.to_string()
}

/// An XDG folder: its variable, else that place in the user's home.
fn xdg(var: &str, home: &str) -> Option<PathBuf> {
    let set = std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute());
    set.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(home)))
}

/// Ferry's settings and history.
pub fn config_dir() -> Option<PathBuf> {
    Some(xdg("XDG_CONFIG_HOME", ".config")?.join(FOLDER))
}

/// What Ferry downloads for itself.
pub fn data_dir() -> Option<PathBuf> {
    Some(xdg("XDG_DATA_HOME", ".local/share")?.join(FOLDER))
}

/// Where downloads go until the user picks another folder.
pub fn downloads_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Downloads"))
}

/// There is no installer on Linux.
pub fn install_dir() -> Option<PathBuf> {
    None
}

/// An installed 7-Zip, for when there's none next to Ferry.
pub fn seven_zip_places() -> Vec<PathBuf> {
    ["/usr/bin/7zz", "/usr/bin/7z"].map(PathBuf::from).to_vec()
}

pub fn tar() -> PathBuf {
    "tar".into()
}

// ---------- the builds each program has for Linux ----------

/// aria2-next's name for this system, as in its releases.
#[cfg(target_arch = "aarch64")]
pub const ENGINE_BUILD: &str = "linux-aarch64";
#[cfg(not(target_arch = "aarch64"))]
pub const ENGINE_BUILD: &str = "linux-x86_64";
pub const YTDLP_BUILD: &str = "yt-dlp_linux.zip";
pub const FFMPEG_BUILD: &str = "ffmpeg-master-latest-linux64-gpl-shared.tar.xz";
/// What Ferry needs from that archive.
pub const FFMPEG_FILES: &[&str] = &["*/bin/*", "*/lib/*"];
pub const DENO_BUILD: &str = "deno-x86_64-unknown-linux-gnu.zip";

// ---------- programs ----------

/// Programs don't open a console of their own here.
pub fn hide_console(_: &mut Command) {}

/// Not done yet: a lower priority.
pub fn hide_console_low(_: &mut Command) {}

/// Not done yet: what the process started (ffmpeg) isn't ended with it.
pub fn kill_tree(pid: u32) {
    let _ = Command::new("kill").arg(pid.to_string()).status();
}

/// Opens a file, a folder or a web page with whatever the user has for it.
pub fn open(target: &str) {
    let _ = Command::new("xdg-open").arg(target).stdin(Stdio::null()).spawn();
}

/// Opens a file's folder. Not done yet: selecting the file in it.
pub fn show_in_folder(path: &str) {
    if let Some(dir) = Path::new(path).parent() {
        open(&dir.to_string_lossy());
    }
}

/// Starts Ferry in the background.
pub fn start_hidden(exe: &Path, _marker: impl FnOnce() -> Option<PathBuf>) {
    let mut cmd = Command::new(exe);
    let _ = cmd.arg("--background").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// Not done yet: a second Ferry isn't noticed.
pub fn claim_instance(_name: &str) -> bool {
    true
}

/// Not done yet.
pub fn instance_running(_name: &str) -> bool {
    false
}

// ---------- disk ----------

/// Not done yet: free and total bytes on the drive that holds `dir`.
pub fn disk_space(_dir: &str) -> Option<(u64, u64)> {
    None
}

/// Files are hidden by their name here, not by a mark.
pub fn hide_file(_: &Path) {}

// ---------- screen and windows ----------

/// Slint finds the scale by itself.
pub fn init_scale() -> f32 {
    1.0
}

pub fn screen_size() -> (f32, f32) {
    (f32::MAX, f32::MAX)
}

/// The desktop places the windows (Wayland doesn't let programs do it).
pub fn work_area() -> Option<(f32, f32, f32, f32)> {
    None
}

pub fn screen_scale() -> f32 {
    1.0
}

pub fn taskbar_button(_: &slint::Window) {}

pub fn dress_window(_: &slint::Window, _popup: bool) -> bool {
    true
}

pub fn recolor() {}

/// Not done yet: the desktop's light or dark setting.
pub fn light_mode() -> bool {
    false
}

/// Not done yet: dragging files out of Ferry.
pub fn drag_files(_: &[PathBuf]) {}

// ---------- power and sound ----------

/// Not done yet.
pub fn sleep() {}

/// Not done yet.
pub fn shut_down() {}

/// Not done yet.
pub fn play_wav(_: &'static [u8]) {}

// ---------- settings of the system ----------

/// Not done yet: starting with the session.
pub fn autostart() -> bool {
    false
}

/// Not done yet.
pub fn set_autostart(_: bool) {}

/// Not done yet: the desktop's proxy.
pub fn proxy_setting() -> Option<String> {
    None
}

/// Not done yet: finding the browsers.
pub fn browser_exe(_: &[&str]) -> Option<PathBuf> {
    None
}

/// Not done yet: telling the browsers where the extension's helper is.
pub fn point_browsers(_name: &str, _manifest: &Path, _firefox: bool) {}

// ---------- network and secrets ----------

/// Not done yet: Ferry's own HTTPS requests (aria2 has its own).
#[allow(clippy::type_complexity)]
pub fn send(_: &str, _: &str, _: Option<&str>, _: Option<&str>, _: &Opts, _: Option<&mut dyn FnMut(&[u8], u64) -> Result<(), String>>) -> Result<Response, String> {
    Err("not supported on this system yet".into())
}

/// Not done yet: keys can't be kept safely, so they aren't kept at all.
pub fn protect(_: &[u8]) -> Option<Vec<u8>> {
    None
}

pub fn unprotect(_: &[u8]) -> Option<Vec<u8>> {
    None
}

/// Not done yet: checksums.
pub struct Hasher;

impl Hasher {
    pub fn new(_: Alg) -> Option<Hasher> {
        None
    }

    pub fn update(&mut self, _: &[u8]) -> bool {
        false
    }

    pub fn finish(self) -> Option<Vec<u8>> {
        None
    }
}

// ---------- tray icon ----------

/// Not done yet: with no icon, closing the window quits Ferry.
pub mod tray {
    use super::super::TrayEvent;

    pub struct Tray;

    pub fn set_limit(_bytes: u64) {}

    pub fn set_labels(_: [String; 11]) {}

    impl Tray {
        pub fn new(_handler: fn(TrayEvent), _tip: &str) -> Option<Tray> {
            None
        }

        pub fn set_tip(&mut self, _: &str) {}

        pub fn notify(&mut self, _title: &str, _body: &str) {}
    }
}
