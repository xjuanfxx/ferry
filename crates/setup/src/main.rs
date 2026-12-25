//! Ferry-Setup.exe installs Ferry for the current user in
//! %LOCALAPPDATA%\Programs\Ferry (no admin rights), with a Start menu entry
//! and an entry in Settings → Apps. A copy of itself stays in that folder as
//! the uninstaller (`--uninstall`). Ferry runs it with `--update` to update
//! itself in one click: it installs without asking and opens Ferry again.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use slint::ComponentHandle;
use std::path::{Path, PathBuf};
use std::process::Command;

slint::include_modules!();

#[path = "../../../src/sys/windows/fonts.rs"]
mod fonts;
include!(concat!(env!("OUT_DIR"), "/payload.rs"));

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// "0.1.7+1" (Cargo has no fourth number) shows as 0.1.7.1.
fn shown_version() -> String {
    VERSION.replace('+', ".")
}
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Ferry";
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const HOST_NAME: &str = "com.ferry.app";
const NO_WINDOW: u32 = 0x0800_0000;

fn env_dir(var: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}
fn install_dir() -> PathBuf {
    env_dir("LOCALAPPDATA").join("Programs").join("Ferry")
}
/// Settings, download list and session (Ferry keeps them in Roaming).
fn data_dir() -> PathBuf {
    env_dir("APPDATA").join("Ferry")
}
fn start_menu_lnk() -> PathBuf {
    env_dir("APPDATA").join(r"Microsoft\Windows\Start Menu\Programs\Ferry.lnk")
}
fn desktop_lnk() -> PathBuf {
    env_dir("USERPROFILE").join("Desktop").join("Ferry.lnk")
}

/// The language picked in Ferry (1 English, 2 Spanish), else Windows'.
fn spanish() -> bool {
    if let Ok(s) = std::fs::read_to_string(data_dir().join("settings.json")) {
        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        if s.contains("\"lang\":2") {
            return true;
        }
        if s.contains("\"lang\":1") {
            return false;
        }
    }
    #[cfg(windows)]
    unsafe {
        (windows_sys::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff) == 0x0a
    }
    #[cfg(not(windows))]
    false
}

fn t(es: bool, en: &str, es_text: &str) -> String {
    if es { es_text } else { en }.to_string()
}

fn cmd(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(NO_WINDOW);
    }
    c
}

/// "aria2-next version 3.1.3" -> [3, 1, 3]
fn engine_version(bin: &Path) -> Vec<u64> {
    let out = cmd(bin).arg("--version").output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let v = out.lines().next().and_then(|l| l.split("version").nth(1)).unwrap_or("").trim().to_string();
    v.split(['.', '-', '+']).map_while(|p| p.parse().ok()).collect()
}

/// Is the installed aria2-next newer than the one in this installer?
fn engine_is_newer(installed: &Path, bundled: &[u8], dir: &Path) -> bool {
    let probe = dir.join("aria2-next.exe.setup");
    if std::fs::write(&probe, bundled).is_err() {
        return false;
    }
    let (have, ours) = (engine_version(installed), engine_version(&probe));
    let _ = std::fs::remove_file(&probe);
    !have.is_empty() && !ours.is_empty() && have > ours
}

/// A .lnk through WScript.Shell.
fn shortcut(lnk: &Path, target: &Path) -> bool {
    let q = |p: &Path| p.display().to_string().replace('\'', "''");
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.WorkingDirectory='{}';$s.IconLocation='{},0';$s.Description='Ferry';$s.Save()",
        q(lnk),
        q(target),
        q(target.parent().unwrap()),
        q(target),
    );
    if let Some(p) = lnk.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    cmd("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &ps]).status().map(|s| s.success()).unwrap_or(false)
}

fn reg_add(key: &str, name: &str, kind: &str, value: &str) {
    let _ = cmd("reg").args(["add", key, "/v", name, "/t", kind, "/d", value, "/f"]).status();
}
fn reg_delete(key: &str, name: Option<&str>) {
    let mut c = cmd("reg");
    c.args(["delete", key]);
    if let Some(n) = name {
        c.args(["/v", n]);
    }
    let _ = c.arg("/f").status();
}
fn reg_value_exists(key: &str, name: &str) -> bool {
    cmd("reg").args(["query", key, "/v", name]).output().map(|o| o.status.success()).unwrap_or(false)
}
fn reg_default(key: &str, value: &str) {
    let _ = cmd("reg").args(["add", key, "/ve", "/d", value, "/f"]).status();
}
/// The default value of a key, as `reg query` prints it ("" when unset).
fn reg_read_default(key: &str) -> Option<String> {
    let o = cmd("reg").args(["query", key, "/ve"]).output().ok()?;
    if !o.status.success() {
        return None;
    }
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    let line = out.lines().find(|l| l.contains("REG_SZ") || l.contains("REG_EXPAND_SZ"))?;
    Some(line.split_once("_SZ").map(|(_, v)| v.trim().to_string()).unwrap_or_default())
}

const CLASSES: &str = r"HKCU\Software\Classes";
const PROGID: &str = "Ferry.Torrent";
const MAGNET_PROGID: &str = "Ferry.Magnet";
/// What Windows lists in "Select an app to open this 'magnet' link" and in
/// Default apps: programs registered with these capabilities.
const CAPABILITIES: &str = r"Software\Ferry\Capabilities";
const REGISTERED_APPS: &str = r"HKCU\Software\RegisteredApplications";

/// .torrent files and magnet links: Ferry shows up in "Open with" and takes
/// over only what no other program handles.
fn register_torrents(exe: &Path) {
    let open = format!("\"{}\" \"%1\"", exe.display());
    reg_default(&format!(r"{CLASSES}\{PROGID}"), "Torrent");
    reg_default(&format!(r"{CLASSES}\{PROGID}\DefaultIcon"), &format!("{},0", exe.display()));
    reg_default(&format!(r"{CLASSES}\{PROGID}\shell\open\command"), &open);
    reg_add(&format!(r"{CLASSES}\.torrent\OpenWithProgids"), PROGID, "REG_SZ", "");
    if reg_read_default(r"HKCR\.torrent").filter(|v| !v.is_empty()).is_none() {
        reg_default(&format!(r"{CLASSES}\.torrent"), PROGID);
    }
    reg_default(&format!(r"{CLASSES}\{MAGNET_PROGID}"), "URL:Magnet link");
    reg_add(&format!(r"{CLASSES}\{MAGNET_PROGID}"), "URL Protocol", "REG_SZ", "");
    reg_default(&format!(r"{CLASSES}\{MAGNET_PROGID}\DefaultIcon"), &format!("{},0", exe.display()));
    reg_default(&format!(r"{CLASSES}\{MAGNET_PROGID}\shell\open\command"), &open);
    let caps = format!(r"HKCU\{CAPABILITIES}");
    reg_add(&caps, "ApplicationName", "REG_SZ", "Ferry");
    reg_add(&caps, "ApplicationDescription", "REG_SZ", "Download manager for Windows");
    reg_add(&caps, "ApplicationIcon", "REG_SZ", &format!("{},0", exe.display()));
    reg_add(&format!(r"{caps}\FileAssociations"), ".torrent", "REG_SZ", PROGID);
    reg_add(&format!(r"{caps}\URLAssociations"), "magnet", "REG_SZ", MAGNET_PROGID);
    reg_add(REGISTERED_APPS, "Ferry", "REG_SZ", CAPABILITIES);
    let magnet_taken = reg_read_default(r"HKCR\magnet\shell\open\command").filter(|v| !v.is_empty());
    if magnet_taken.as_deref().is_none_or(|v| v.to_lowercase().contains("ferry.exe")) {
        reg_default(&format!(r"{CLASSES}\magnet"), "URL:Magnet link");
        reg_add(&format!(r"{CLASSES}\magnet"), "URL Protocol", "REG_SZ", "");
        reg_default(&format!(r"{CLASSES}\magnet\shell\open\command"), &open);
    }
}

fn unregister_torrents() {
    reg_delete(&format!(r"{CLASSES}\{PROGID}"), None);
    reg_delete(&format!(r"{CLASSES}\{MAGNET_PROGID}"), None);
    reg_delete(REGISTERED_APPS, Some("Ferry"));
    reg_delete(r"HKCU\Software\Ferry", None);
    reg_delete(&format!(r"{CLASSES}\.torrent\OpenWithProgids"), Some(PROGID));
    if reg_read_default(&format!(r"{CLASSES}\.torrent")).as_deref() == Some(PROGID) {
            let _ = cmd("reg").args(["delete", &format!(r"{CLASSES}\.torrent"), "/ve", "/f"]).status();
    }
    if reg_read_default(&format!(r"{CLASSES}\magnet\shell\open\command")).is_some_and(|v| v.to_lowercase().contains("ferry.exe")) {
        reg_delete(&format!(r"{CLASSES}\magnet"), None);
    }
}

fn torrents_registered() -> bool {
    reg_read_default(&format!(r"{CLASSES}\{PROGID}\shell\open\command")).is_some()
}

/// Running ferry.exe processes (any copy: only one Ferry can run at a time)
/// and the aria2-next started from the install folder.
#[cfg(windows)]
fn ferry_processes(dir: &Path) -> Vec<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::Threading::*;
    let dir = dir.to_string_lossy().to_lowercase();
    let me = std::process::id();
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let name = String::from_utf16_lossy(&e.szExeFile[..n]);
            if e.th32ProcessID != me {
                if name.eq_ignore_ascii_case("ferry.exe") {
                    out.push(e.th32ProcessID);
                } else if name.eq_ignore_ascii_case("aria2-next.exe") {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
                    if !h.is_null() {
                        let mut buf = [0u16; 1024];
                        let mut len = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0
                            && String::from_utf16_lossy(&buf[..len as usize]).to_lowercase().starts_with(&dir)
                        {
                            out.push(e.th32ProcessID);
                        }
                        CloseHandle(h);
                    }
                }
            }
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}
#[cfg(not(windows))]
fn ferry_processes(_: &Path) -> Vec<u32> {
    Vec::new()
}

/// Waits a moment for Ferry to quit by itself (an update closes it), then
/// ends it. aria2-next follows Ferry and saves the unfinished downloads.
fn stop_ferry(dir: &Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    while !ferry_processes(dir).is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::*;
        for pid in ferry_processes(dir) {
            let h = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                TerminateProcess(h, 0);
                WaitForSingleObject(h, 3000);
                CloseHandle(h);
            }
        }
    }
    // let aria2-next write its session and let go of its files
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !ferry_processes(dir).is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
}

struct Opts {
    start_menu: bool,
    desktop: bool,
    autostart: bool,
    torrents: bool,
    wipe: bool,
}

type Report = Box<dyn Fn(f32, String) + Send>;

fn install(o: &Opts, es: bool, report: &Report) -> Result<String, String> {
    let dir = install_dir();
    report(0.05, t(es, "Closing Ferry…", "Cerrando Ferry…"));
    stop_ferry(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let total: usize = PAYLOAD.iter().map(|(_, n, _)| *n).sum::<usize>().max(1);
    let mut done = 0usize;
    for (name, size, z) in PAYLOAD {
        report(0.1 + 0.6 * done as f32 / total as f32, format!("{} {name}…", t(es, "Copying", "Copiando")));
        let data = miniz_oxide::inflate::decompress_to_vec(z).map_err(|_| format!("{name}: {}", t(es, "damaged installer", "instalador dañado")))?;
        if data.len() != *size {
            return Err(format!("{name}: {}", t(es, "damaged installer", "instalador dañado")));
        }
        let dst = dir.join(name);
        // Ferry may have updated its engine since this installer was built:
        // keep the newer one.
        if *name == "aria2-next.exe" && dst.is_file() && engine_is_newer(&dst, &data, &dir) {
            done += size;
            continue;
        }
        let _ = std::fs::remove_file(dir.join(format!("{name}.old")));
        let mut r = std::fs::write(&dst, &data);
        // Still in use: Windows lets a running exe be renamed, so the new one
        // can take its place.
        if r.as_ref().is_err_and(|e| matches!(e.raw_os_error(), Some(5) | Some(32))) {
            let old = dir.join(format!("{name}.old"));
            if std::fs::rename(&dst, &old).is_ok() {
                r = std::fs::write(&dst, &data);
            }
        }
        r.map_err(|e| {
            if e.raw_os_error() == Some(32) {
                t(es, &format!("{name} is in use. Close Ferry and try again."), &format!("{name} está en uso. Cierra Ferry y vuelve a intentarlo."))
            } else {
                format!("{name}: {e}")
            }
        })?;
        done += size;
    }

    // This same program stays as the uninstaller.
    report(0.75, t(es, "Registering Ferry…", "Registrando Ferry…"));
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let uninstaller = dir.join("Ferry-Setup.exe");
    if me != uninstaller {
        let _ = std::fs::copy(&me, &uninstaller);
    }
    let exe = dir.join("ferry.exe");
    let size_kb = (total as u64 + std::fs::metadata(&uninstaller).map(|m| m.len()).unwrap_or(0)) / 1024;
    reg_add(UNINSTALL_KEY, "DisplayName", "REG_SZ", "Ferry");
    reg_add(UNINSTALL_KEY, "DisplayVersion", "REG_SZ", &shown_version());
    reg_add(UNINSTALL_KEY, "Publisher", "REG_SZ", "xjuanfxx");
    reg_add(UNINSTALL_KEY, "DisplayIcon", "REG_SZ", &exe.display().to_string());
    reg_add(UNINSTALL_KEY, "InstallLocation", "REG_SZ", &dir.display().to_string());
    reg_add(UNINSTALL_KEY, "URLInfoAbout", "REG_SZ", "https://github.com/xjuanfxx/ferry");
    reg_add(UNINSTALL_KEY, "UninstallString", "REG_SZ", &format!("\"{}\" --uninstall", uninstaller.display()));
    reg_add(UNINSTALL_KEY, "NoModify", "REG_DWORD", "1");
    reg_add(UNINSTALL_KEY, "NoRepair", "REG_DWORD", "1");
    reg_add(UNINSTALL_KEY, "EstimatedSize", "REG_DWORD", &size_kb.to_string());
    if o.autostart {
        reg_add(RUN_KEY, "Ferry", "REG_SZ", &format!("\"{}\" --background", exe.display()));
    } else {
        reg_delete(RUN_KEY, Some("Ferry"));
    }
    if o.torrents {
        register_torrents(&exe);
    } else if torrents_registered() {
        unregister_torrents();
    }
    // The browser extension starts this ferry.exe when Ferry is closed.
    let _ = cmd(&exe).arg("--register").status();

    report(0.88, t(es, "Creating shortcuts…", "Creando accesos directos…"));
    if o.start_menu {
        shortcut(&start_menu_lnk(), &exe);
    } else {
        let _ = std::fs::remove_file(start_menu_lnk());
    }
    if o.desktop {
        shortcut(&desktop_lnk(), &exe);
    } else {
        let _ = std::fs::remove_file(desktop_lnk());
    }
    report(1.0, String::new());
    Ok(t(es, "You'll find it in the Start menu and in Settings → Apps.", "Lo encontrarás en el menú Inicio y en Configuración → Aplicaciones."))
}

fn uninstall(o: &Opts, es: bool, report: &Report) -> Result<String, String> {
    let dir = install_dir();
    report(0.1, t(es, "Closing Ferry…", "Cerrando Ferry…"));
    stop_ferry(&dir);
    report(0.4, t(es, "Removing shortcuts…", "Quitando accesos directos…"));
    let _ = std::fs::remove_file(start_menu_lnk());
    let _ = std::fs::remove_file(desktop_lnk());
    reg_delete(UNINSTALL_KEY, None);
    reg_delete(RUN_KEY, Some("Ferry"));
    // Browser extension host (written by Ferry on every start).
    for vendor in [r"Google\Chrome", r"Microsoft\Edge", r"BraveSoftware\Brave-Browser", "Chromium", "Vivaldi", "Mozilla", "LibreWolf", "Zen", "Floorp", "Waterfox"] {
        reg_delete(&format!(r"HKCU\Software\{vendor}\NativeMessagingHosts\{HOST_NAME}"), None);
    }
    let _ = std::fs::remove_dir_all(data_dir().join("native"));
    unregister_torrents();
    if o.wipe {
        report(0.65, t(es, "Deleting settings…", "Borrando la configuración…"));
        let _ = std::fs::remove_dir_all(data_dir());
    }
    report(0.85, t(es, "Removing files…", "Quitando archivos…"));
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if !e.file_name().eq_ignore_ascii_case("Ferry-Setup.exe") {
                let p = e.path();
                let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
            }
        }
    }
    report(1.0, String::new());
    Ok(if o.wipe {
        t(es, "Your downloaded files are still in their folders.", "Tus archivos descargados siguen en sus carpetas.")
    } else {
        t(
            es,
            "Your settings and download list are kept in case you install Ferry again.",
            "Tu configuración y la lista de descargas se conservan por si vuelves a instalar Ferry.",
        )
    })
}

/// The uninstaller can't delete itself: a hidden cmd does it once it exits.
fn delete_install_dir_after_exit() {
    let dir = install_dir();
    let script = format!("/c ping 127.0.0.1 -n 3 > nul & rmdir /s /q \"{}\"", dir.display());
    let mut c = cmd("cmd");
    // cmd doesn't understand Rust's escaped quotes: pass the line as is
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.raw_arg(&script);
        c.current_dir(std::env::temp_dir());
    }
    let _ = c.spawn();
}

fn main() -> Result<(), slint::PlatformError> {
    let uninstall_mode = std::env::args().any(|a| a == "--uninstall");
    // Started by Ferry to update itself: install without asking, then reopen it.
    let update_mode = !uninstall_mode && std::env::args().any(|a| a == "--update");
    let es = spanish();
    let ui = SetupWindow::new()?;
    if !fonts::has(fonts::ICONS) {
        ui.global::<Theme>().set_icons(fonts::OWN_ICONS.into());
    }
    ui.global::<L>().set_es(es);
    ui.set_uninstall(uninstall_mode);
    ui.set_quick(update_mode);
    ui.set_version(shown_version().into());
    ui.set_install_dir(install_dir().display().to_string().into());
    let installed = install_dir().join("ferry.exe").is_file();
    ui.set_updating(!uninstall_mode && installed);
    ui.set_payload_ok(["ferry.exe", "aria2-next.exe"].iter().all(|f| PAYLOAD.iter().any(|(n, s, _)| n == f && *s > 0)));
    ui.set_ferry_open(!update_mode && !ferry_processes(&install_dir()).is_empty());
    if installed {
        // keep what the user had
        ui.set_opt_start_menu(start_menu_lnk().is_file());
        ui.set_opt_desktop(desktop_lnk().is_file());
        ui.set_opt_autostart(reg_value_exists(RUN_KEY, "Ferry"));
        ui.set_opt_torrents(torrents_registered());
    }

    let w = ui.as_weak();
    ui.on_drag(move || {
        use slint::winit_030::{winit, WinitWindowAccessor};
        if let Some(ui) = w.upgrade() {
            ui.window().with_winit_window(|win: &winit::window::Window| {
                let _ = win.drag_window();
            });
            // Windows ran its own move loop: tell Slint the button is up.
            use slint::platform::{PointerEventButton, WindowEvent};
            let position = slint::LogicalPosition::new(-10_000.0, -10_000.0);
            ui.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
            ui.window().dispatch_event(WindowEvent::PointerExited);
        }
    });
    let w = ui.as_weak();
    ui.on_minimize(move || {
        if let Some(ui) = w.upgrade() {
            ui.window().set_minimized(true);
        }
    });
    ui.on_close_window(|| {
        let _ = slint::quit_event_loop();
    });

    let w = ui.as_weak();
    ui.on_run(move || {
        let Some(ui) = w.upgrade() else { return };
        let o = Opts { start_menu: ui.get_opt_start_menu(), desktop: ui.get_opt_desktop(), autostart: ui.get_opt_autostart(), torrents: ui.get_opt_torrents(), wipe: ui.get_opt_wipe() };
        ui.set_stage(1);
        ui.set_progress(0.0);
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let rw = weak.clone();
            let report: Report = Box::new(move |p, s| {
                let rw = rw.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = rw.upgrade() {
                        ui.set_progress(p);
                        if !s.is_empty() {
                            ui.set_status(s.into());
                        }
                    }
                });
            });
            let r = if uninstall_mode { uninstall(&o, es, &report) } else { install(&o, es, &report) };
            std::thread::sleep(std::time::Duration::from_millis(250));
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                match r {
                    Ok(m) => {
                        ui.set_status(m.into());
                        ui.set_stage(2);
                        // update: open Ferry and close by itself
                        if update_mode {
                            let w = ui.as_weak();
                            slint::Timer::single_shot(std::time::Duration::from_millis(350), move || {
                                if let Some(ui) = w.upgrade() {
                                    ui.invoke_finish();
                                }
                            });
                        }
                    }
                    Err(e) => {
                        ui.set_status(e.into());
                        ui.set_stage(3);
                    }
                }
            });
        });
    });

    let w = ui.as_weak();
    ui.on_finish(move || {
        if let Some(ui) = w.upgrade() {
            if ui.get_stage() == 2 {
                if uninstall_mode {
                    delete_install_dir_after_exit();
                } else if ui.get_opt_launch() {
                    let dir = install_dir();
                    let _ = Command::new(dir.join("ferry.exe")).current_dir(&dir).spawn();
                }
            }
        }
        let _ = slint::quit_event_loop();
    });

    if update_mode {
        center_window(ui.window(), 440.0, 156.0);
    } else {
        center_window(ui.window(), 760.0, 380.0);
    }
    ui.show()?;
    dark_border(ui.window());
    if update_mode {
        ui.set_opt_launch(true);
        let w = ui.as_weak();
        // Just long enough for the window to paint first.
        slint::Timer::single_shot(std::time::Duration::from_millis(50), move || {
            if let Some(ui) = w.upgrade() {
                ui.invoke_run();
            }
        });
    }
    slint::run_event_loop()
}

/// Thin dark border like Ferry's windows (Windows 11).
fn dark_border(w: &slint::Window) {
    #[cfg(windows)]
    {
        use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use slint::winit_030::{winit, WinitWindowAccessor};
        w.with_winit_window(|win: &winit::window::Window| {
            if let Ok(h) = win.window_handle() {
                if let RawWindowHandle::Win32(h) = h.as_raw() {
                    let color: u32 = 0x002b_2626; // #26262b
                    unsafe {
                        windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                            h.hwnd.get() as _,
                            windows_sys::Win32::Graphics::Dwm::DWMWA_BORDER_COLOR as u32,
                            &color as *const u32 as *const _,
                            4,
                        );
                    }
                }
            }
        });
    }
}

/// Centres the window on the monitor under the mouse (frameless windows
/// otherwise open in the top-left corner). Called before showing it.
fn center_window(w: &slint::Window, width: f32, height: f32) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
        use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let scale = dx as f32 / 96.0;
        let r = mi.rcWork;
        let x = r.left + ((r.right - r.left) - (width * scale) as i32) / 2;
        let y = r.top + ((r.bottom - r.top) - (height * scale) as i32) / 2;
        w.set_position(slint::PhysicalPosition::new(x.max(r.left), y.max(r.top)));
    }
}
