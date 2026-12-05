//! What happens when downloads end: a sound and a Windows notification from
//! the tray icon. Called from the aria2 worker; the notification itself is
//! shown on the Slint event loop, where the tray icon lives.
use crate::sound::{self, Sound};
use std::sync::atomic::{AtomicBool, Ordering};

/// A download that just finished or failed.
#[derive(Clone, Debug)]
pub struct Notice {
    pub gid: String,
    pub name: String,
    /// The file on disk, when there is one.
    pub path: String,
    pub ok: bool,
    pub error: String,
}

/// Settings → General → Notifications.
static ON: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

pub fn finished(list: Vec<Notice>) {
    if list.is_empty() {
        return;
    }
    sound::play(if list.iter().any(|n| !n.ok) { Sound::Error } else { Sound::Done });
    if ON.load(Ordering::Relaxed) {
        let _ = slint::invoke_from_event_loop(move || crate::show_notice(list));
    }
}
