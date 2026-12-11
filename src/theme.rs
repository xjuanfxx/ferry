//! Light or dark (Settings → General → Theme): follow Windows (the default),
//! or always one of them. Every window gets it through Slint's `Theme`
//! global, and the thin window border follows too (see chrome.rs).

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// 0 = follow Windows, 1 = light, 2 = dark.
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

/// Works out light or dark again (Windows' setting may have changed).
/// True when it changed.
pub fn refresh() -> bool {
    let light = match mode() {
        1 => true,
        2 => false,
        _ => windows_light(),
    };
    LIGHT.swap(light, Ordering::Relaxed) != light
}

pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// Windows' "app mode" (Settings → Personalization → Colors).
#[cfg(windows)]
fn windows_light() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (k, n) = (w("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w("AppsUseLightTheme"));
    let mut v: u32 = 0;
    let mut size = 4u32;
    let st = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as *mut _, &mut size)
    };
    st == 0 && v == 1
}

#[cfg(not(windows))]
fn windows_light() -> bool {
    false
}

/// The border colour Windows draws around the frameless windows (COLORREF).
pub fn border() -> u32 {
    if is_light() { 0x00d9_d2d2 } else { 0x002b_2626 }
}
