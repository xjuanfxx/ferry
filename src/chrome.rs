//! Native window dragging and resizing for the frameless windows.
//!
//! Instead of starting a drag from a Slint touch area (which left Slint
//! thinking the button was still down after Windows' own move loop, so the
//! window stopped moving), the windows answer WM_NCHITTEST: empty parts of the
//! top bar and sidebar count as the title bar and the edges as resize borders.
//! Windows then does the dragging, Aero Snap and the double-click maximize.

use std::cell::Cell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Which window a subclass belongs to.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Main = 0,
    /// Download popup: dragged by its header, not resizable, never maximized.
    Popup = 1,
}

thread_local! {
    /// Zone of the last title-bar hit on the main window: 1 = top bar, 2 = sidebar.
    static LAST_ZONE: Cell<i32> = const { Cell::new(0) };
    static LAST_MAX: Cell<Option<bool>> = const { Cell::new(None) };
    /// Current DPI of each subclassed window.
    static DPI: std::cell::RefCell<std::collections::HashMap<isize, u32>> = Default::default();
}

/// Posted to a window to set its size again after a DPI change.
const WM_FIX_SIZE: u32 = WM_APP + 0x46;

pub fn install(hwnd: HWND, kind: Kind) {
    unsafe {
        DPI.with(|d| d.borrow_mut().insert(hwnd as isize, GetDpiForWindow(hwnd)));
        border(hwnd);
        SetWindowSubclass(hwnd, Some(proc), 1, kind as usize);
    }
}

/// A thin border in the theme's colour instead of Windows' default (Windows 11).
unsafe fn border(hwnd: HWND) {
    let color: u32 = crate::theme::border();
    windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
        hwnd,
        windows_sys::Win32::Graphics::Dwm::DWMWA_BORDER_COLOR as u32,
        &color as *const u32 as *const _,
        4,
    );
}

/// Light or dark changed: every frameless window's border follows.
pub fn recolor() {
    let all: Vec<isize> = DPI.with(|d| d.borrow().keys().copied().collect());
    for h in all {
        unsafe { border(h as HWND) };
    }
}

fn lparam_point(lp: LPARAM) -> POINT {
    POINT { x: (lp & 0xffff) as i16 as i32, y: ((lp >> 16) & 0xffff) as i16 as i32 }
}

unsafe fn resize_edge(pt: POINT, rc: &RECT, scale: f32) -> u32 {
    let b = (6.0 * scale) as i32;
    let (l, t, r, bb) = (pt.x < b, pt.y < b, pt.x >= rc.right - b, pt.y >= rc.bottom - b);
    let c = (14.0 * scale) as i32; // larger grab area at the corners
    let (lc, tc, rc2, bc) = (pt.x < c, pt.y < c, pt.x >= rc.right - c, pt.y >= rc.bottom - c);
    if (t && lc) || (l && tc) {
        HTTOPLEFT
    } else if (t && rc2) || (r && tc) {
        HTTOPRIGHT
    } else if (bb && lc) || (l && bc) {
        HTBOTTOMLEFT
    } else if (bb && rc2) || (r && bc) {
        HTBOTTOMRIGHT
    } else if l {
        HTLEFT
    } else if r {
        HTRIGHT
    } else if t {
        HTTOP
    } else if bb {
        HTBOTTOM
    } else {
        0
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, data: usize) -> LRESULT {
    let kind = if data == Kind::Popup as usize { Kind::Popup } else { Kind::Main };
    match msg {
        WM_NCHITTEST => {
            let r = DefSubclassProc(hwnd, msg, wp, lp);
            if r != HTCLIENT as LRESULT {
                return r;
            }
            let mut pt = lparam_point(lp);
            ScreenToClient(hwnd, &mut pt);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
            let (x, y) = (pt.x as f32 / scale, pt.y as f32 / scale);
            match kind {
                Kind::Popup => {
                    // The header, minus the minimize and close buttons in its corner.
                    let w = rc.right as f32 / scale;
                    if y < 50.0 && x < w - 84.0 {
                        return HTCAPTION as LRESULT;
                    }
                    r
                }
                Kind::Main => {
                    if IsZoomed(hwnd) == 0 {
                        let hit = resize_edge(pt, &rc, scale);
                        if hit != 0 {
                            return hit as LRESULT;
                        }
                    }
                    let zone = crate::drag_zone(x, y);
                    if zone != 0 {
                        LAST_ZONE.with(|z| z.set(zone));
                        return HTCAPTION as LRESULT;
                    }
                    r
                }
            }
        }
        // Only the main window's top bar maximizes on double-click.
        WM_NCLBUTTONDBLCLK if wp == HTCAPTION as WPARAM && (kind == Kind::Popup || LAST_ZONE.with(|z| z.get()) == 2) => 0,
        // No system menu on right-click in the drag areas.
        WM_NCRBUTTONUP if wp == HTCAPTION as WPARAM => 0,
        WM_SIZE if kind == Kind::Main => {
            let r = DefSubclassProc(hwnd, msg, wp, lp);
            let m = match wp as u32 {
                SIZE_MAXIMIZED => Some(true),
                SIZE_RESTORED => Some(false),
                _ => None,
            };
            if let Some(m) = m {
                if LAST_MAX.with(|l| l.replace(Some(m))) != Some(m) {
                    let _ = slint::invoke_from_event_loop(move || crate::set_max_flag(m));
                }
            }
            r
        }
        // winit and Slint both rescale the window when it moves to a monitor
        // with another DPI, so it ended up scaled twice (1.25 x 1.25). Keep its
        // size in logical pixels instead.
        WM_DPICHANGED => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let old = DPI.with(|d| d.borrow().get(&(hwnd as isize)).copied());
            let new = (wp & 0xffff) as u32;
            let r = DefSubclassProc(hwnd, msg, wp, lp);
            DPI.with(|d| d.borrow_mut().insert(hwnd as isize, new));
            if let Some(old) = old.filter(|&o| o != new && IsZoomed(hwnd) == 0) {
                let f = new as f32 / old as f32;
                let (w, h) = ((rc.right as f32 * f).round() as i32, (rc.bottom as f32 * f).round() as i32);
                SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                // Slint may still apply its own resize afterwards: set it again
                // once the messages already queued have run.
                PostMessageW(hwnd, WM_FIX_SIZE, w as WPARAM, h as LPARAM);
            }
            r
        }
        WM_FIX_SIZE => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let (w, h) = (wp as i32, lp as i32);
            if (rc.right, rc.bottom) != (w, h) && IsZoomed(hwnd) == 0 {
                SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            0
        }
        _ => DefSubclassProc(hwnd, msg, wp, lp),
    }
}
