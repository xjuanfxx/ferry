//! The "Connection details" dialog of one download: which pieces it has,
//! the servers (or peers) it comes from, and what the server answers.

use std::cell::{Cell, RefCell};
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;

use slint::ComponentHandle;

use crate::aria2::{Cmd, Inspect};
use crate::{human, tr, AppWindow};

const COLS: usize = 40;
const ROWS: usize = 5;

thread_local! {
    static GID: RefCell<String> = const { RefCell::new(String::new()) };
    static TIMER: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
    /// A question to the worker is on its way.
    static ASKED: Cell<bool> = const { Cell::new(false) };
    /// The address the file comes from now, for "Ask the server".
    static URL: RefCell<(String, String)> = const { RefCell::new((String::new(), String::new())) };
}

/// How much of each square of the map is downloaded (0…1). `bits` is aria2's
/// bitfield: hex, the highest bit first. With few pieces, one square each.
fn squares(bits: &str, pieces: usize) -> Vec<f32> {
    if pieces == 0 {
        return vec![];
    }
    let have = |i: usize| {
        let d = bits.as_bytes().get(i / 4).and_then(|c| (*c as char).to_digit(16)).unwrap_or(0);
        d >> (3 - i % 4) & 1 == 1
    };
    let n = pieces.min(COLS * ROWS);
    (0..n)
        .map(|s| {
            let (a, b) = (s * pieces / n, (s + 1) * pieces / n);
            (a..b).filter(|i| have(*i)).count() as f32 / (b - a) as f32
        })
        .collect()
}

/// The squares `pick` accepts, as one path in a COLS × ROWS box.
fn path_of(sq: &[f32], pick: impl Fn(f32) -> bool) -> String {
    let each = sq.iter().enumerate().filter(|(_, v)| pick(**v));
    each.map(|(i, _)| format!("M {} {} h 0.8 v 0.8 h -0.8 Z ", (i % COLS) as f32 + 0.1, (i / COLS) as f32 + 0.1)).collect()
}

/// "https://user:pass@dl.site.com:8080/x" → "dl.site.com:8080".
fn host(url: &str) -> &str {
    let r = url.split_once("://").map_or(url, |x| x.1);
    let r = r.split(['/', '?', '#']).next().unwrap_or(r);
    r.rsplit_once('@').map_or(r, |x| x.1)
}

/// What the server says about the file, without its cookies (they may be a
/// session: not something to copy into a forum).
fn tidy(headers: &str) -> String {
    let keep = headers.lines().map(str::trim_end).filter(|l| !l.is_empty() && !l.to_ascii_lowercase().starts_with("set-cookie"));
    keep.collect::<Vec<_>>().join("\n")
}

pub fn open(ui: &AppWindow, gid: &str, name: &str, tx: &Sender<Cmd>) {
    GID.with(|g| *g.borrow_mut() = gid.to_string());
    URL.with(|u| *u.borrow_mut() = Default::default());
    ASKED.with(|a| a.set(false));
    ui.set_ins_name(name.into());
    for f in [AppWindow::set_ins_server, AppWindow::set_ins_conns, AppWindow::set_ins_pieces, AppWindow::set_ins_url, AppWindow::set_ins_list, AppWindow::set_ins_headers] {
        f(ui, "".into());
    }
    ui.set_ins_have("".into());
    ui.set_ins_part("".into());
    ui.set_ins_none("".into());
    ui.set_ins_can_ask(false);
    ui.set_ins_asking(false);
    ui.set_show_inspect(true);
    ask(ui.as_weak(), tx.clone());
    let (w, tx) = (ui.as_weak(), tx.clone());
    let t = slint::Timer::default();
    t.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || ask(w.clone(), tx.clone()));
    TIMER.with(|x| *x.borrow_mut() = Some(t));
}

pub fn close() {
    TIMER.with(|t| *t.borrow_mut() = None);
    GID.with(|g| g.borrow_mut().clear());
}

fn ask(w: slint::Weak<AppWindow>, tx: Sender<Cmd>) {
    if ASKED.with(|a| a.replace(true)) {
        return;
    }
    let gid = GID.with(|g| g.borrow().clone());
    std::thread::spawn(move || {
        let (stx, srx) = channel();
        let _ = tx.send(Cmd::Inspect(gid.clone(), stx));
        let got = srx.recv_timeout(Duration::from_secs(5)).ok();
        let _ = slint::invoke_from_event_loop(move || {
            if GID.with(|g| *g.borrow() != gid) {
                return;
            }
            ASKED.with(|a| a.set(false));
            if let (Some(ui), Some(i)) = (w.upgrade(), got) {
                show(&ui, &i);
            }
        });
    });
}

fn show(ui: &AppWindow, i: &Inspect) {
    let sq = if i.done { vec![1.0; COLS * ROWS] } else { squares(&i.bits, i.pieces) };
    ui.set_ins_have(path_of(&sq, |v| v >= 1.0).into());
    ui.set_ins_part(path_of(&sq, |v| v > 0.0 && v < 1.0).into());
    ui.set_ins_none(path_of(&sq, |v| v <= 0.0).into());
    ui.set_ins_rows(sq.len().div_ceil(COLS).max(1) as i32);
    let have: u32 = i.bits.chars().filter_map(|c| c.to_digit(16)).map(u32::count_ones).sum();
    let pieces = if i.done {
        tr("Complete", "Completo")
    } else if i.pieces == 0 {
        tr("Not known until it starts", "No se sabe hasta que empiece")
    } else {
        tr("{} of {} · {} each", "{} de {} · {} cada uno").replacen("{}", &have.to_string(), 1).replacen("{}", &i.pieces.to_string(), 1).replacen("{}", &human(i.piece), 1)
    };
    ui.set_ins_pieces(pieces.into());
    ui.set_ins_conns(if i.active { format!("{} {} {}", i.connections, tr("of", "de"), i.max.max(1)) } else { String::new() }.into());
    // The server it's really downloaded from (after any redirect).
    let url = i.servers.first().map_or(&i.url, |s| &s.0);
    let web = url.starts_with("http://") || url.starts_with("https://");
    let mut hosts: Vec<&str> = i.servers.iter().map(|s| host(&s.0)).collect();
    hosts.dedup();
    let server = if !hosts.is_empty() { hosts.join(", ") } else if web { host(url).to_string() } else { String::new() };
    ui.set_ins_server(server.into());
    ui.set_ins_url(if web { url.as_str() } else { "" }.into());
    ui.set_ins_can_ask(web);
    URL.with(|u| *u.borrow_mut() = (url.clone(), i.url.clone()));
    // A torrent's fastest peers.
    let peers: Vec<String> = i.peers.iter().take(8).map(|(ip, speed)| format!("{ip:<24}{}/s", human(*speed))).collect();
    ui.set_ins_list(peers.join("\n").into());
}

/// Asks the server for the first byte, as the download does, and shows what
/// it answers. Only when asked to: some links work just once.
pub fn headers(ui: &AppWindow) {
    let (url, first) = URL.with(|u| u.borrow().clone());
    if url.is_empty() || ui.get_ins_asking() {
        return;
    }
    ui.set_ins_asking(true);
    let gid = GID.with(|g| g.borrow().clone());
    let w = ui.as_weak();
    std::thread::spawn(move || {
        // The browser's cookies are for the site the link was taken from.
        let x = crate::aria2::browser_extra(&first).unwrap_or_default();
        let cookie = if host(&url) == host(&first) { x.cookie.as_str() } else { "" };
        let text = match crate::net::probe(&url, cookie, &x.referer, &x.user_agent) {
            Ok(r) => tidy(&r.headers),
            Err(e) => format!("{} {e}", tr("The server didn't answer:", "El servidor no respondió:")),
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            if GID.with(|g| *g.borrow() == gid) {
                ui.set_ins_headers(text.into());
                ui.set_ins_asking(false);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piece_map() {
        assert!(squares("", 0).is_empty());
        // aria2's own answer for 60 pieces, 21 of them done.
        let s = squares("e0e0c1c183830700", 60);
        assert_eq!((s.len(), s.iter().filter(|v| **v == 1.0).count()), (60, 21));
        assert_eq!(s[..5], [1.0, 1.0, 1.0, 0.0, 0.0]);
        // More pieces than squares: each one covers several.
        let s = squares(&"f0".repeat(100), 800);
        assert_eq!(s.len(), 200);
        assert_eq!(s[..3], [1.0, 0.0, 1.0]);
        assert_eq!(squares("80", 1), [1.0]);
        // A short bitfield is just "not yet".
        assert_eq!(squares("f", 8), [1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn server_text() {
        assert_eq!(host("https://me:pw@dl.site.com:8080/a@b/c?x=1"), "dl.site.com:8080");
        assert_eq!(host("http://a.com?x"), "a.com");
        assert_eq!(tidy("HTTP/1.1 206 OK\r\nServer: nginx\r\nSet-Cookie: s=1\r\n\r\n"), "HTTP/1.1 206 OK\nServer: nginx");
    }
}
