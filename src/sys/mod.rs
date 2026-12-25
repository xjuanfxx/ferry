//! Everything that depends on the operating system. The rest of Ferry calls
//! `sys::…` and doesn't know which one it runs on: `windows/` and `linux/`
//! have the same functions.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(windows))]
mod linux;
#[cfg(not(windows))]
pub use linux::*;

/// What the system is about to do, or just did.
#[derive(Clone, Copy, Debug)]
pub enum Power {
    /// About to sleep or hibernate, once the handler returns.
    Sleep,
    Woke,
    /// Shutting down, restarting or signing out, once the handler returns.
    End,
}

/// What the user chose in the tray icon's menu (or its notification).
#[derive(Clone, Copy, Debug)]
pub enum TrayEvent {
    Show,
    PauseAll,
    ResumeAll,
    Quit,
    /// The last notification was clicked.
    NoticeClick,
    /// A speed limit from the menu, in bytes per second (0 = none).
    Limit(u64),
    /// "Custom…" in the speed limit menu.
    LimitCustom,
    /// When downloads finish: 0 do nothing · 1 sleep · 2 shut down.
    WhenDone(i32),
}
