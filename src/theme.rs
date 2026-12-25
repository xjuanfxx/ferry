//! Light or dark (Settings → General → Theme): follow the system (the default),
//! or always one of them. Every window gets it through Slint's `Theme`
//! global, and the thin window border follows too (see sys/windows/chrome.rs).

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// 0 = follow the system, 1 = light, 2 = dark.
static MODE: AtomicI32 = AtomicI32::new(0);
/// What is shown now.
static LIGHT: AtomicBool = AtomicBool::new(false);

pub fn set_mode(m: i32) {
    MODE.store(m.clamp(0, 2), Ordering::Relaxed);
    refresh();
}

pub fn mode() -> i32 {
    MODE.load(Ordering::Relaxed)
}

/// Works out light or dark again (the system's setting may have changed).
/// True when it changed.
pub fn refresh() -> bool {
    let light = match mode() {
        1 => true,
        2 => false,
        _ => crate::sys::light_mode(),
    };
    LIGHT.swap(light, Ordering::Relaxed) != light
}

pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// Gives a window its colours and icons.
pub fn dress(t: &crate::Theme) {
    t.set_light(is_light());
    #[cfg(windows)]
    {
        use crate::sys::fonts;
        static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*HAS.get_or_init(|| fonts::has(fonts::ICONS)) {
            t.set_icons(fonts::OWN_ICONS.into());
        }
    }
}

/// The border colour Windows draws around the frameless windows (COLORREF).
#[cfg(windows)]
pub fn border() -> u32 {
    if is_light() { 0x00d9_d2d2 } else { 0x002b_2626 }
}
