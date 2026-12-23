//! "When downloads finish": put the PC to sleep or shut it down. Chosen from
//! the tray or Settings, used once, then back to "do nothing".
use std::sync::atomic::{AtomicI32, Ordering};

/// 0 do nothing · 1 sleep · 2 shut down.
static WHEN_DONE: AtomicI32 = AtomicI32::new(0);

pub fn set(v: i32) {
    WHEN_DONE.store(v.clamp(0, 2), Ordering::Relaxed);
}

pub fn get() -> i32 {
    WHEN_DONE.load(Ordering::Relaxed)
}

/// Does it now (after the countdown).
pub fn act(what: i32) {
    match what {
        1 => crate::sys::sleep(),
        2 => crate::sys::shut_down(),
        _ => {}
    }
}
