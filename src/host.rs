//! Native messaging host, so the browser extension can start Ferry when it
//! is closed.
//!
//! The browser runs `ferry.exe` itself as the host (Chrome passes the
//! extension's origin as the first argument, Firefox the manifest path and the
//! extension ID). In that mode Ferry shows no window: it reads the messages on
//! stdin, starts the real Ferry in the background if needed, hands the
//! download over through the local endpoint and answers on stdout.
//!
//! On every normal start Ferry registers itself as the host for Chrome, Edge,
//! Brave, Chromium and Firefox (per user: HKCU, no admin rights needed).

use crate::browser;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::time::{Duration, Instant};

pub const HOST_NAME: &str = "com.ferry.app";
/// Fixed by the "key" in extension/manifest.json.
pub const CHROME_ID: &str = "ebcelebbmdemhjeiemjlphphofkflbeo";
/// browser_specific_settings.gecko.id in extension/manifest.firefox.json.
pub const FIREFOX_ID: &str = "ferry-browser@ferry.app";

/// Started by a browser as its native messaging host?
pub fn is_host_launch() -> bool {
    std::env::args().skip(1).any(|a| a.starts_with("chrome-extension://") || a == FIREFOX_ID)
}

fn read_message(input: &mut impl Read) -> Option<Value> {
    let mut len = [0u8; 4];
    input.read_exact(&mut len).ok()?;
    let len = u32::from_ne_bytes(len) as usize;
    if len > 4 << 20 {
        return None;
    }
    let mut buf = vec![0; len];
    input.read_exact(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

fn write_message(out: &mut impl Write, v: &Value) {
    let b = v.to_string();
    let _ = out.write_all(&(b.len() as u32).to_ne_bytes());
    let _ = out.write_all(b.as_bytes());
    let _ = out.flush();
}

pub fn run() {
    let (mut input, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    while let Some(msg) = read_message(&mut input) {
        let reply = handle(&msg);
        write_message(&mut out, &reply);
    }
}

fn handle(msg: &Value) -> Value {
    let cmd = msg.get("cmd").and_then(Value::as_str).unwrap_or("");
    if !ensure_running() {
        return json!({ "ok": false, "error": "Ferry did not start" });
    }
    match cmd {
        "ping" => json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }),
        "add" => {
            let mut body = msg.clone();
            if let Some(o) = body.as_object_mut() {
                o.remove("cmd");
            }
            match browser::post("/add", &body, Duration::from_secs(5)) {
                Some(_) => json!({ "ok": true }),
                None => json!({ "ok": false, "error": "Ferry did not take the download" }),
            }
        }
        _ => json!({ "ok": false, "error": "unknown command" }),
    }
}

fn answers() -> bool {
    browser::post("/ping", &json!({}), Duration::from_millis(500)).is_some()
}

/// Starts Ferry in the tray if it is not running, and waits for its endpoint.
fn ensure_running() -> bool {
    if browser::is_running() && answers() {
        return true;
    }
    if !browser::is_running() {
        let Ok(exe) = std::env::current_exe() else { return false };
        spawn_detached(&exe);
    }
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        if answers() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

fn spawn_detached(exe: &std::path::Path) {
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--background");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        // The browser runs hosts in a job that ends their children with them.
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
        if cmd.spawn().is_ok() {
            return;
        }
        // Some browsers (Helium, for one) don't let children leave their job,
        // so a Ferry started from here would be killed with the host, in the
        // middle of its downloads. Explorer starts it instead, outside the
        // job; it takes no arguments, so a marker file says "start hidden".
        if let Some(flag) = hidden_flag() {
            if std::fs::write(&flag, b"").is_ok() {
                if std::process::Command::new("explorer.exe").arg(exe).spawn().is_ok() {
                    return;
                }
                let _ = std::fs::remove_file(&flag);
            }
        }
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    let _ = cmd.spawn();
}

/// `%APPDATA%\Ferry\start-hidden`: the next Ferry starts in the tray.
fn hidden_flag() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join("Ferry");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join("start-hidden"))
}

/// Was this Ferry started by the host through Explorer (see `spawn_detached`)?
/// Only a fresh marker counts, and it is used once.
pub fn take_hidden_flag() -> bool {
    let Some(flag) = hidden_flag() else { return false };
    let fresh = std::fs::metadata(&flag)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(30));
    let _ = std::fs::remove_file(&flag);
    fresh
}

/// Writes the host manifests next to the settings and points every browser at them.
pub fn register() {
    // A second Ferry for testing (FERRY_PORT) leaves the browsers pointing
    // at the installed one.
    if std::env::var_os("FERRY_PORT").is_some() {
        return;
    }
    #[cfg(windows)]
    {
        let Ok(exe) = std::env::current_exe() else { return };
        let Ok(appdata) = std::env::var("APPDATA") else { return };
        let dir = std::path::Path::new(&appdata).join(crate::APP).join("native");
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let path = exe.to_string_lossy().to_string();
        let chrome = json!({
            "name": HOST_NAME,
            "description": "Ferry",
            "path": path,
            "type": "stdio",
            "allowed_origins": [format!("chrome-extension://{CHROME_ID}/")],
        });
        let firefox = json!({
            "name": HOST_NAME,
            "description": "Ferry",
            "path": path,
            "type": "stdio",
            "allowed_extensions": [FIREFOX_ID],
        });
        let (cpath, fpath) = (dir.join("chrome.json"), dir.join("firefox.json"));
        let ok_c = std::fs::write(&cpath, serde_json::to_vec_pretty(&chrome).unwrap_or_default()).is_ok();
        let ok_f = std::fs::write(&fpath, serde_json::to_vec_pretty(&firefox).unwrap_or_default()).is_ok();
        let key = |vendor: &str| format!("Software\\{vendor}\\NativeMessagingHosts\\{HOST_NAME}");
        if ok_c {
            // Opera reads Chrome's key, Helium and Thorium Chromium's.
            for vendor in ["Google\\Chrome", "Microsoft\\Edge", "BraveSoftware\\Brave-Browser", "Chromium", "Vivaldi"] {
                set_default_value(&key(vendor), &cpath.to_string_lossy());
            }
        }
        if ok_f {
            // Firefox forks read Mozilla's key unless they renamed it
            // (LibreWolf does on other systems): both, to be sure.
            for vendor in ["Mozilla", "LibreWolf", "Zen", "Floorp", "Waterfox"] {
                set_default_value(&key(vendor), &fpath.to_string_lossy());
            }
        }
    }
}

#[cfg(windows)]
fn set_default_value(subkey: &str, value: &str) {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let k: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
    let v: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), std::ptr::null(), REG_SZ, v.as_ptr() as *const _, (v.len() * 2) as u32);
    }
}
