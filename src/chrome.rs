//! Native window dragging and resizing for the frameless window.
//!
//! Instead of starting a drag from a Slint touch area (which left Slint
//! thinking the button was still down after Windows' own move loop, so the
//! window stopped moving), the window answers WM_NCHITTEST: empty parts of the
//! top bar and sidebar count as the title bar and the edges as resize borders.
//! Windows then does the dragging, Aero Snap and the double-click maximize.

use std::cell::Cell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    /// Zone of the last title-bar hit: 1 = top bar, 2 = sidebar.
    static LAST_ZONE: Cell<i32> = const { Cell::new(0) };
    static LAST_MAX: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Installs the hit test on the main window.
pub fn install(hwnd: HWND) {
    unsafe {
        SetWindowSubclass(hwnd, Some(proc), 1, 0);
    }
}

fn lparam_point(lp: LPARAM) -> POINT {
    POINT { x: (lp & 0xffff) as i16 as i32, y: ((lp >> 16) & 0xffff) as i16 as i32 }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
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
            let Some((scale, maximized)) = crate::window_scale() else { return r };
            // Resize borders (not while maximized).
            if !maximized {
                let b = (6.0 * scale) as i32;
                let (l, t, rr, bb) = (pt.x < b, pt.y < b, pt.x >= rc.right - b, pt.y >= rc.bottom - b);
                let c = (14.0 * scale) as i32; // larger grab area at the corners
                let (lc, tc, rc2, bc) = (pt.x < c, pt.y < c, pt.x >= rc.right - c, pt.y >= rc.bottom - c);
                let hit = if (t && lc) || (l && tc) {
                    HTTOPLEFT
                } else if (t && rc2) || (rr && tc) {
                    HTTOPRIGHT
                } else if (bb && lc) || (l && bc) {
                    HTBOTTOMLEFT
                } else if (bb && rc2) || (rr && bc) {
                    HTBOTTOMRIGHT
                } else if l {
                    HTLEFT
                } else if rr {
                    HTRIGHT
                } else if t {
                    HTTOP
                } else if bb {
                    HTBOTTOM
                } else {
                    0
                };
                if hit != 0 {
                    return hit as LRESULT;
                }
            }
            let zone = crate::drag_zone(pt.x as f32 / scale, pt.y as f32 / scale);
            if zone != 0 {
                LAST_ZONE.with(|z| z.set(zone));
                return HTCAPTION as LRESULT;
            }
            r
        }
        // Double-clicking the sidebar must not maximize (only the top bar does).
        WM_NCLBUTTONDBLCLK if wp == HTCAPTION as WPARAM && LAST_ZONE.with(|z| z.get()) == 2 => 0,
        // No system menu on right-click in the drag areas.
        WM_NCRBUTTONUP if wp == HTCAPTION as WPARAM => 0,
        WM_SIZE => {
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
        _ => DefSubclassProc(hwnd, msg, wp, lp),
    }
}
