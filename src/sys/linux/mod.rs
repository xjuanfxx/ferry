//! Linux: folders, programs and the screen. The bigger parts have their
//! own file.

mod appimage;
mod crypto;
mod desktop;
mod http;
pub mod tray;
mod window;

pub use appimage::{can_update, engine_home, own_exe, set_menu, start_update, UPDATE_FILE};
pub use crypto::{ask_secrets, protect, secrets_locked, secrets_ready, unprotect, Hasher};
pub use desktop::{autostart, browser_exe, light_mode, play_wav, point_browsers, proxy_setting, refresh_autostart, set_autostart, shut_down, sleep};
pub use http::send;
pub use window::{dress_window, screen_scale, work_area};

use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

/// Where downloads go until the user picks another folder: the desktop's
/// own, which has a name in each language ("Descargas").
pub fn downloads_dir() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let set = std::fs::read_to_string(xdg("XDG_CONFIG_HOME", ".config")?.join("user-dirs.dirs")).ok();
    Some(set.and_then(|t| download_dir(&t, &home)).unwrap_or_else(|| home.join("Downloads")))
}

/// XDG_DOWNLOAD_DIR="$HOME/Descargas" in user-dirs.dirs.
fn download_dir(text: &str, home: &Path) -> Option<PathBuf> {
    let v = text.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?.trim().trim_matches('"');
    let p = match v.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(v),
    };
    // Set to the home folder itself means there isn't one.
    (p.is_absolute() && p != home).then_some(p)
}

/// 7-Zip: the one that comes with Ferry, or an installed one.
pub fn seven_zip_places() -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("7zz"))).into_iter().collect();
    list.extend(["/usr/bin/7zz", "/usr/bin/7z"].map(PathBuf::from));
    list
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
/// The program inside it.
pub const YTDLP_EXE: &str = "yt-dlp_linux";
pub const FFMPEG_BUILD: &str = "ffmpeg-master-latest-linux64-gpl.tar.xz";
/// What Ferry needs from that archive.
pub const FFMPEG_FILES: &[&str] = &["--wildcards", "*/bin/*"];
pub const DENO_BUILD: &str = "deno-x86_64-unknown-linux-gnu.zip";

// ---------- programs ----------

/// Programs don't open a console of their own here; but each one leads a
/// group with what it starts, so `kill_tree` can end them all.
pub fn hide_console(cmd: &mut Command) {
    cmd.process_group(0);
}

/// The same, and after the other programs so the PC stays usable.
pub fn hide_console_low(cmd: &mut Command) {
    hide_console(cmd);
    // One system call, which is all that's allowed there.
    unsafe {
        cmd.pre_exec(|| {
            let _ = rustix::process::nice(10);
            Ok(())
        });
    }
}

/// Ends a process and everything it started.
pub fn kill_tree(pid: u32) {
    if let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
}

/// Unpacks a .zip into a folder. The usual tar can't read them here: 7-Zip,
/// or else what the system has.
pub fn unzip(zip: &Path, to: &Path) -> bool {
    let ok = |cmd: &mut Command| cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let mut out = std::ffi::OsString::from("-o");
    out.push(to);
    crate::extract::find_7z().is_some_and(|z| ok(Command::new(z).args(["x", "-y"]).arg(&out).arg(zip)))
        || ok(Command::new("unzip").arg("-qo").arg(zip).arg("-d").arg(to))
        || ok(Command::new("bsdtar").arg("-xf").arg(zip).arg("-C").arg(to))
}

/// Opens a file, a folder or a web page with whatever the user has for it.
pub fn open(target: &str) {
    if let Ok(mut c) = Command::new("xdg-open").arg(target).process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        std::thread::spawn(move || c.wait());
    }
}

/// Shows a file selected in its folder.
pub fn show_in_folder(path: &str) {
    let path = PathBuf::from(path);
    std::thread::spawn(move || {
        if !desktop::select_file(&path) {
            if let Some(dir) = path.parent() {
                open(&dir.to_string_lossy());
            }
        }
    });
}

/// Starts Ferry in the background, free from the program that runs this one.
pub fn start_hidden(exe: &Path, _marker: impl FnOnce() -> Option<PathBuf>) {
    let mut cmd = Command::new(exe);
    let _ = cmd.arg("--background").process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// A socket name of this user's that lives only in memory: it goes away
/// with the process that holds it, even if it crashes.
fn hold(name: &str) -> std::io::Result<UnixListener> {
    let user = std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0);
    UnixListener::bind_addr(&SocketAddr::from_abstract_name(format!("{FOLDER}.{name}.{user}"))?)
}

/// Claims `name` for this process. False when another Ferry has it already.
pub fn claim_instance(name: &str) -> bool {
    match hold(name) {
        Ok(l) => {
            // Kept for the life of the process on purpose.
            std::mem::forget(l);
            true
        }
        Err(e) => e.kind() != std::io::ErrorKind::AddrInUse,
    }
}

/// Has some Ferry claimed `name`? (Without keeping it.)
pub fn instance_running(name: &str) -> bool {
    hold(name).is_err_and(|e| e.kind() == std::io::ErrorKind::AddrInUse)
}

// ---------- disk ----------

/// Free and total bytes on the drive that holds `dir`.
pub fn disk_space(dir: &str) -> Option<(u64, u64)> {
    // The download folder may not exist yet: the closest one that does.
    let path = Path::new(dir).ancestors().find(|p| p.exists())?;
    let s = rustix::fs::statvfs(path).ok()?;
    (s.f_blocks > 0).then_some((s.f_bavail * s.f_frsize, s.f_blocks * s.f_frsize))
}

/// Drives have no letter here.
pub fn drive_name(_dir: &str) -> String {
    String::new()
}

/// Lets a downloaded program run.
pub fn allow_run(p: &Path) {
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755));
}

/// Files are hidden by their name here, not by a mark.
pub fn hide_file(_: &Path) {}

// ---------- screen and windows ----------

/// Before the first window. Slint finds the scale by itself.
pub fn init_scale() -> f32 {
    appimage::load_missing();
    1.0
}

/// Calls `f` when the PC is about to sleep, wakes up, or the system asks
/// Ferry to end (signing out, shutting down).
pub fn on_power(f: fn(super::Power)) {
    desktop::on_sleep(f);
    use signal_hook::consts::{SIGINT, SIGTERM};
    if let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGTERM, SIGINT]) {
        std::thread::spawn(move || signals.forever().for_each(|_| f(super::Power::End)));
    }
}

/// How the desktop knows whose windows these are (their icon and name).
/// Once Slint is running, and before the first window shows.
pub fn name_windows() {
    if let Err(e) = slint::set_xdg_app_id(FOLDER) {
        eprintln!("Ferry: app id: {e}");
    }
}

pub fn screen_size() -> (f32, f32) {
    (f32::MAX, f32::MAX)
}

pub fn taskbar_button(_: &slint::Window) {}

pub fn recolor() {}

/// Slint has no way to drag files out to other programs here, so Ferry
/// doesn't offer it (see Theme.drag-out in ui/app.slint).
pub const DRAG_OUT: bool = false;

pub fn drag_files(_: &[PathBuf]) {}

/// From these two, the one that goes with this system.
pub const fn pick<T: Copy>(_windows: T, linux: T) -> T {
    linux
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn downloads_folder() {
        let home = Path::new("/home/me");
        let of = |t: &str| download_dir(t, home);
        assert_eq!(of("# x\nXDG_DESKTOP_DIR=\"$HOME/Escritorio\"\nXDG_DOWNLOAD_DIR=\"$HOME/Descargas\"\n"), Some(home.join("Descargas")));
        assert_eq!(of("XDG_DOWNLOAD_DIR=\"/data/dl\""), Some("/data/dl".into()));
        assert_eq!(of("XDG_DOWNLOAD_DIR=\"$HOME/\""), None);
        assert_eq!(of(""), None);
    }

    /// Stopping a video also ends the ffmpeg that yt-dlp started.
    #[test]
    fn kills_what_it_started() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 30 & echo; wait"]).stdout(Stdio::piped());
        hide_console_low(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let mut out = child.stdout.take().unwrap();
        // The line says that the second program is running.
        out.read_exact(&mut [0]).unwrap();
        let start = std::time::Instant::now();
        kill_tree(child.id());
        assert!(!child.wait().unwrap().success());
        // Ends when nobody holds the other side: the second one is gone too.
        out.read_to_end(&mut vec![]).unwrap();
        assert!(start.elapsed().as_secs() < 10);
    }
}
