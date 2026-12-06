//! Download only between two times of day (Settings → General → Schedule).
//! Outside that window the aria2 worker pauses what is running and marks it
//! `held`; when the window opens again it resumes only those, so downloads
//! the user paused stay paused.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static ON: AtomicBool = AtomicBool::new(false);
/// Minutes after midnight.
static FROM: AtomicU32 = AtomicU32::new(0);
static TO: AtomicU32 = AtomicU32::new(0);

pub fn set(on: bool, from: u32, to: u32) {
    FROM.store(from, Ordering::Relaxed);
    TO.store(to, Ordering::Relaxed);
    ON.store(on, Ordering::Relaxed);
}

/// Minutes after midnight, now (local time).
fn now_min() -> u32 {
    use chrono::Timelike;
    let t = chrono::Local::now();
    t.hour() * 60 + t.minute()
}

/// Is a minute of the day outside the window? It may cross midnight (22:00–06:00).
fn closed_at(m: u32, from: u32, to: u32) -> bool {
    if from == to {
        false
    } else if from < to {
        !(from <= m && m < to)
    } else {
        !(m >= from || m < to)
    }
}

/// Should downloads be paused right now?
pub fn closed_now() -> bool {
    ON.load(Ordering::Relaxed) && closed_at(now_min(), FROM.load(Ordering::Relaxed), TO.load(Ordering::Relaxed))
}

/// When the window opens next, as "HH:MM".
pub fn opens_at() -> String {
    fmt(FROM.load(Ordering::Relaxed))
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
        // 02:00–08:00
        assert!(closed_at(60, 120, 480));
        assert!(!closed_at(120, 120, 480));
        assert!(closed_at(480, 120, 480));
        // 22:00–06:00, across midnight
        assert!(!closed_at(23 * 60, 22 * 60, 360));
        assert!(!closed_at(30, 22 * 60, 360));
        assert!(closed_at(12 * 60, 22 * 60, 360));
        assert_eq!(parse("7:30"), Some(450));
        assert_eq!(parse("24:00"), None);
        assert_eq!(fmt(450), "07:30");
    }
}
