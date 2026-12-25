//! What Ferry asks the desktop and the session: starting with them, the
//! proxy, light or dark, sleep and shut down, sounds, and the browsers.

use super::{config_dir, data_dir, own_exe, xdg, FOLDER};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

/// Ferry's icon as a file, for what only takes files.
pub fn icon_file() -> Option<PathBuf> {
    const DATA: &[u8] = include_bytes!("../../../assets/logo-256.png");
    let p = data_dir()?.join("ferry.png");
    if std::fs::metadata(&p).map(|m| m.len()).ok() != Some(DATA.len() as u64) {
        std::fs::create_dir_all(p.parent()?).ok()?;
        std::fs::write(&p, DATA).ok()?;
    }
    Some(p)
}

// ---------- starting with the session ----------

fn autostart_file() -> Option<PathBuf> {
    Some(xdg("XDG_CONFIG_HOME", ".config")?.join("autostart").join(format!("{FOLDER}.desktop")))
}

/// Does Ferry start with the session?
pub fn autostart() -> bool {
    autostart_file().is_some_and(|p| p.is_file())
}

/// A path for a .desktop file's Exec line. Quoted only if it has to be:
/// xdg-open, without a known desktop, doesn't understand the quotes.
fn quoted(path: &str) -> String {
    if path.chars().all(|c| c.is_alphanumeric() || "/._-+".contains(c)) {
        return path.into();
    }
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            // Escaped twice: as a string of the file, and inside quotes.
            '\\' => out.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out + "\""
}

/// A .desktop file that starts Ferry with `args`.
pub fn entry(exe: &Path, args: &str, more: &str) -> String {
    let icon = icon_file().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    format!("[Desktop Entry]\nType=Application\nName=Ferry\nExec={} {args}\nIcon={icon}\nTerminal=false\nStartupWMClass={FOLDER}\n{more}", quoted(&exe.to_string_lossy()))
}

pub fn set_autostart(on: bool) {
    let Some(p) = autostart_file() else { return };
    if !on {
        let _ = std::fs::remove_file(p);
        return;
    }
    let Ok(exe) = own_exe() else { return };
    let text = entry(&exe, "--background", "");
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(p, text);
}

/// Starts with the session already: the path may have changed (a newer
/// AppImage, or moved). Not from a test copy.
pub fn refresh_autostart() {
    if autostart() && std::env::var_os("FERRY_PORT").is_none() {
        set_autostart(true);
    }
}

// ---------- proxy ----------

fn setting(schema: &str, key: &str) -> Option<String> {
    let out = Command::new("gsettings").args(["get", schema, key]).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().trim_matches('\'').to_string())
}

/// The proxy set by hand in KDE's settings, from the text of `kioslaverc`.
fn kde_proxy(text: &str) -> Option<String> {
    let part = text.split("[Proxy Settings]").nth(1)?;
    let part = part.split("\n[").next()?;
    let get = |k: &str| part.lines().find_map(|l| l.split_once('=').filter(|(n, _)| n.trim() == k)).map(|(_, v)| v.trim().to_string());
    // 1 = by hand; the others are none, a script, or the variables.
    if get("ProxyType")? != "1" {
        return None;
    }
    // "http://host 8080", or with ":".
    let entry = |k: &str| get(k).map(|v| v.replace(' ', ":")).filter(|v| !v.is_empty() && !v.ends_with(":0"));
    entry("httpsProxy").or_else(|| entry("httpProxy")).or_else(|| entry("socksProxy").map(|v| format!("socks={v}")))
}

/// The desktop's proxy, set by hand (scripts can't be used by aria2), else
/// the one in the session's variables. Written like Windows' own.
pub fn proxy_setting() -> Option<String> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase();
    let set = if desktop.contains("KDE") {
        std::fs::read_to_string(xdg("XDG_CONFIG_HOME", ".config")?.join("kioslaverc")).ok().and_then(|t| kde_proxy(&t))
    } else if setting("org.gnome.system.proxy", "mode").as_deref() == Some("manual") {
        ["https", "http", "socks"].iter().find_map(|kind| {
            let schema = format!("org.gnome.system.proxy.{kind}");
            let host = setting(&schema, "host").filter(|h| !h.is_empty())?;
            let port = setting(&schema, "port").filter(|p| p != "0")?;
            Some(format!("{kind}={host}:{port}"))
        })
    } else {
        None
    };
    set.or_else(|| {
        ["https_proxy", "HTTPS_PROXY", "http_proxy", "all_proxy", "ALL_PROXY"].iter().find_map(|v| std::env::var(v).ok()).filter(|v| !v.trim().is_empty())
    })
}

// ---------- light or dark ----------

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const LOOK: (&str, &str) = ("org.freedesktop.appearance", "color-scheme");
/// 0 not known (Ferry's own dark) · 1 dark · 2 light.
static SCHEME: AtomicU8 = AtomicU8::new(0);

/// The portal's number: 1 prefers dark, 2 light, 0 nothing in particular,
/// which is what GNOME says with its light look.
fn scheme(v: &Value) -> Option<u8> {
    match v {
        Value::Value(v) => scheme(v),
        Value::U32(1) => Some(1),
        Value::U32(_) => Some(2),
        _ => None,
    }
}

/// Reads the desktop's setting and follows its changes.
fn watch_scheme(ready: std::sync::mpsc::Sender<()>) -> zbus::Result<()> {
    let bus = Connection::session()?;
    let portal = Proxy::new(&bus, PORTAL, PORTAL_PATH, "org.freedesktop.portal.Settings")?;
    let changes = portal.receive_signal("SettingChanged")?;
    let now: OwnedValue = portal.call("Read", &LOOK)?;
    if let Some(s) = scheme(&now) {
        SCHEME.store(s, Ordering::Relaxed);
    }
    let _ = ready.send(());
    for m in changes {
        let body = m.body();
        if let Ok((space, key, v)) = body.deserialize::<(String, String, Value)>() {
            if (space.as_str(), key.as_str()) == LOOK {
                if let Some(s) = scheme(&v) {
                    SCHEME.store(s, Ordering::Relaxed);
                }
            }
        }
    }
    Ok(())
}

/// Is the desktop in light mode? Asked every few seconds: the answer is kept.
pub fn light_mode() -> bool {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Err(e) = watch_scheme(tx) {
                eprintln!("light or dark: {e}");
            }
        });
        // The first window should open with the right colours.
        let _ = rx.recv_timeout(Duration::from_millis(600));
    });
    SCHEME.load(Ordering::Relaxed) == 2
}

// ---------- power and sound ----------

/// Asks the session manager; it may want the user's password.
fn login(method: &'static str) {
    std::thread::spawn(move || {
        let ask = || -> zbus::Result<()> {
            let bus = Connection::system()?;
            Proxy::new(&bus, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager")?.call(method, &(true,))
        };
        if let Err(e) = ask() {
            eprintln!("{method}: {e}");
        }
    });
}

/// Tells `f` when the PC is about to sleep and when it woke up. The session
/// manager waits for it (a few seconds at most) while Ferry holds its "delay".
pub fn on_sleep(f: fn(super::super::Power)) {
    std::thread::spawn(move || {
        let watch = || -> zbus::Result<()> {
            let bus = Connection::system()?;
            let login = Proxy::new(&bus, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager")?;
            let hold = || login.call::<_, _, zbus::zvariant::OwnedFd>("Inhibit", &("sleep", "Ferry", "Saving the downloads", "delay")).map_err(|e| eprintln!("sleep: {e}")).ok();
            let mut signals = login.receive_signal("PrepareForSleep")?;
            let mut delay = hold();
            while let Some(m) = signals.next() {
                if m.body().deserialize::<bool>()? {
                    f(super::super::Power::Sleep);
                    drop(delay.take()); // now it can sleep
                } else {
                    delay = hold();
                    f(super::super::Power::Woke);
                }
            }
            Ok(())
        };
        if let Err(e) = watch() {
            eprintln!("sleep: {e}");
        }
    });
}

pub fn sleep() {
    login("Suspend");
}

pub fn shut_down() {
    login("PowerOff");
}

/// Plays a WAV without waiting for it to end, with the first player there is
/// (PipeWire, PulseAudio, ALSA).
pub fn play_wav(data: &'static [u8]) {
    std::thread::spawn(move || {
        let Some(dir) = data_dir() else { return };
        let file = dir.join(format!("sound-{}.wav", data.len()));
        if !file.is_file() && std::fs::create_dir_all(&dir).and_then(|_| std::fs::File::create(&file)?.write_all(data)).is_err() {
            return;
        }
        for player in ["pw-play", "paplay", "aplay"] {
            let mut cmd = Command::new(player);
            if player == "aplay" {
                cmd.arg("-q");
            }
            if cmd.arg(&file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) {
                return;
            }
        }
    });
}

// ---------- browsers ----------

/// The first of these commands that is there: in PATH, or as a Flatpak.
pub fn browser_exe(names: &[&str]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend(xdg("XDG_DATA_HOME", ".local/share").map(|d| d.join("flatpak/exports/bin")));
    dirs.push("/var/lib/flatpak/exports/bin".into());
    names.iter().find_map(|n| dirs.iter().map(|d| d.join(n)).find(|p| p.is_file()))
}

/// Tells every browser of that family where the extension's helper is, with
/// a copy of `manifest` in the folder each one looks at. Only for the ones
/// the user has: Ferry does this on every start.
pub fn point_browsers(name: &str, manifest: &Path, firefox: bool) {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
    let Some(config) = config_dir().and_then(|d| Some(d.parent()?.to_path_buf())) else { return };
    let mut to: Vec<PathBuf> = vec![];
    if firefox {
        // Firefox looks in ~/.mozilla even with its profile in ~/.config, and
        // so do Zen and Floorp. The others have a folder of their own. Ubuntu's
        // Firefox is a Snap with its profile elsewhere, and the system reads
        // ~/.mozilla for it.
        let theirs = [
            home.join(".mozilla"),
            home.join(".librewolf"),
            home.join(".waterfox"),
            home.join(".zen"),
            home.join(".floorp"),
            config.join("mozilla"),
            config.join("librewolf"),
            config.join("waterfox"),
            config.join("zen"),
            config.join("floorp"),
        ];
        to.extend(theirs.into_iter().filter(|d| d.is_dir()));
        let snap = home.join("snap/firefox").is_dir();
        if (snap || !to.is_empty()) && !to.contains(&home.join(".mozilla")) {
            to.push(home.join(".mozilla"));
        }
        to.iter_mut().for_each(|d| d.push("native-messaging-hosts"));
    } else {
        let theirs = [
            "google-chrome",
            "google-chrome-beta",
            "google-chrome-unstable",
            "chromium",
            "microsoft-edge",
            "BraveSoftware/Brave-Browser",
            "vivaldi",
            "opera",
            "net.imput.helium",
            "thorium",
        ];
        to.extend(theirs.iter().map(|d| config.join(d)).filter(|d| d.is_dir()).map(|d| d.join("NativeMessagingHosts")));
    }
    for dir in to {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::copy(manifest, dir.join(format!("{name}.json")));
    }
}

/// Shows a file selected in its folder. False if the desktop's file manager
/// can't be asked to.
pub fn select_file(path: &Path) -> bool {
    let Some(uri) = file_uri(path) else { return false };
    let ask = || -> zbus::Result<()> {
        let bus = Connection::session()?;
        let files = Proxy::new(&bus, "org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1")?;
        files.call("ShowItems", &([uri.as_str()].as_slice(), ""))
    };
    ask().is_ok()
}

/// file:///home/me/A%20file.zip
fn file_uri(path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    if !path.is_absolute() {
        return None;
    }
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_line() {
        assert_eq!(quoted("/home/me/Ferry-x86_64.AppImage"), "/home/me/Ferry-x86_64.AppImage");
        assert_eq!(quoted("/opt/My Apps/ferry"), "\"/opt/My Apps/ferry\"");
        assert_eq!(quoted("/a$b/100%"), "\"/a\\\\$b/100%%\"");
    }

    #[test]
    fn uris() {
        assert_eq!(file_uri(Path::new("/home/me/Añadir 1.zip")).as_deref(), Some("file:///home/me/A%C3%B1adir%201.zip"));
        assert_eq!(file_uri(Path::new("a.zip")), None);
    }

    #[test]
    fn kde() {
        let file = |kind: &str| format!("[$Version]\nx=1\n\n[Proxy Settings]\nProxyType={kind}\nhttpProxy=http://a 80\nhttpsProxy=http://b 8080\n\n[Other]\nProxyType=9\n");
        assert_eq!(kde_proxy(&file("1")).as_deref(), Some("http://b:8080"));
        assert_eq!(kde_proxy(&file("0")), None);
        assert_eq!(kde_proxy("[Proxy Settings]\nProxyType=1\nsocksProxy=socks://s 1080\n").as_deref(), Some("socks=socks://s:1080"));
        assert_eq!(kde_proxy(""), None);
    }

    #[test]
    fn look() {
        assert_eq!(scheme(&Value::U32(1)), Some(1));
        assert_eq!(scheme(&Value::Value(Box::new(Value::U32(2)))), Some(2));
        assert_eq!(scheme(&Value::U32(0)), Some(2));
        assert_eq!(scheme(&Value::from("x")), None);
    }
}
