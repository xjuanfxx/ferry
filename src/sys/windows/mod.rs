//! Windows: folders, programs, screen, power and sound. The bigger parts
//! have their own file.

pub mod chrome;
mod crypto;
mod drag;
pub mod fonts;
mod http;
mod registry;
pub mod tray;

pub use chrome::recolor;
pub use crypto::{protect, unprotect, Hasher};
pub use drag::drag_files;
pub use http::send;
pub use registry::{autostart, browser_exe, light_mode, point_browsers, proxy_setting, refresh_autostart, set_autostart};

use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// NUL-terminated UTF-16, as Win32 wants its texts.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

// ---------- names and folders ----------

/// Between the folders of a path.
pub const SEP: &str = "\\";

/// A path the way Windows writes it (aria2 gives them with "/").
pub fn native(path: &str) -> String {
    path.replace('/', "\\")
}

/// A program's file name.
pub fn exe(name: &str) -> String {
    format!("{name}.exe")
}

fn var_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

/// Ferry's settings and history: `%APPDATA%\Ferry`.
pub fn config_dir() -> Option<PathBuf> {
    Some(var_dir("APPDATA")?.join(crate::APP))
}

/// What Ferry downloads for itself: `%LOCALAPPDATA%\Ferry`.
pub fn data_dir() -> Option<PathBuf> {
    Some(var_dir("LOCALAPPDATA")?.join(crate::APP))
}

/// Where downloads go until the user picks another folder.
pub fn downloads_dir() -> Option<PathBuf> {
    Some(var_dir("USERPROFILE")?.join("Downloads"))
}

/// Where Ferry-Setup.exe installs Ferry.
fn install_dir() -> Option<PathBuf> {
    Some(var_dir("LOCALAPPDATA")?.join("Programs").join("Ferry"))
}

/// The installer, as named in Ferry's releases. It leaves a copy of itself.
pub const UPDATE_FILE: &str = "Ferry-Setup.exe";

/// Is this ferry.exe the one Ferry-Setup.exe installed?
pub fn can_update() -> bool {
    let (Ok(exe), Some(dir)) = (std::env::current_exe(), install_dir()) else { return false };
    let same = |a: &Path, b: &Path| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
    exe.parent().is_some_and(|p| same(p, &dir)) && dir.join(UPDATE_FILE).is_file()
}

/// Starts the new installer (already checked): it closes and reopens Ferry.
pub fn start_update(data: &[u8], version: &str) -> Result<(), String> {
    let path = std::env::temp_dir().join(format!("Ferry-Setup-{version}.exe"));
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Command::new(&path).arg("--update").spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// aria2-next is replaced right where it is, next to Ferry.
pub fn engine_home() -> Option<PathBuf> {
    None
}

/// The installer takes care of the Start menu and the file types.
pub fn set_menu(_on: bool) {}

/// An installed 7-Zip, for when there's none next to Ferry.
pub fn seven_zip_places() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramW6432"].iter().filter_map(|v| var_dir(v)).map(|p| p.join("7-Zip").join("7z.exe")).collect()
}

fn system32(name: &str) -> PathBuf {
    var_dir("SystemRoot").unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("System32").join(name)
}

/// Windows' own tar (it reads zip files).
pub fn tar() -> PathBuf {
    system32("tar.exe")
}

// ---------- the builds each program has for Windows ----------

/// aria2-next's name for this system, as in its releases.
#[cfg(target_arch = "aarch64")]
pub const ENGINE_BUILD: &str = "windows-arm64.exe";
#[cfg(not(target_arch = "aarch64"))]
pub const ENGINE_BUILD: &str = "windows-x86_64.exe";
pub const YTDLP_BUILD: &str = "yt-dlp_win.zip";
/// The program inside it.
pub const YTDLP_EXE: &str = "yt-dlp.exe";
pub const FFMPEG_BUILD: &str = "ffmpeg-master-latest-win64-gpl-shared.zip";
/// What Ferry needs from that archive.
pub const FFMPEG_FILES: &[&str] = &["*/bin/*.exe", "*/bin/*.dll"];
pub const DENO_BUILD: &str = "deno-x86_64-pc-windows-msvc.zip";

// ---------- programs ----------

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

/// No console window for this program.
pub fn hide_console(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

/// The same, and below the other programs so the PC stays usable.
pub fn hide_console_low(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
}

/// Ends a process and everything it started.
pub fn kill_tree(pid: u32) {
    let mut cmd = Command::new(system32("taskkill.exe"));
    hide_console(&mut cmd);
    let _ = cmd.args(["/T", "/F", "/PID", &pid.to_string()]).status();
}

/// Unpacks a .zip into a folder (Windows' tar reads them).
pub fn unzip(zip: &Path, to: &Path) -> bool {
    let mut cmd = Command::new(tar());
    hide_console(&mut cmd);
    cmd.arg("-xf").arg(zip).arg("-C").arg(to).status().is_ok_and(|s| s.success())
}

/// The program to start Ferry with.
pub fn own_exe() -> std::io::Result<PathBuf> {
    std::env::current_exe()
}

/// Files can be dragged out of Ferry.
pub const DRAG_OUT: bool = true;

/// From these two, the one that goes with this system.
pub const fn pick<T: Copy>(windows: T, _linux: T) -> T {
    windows
}

fn explorer(arg: String) {
    let _ = Command::new("explorer.exe").raw_arg(arg).spawn();
}

/// Opens a file, a folder or a web page with whatever the user has for it.
pub fn open(target: &str) {
    explorer(format!("\"{target}\""));
}

/// Shows a file selected in its folder.
pub fn show_in_folder(path: &str) {
    explorer(format!("/select,\"{path}\""));
}

/// Starts Ferry in the tray, free from the program that runs this one.
/// `marker` is the file that tells it to start hidden (see host.rs).
pub fn start_hidden(exe: &Path, marker: impl FnOnce() -> Option<PathBuf>) {
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    // The browser runs hosts in a job that ends their children with them.
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    use std::process::Stdio;
    let mut cmd = Command::new(exe);
    cmd.arg("--background").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
    if cmd.spawn().is_ok() {
        return;
    }
    // Some browsers (Helium, for one) don't let children leave their job,
    // so a Ferry started from here would be killed with the host, in the
    // middle of its downloads. Explorer starts it instead, outside the
    // job; it takes no arguments, so a marker file says "start hidden".
    if let Some(flag) = marker() {
        if std::fs::write(&flag, b"").is_ok() {
            if Command::new("explorer.exe").arg(exe).spawn().is_ok() {
                return;
            }
            let _ = std::fs::remove_file(&flag);
        }
    }
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    let _ = cmd.spawn();
}

/// Claims `name` for this process. False when another Ferry of this user
/// session has it already.
pub fn claim_instance(name: &str) -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name = wide(&format!("Local\\{name}"));
    unsafe {
        // The handle is kept for the life of the process on purpose.
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        h.is_null() || GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Has some Ferry claimed `name`? (Without claiming it.)
pub fn instance_running(name: &str) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::OpenMutexW;
    let name = wide(&format!("Local\\{name}"));
    unsafe {
        let h = OpenMutexW(0x0010_0000 /* SYNCHRONIZE */, 0, name.as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

// ---------- disk ----------

/// Free and total bytes on the drive that holds `dir`.
pub fn disk_space(dir: &str) -> Option<(u64, u64)> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    // Walk up until an existing folder is found (the download folder may not exist yet).
    let mut path = PathBuf::from(dir);
    while !path.exists() {
        if !path.pop() {
            return None;
        }
    }
    let dir = wide(&path.as_os_str().to_string_lossy());
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(dir.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok != 0 && total > 0 { Some((avail, total)) } else { None }
}

/// The drive's letter, to show before its size ("C: ").
pub fn drive_name(dir: &str) -> String {
    dir.chars().take(2).collect::<String>().to_uppercase() + " "
}

/// Hides a file in Explorer.
pub fn hide_file(p: &Path) {
    use windows_sys::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
    let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        SetFileAttributesW(w.as_ptr(), FILE_ATTRIBUTE_HIDDEN);
    }
}

/// Any file named .exe can run here.
pub fn allow_run(_: &Path) {}

/// Are the stored secrets out of reach for now? Never here: Windows always
/// has the user's key.
pub fn secrets_locked() -> bool {
    false
}

/// Can secrets be stored without asking the user for anything? Always.
pub fn secrets_ready() -> bool {
    true
}

pub fn ask_secrets() {}

// ---------- screen and windows ----------

/// Windows' scale for this machine (1.0 = 100 %). Called once, at the start.
pub fn init_scale() -> f32 {
    #[link(name = "user32")]
    extern "system" {
        fn SetProcessDpiAwarenessContext(value: isize) -> i32;
        fn GetDpiForSystem() -> u32;
    }
    // Per-monitor aware (v2), the same mode winit uses; then the DPI is real.
    unsafe {
        SetProcessDpiAwarenessContext(-4);
        GetDpiForSystem() as f32 / 96.0
    }
}

/// Calls `f` when the PC is about to sleep, wakes up, or the session ends.
/// The tray icon's window hears it (see tray.rs).
pub fn on_power(f: fn(super::Power)) {
    tray::on_power(f);
    // Windows closes programs with a higher number first (0x280 is the usual):
    // Ferry has to end before aria2, to save with it.
    unsafe { windows_sys::Win32::System::Threading::SetProcessShutdownParameters(0x300, 0) };
}

/// The windows are known by their program here.
pub fn name_windows() {}

/// Usable screen size in pixels (without the taskbar).
pub fn screen_size() -> (f32, f32) {
    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
    }
    // SM_CXFULLSCREEN / SM_CYFULLSCREEN
    unsafe { (GetSystemMetrics(16) as f32, GetSystemMetrics(17) as f32) }
}

/// The screen without the taskbar, in pixels: left, top, width, height.
pub fn work_area() -> Option<(f32, f32, f32, f32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
    unsafe {
        let mut wa: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0) == 0 {
            return None;
        }
        Some((wa.left as f32, wa.top as f32, (wa.right - wa.left) as f32, (wa.bottom - wa.top) as f32))
    }
}

/// The scale windows are placed with (never under 100 %).
pub fn screen_scale() -> f32 {
    unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem().max(96) as f32 / 96.0 }
}

/// The taskbar button and Alt+Tab icon, from the icon built into the exe
/// (resource 1).
fn taskbar(win: &slint::winit_030::winit::window::Window) {
    use slint::winit_030::winit::platform::windows::{IconExtWindows, WindowExtWindows};
    use slint::winit_030::winit::window::Icon;
    if let Ok(icon) = Icon::from_resource(1, None) {
        win.set_taskbar_icon(Some(icon));
    }
    win.set_skip_taskbar(false);
}

/// Gives a window its taskbar button.
pub fn taskbar_button(win: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    win.with_winit_window(taskbar);
}

/// Native rounded corners and shadow for a frameless window (Windows 11), the
/// taskbar icon and the native hit test. False while the native window
/// doesn't exist yet.
pub fn dress_window(win: &slint::Window, popup: bool) -> bool {
    use slint::winit_030::WinitWindowAccessor;
    win.with_winit_window(|win: &slint::winit_030::winit::window::Window| {
        use slint::winit_030::winit::platform::windows::{CornerPreference, WindowExtWindows};
        use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        win.set_undecorated_shadow(true);
        win.set_corner_preference(CornerPreference::Round);
        // Browser windows get a taskbar button too: each is its own window
        // ("file.zip — Ferry"), so one that ended up behind another app can
        // be brought back from the taskbar.
        taskbar(win);
        if let Ok(h) = win.window_handle() {
            if let RawWindowHandle::Win32(h) = h.as_raw() {
                let kind = if popup { chrome::Kind::Popup } else { chrome::Kind::Main };
                chrome::install(h.hwnd.get() as _, kind);
            }
        }
    })
    .is_some()
}

// ---------- power and sound ----------

/// Sleep (not hibernate), wake events allowed.
pub fn sleep() {
    unsafe { windows_sys::Win32::System::Power::SetSuspendState(0, 0, 0) };
}

pub fn shut_down() {
    let mut cmd = Command::new("shutdown");
    hide_console(&mut cmd);
    let _ = cmd.args(["/s", "/t", "0"]).spawn();
}

/// Plays a WAV without waiting for it to end (Windows reads it from memory
/// meanwhile, so it has to live as long as the program).
pub fn play_wav(data: &'static [u8]) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    unsafe {
        PlaySoundW(data.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}
