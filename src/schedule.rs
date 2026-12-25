//! Download only between two times of day, on chosen days
//! (Settings → Downloads → Schedule). Outside that window the aria2 worker
//! pauses what is running and marks it `held`; when the window opens again it
//! resumes only those, so downloads the user paused stay paused.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static ON: AtomicBool = AtomicBool::new(false);
/// Minutes after midnight.
static FROM: AtomicU32 = AtomicU32::new(0);
static TO: AtomicU32 = AtomicU32::new(0);
/// Days the window opens: bit 0 = Monday … bit 6 = Sunday.
static DAYS: AtomicU32 = AtomicU32::new(ALL_DAYS);

pub const ALL_DAYS: u32 = 0x7f;

pub fn set(on: bool, from: u32, to: u32, days: u32) {
    FROM.store(from, Ordering::Relaxed);
    TO.store(to, Ordering::Relaxed);
    DAYS.store(days & ALL_DAYS, Ordering::Relaxed);
    ON.store(on, Ordering::Relaxed);
}

/// (weekday 0 = Monday, minutes after midnight), now (local time).
fn now() -> (u32, u32) {
    use chrono::{Datelike, Timelike};
    let t = chrono::Local::now();
    (t.weekday().num_days_from_monday(), t.hour() * 60 + t.minute())
}

fn has(days: u32, d: u32) -> bool {
    days & (1 << (d % 7)) != 0
}

/// Is this moment outside the window? A window may cross midnight
/// (22:00–06:00): then the early hours belong to the day it started.
fn closed_at(day: u32, m: u32, from: u32, to: u32, days: u32) -> bool {
    let yesterday = (day + 6) % 7;
    let open = if from == to {
        has(days, day)
    } else if from < to {
        has(days, day) && from <= m && m < to
    } else {
        (m >= from && has(days, day)) || (m < to && has(days, yesterday))
    };
    !open
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Should downloads be paused right now?
pub fn closed_now() -> bool {
    if !ON.load(Ordering::Relaxed) {
        return false;
    }
    let (d, m) = now();
    closed_at(d, m, FROM.load(Ordering::Relaxed), TO.load(Ordering::Relaxed), DAYS.load(Ordering::Relaxed))
}

/// When the window opens next: (days from today, weekday 0 = Monday, minute).
/// None if it never opens (no day ticked).
pub fn next_open() -> Option<(u32, u32, u32)> {
    let (d, m) = now();
    next_open_from(d, m, FROM.load(Ordering::Relaxed), TO.load(Ordering::Relaxed), DAYS.load(Ordering::Relaxed))
}

fn next_open_from(day: u32, m: u32, from: u32, to: u32, days: u32) -> Option<(u32, u32, u32)> {
    // Minute by minute for up to 8 days: cheap, and it is only asked while closed.
    for step in 1..=(8 * 24 * 60) {
        let t = m + step;
        let (ahead, mm) = (t / 1440, t % 1440);
        let dd = (day + ahead) % 7;
        if !closed_at(dd, mm, from, to, days) {
            return Some((ahead, dd, mm));
        }
    }
    None
}

/// "7:30", "07:30" or "7" → minutes after midnight.
pub fn parse(s: &str) -> Option<u32> {
    let s = s.trim();
    let (h, m) = s.split_once(':').unwrap_or((s, "0"));
    let (h, m): (u32, u32) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn fmt(min: u32) -> String {
    format!("{:02}:{:02}", min / 60 % 24, min % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window() {
        let all = ALL_DAYS;
        // 02:00–08:00
        assert!(closed_at(0, 60, 120, 480, all));
        assert!(!closed_at(0, 120, 120, 480, all));
        assert!(closed_at(0, 480, 120, 480, all));
        // 22:00–06:00, across midnight
        assert!(!closed_at(0, 23 * 60, 22 * 60, 360, all));
        assert!(!closed_at(0, 30, 22 * 60, 360, all));
        assert!(closed_at(0, 12 * 60, 22 * 60, 360, all));
        // Weekdays only (Mon–Fri): Saturday is closed, but the early hours of
        // Saturday still belong to Friday night's window.
        let week = 0b0011111;
        assert!(closed_at(5, 23 * 60, 22 * 60, 360, week));
        assert!(!closed_at(5, 60, 22 * 60, 360, week));
        assert!(closed_at(6, 60, 22 * 60, 360, week));
        // Next opening: Saturday noon, weekdays 01:00–07:00 → Monday 01:00.
        assert_eq!(next_open_from(5, 12 * 60, 60, 420, week), Some((2, 0, 60)));
        assert_eq!(next_open_from(0, 0, 60, 420, 0), None);
        assert_eq!(parse("7:30"), Some(450));
        assert_eq!(parse("24:00"), None);
        assert_eq!(fmt(450), "07:30");
    }
}
