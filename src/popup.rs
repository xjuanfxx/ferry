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
    let Ok(win) = AddWindow::new() else { return };
    win.global::<Theme>().set_light(crate::theme::is_light());
    let id = NEXT_ID.with(|n| n.replace(n.get() + 1));
    win.set_url(url.into());
    win.set_filename(name.into());
    win.set_folder(dir.into());
    win.set_recent_dirs(crate::recent_dirs_model());
    win.set_use_category(sort);
    win.set_size_text(if size > 0 { human(size) } else { crate::tr("Unknown size", "Tamaño desconocido") }.into());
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
    {
        let (weak, go) = (win.as_weak(), go.clone());
        win.on_download(move || {
            if let Some(w) = weak.upgrade() {
                go(&w, false);
            }
            forget(id);
        });
    }
    {
        let (weak, go) = (win.as_weak(), go.clone());
        win.on_add(move || {
            if let Some(w) = weak.upgrade() {
                go(&w, true);
            }
            forget(id);
        });
    }
    {
        win.on_cancel(move || forget(id));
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
    OPEN.with(|o| !o.borrow().is_empty()) || ASKING.with(|a| !a.borrow().is_empty()) || VIDEOS.with(|v| !v.borrow().is_empty()) || EXPECT.with(|e| !e.borrow().is_empty())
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

