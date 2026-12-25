//! Which fonts Windows has. The installer uses this file too.

use windows_sys::Win32::Foundation::LPARAM;
use windows_sys::Win32::Graphics::Gdi::{EnumFontFamiliesExW, GetDC, ReleaseDC, DEFAULT_CHARSET, LOGFONTW, TEXTMETRICW};

/// Windows 11's own icons. Windows 10 doesn't have them, and draws nothing in
/// their place: Ferry uses the ones it carries (assets/fonts/FerryIcons.ttf).
pub const ICONS: &str = "Segoe Fluent Icons";
pub const OWN_ICONS: &str = "Ferry Icons";

/// Is this font installed?
pub fn has(name: &str) -> bool {
    unsafe extern "system" fn found(_: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, seen: LPARAM) -> i32 {
        // SAFETY: `seen` is the bool below, alive during the whole call.
        unsafe { *(seen as *mut bool) = true };
        0 // one is enough
    }
    // SAFETY: an all-zero LOGFONTW is valid.
    let mut font: LOGFONTW = unsafe { std::mem::zeroed() };
    font.lfCharSet = DEFAULT_CHARSET;
    // The last one stays 0.
    let room = font.lfFaceName.len() - 1;
    for (to, c) in font.lfFaceName[..room].iter_mut().zip(name.encode_utf16()) {
        *to = c;
    }
    let mut seen = false;
    // SAFETY: the screen's DC is given back, and the pointers live until then.
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        EnumFontFamiliesExW(dc, &font, Some(found), &mut seen as *mut bool as LPARAM, 0);
        ReleaseDC(std::ptr::null_mut(), dc);
    }
    seen
}

#[cfg(test)]
mod tests {
    #[test]
    fn installed_fonts() {
        assert!(super::has("Segoe UI"));
        assert!(!super::has("Ferry has no such font"));
    }
}
