//! The tray icon (StatusNotifierItem, which KDE, Ubuntu and most desktops
//! show; plain GNOME needs an extension) and the notifications.
//!
//! The menu has the same entries as on Windows (../windows/tray.rs). Its
//! choices go to the Slint event loop, never touched from the D-Bus threads.

use super::super::TrayEvent;
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::MenuItem;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use zbus::blocking::Connection;
use zbus::zvariant::Value;

const LIMITS_MB: [u64; 5] = [0, 1, 5, 10, 25];
/// The speed limit in force, to tick it in the menu.
static LIMIT: AtomicU64 = AtomicU64::new(0);
/// Runs on the Slint event loop thread.
static HANDLER: OnceLock<fn(TrayEvent)> = OnceLock::new();
/// Show, pause all, resume all, quit, speed limit, no limit, custom, when
/// downloads finish, do nothing, sleep, shut down.
static LABELS: Mutex<[String; 11]> = Mutex::new([const { String::new() }; 11]);
/// Does the desktop show the icon right now?
static SHOWN: AtomicBool = AtomicBool::new(false);
static ICON: OnceLock<Handle<Item>> = OnceLock::new();

pub fn set_limit(bytes: u64) {
    LIMIT.store(bytes, Ordering::Relaxed);
}

pub fn set_labels(labels: [String; 11]) {
    if let Ok(mut l) = LABELS.lock() {
        *l = labels;
    }
}

/// Is there an icon to come back from? Not every desktop shows it.
pub fn available() -> bool {
    SHOWN.load(Ordering::Relaxed)
}

fn send(ev: TrayEvent) {
    if let Some(f) = HANDLER.get().copied() {
        let _ = slint::invoke_from_event_loop(move || f(ev));
    }
}

/// A PNG as the tray wants it: ARGB.
fn pixels(data: &[u8]) -> Option<ksni::Icon> {
    let mut r = png::Decoder::new(std::io::Cursor::new(data)).read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let data = buf[..info.buffer_size()].chunks_exact(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
    Some(ksni::Icon { width: info.width as i32, height: info.height as i32, data })
}

struct Item {
    tip: String,
}

fn entry(label: &str, ev: TrayEvent) -> MenuItem<Item> {
    StandardItem { label: label.replace('_', "__"), activate: Box::new(move |_| send(ev)), ..Default::default() }.into()
}

fn tick(label: &str, on: bool, ev: TrayEvent) -> MenuItem<Item> {
    CheckmarkItem { label: label.replace('_', "__"), checked: on, activate: Box::new(move |_| send(ev)), ..Default::default() }.into()
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        super::FOLDER.into()
    }

    fn title(&self) -> String {
        "Ferry".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let all: [&[u8]; 4] = [
            include_bytes!("../../../extension/icons/16.png"),
            include_bytes!("../../../extension/icons/32.png"),
            include_bytes!("../../../extension/icons/48.png"),
            include_bytes!("../../../extension/icons/128.png"),
        ];
        all.iter().filter_map(|d| pixels(d)).collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: self.tip.clone(), ..Default::default() }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        send(TrayEvent::Show);
    }

    fn watcher_online(&self) {
        SHOWN.store(true, Ordering::Relaxed);
    }

    /// The panel closed or restarted: wait for it.
    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        SHOWN.store(false, Ordering::Relaxed);
        true
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let l = LABELS.lock().map(|l| l.clone()).unwrap_or_default();
        let cur = LIMIT.load(Ordering::Relaxed);
        let known = LIMITS_MB.iter().any(|mb| cur == mb << 20);
        let mut limits: Vec<MenuItem<Self>> = LIMITS_MB
            .iter()
            .map(|mb| tick(&if *mb == 0 { l[5].clone() } else { format!("{mb} MB/s") }, cur == mb << 20, TrayEvent::Limit(mb << 20)))
            .collect();
        limits.push(MenuItem::Separator);
        limits.push(if known { entry(&l[6], TrayEvent::LimitCustom) } else { tick(&format!("{} ({})", l[6], crate::limit_text(cur)), true, TrayEvent::LimitCustom) });
        let when = crate::power::get();
        vec![
            entry(&l[0], TrayEvent::Show),
            entry(&l[1], TrayEvent::PauseAll),
            entry(&l[2], TrayEvent::ResumeAll),
            SubMenu { label: l[4].clone(), submenu: limits, ..Default::default() }.into(),
            SubMenu {
                label: l[7].clone(),
                submenu: (0..3).map(|i| tick(&l[8 + i as usize], when == i, TrayEvent::WhenDone(i))).collect(),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            entry(&l[3], TrayEvent::Quit),
        ]
    }
}

pub struct Tray {
    notices: std::sync::mpsc::Sender<(String, String)>,
}

impl Tray {
    /// Puts the icon up as soon as the desktop has a place for it.
    /// `handler` is called on the Slint event loop.
    pub fn new(handler: fn(TrayEvent), tip: &str) -> Option<Tray> {
        let _ = HANDLER.set(handler);
        let tip = tip.to_string();
        // Off the event loop: the session's D-Bus may be slow to answer.
        std::thread::spawn(move || {
            // Only told when there's no place for it (`watcher_offline`).
            SHOWN.store(true, Ordering::Relaxed);
            match (Item { tip }).assume_sni_available(true).spawn() {
                Ok(h) => {
                    let _ = ICON.set(h);
                }
                Err(e) => {
                    SHOWN.store(false, Ordering::Relaxed);
                    eprintln!("tray: {e}");
                }
            }
        });
        let (notices, list) = std::sync::mpsc::channel::<(String, String)>();
        std::thread::spawn(move || {
            // Connects with the first notification.
            let mut bus = None;
            for (title, body) in list {
                bus = bus.or_else(notice_bus);
                if let Some(Err(e)) = bus.as_ref().map(|c| show(c, &title, &body)) {
                    eprintln!("notification: {e}");
                    bus = None;
                }
            }
        });
        Some(Tray { notices })
    }

    /// Hover text, e.g. "Ferry · 6.2 MB/s · 1 active". The menu is read
    /// again with it, so its ticks follow the settings.
    pub fn set_tip(&mut self, tip: &str) {
        let tip = tip.to_string();
        if let Some(h) = ICON.get() {
            h.update(|i| i.tip = tip);
        }
    }

    /// A notification of the desktop's. Silent: Ferry plays its own sound.
    pub fn notify(&mut self, title: &str, body: &str) {
        let _ = self.notices.send((title.into(), body.into()));
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if let Some(h) = ICON.get() {
            h.shutdown().wait();
        }
    }
}

// ---------- notifications ----------

const NOTICES: &str = "org.freedesktop.Notifications";
const NOTICES_PATH: &str = "/org/freedesktop/Notifications";
/// The last one shown: a click on an older one does nothing, as on Windows.
static LAST: AtomicU32 = AtomicU32::new(0);

/// The session's D-Bus, listening to clicks on the notifications.
fn notice_bus() -> Option<Connection> {
    let bus = Connection::session().ok()?;
    let clicks = zbus::blocking::Proxy::new(&bus, NOTICES, NOTICES_PATH, NOTICES).ok()?.receive_signal("ActionInvoked").ok()?;
    std::thread::spawn(move || {
        for m in clicks {
            if m.body().deserialize::<(u32, String)>().is_ok_and(|(id, _)| id == LAST.load(Ordering::Relaxed)) {
                send(TrayEvent::NoticeClick);
            }
        }
    });
    Some(bus)
}

fn show(bus: &Connection, title: &str, body: &str) -> zbus::Result<()> {
    // The text may carry marks, so a file called "<b>" has to be escaped.
    let body = body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let icon = super::desktop::icon_file().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let hints: HashMap<&str, Value> = HashMap::from([("suppress-sound", true.into()), ("desktop-entry", super::FOLDER.into())]);
    // Some desktops show the click on it as a button.
    let button = crate::i18n::tr("Show");
    let actions = ["default", button.as_str()];
    let args = ("Ferry", 0u32, icon.as_str(), title, body.as_str(), actions.as_slice(), hints, -1i32);
    let r = bus.call_method(Some(NOTICES), NOTICES_PATH, Some(NOTICES), "Notify", &args)?;
    LAST.store(r.body().deserialize()?, Ordering::Relaxed);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon() {
        let i = super::pixels(include_bytes!("../../../extension/icons/32.png")).unwrap();
        assert_eq!((i.width, i.height, i.data.len()), (32, 32, 32 * 32 * 4));
        // Something in the middle, opaque.
        assert_eq!(i.data[(16 * 32 + 16) * 4], 255);
    }
}
