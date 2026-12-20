//! Progress popups for downloads that came from the browser: one small
//! window per download (on top only as it opens), stacked above the taskbar's corner.

use crate::aria2::{Cmd, Item};
use crate::{human, kind_of, state_of, to_row, AddWindow, DownloadPopup, Theme};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use slint::{ComponentHandle, Model};
use std::cell::RefCell;
use std::time::{Duration, Instant};

/// Logical size of the popup (see DownloadPopup in app.slint).
const W: f32 = 384.0;
const H: f32 = 196.0;

struct Open {
    /// Stays the same while `gid` may change (a debrid link becomes a real download).
    id: u64,
    gid: String,
    url: String,
    win: DownloadPopup,
    slot: usize,
}

/// Current download of a popup.
fn gid_of(id: u64) -> String {
    OPEN.with(|o| o.borrow().iter().find(|p| p.id == id).map(|p| p.gid.clone())).unwrap_or_default()
}

thread_local! {
    /// Links just sent from the browser, waiting for their download to show up.
    static EXPECT: RefCell<Vec<(String, Instant)>> = const { RefCell::new(Vec::new()) };
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
    /// "Add download" windows waiting for an answer, by id.
    static ASKING: RefCell<Vec<(u64, AddWindow)>> = const { RefCell::new(Vec::new()) };
    /// "Download video" windows waiting for an answer.
    static VIDEOS: RefCell<Vec<(u64, crate::VideoAddWindow)>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    /// Browser downloads that came while an "Add download" window was open
    /// (several parts of one Google Drive file, say): shown one after the
    /// other in that same window instead of a window each.
    static QUEUE: RefCell<std::collections::VecDeque<Pending>> = const { RefCell::new(std::collections::VecDeque::new()) };
}

struct Pending {
    url: String,
    name: String,
    size: u64,
}

fn size_text(size: u64) -> String {
    if size > 0 { human(size) } else { crate::tr("Unknown size", "Tamaño desconocido") }
}

/// Shows the next queued download in this window; false when none is left.
fn next_queued(w: &AddWindow) -> bool {
    let Some(p) = QUEUE.with(|q| q.borrow_mut().pop_front()) else { return false };
    w.set_url(p.url.into());
    w.set_filename(p.name.into());
    w.set_size_text(size_text(p.size).into());
    w.set_choice(0);
    w.set_more(QUEUE.with(|q| q.borrow().len()) as i32);
    w.set_conflict(clash(w).0);
    true
}

fn forget(id: u64) {
    ASKING.with(|a| {
        a.borrow_mut().retain(|(i, w)| {
            if *i == id {
                let _ = w.hide();
                false
            } else {
                true
            }
        })
    });
}

/// Asks where to save a download from the browser (like ABDM's Add Download).
pub fn confirm(url: String, name: String, dir: String, sort: bool, size: u64, conns: u32, tx: Rc<Sender<Cmd>>) {
    // A window is already asking: this one waits its turn in it.
    if let Some(w) = ASKING.with(|a| a.borrow().first().map(|(_, w)| w.clone_strong())) {
        QUEUE.with(|q| q.borrow_mut().push_back(Pending { url, name, size }));
        w.set_more(QUEUE.with(|q| q.borrow().len()) as i32);
        return;
    }
    let Ok(win) = AddWindow::new() else { return };
    win.global::<Theme>().set_light(crate::theme::is_light());
    let id = NEXT_ID.with(|n| n.replace(n.get() + 1));
    win.set_url(url.into());
    win.set_filename(name.into());
    win.set_folder(dir.into());
    win.set_recent_dirs(crate::recent_dirs_model());
    win.set_use_category(sort);
    win.set_size_text(size_text(size).into());
    win.on_kind_of(|n| kind_of(n.as_str()));
    win.on_browse(|cur| crate::pick_folder(cur));
    {
        let weak = win.as_weak();
        win.on_recheck(move || {
            if let Some(w) = weak.upgrade() {
                w.set_conflict(clash(&w).0);
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_show_existing(move || {
            let Some(w) = weak.upgrade() else { return };
            match clash(&w) {
                (2, Some(gid), _) => crate::show_in_list(&gid),
                (1, _, path) => crate::open_in_explorer(format!("/select,\"{path}\"")),
                _ => {}
            }
        });
    }
    win.set_conflict(clash(&win).0);
    let go = move |w: &AddWindow, paused: bool| {
        let url = w.get_url().trim().to_string();
        let folder = w.get_folder().trim().to_string();
        let name = w.get_filename().trim().to_string();
        if url.is_empty() || folder.is_empty() {
            return;
        }
        let name = if name.is_empty() { None } else { Some(name) };
        if !paused {
            expect(std::slice::from_ref(&url));
        }
        let overwrite = w.get_conflict() > 0 && w.get_choice() == 1;
        crate::send_adds(&tx, vec![url], &name, conns, &folder, w.get_use_category(), overwrite, paused);
    };
    let go = Rc::new(go);
    // Answered: the next one in the queue, or close.
    let done = move |w: &AddWindow| {
        if !next_queued(w) {
            forget(id);
        }
    };
    {
        let (weak, go) = (win.as_weak(), go.clone());
        win.on_download(move || {
            let Some(w) = weak.upgrade() else { return };
            go(&w, false);
            done(&w);
        });
    }
    {
        let (weak, go) = (win.as_weak(), go.clone());
        win.on_add(move || {
            let Some(w) = weak.upgrade() else { return };
            go(&w, true);
            done(&w);
        });
    }
    {
        let weak = win.as_weak();
        win.on_cancel(move || {
            let Some(w) = weak.upgrade() else { return };
            done(&w);
        });
    }
    {
        // This one and every one waiting, in the same folder.
        let (weak, go) = (win.as_weak(), go.clone());
        win.on_download_all(move || {
            let Some(w) = weak.upgrade() else { return };
            go(&w, false);
            while next_queued(&w) {
                go(&w, false);
            }
            forget(id);
        });
    }
    {
        // The window's X: none of them.
        win.on_close_all(move || {
            QUEUE.with(|q| q.borrow_mut().clear());
            forget(id);
        });
    }
    {
        let weak = win.as_weak();
        win.on_minimize(move || {
            if let Some(w) = weak.upgrade() {
                crate::minimize_popup(&w);
            }
        });
    }
    center(&win, ASKING.with(|a| a.borrow().len()));
    let _ = win.show();
    crate::native_setup(win.as_weak(), true);
    crate::bring_to_front(win.window());
    ASKING.with(|a| a.borrow_mut().push((id, win)));
}

/// "Download video" from the browser: a small window like Add download.
/// Video or audio; with a preset for it, only where to save; without, the
/// qualities yt-dlp finds (asked as the window opens). `audio`: what the
/// extension asked for, if it did.
pub fn video_window(url: String, title: String, dir: String, audio: Option<bool>, conns: u32, tx: Rc<Sender<Cmd>>) {
    use crate::video::{self, Opts, Probe};
    let Ok(win) = crate::VideoAddWindow::new() else { return };
    win.global::<Theme>().set_light(crate::theme::is_light());
    let id = NEXT_ID.with(|n| n.replace(n.get() + 1));
    let saved = crate::saved_video_opts();
    let label = |a: bool| crate::video_preset(a).map(|o| crate::preset_text(&o)).unwrap_or_default();
    win.set_url(url.clone().into());
    win.set_name(title.clone().into());
    win.set_filename(video::clean_name(&title).into());
    win.set_folder(dir.into());
    win.set_recent_dirs(crate::recent_dirs_model());
    win.set_use_category(false);
    win.set_kind(audio.unwrap_or(false) as i32);
    win.set_video_preset(label(false).into());
    win.set_audio_preset(label(true).into());
    win.set_vfmt(if saved.container == "mkv" { 1 } else { 0 });
    win.set_afmt(match saved.container.as_str() { "mp3" => 1, "opus" => 2, _ => 0 });
    win.set_subs(saved.subs);
    win.set_loading(true);
    win.on_browse(|cur| crate::pick_folder(cur));
    // What yt-dlp found, and the name the window filled in by itself (one
    // the user typed instead names the file).
    let found: std::sync::Arc<std::sync::Mutex<Option<Probe>>> = Default::default();
    let auto = std::sync::Arc::new(std::sync::Mutex::new(video::clean_name(&title)));
    {
        let (weak, found, auto, saved) = (win.as_weak(), found.clone(), auto.clone(), saved.clone());
        let u = url.clone();
        std::thread::spawn(move || {
            let r = video::probe_cached(&u);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(w) = weak.upgrade() else { return };
                w.set_loading(false);
                match r {
                    Ok(p) => {
                        let (quals, sizes, pick) = crate::quality_lists(&p, &saved);
                        w.set_qualities(slint::ModelRc::new(slint::VecModel::from(quals.into_iter().map(Into::into).collect::<Vec<slint::SharedString>>())));
                        w.set_sizes(slint::ModelRc::new(slint::VecModel::from(sizes.into_iter().map(Into::into).collect::<Vec<slint::SharedString>>())));
                        w.set_quality(pick as i32);
                        w.set_info(crate::video_info(&p).into());
                        w.set_has_video(!p.audio_only);
                        if p.audio_only {
                            w.set_kind(1);
                        }
                        w.set_has_subs(!p.subs.is_empty() || !p.entries.is_empty());
                        w.set_audio_size(if p.audio > 0 { format!("≈ {}", human(p.audio)) } else { String::new() }.into());
                        w.set_playlist(p.entries.len() as i32);
                        if !p.title.is_empty() {
                            w.set_name(p.title.clone().into());
                            // Still the name the window put: the real title.
                            if Some(w.get_filename().as_str()) == auto.lock().ok().as_deref().map(String::as_str) {
                                let n = video::clean_name(&p.title);
                                w.set_filename(n.clone().into());
                                if let Ok(mut a) = auto.lock() {
                                    *a = n;
                                }
                            }
                        }
                        if let Ok(mut f) = found.lock() {
                            *f = Some(p);
                        }
                    }
                    Err(e) if e == "no video" || e == "empty playlist" => {
                        w.set_error(crate::tr("No video found on this page.", "No se encontró ningún vídeo en esta página.").into());
                    }
                    Err(e) => w.set_error(e.into()),
                }
            });
        });
    }
    let go = {
        let (found, auto, tx) = (found.clone(), auto.clone(), tx.clone());
        move |w: &crate::VideoAddWindow, paused: bool| {
            let url = w.get_url().trim().to_string();
            let folder = w.get_folder().trim().to_string();
            if url.is_empty() || folder.is_empty() {
                return;
            }
            let audio = w.get_kind() == 1;
            let preset = if w.get_custom() { None } else { crate::video_preset(audio) };
            let mut o = match preset {
                Some(o) => o,
                None => {
                    let label = w.get_qualities().row_data(w.get_quality().max(0) as usize).map(|s| s.to_string()).unwrap_or_default();
                    let o = Opts {
                        audio,
                        height: if audio { 0 } else { label.trim_end_matches('p').parse().unwrap_or(0) },
                        container: if audio { ["m4a", "mp3", "opus"][w.get_afmt().clamp(0, 2) as usize] } else { ["mp4", "mkv"][w.get_vfmt().clamp(0, 1) as usize] }.to_string(),
                        subs: !audio && w.get_subs(),
                        name: String::new(),
                    };
                    crate::save_video_opts(&o);
                    if w.get_always() {
                        crate::save_video_preset(audio, &o.encode());
                    }
                    o
                }
            };
            let typed = video::clean_name(w.get_filename().as_str());
            if !typed.is_empty() && auto.lock().is_ok_and(|a| typed != *a) {
                o.name = typed;
            }
            let ext = o.container.clone();
            let dir = crate::target_dir(&folder, &format!("x.{ext}"), w.get_use_category());
            crate::remember_dir(&folder);
            let p = found.lock().ok().and_then(|f| f.clone());
            if !paused {
                expect(std::slice::from_ref(&url));
            }
            crate::sound::play(crate::sound::Sound::Ready);
            match p {
                // A playlist: each picked video (all of them).
                Some(p) if !p.entries.is_empty() => crate::send_video(&p, &o, &dir, &[]),
                Some(p) if !paused => {
                    let o2 = o.clone();
                    if o2.name.is_empty() {
                        crate::send_video(&p, &o2, &dir, &[]);
                    } else {
                        let _ = tx.send(Cmd::AddVideo { url, id: p.id.clone(), title: o2.name.clone(), dir, opts: o2.encode(), total: 0, paused });
                    }
                }
                p => {
                    let (id, title) = p.map(|p| (p.id, p.title)).unwrap_or_default();
                    let title = if !o.name.is_empty() { o.name.clone() } else if !title.is_empty() { title } else { w.get_name().to_string() };
                    let _ = tx.send(Cmd::AddVideo { url, id, title, dir, opts: o.encode(), total: 0, paused });
                }
            }
        }
    };
    let go = Rc::new(go);
    {
        let (weak, go) = (win.as_weak(), go.clone());
        win.on_download(move || {
            if let Some(w) = weak.upgrade() {
                go(&w, false);
            }
            forget_video(id);
        });
    }
    {
        let (weak, go) = (win.as_weak(), go.clone());
        win.on_add(move || {
            if let Some(w) = weak.upgrade() {
                go(&w, true);
            }
            forget_video(id);
        });
    }
    {
        let weak = win.as_weak();
        win.on_as_file(move || {
            if let Some(w) = weak.upgrade() {
                let folder = w.get_folder().trim().to_string();
                crate::send_adds(&tx, vec![w.get_url().to_string()], &None, conns, &folder, true, false, false);
            }
            forget_video(id);
        });
    }
    win.on_cancel(move || forget_video(id));
    {
        let weak = win.as_weak();
        win.on_minimize(move || {
            if let Some(w) = weak.upgrade() {
                crate::minimize_popup(&w);
            }
        });
    }
    let n = ASKING.with(|a| a.borrow().len()) + VIDEOS.with(|v| v.borrow().len());
    place_center(win.window(), 560.0, 330.0, n);
    let _ = win.show();
    crate::native_setup(win.as_weak(), true);
    crate::bring_to_front(win.window());
    VIDEOS.with(|v| v.borrow_mut().push((id, win)));
}

fn forget_video(id: u64) {
    VIDEOS.with(|v| {
        v.borrow_mut().retain(|(i, w)| {
            if *i == id {
                let _ = w.hide();
                false
            } else {
                true
            }
        })
    });
}

/// Puts a window of this logical size in the middle of the work area.
fn place_center(win: &slint::Window, w: f32, h: f32, nth: usize) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
        let mut wa: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0) == 0 {
            return;
        }
        let s = GetDpiForSystem().max(96) as f32 / 96.0;
        let (w, h) = (w * s, h * s);
        let x = wa.left as f32 + ((wa.right - wa.left) as f32 - w) / 2.0;
        let y = wa.top as f32 + ((wa.bottom - wa.top) as f32 - h) / 2.0;
        let off = (nth % 6) as f32 * 40.0 * s;
        win.set_position(slint::PhysicalPosition::new((x + off) as i32, (y + off) as i32));
    }
    #[cfg(not(windows))]
    let _ = (win, w, h, nth);
}

/// Does this download clash with something? (kind, gid in the list, file path)
fn clash(w: &AddWindow) -> (i32, Option<String>, String) {
    let url = w.get_url().trim().to_string();
    let folder = w.get_folder().trim().to_string();
    let name = w.get_filename().trim().to_string();
    let name = if name.is_empty() { crate::guess_name(&url) } else { name };
    let path = std::path::Path::new(&crate::target_dir(&folder, &name, w.get_use_category())).join(&name);
    let path_s = path.to_string_lossy().to_string();
    if let Some(gid) = crate::gid_for_url(&url) {
        return (2, Some(gid), path_s);
    }
    if !name.is_empty() && path.is_file() {
        return (1, None, path_s);
    }
    (0, None, path_s)
}

/// Middle of the work area.
fn center(win: &AddWindow, nth: usize) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
        let mut wa: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0) == 0 {
            return;
        }
        let s = GetDpiForSystem().max(96) as f32 / 96.0;
        let (w, h) = (440.0 * s, 244.0 * s);
        let x = wa.left as f32 + ((wa.right - wa.left) as f32 - w) / 2.0;
        let y = wa.top as f32 + ((wa.bottom - wa.top) as f32 - h) / 2.0;
        // Several at once: each one a little lower and to the right.
        let off = (nth % 6) as f32 * 40.0 * s;
        win.window().set_position(slint::PhysicalPosition::new((x + off) as i32, (y + off) as i32));
    }
    #[cfg(not(windows))]
    let _ = (win, nth);
}

/// The next downloads of these links get a popup.
pub fn expect(urls: &[String]) {
    EXPECT.with(|e| {
        let mut e = e.borrow_mut();
        let now = Instant::now();
        e.retain(|(_, t)| now.duration_since(*t) < Duration::from_secs(60));
        e.extend(urls.iter().map(|u| (u.clone(), now)));
    });
}

fn detail(i: &Item) -> String {
    match state_of(i) {
        4 => i.path.replace('/', "\\"),
        3 => i.url.clone(),
        _ => {
            let mut parts = vec![];
            if i.total > 0 {
                parts.push(format!("{} / {}", human(i.done), human(i.total)));
            } else if i.done > 0 {
                parts.push(human(i.done));
            }
            if i.connections > 0 {
                parts.push(crate::tr(&format!("{} connections", i.connections), &format!("{} conexiones", i.connections)));
            }
            parts.join("  ·  ")
        }
    }
}

/// Called after every refresh with the current list.
pub fn update(items: &[Item]) {
    // New downloads of expected links.
    let fresh: Vec<&Item> = EXPECT.with(|e| {
        let mut e = e.borrow_mut();
        if e.is_empty() {
            return vec![];
        }
        let open: Vec<String> = OPEN.with(|o| o.borrow().iter().map(|p| p.gid.clone()).collect());
        let mut found = vec![];
        e.retain(|(url, _)| {
            match items.iter().find(|i| &i.url == url && !open.contains(&i.gid) && !found.iter().any(|f: &&Item| f.gid == i.gid)) {
                Some(i) => {
                    found.push(i);
                    false
                }
                None => true,
            }
        });
        found
    });
    for i in fresh {
        open_popup(i);
    }

    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        // A debrid link turned into the real download (same link, new gid).
        let taken: Vec<String> = o.iter().map(|p| p.gid.clone()).collect();
        for p in o.iter_mut() {
            if !items.iter().any(|i| i.gid == p.gid) {
                if let Some(i) = items.iter().find(|i| i.url == p.url && !taken.contains(&i.gid)) {
                    p.gid = i.gid.clone();
                }
            }
        }
        // Removed from the list: close the popup.
        o.retain(|p| {
            let keep = items.iter().any(|i| i.gid == p.gid);
            if !keep {
                let _ = p.win.hide();
            }
            keep
        });
        for p in o.iter() {
            if let Some(i) = items.iter().find(|i| i.gid == p.gid) {
                let row = to_row(i, false);
                if p.win.get_task() != row {
                    p.win.set_task(row);
                }
                let d = detail(i);
                if p.win.get_detail().as_str() != d {
                    p.win.set_detail(d.into());
                }
            }
        }
    });
}

/// Is a progress popup on screen for this download?
/// Any popup open (or about to open)? Then the list must keep updating every second.
pub fn any_open() -> bool {
    OPEN.with(|o| !o.borrow().is_empty()) || ASKING.with(|a| !a.borrow().is_empty()) || VIDEOS.with(|v| !v.borrow().is_empty()) || EXPECT.with(|e| !e.borrow().is_empty()) || TORRENTS.with(|t| !t.borrow().is_empty())
}

pub fn showing(gid: &str) -> bool {
    OPEN.with(|o| o.borrow().iter().any(|p| p.gid == gid && !p.win.window().is_minimized()))
}

fn close(gid: &str) {
    OPEN.with(|o| {
        o.borrow_mut().retain(|p| {
            if p.gid == gid {
                let _ = p.win.hide();
                false
            } else {
                true
            }
        })
    });
}

/// Light or dark changed: the open popups follow.
pub fn retheme() {
    let light = crate::theme::is_light();
    OPEN.with(|o| o.borrow().iter().for_each(|p| p.win.global::<Theme>().set_light(light)));
    ASKING.with(|a| a.borrow().iter().for_each(|(_, w)| w.global::<Theme>().set_light(light)));
    TORRENTS.with(|t| t.borrow().iter().for_each(|o| o.win.global::<Theme>().set_light(light)));
}

fn open_popup(i: &Item) {
    let Ok(win) = DownloadPopup::new() else { return };
    win.global::<Theme>().set_light(crate::theme::is_light());
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let gid = i.gid.clone();
    win.set_task(to_row(i, false));
    win.set_detail(detail(i).into());

    win.on_toggle(move || {
        let g = gid_of(id);
        let paused = OPEN.with(|o| o.borrow().iter().find(|p| p.id == id).map(|p| p.win.get_task().state == 2)).unwrap_or(false);
        crate::send_cmd(if paused { Cmd::Resume(vec![g]) } else { Cmd::Pause(vec![g]) });
    });
    win.on_cancel(move || {
        let g = gid_of(id);
        crate::send_cmd(Cmd::Cancel(vec![g.clone()]));
        close(&g);
    });
    win.on_retry(move || {
        // Retrying makes a new download: follow that one instead.
        let g = gid_of(id);
        let url = crate::item_url(&g);
        crate::send_cmd(Cmd::Retry(vec![g.clone()]));
        close(&g);
        if let Some(u) = url {
            expect(&[u]);
        }
    });
    win.on_open(move || {
        let g = gid_of(id);
        crate::open_item(&g);
        close(&g);
    });
    win.on_open_folder(move || {
        let g = gid_of(id);
        crate::open_folder(&g);
        close(&g);
    });
    win.on_close(move || close(&gid_of(id)));
    {
        let weak = win.as_weak();
        win.on_drag(move || crate::drag_out(weak.clone(), vec![gid_of(id)]));
    }
    {
        let weak = win.as_weak();
        win.on_minimize(move || {
            if let Some(w) = weak.upgrade() {
                crate::minimize_popup(&w);
            }
        });
    }

    // First free slot.
    let slot = OPEN.with(|o| {
        let used: Vec<usize> = o.borrow().iter().map(|p| p.slot).collect();
        (0..).find(|s| !used.contains(s)).unwrap_or(0)
    });
    place(&win, slot);
    let _ = win.show();
    crate::native_setup(win.as_weak(), true);
    OPEN.with(|o| o.borrow_mut().push(Open { id, gid, url: i.url.clone(), win, slot }));
}

/// Middle of the work area, like the "Add download" window; several at
/// once are stacked a little lower and to the right.
fn place(win: &DownloadPopup, slot: usize) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
        let mut wa: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0) == 0 {
            return;
        }
        let s = GetDpiForSystem().max(96) as f32 / 96.0;
        let x = wa.left as f32 + ((wa.right - wa.left) as f32 - W * s) / 2.0;
        let y = wa.top as f32 + ((wa.bottom - wa.top) as f32 - H * s) / 2.0;
        let off = (slot % 6) as f32 * 40.0 * s;
        win.window().set_position(slint::PhysicalPosition::new((x + off) as i32, (y + off) as i32));
    }
    #[cfg(not(windows))]
    let _ = (win, slot);
}


// ---------- "Add torrent": a magnet or .torrent opened from outside ----------

/// The files of an "Add torrent" window, as a folder tree.
#[derive(Default)]
struct TTree {
    list: Vec<crate::aria2::TFile>,
    /// The download's folder: file paths are shown under it.
    dir: String,
    view: Vec<crate::FRow>,
    folded: std::collections::HashSet<String>,
    rows: Rc<slint::VecModel<crate::FileRow>>,
}

impl TTree {
    fn render(&mut self) {
        let (view, rows) = crate::tree_rows(&self.list, &self.dir, &self.folded);
        self.view = view;
        crate::sync_rows(&self.rows, rows);
    }
    fn info(&self) -> String {
        let on: Vec<&crate::aria2::TFile> = self.list.iter().filter(|f| f.selected).collect();
        let size = human(on.iter().map(|f| f.size).sum());
        if self.list.len() == 1 {
            size
        } else {
            crate::tr(&format!("{size} · {} of {} files", on.len(), self.list.len()), &format!("{size} · {} de {} archivos", on.len(), self.list.len()))
        }
    }
}

struct TOpen {
    id: u64,
    /// The magnet, or the .torrent's path.
    url: String,
    win: crate::TorrentAddWindow,
    tree: Rc<RefCell<TTree>>,
    /// A magnet's download once its files are asked (None while they come).
    gid: Option<String>,
}

/// A magnet whose window was answered before its file list came.
enum Later {
    Start(String),
    Paused(String),
    Cancel,
}

thread_local! {
    static TORRENTS: RefCell<Vec<TOpen>> = const { RefCell::new(Vec::new()) };
    static LATER: RefCell<Vec<(String, Later)>> = const { RefCell::new(Vec::new()) };
}

/// Centers a window of this logical size on the screen's work area, each
/// further one a little lower and to the right.
fn center_any(win: &slint::Window, w: f32, h: f32, nth: usize) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
        let mut wa: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0) == 0 {
            return;
        }
        let s = GetDpiForSystem().max(96) as f32 / 96.0;
        let (w, h) = (w * s, h * s);
        let x = wa.left as f32 + ((wa.right - wa.left) as f32 - w) / 2.0;
        let y = wa.top as f32 + ((wa.bottom - wa.top) as f32 - h) / 2.0;
        let off = (nth % 6) as f32 * 40.0 * s;
        win.set_position(slint::PhysicalPosition::new((x + off) as i32, (y + off) as i32));
    }
    #[cfg(not(windows))]
    let _ = (win, w, h, nth);
}

fn torrent_close(id: u64) {
    TORRENTS.with(|t| {
        t.borrow_mut().retain(|o| {
            if o.id == id {
                let _ = o.win.hide();
                false
            } else {
                true
            }
        })
    });
}

/// Opens "Add torrent" for a magnet or a .torrent file. A magnet is added
/// right away (so its metadata comes while you look) and waits, paused, for
/// the answer; a .torrent is only added once you say so.
pub fn torrent_window(url: String, dir: String, conns: u32, tx: Rc<Sender<Cmd>>) {
    // Already in the list (aria2 would refuse it): show that one instead.
    if let Some(gid) = crate::torrent_in_list(&url) {
        crate::show_in_list(&gid);
        return;
    }
    let Ok(win) = crate::TorrentAddWindow::new() else { return };
    win.global::<Theme>().set_light(crate::theme::is_light());
    let id = NEXT_ID.with(|n| n.replace(n.get() + 1));
    let magnet = url.to_ascii_lowercase().starts_with("magnet:");
    let tree = Rc::new(RefCell::new(TTree::default()));
    win.set_files(slint::ModelRc::from(tree.borrow().rows.clone()));
    win.set_folder(dir.clone().into());
    win.set_recent_dirs(crate::recent_dirs_model());
    win.on_browse(|cur| crate::pick_folder(cur));
    if magnet {
        win.set_name(crate::aria2::name_from_url(&url).into());
        win.set_loading(true);
        crate::aria2::hold_magnet(&url);
        crate::send_adds(&tx, vec![url.clone()], &None, conns, &dir, false, false, false);
    } else {
        let t = std::fs::read(crate::torrent::path_of(&url)).ok().and_then(|d| crate::torrent::parse(&d));
        let Some(t) = t else {
            // Unreadable: add it as it is and let the engine say what's wrong.
            crate::send_adds(&tx, vec![url], &None, conns, &dir, false, false, false);
            return;
        };
        let root = if t.files.len() > 1 && !t.name.is_empty() { format!("{}\\", t.name) } else { String::new() };
        let mut tr = tree.borrow_mut();
        tr.list = t
            .files
            .iter()
            .enumerate()
            .map(|(i, (p, size))| crate::aria2::TFile { index: i + 1, path: format!("{root}{p}"), size: *size, selected: true })
            .collect();
        tr.render();
        win.set_info(tr.info().into());
        win.set_folders(tr.view.iter().any(|r| matches!(r, crate::FRow::Folder(..))));
        win.set_name(t.name.into());
        win.set_loading(false);
    }
    {
        let (tree, weak) = (tree.clone(), win.as_weak());
        win.on_toggle(move |i| {
            let mut t = tree.borrow_mut();
            let TTree { list, view, dir, .. } = &mut *t;
            crate::tree_toggle(list, view, dir, Some(i as usize), None);
            t.render();
            if let Some(w) = weak.upgrade() {
                w.set_info(t.info().into());
            }
        });
    }
    {
        let (tree, weak) = (tree.clone(), win.as_weak());
        win.on_all(move |on| {
            let mut t = tree.borrow_mut();
            let TTree { list, view, dir, .. } = &mut *t;
            crate::tree_toggle(list, view, dir, None, Some(on));
            t.render();
            if let Some(w) = weak.upgrade() {
                w.set_info(t.info().into());
            }
        });
    }
    {
        let tree = tree.clone();
        win.on_fold(move |i| {
            let mut t = tree.borrow_mut();
            let TTree { list, view, folded, dir, .. } = &mut *t;
            crate::tree_fold(list, view, dir, folded, Some(i as usize), true);
            t.render();
        });
    }
    {
        let tree = tree.clone();
        win.on_fold_all(move |open| {
            let mut t = tree.borrow_mut();
            let TTree { list, view, folded, dir, .. } = &mut *t;
            crate::tree_fold(list, view, dir, folded, None, open);
            t.render();
        });
    }
    // Download (paused = false) or Add paused (true).
    let go = {
        let (tx, tree, url) = (tx.clone(), tree.clone(), url.clone());
        Rc::new(move |w: &crate::TorrentAddWindow, paused: bool| {
            let folder = w.get_folder().trim().to_string();
            let folder = if folder.is_empty() { dir.clone() } else { folder };
            crate::remember_dir(&folder);
            let t = tree.borrow();
            let idx: Vec<usize> = t.list.iter().filter(|f| f.selected).map(|f| f.index).collect();
            let all = t.list.iter().all(|f| f.selected);
            if magnet {
                let gid = TORRENTS.with(|o| o.borrow().iter().find(|o| o.id == id).and_then(|o| o.gid.clone()));
                match gid {
                    Some(gid) => {
                        crate::aria2::release_magnet(&url);
                        let _ = tx.send(Cmd::SetDir(gid.clone(), folder));
                        if paused || idx.is_empty() {
                            let _ = tx.send(Cmd::SkipPick(gid));
                        } else {
                            expect(std::slice::from_ref(&url));
                            let _ = tx.send(Cmd::StartPicked(gid, if all { vec![] } else { idx }));
                        }
                    }
                    // The list hasn't come yet: everything, once it does.
                    None => LATER.with(|l| l.borrow_mut().push((url.clone(), if paused { Later::Paused(folder) } else { Later::Start(folder) }))),
                }
            } else if !idx.is_empty() {
                if !all {
                    let names = t.list.iter().filter(|f| f.selected).map(|f| (f.path.clone(), f.size)).collect();
                    crate::torrent::set_selection(&crate::torrent::path_of(&url), idx, names);
                }
                crate::send_adds(&tx, vec![url.clone()], &None, conns, &folder, false, false, paused);
            }
        })
    };
    {
        let (weak, go) = (win.as_weak(), go.clone());
        win.on_download(move || {
            if let Some(w) = weak.upgrade() {
                go(&w, false);
            }
            torrent_close(id);
        });
    }
    {
        let (weak, go) = (win.as_weak(), go.clone());
        win.on_add(move || {
            if let Some(w) = weak.upgrade() {
                go(&w, true);
            }
            torrent_close(id);
        });
    }
    {
        let (tx, url) = (tx.clone(), url.clone());
        win.on_cancel(move || {
            if magnet {
                // Take the magnet back out of the list.
                let gid = TORRENTS.with(|o| o.borrow().iter().find(|o| o.id == id).and_then(|o| o.gid.clone()));
                let mut gids: Vec<String> = gid.into_iter().collect();
                gids.extend(crate::aria2::held_gids(&url));
                gids.dedup();
                if !gids.is_empty() {
                    let _ = tx.send(Cmd::Remove(gids, false));
                }
                if TORRENTS.with(|o| o.borrow().iter().any(|o| o.id == id && o.gid.is_none())) {
                    LATER.with(|l| l.borrow_mut().push((url.clone(), Later::Cancel)));
                } else {
                    crate::aria2::release_magnet(&url);
                }
            }
            torrent_close(id);
        });
    }
    {
        let weak = win.as_weak();
        win.on_minimize(move || {
            if let Some(w) = weak.upgrade() {
                crate::minimize_popup(&w);
            }
        });
    }
    center_any(win.window(), 560.0, 480.0, TORRENTS.with(|t| t.borrow().len()));
    let _ = win.show();
    crate::native_setup(win.as_weak(), true);
    crate::bring_to_front(win.window());
    TORRENTS.with(|t| t.borrow_mut().push(TOpen { id, url, win, tree, gid: None }));
}

/// File questions from the engine: the ones for a magnet an "Add torrent"
/// window has (or had) are answered here; the rest are returned for the
/// main window's dialog.
pub fn take_picks(pick: Vec<(String, String)>, items: &[Item], tx: &Sender<Cmd>) -> Vec<(String, String)> {
    let mut rest = vec![];
    for (gid, name) in pick {
        let Some(url) = crate::aria2::take_held(&gid) else {
            rest.push((gid, name));
            continue;
        };
        // Answered before the list came.
        let later = LATER.with(|l| {
            let mut l = l.borrow_mut();
            let i = l.iter().position(|x| x.0 == url)?;
            Some(l.remove(i).1)
        });
        if let Some(later) = later {
            crate::aria2::release_magnet(&url);
            match later {
                Later::Start(dir) => {
                    let _ = tx.send(Cmd::SetDir(gid.clone(), dir));
                    expect(std::slice::from_ref(&url));
                    let _ = tx.send(Cmd::StartPicked(gid, vec![]));
                }
                Later::Paused(dir) => {
                    let _ = tx.send(Cmd::SetDir(gid.clone(), dir));
                    let _ = tx.send(Cmd::SkipPick(gid));
                }
                Later::Cancel => {
                    let _ = tx.send(Cmd::Remove(vec![gid], false));
                }
            }
            continue;
        }
        let found = TORRENTS.with(|t| {
            let mut t = t.borrow_mut();
            let o = t.iter_mut().find(|o| o.url == url && o.gid.is_none())?;
            o.gid = Some(gid.clone());
            if !name.is_empty() {
                o.win.set_name(name.clone().into());
            }
            Some(o.id)
        });
        let Some(id) = found else {
            // The window is gone without an answer: leave it paused in the list.
            crate::aria2::release_magnet(&url);
            let _ = tx.send(Cmd::SkipPick(gid));
            continue;
        };
        let (via, dir) = items.iter().find(|i| i.gid == gid).map(|i| (crate::source_of(i), i.dir.clone())).unwrap_or_default();
        let via = if via == "P2P" { String::new() } else { via };
        let (stx, srx) = std::sync::mpsc::channel();
        let _ = tx.send(Cmd::Files(gid.clone(), stx));
        std::thread::spawn(move || {
            let list = srx.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
            let _ = slint::invoke_from_event_loop(move || {
                let Some((w, tree)) = TORRENTS.with(|t| t.borrow().iter().find(|o| o.id == id).map(|o| (o.win.clone_strong(), o.tree.clone()))) else { return };
                let mut t = tree.borrow_mut();
                t.list = list;
                t.dir = dir;
                t.folded.clear();
                t.render();
                w.set_info(t.info().into());
                w.set_folders(t.view.iter().any(|r| matches!(r, crate::FRow::Folder(..))));
                if !via.is_empty() {
                    w.set_source(crate::tr(&format!("{via} has it ready"), &format!("{via} lo tiene listo")).into());
                }
                w.set_loading(false);
            });
        });
    }
    rest
}
