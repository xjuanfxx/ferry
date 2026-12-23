//! Moving and resizing the frameless windows: the same areas as on Windows
//! (see ../windows/chrome.rs), handed to the desktop, which does the rest
//! (snapping to the edges too). Works on X11 and Wayland.

use slint::winit_030::winit::event::{ElementState, MouseButton, WindowEvent};
use slint::winit_030::winit::window::{CursorIcon, ResizeDirection, Window};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The edge under the mouse, wider at the corners. In logical pixels.
fn edge(x: f32, y: f32, w: f32, h: f32) -> Option<ResizeDirection> {
    let near = |b: f32| (x < b, y < b, x >= w - b, y >= h - b);
    let (l, t, r, b) = near(6.0);
    let (lc, tc, rc, bc) = near(14.0);
    Some(if (t && lc) || (l && tc) {
        ResizeDirection::NorthWest
    } else if (t && rc) || (r && tc) {
        ResizeDirection::NorthEast
    } else if (b && lc) || (l && bc) {
        ResizeDirection::SouthWest
    } else if (b && rc) || (r && bc) {
        ResizeDirection::SouthEast
    } else if l {
        ResizeDirection::West
    } else if r {
        ResizeDirection::East
    } else if t {
        ResizeDirection::North
    } else if b {
        ResizeDirection::South
    } else {
        return None;
    })
}

#[derive(PartialEq)]
enum Area {
    Edge(ResizeDirection),
    /// Moves the window; the top bar also maximizes it with a double click.
    Bar { top: bool },
    /// Slint's.
    Inside,
}

fn area(win: &Window, popup: bool, x: f32, y: f32) -> Area {
    let size = win.inner_size().to_logical::<f32>(win.scale_factor());
    if popup {
        // The header, minus the minimize and close buttons in its corner.
        return if y < 50.0 && x < size.width - 84.0 { Area::Bar { top: false } } else { Area::Inside };
    }
    if !win.is_maximized() {
        if let Some(e) = edge(x, y, size.width, size.height) {
            return Area::Edge(e);
        }
    }
    match crate::drag_zone(x, y) {
        0 => Area::Inside,
        zone => Area::Bar { top: zone == 1 },
    }
}

/// The screen Ferry was last seen on, in pixels (left, top, width, height),
/// and its scale. Not known until a window opens.
static SCREEN: Mutex<Option<((f32, f32, f32, f32), f32)>> = Mutex::new(None);

/// Where to put the next window. On Wayland the desktop decides anyway.
pub fn work_area() -> Option<(f32, f32, f32, f32)> {
    SCREEN.lock().ok()?.map(|s| s.0)
}

pub fn screen_scale() -> f32 {
    SCREEN.lock().ok().and_then(|s| *s).map_or(1.0, |s| s.1)
}

fn note_screen(win: &Window) {
    let Some(m) = win.current_monitor() else { return };
    let (p, s) = (m.position(), m.size());
    if s.width > 0 && s.height > 0 {
        if let Ok(mut screen) = SCREEN.lock() {
            *screen = Some(((p.x as f32, p.y as f32, s.width as f32, s.height as f32), win.scale_factor() as f32));
        }
    }
}

/// Watches the mouse of a window. False while the native one doesn't exist.
pub fn dress_window(window: &slint::Window, popup: bool) -> bool {
    if !window.has_winit_window() {
        return false;
    }
    window.with_winit_window(note_screen);
    let mut at = (0.0f32, 0.0f32);
    let mut on_edge = false;
    let mut last: Option<Instant> = None;
    // Where the bar was pressed: it moves once the mouse does, so that a
    // double click isn't taken for a drag.
    let mut held: Option<(f32, f32)> = None;
    let mut maximized = false;
    window.on_winit_window_event(move |w, event| {
        w.with_winit_window(|win: &Window| match event {
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(win.scale_factor());
                at = (p.x, p.y);
                if held.is_some_and(|h| (h.0 - at.0).abs().max((h.1 - at.1).abs()) > 3.0) {
                    held = None;
                    last = None;
                    let _ = win.drag_window();
                    return EventResult::PreventDefault;
                }
                if let Area::Edge(e) = area(win, popup, at.0, at.1) {
                    win.set_cursor(CursorIcon::from(e));
                    on_edge = true;
                } else if std::mem::take(&mut on_edge) {
                    win.set_cursor(CursorIcon::Default);
                }
                EventResult::Propagate
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => match area(win, popup, at.0, at.1) {
                Area::Inside => EventResult::Propagate,
                Area::Edge(e) => {
                    let _ = win.drag_resize_window(e);
                    EventResult::PreventDefault
                }
                Area::Bar { top } => {
                    let again = last.take().is_some_and(|t| t.elapsed() < Duration::from_millis(400));
                    if top && again {
                        win.set_maximized(!win.is_maximized());
                    } else {
                        last = Some(Instant::now());
                        held = Some(at);
                    }
                    EventResult::PreventDefault
                }
            },
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
                held = None;
                EventResult::Propagate
            }
            WindowEvent::Moved(_) => {
                note_screen(win);
                EventResult::Propagate
            }
            // The desktop may maximize it by itself (dragged to the top…).
            WindowEvent::Resized(_) if !popup => {
                let now = win.is_maximized();
                if std::mem::replace(&mut maximized, now) != now {
                    let _ = slint::invoke_from_event_loop(move || crate::set_max_flag(now));
                }
                EventResult::Propagate
            }
            _ => EventResult::Propagate,
        })
        .unwrap_or(EventResult::Propagate)
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges() {
        let at = |x, y| edge(x, y, 1000.0, 600.0);
        assert_eq!(at(500.0, 300.0), None);
        assert_eq!(at(2.0, 300.0), Some(ResizeDirection::West));
        assert_eq!(at(2.0, 10.0), Some(ResizeDirection::NorthWest));
        assert_eq!(at(990.0, 598.0), Some(ResizeDirection::SouthEast));
        assert_eq!(at(10.0, 10.0), None);
    }
}
