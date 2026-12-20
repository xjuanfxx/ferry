#![windows_subsystem = "windows"]

mod aria2;
mod history;
mod inspect;
mod links;
mod browser;
mod debrid;
mod drag;
mod net;
mod host;
mod popup;
#[cfg(windows)]
mod chrome;
#[cfg(windows)]
mod tray;
mod update;
mod extension;
mod torrent;
mod engine;
mod sound;
mod notify;
mod schedule;
mod power;
mod checksum;
mod extract;
mod autostart;
mod theme;
mod video;

use aria2::{Cmd, Item, Snapshot};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};

slint::include_modules!();

const APP: &str = "Ferry";
const GRAPH_SAMPLES: usize = 60;

// ---------- language ----------

static SPANISH: AtomicBool = AtomicBool::new(false);

/// Text built in Rust (the .slint strings use @tr and the bundled .po file).
fn tr(en: &str, es: &str) -> String {
    if SPANISH.load(Ordering::Relaxed) { es.to_string() } else { en.to_string() }
}

/// 0 = follow Windows, 1 = English, 2 = Spanish.
fn apply_language(choice: i32) {
    let spanish = match choice {
        1 => false,
        2 => true,
        _ => sys_locale::get_locale().map(|l| l.to_lowercase().starts_with("es")).unwrap_or(false),
    };
    SPANISH.store(spanish, Ordering::Relaxed);
    let _ = slint::select_bundled_translation(if spanish { "es" } else { "en" });
}

// ---------- state ----------

struct UiState {
    items: Vec<Item>,
    selected: HashSet<String>,
    anchor: Option<String>,
    visible: Vec<String>,
    model: Rc<VecModel<TaskData>>,
    kinds: Rc<VecModel<KindCount>>,
    /// Last finished downloads, for the overview.
    recents: Rc<VecModel<Recent>>,
    /// Last disk reading: (folder, free, total, when).
    disk: Option<(String, u64, u64, std::time::Instant)>,
    /// Total download speed, last minute.
    speeds: VecDeque<u64>,
    /// Speed of each live download, last minute.
    item_speeds: HashMap<String, VecDeque<u64>>,
    /// The files behind each torrent row ("g:…").
    members: HashMap<String, Vec<Item>>,
}

thread_local! {
    static ST: RefCell<Option<UiState>> = const { RefCell::new(None) };
}

/// Links waiting for the user to decide what to do with duplicates.
struct PendingAdd {
    name: Option<String>,
    conns: u32,
    dir: String,
    /// Put each link in its category subfolder of `dir`.
    sort: bool,
    conflicts: VecDeque<(String, Option<String>)>, // (url, existing gid)
}

fn human(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} B") } else { format!("{v:.1} {}", U[i]) }
}

/// "8.4 MB" -> ("8.4", "MB")
fn split_unit(s: &str) -> (String, String) {
    match s.split_once(' ') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (s.to_string(), String::new()),
    }
}

fn eta(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, (secs % 3600) / 60),
    }
}

/// "14:05" today, "03/12 14:05" this year, "03/12/25" otherwise.
fn added_text(ts: u64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    if ts == 0 {
        return String::new();
    }
    let Some(t) = Local.timestamp_opt(ts as i64, 0).single() else { return String::new() };
    let now = Local::now();
    if t.date_naive() == now.date_naive() {
        t.format("%H:%M").to_string()
    } else if t.year() == now.year() {
        t.format("%d/%m %H:%M").to_string()
    } else {
        t.format("%d/%m/%y").to_string()
    }
}

/// "Today · 14:05" or "03/12/2026 · 14:05".
fn long_date(ts: u64) -> String {
    use chrono::{Local, TimeZone};
    if ts == 0 {
        return String::new();
    }
    let Some(t) = Local.timestamp_opt(ts as i64, 0).single() else { return String::new() };
    if t.date_naive() == Local::now().date_naive() {
        format!("{} · {}", tr("Today", "Hoy"), t.format("%H:%M:%S"))
    } else {
        t.format("%d/%m/%Y · %H:%M").to_string()
    }
}

fn state_of(i: &Item) -> i32 {
    match i.status.as_str() {
        "active" => 0,
        "waiting" => 1,
        "paused" => 2,
        "error" => 3,
        _ => 4,
    }
}

/// File type for the coloured tile (see Kinds in app.slint).
fn kind_of(name: &str) -> i32 {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" | "flv" | "m4v" | "ts" => 1,
        "mp3" | "flac" | "wav" | "aac" | "ogg" | "m4a" | "opus" | "wma" => 2,
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "zst" => 3,
        "pdf" | "doc" | "docx" | "txt" | "xls" | "xlsx" | "ppt" | "pptx" | "epub" | "md" | "csv" => 4,
        "exe" | "msi" | "msix" | "appx" | "apk" | "dmg" | "pkg" | "deb" | "rpm" | "appimage" => 5,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif" | "heic" => 6,
        "iso" | "img" | "vhd" | "vhdx" => 7,
        _ => 0,
    }
}

fn kind_name(k: i32) -> String {
    match k {
        1 => tr("Video", "Vídeo"),
        2 => tr("Audio", "Audio"),
        3 => tr("Archive", "Comprimido"),
        4 => tr("Document", "Documento"),
        5 => tr("Program", "Programa"),
        6 => tr("Image", "Imagen"),
        7 => tr("Disk image", "Imagen de disco"),
        _ => tr("File", "Archivo"),
    }
}

/// Downloaded, and its archive being extracted (or waiting its turn).
fn extracting(i: &Item) -> bool {
    i.extract.starts_with("run:")
}

/// The state for tabs and counters: one still extracting is active.
fn shown_state(i: &Item) -> i32 {
    if extracting(i) { 0 } else { state_of(i) }
}

/// Status tab: 0 all, 1 active, 2 queued/paused, 3 completed, 4 failed.
/// One still extracting counts as active, not completed.
fn matches_status(filter: i32, i: &Item) -> bool {
    let st = state_of(i);
    match filter {
        1 => st == 0 || extracting(i),
        2 => st == 1 || st == 2,
        3 => st == 4 && !extracting(i),
        4 => st == 3,
        _ => true,
    }
}

/// Category from the sidebar: -1 = all, otherwise a file type.
fn matches_category(category: i32, i: &Item) -> bool {
    category < 0 || kind_of(&i.name) == category
}

/// Subfolder for a file type when "category folders" is on (None = keep the base folder).
fn category_folder(kind: i32) -> Option<&'static str> {
    match kind {
        1 => Some("Video"),
        2 => Some("Music"),
        3 => Some("Compressed"),
        4 => Some("Documents"),
        5 => Some("Programs"),
        6 => Some("Images"),
        7 => Some("Disk images"),
        _ => None,
    }
}

/// Where a link is saved: the base folder, or its category subfolder.
pub(crate) fn target_dir(base: &str, file: &str, sort: bool) -> String {
    match category_folder(kind_of(file)).filter(|_| sort) {
        Some(sub) => Path::new(base).join(sub).to_string_lossy().to_string(),
        None => base.to_string(),
    }
}

fn error_text(e: &str) -> String {
    if e == "interrupted" || e == "Interrumpida" {
        tr("Interrupted", "Interrumpida")
    } else if e == "checksum" {
        tr("The checksum doesn't match: the file is different or damaged", "El checksum no coincide: el archivo es distinto o está dañado")
    } else if e == debrid::NEEDS_PASSWORD {
        tr("The link has a password: right click → Link password…", "El enlace tiene contraseña: clic derecho → Contraseña del enlace…")
    } else if e == debrid::BAD_PASSWORD {
        tr("Wrong link password: right click → Link password…", "Contraseña del enlace incorrecta: clic derecho → Contraseña del enlace…")
    } else if e == "retry" {
        tr("Connection failed · trying again…", "Falló la conexión · reintentando…")
    } else {
        // aria2 says "HTTP 404" and the like: say what it means.
        match e.trim().strip_prefix("HTTP ").and_then(|c| c.get(..3)) {
            Some("404") | Some("410") => tr(
                "The link no longer works (HTTP 404): it may have expired or work only once. Get a new one from the site",
                "El enlace ya no funciona (HTTP 404): puede que haya caducado o solo sirviera una vez. Saca uno nuevo en la web",
            ),
            Some("401") | Some("403") => tr(
                "The site refused the download (HTTP 403): it may need you signed in or a browser check. Download it from the browser",
                "El sitio rechazó la descarga (HTTP 403): puede pedir iniciar sesión o una comprobación del navegador. Descárgalo desde el navegador",
            ),
            Some("429") => tr("The site is limiting downloads (HTTP 429): try again in a while", "El sitio está limitando las descargas (HTTP 429): prueba de nuevo en un rato"),
            _ => e.to_string(),
        }
    }
}

fn short_url(u: &str) -> String {
    u.trim_start_matches("https://").trim_start_matches("http://").to_string()
}

fn progress_of(i: &Item) -> f32 {
    if i.total > 0 {
        (i.done as f64 / i.total as f64) as f32
    } else if state_of(i) == 4 {
        1.0
    } else {
        0.0
    }
}

/// Settings → Downloads → Torrents, as saved.
fn torrent_opts(s: &serde_json::Value) -> aria2::TorrentOpts {
    let b = |k: &str, d: bool| s.get(k).and_then(|v| v.as_bool()).unwrap_or(d);
    let n = |k: &str, d: u64| s.get(k).and_then(|v| v.as_u64()).unwrap_or(d) as u32;
    aria2::TorrentOpts {
        dht: b("torrent_dht", true),
        pex: b("torrent_pex", true),
        crypto: b("torrent_crypto", false),
        seed: b("seed", false),
        ratio: n("seed_ratio", 1).clamp(1, 10),
        hours: n("seed_hours", 0).min(72),
    }
}

/// Light or dark changed: every window follows.
fn retheme(ui: &AppWindow) {
    ui.global::<Theme>().set_light(theme::is_light());
    popup::retheme();
    #[cfg(windows)]
    chrome::recolor();
}

/// A debrid download waiting until the service allows one more at once.
fn waiting_for(svc: &str) -> String {
    tr("Waiting for {}", "Esperando a {}").replace("{}", svc)
}

fn to_row(i: &Item, selected: bool) -> TaskData {
    let st = state_of(i);
    let progress = progress_of(i);
    let status = match st {
        0 if i.error == "merging" => tr("Joining video and audio…", "Uniendo vídeo y audio…"),
        0 if i.error == "converting" => tr("Converting audio…", "Convirtiendo el audio…"),
        0 => tr("Downloading", "Descargando"),
        1 if i.error == "resolving" => tr("Getting the link…", "Obteniendo el enlace…"),
        1 if i.error.starts_with("slot:") => waiting_for(&i.error[5..]),
        1 => tr("Queued", "En cola"),
        2 => tr("Paused", "Pausada"),
        3 => {
            let e = error_text(&i.error);
            if e.is_empty() { tr("Failed", "Error") } else { e }
        }
        _ => done_text(i),
    };
    let (speed, left) = if st == 0 {
        let left = if i.speed > 0 && i.total > i.done { eta((i.total - i.done) / i.speed) } else { "—".into() };
        (format!("{}/s", human(i.speed)), left)
    } else {
        (String::new(), String::new())
    };
    let url = if i.files.1 > 0 {
        format!("{} {} {} {}", i.files.0, tr("of", "de"), i.files.1, tr("files", "archivos"))
    } else {
        short_url(&i.url)
    };
    TaskData {
        drag: drag::allowed(i),
        hoster: i.hoster,
        prio: if state_of(i) <= 3 { i.prio as i32 } else { 0 },
        gid: i.gid.clone().into(),
        name: i.name.clone().into(),
        url: url.into(),
        status: status.into(),
        pct: format!("{}%", (progress * 100.0).floor() as u32).into(),
        size: if i.total > 0 { human(i.total) } else { "—".into() }.into(),
        progress,
        speed: speed.into(),
        eta: left.into(),
        added: added_text(i.added).into(),
        state: st,
        kind: if i.files.1 > 0 { 8 } else { kind_of(&i.name) },
        selected,
        torrent: i.torrent,
        via: source_of(i).into(),
        open: false,
        files: ModelRc::default(),
        archive: i.archive,
        locked: i.extract == "err:password",
    }
}

/// A finished download: "Completed", or what happened to its archive.
fn done_text(i: &Item) -> String {
    let e = i.extract.as_str();
    if i.seeder {
        return if i.up_speed > 0 {
            format!("{} · ↑ {}/s", tr("Sharing", "Compartiendo"), human(i.up_speed))
        } else {
            tr("Sharing", "Compartiendo")
        };
    }
    if e == "run:wait" {
        return tr("Waiting to extract", "Esperando para extraer");
    }
    if let Some(p) = e.strip_prefix("run:") {
        let p = if p.is_empty() { "0" } else { p };
        return format!("{} {p}%", tr("Extracting…", "Extrayendo…"));
    }
    if e.starts_with("ok:") {
        return tr("Extracted", "Extraído");
    }
    match e.strip_prefix("err:") {
        Some("password") => tr("Couldn't extract: it has a password", "No se pudo extraer: tiene contraseña"),
        Some("parts") => tr("Couldn't extract: a part is missing or damaged", "No se pudo extraer: falta una parte o está dañada"),
        Some("space") => tr("Couldn't extract: not enough space", "No se pudo extraer: no hay espacio"),
        Some("notarchive") => tr("Couldn't extract: not an archive", "No se pudo extraer: no es un comprimido"),
        Some("no7z") => tr("Couldn't extract: 7-Zip not found", "No se pudo extraer: falta 7-Zip"),
        Some(_) => tr("Couldn't extract", "No se pudo extraer"),
        None => tr("Completed", "Completada"),
    }
}

/// Where a download comes from: its debrid service, P2P for a torrent,
/// nothing for a plain link.
pub(crate) fn source_of(i: &Item) -> String {
    match crate::debrid::Svc::from_id(&i.via) {
        Some(s) => s.name().to_string(),
        None if i.via == "video" => tr("Video", "Vídeo"),
        None if !i.via.is_empty() => "Debrid".into(),
        None if i.torrent => "P2P".into(),
        None => String::new(),
    }
}

/// Sparkline path commands in a 100×32 box: (line, filled area).
fn spark(h: Option<&VecDeque<u64>>) -> (String, String) {
    let n = GRAPH_SAMPLES;
    let mut v: Vec<u64> = vec![0; n];
    if let Some(h) = h {
        let off = n.saturating_sub(h.len());
        for (k, x) in h.iter().rev().take(n).rev().enumerate() {
            v[off + k] = *x;
        }
    }
    let max = v.iter().copied().max().unwrap_or(0).max(1) as f32;
    let mut line = String::new();
    for (k, x) in v.iter().enumerate() {
        let px = k as f32 * 100.0 / (n - 1) as f32;
        let py = 30.5 - (*x as f32 / max) * 26.0;
        line.push_str(&format!("{}{px:.1} {py:.1} ", if k == 0 { "M " } else { "L " }));
    }
    let area = format!("{line}L 100 32 L 0 32 Z");
    (line, area)
}

fn peak_avg(h: Option<&VecDeque<u64>>) -> String {
    let Some(h) = h.filter(|h| !h.is_empty()) else { return String::new() };
    let peak = h.iter().copied().max().unwrap_or(0);
    let nz: Vec<u64> = h.iter().copied().filter(|x| *x > 0).collect();
    let avg = if nz.is_empty() { 0 } else { nz.iter().sum::<u64>() / nz.len() as u64 };
    format!("{} {}/s  ·  {} {}/s", tr("PEAK", "PICO"), human(peak), tr("AVG", "MEDIA"), human(avg))
}

fn details_of(s: &UiState) -> (Details, Option<String>) {
    let sel: Vec<&Item> = s.items.iter().filter(|i| s.selected.contains(&i.gid)).collect();
    let mut d = Details::default();
    match sel.len() {
        0 => {
            let down: u64 = s.speeds.back().copied().unwrap_or(0);
            let (a, b) = split_unit(&human(down));
            d.mode = 0;
            d.speed = a.into();
            d.unit = format!("{b}/s").into();
            d.sub = peak_avg(Some(&s.speeds)).into();
            d.size = human(s.items.iter().map(|i| i.total).sum()).into();
            (d, None)
        }
        1 => {
            let i = sel[0];
            let st = state_of(i);
            let p = progress_of(i);
            let hist = s.item_speeds.get(&i.gid);
            d.mode = 1;
            d.status = match st {
                0 if i.error == "merging" => tr("Joining video and audio…", "Uniendo vídeo y audio…"),
                0 if i.error == "converting" => tr("Converting audio…", "Convirtiendo el audio…"),
                0 => tr("Downloading", "Descargando"),
                1 if i.error == "resolving" => tr("Getting the link…", "Obteniendo el enlace…"),
                1 if i.error.starts_with("slot:") => waiting_for(&i.error[5..]),
                1 => tr("Queued", "En cola"),
                2 => tr("Paused", "Pausada"),
                3 => tr("Failed", "Error"),
                _ => done_text(i),
            }
            .into();
            d.name = i.name.clone().into();
            d.url = short_url(&i.url).into();
            d.kind = if i.files.1 > 0 { 8 } else { kind_of(&i.name) };
            d.state = st;
            d.progress = p;
            match st {
                0 => {
                    let (a, b) = split_unit(&human(i.speed));
                    d.speed = a.into();
                    d.unit = format!("{b}/s").into();
                    d.sub = peak_avg(hist).into();
                    if i.speed > 0 && i.total > i.done {
                        d.eta = format!("ETA {}", eta((i.total - i.done) / i.speed)).into();
                    }
                }
                4 => {
                    let (a, b) = split_unit(&human(i.total));
                    d.speed = a.into();
                    d.unit = b.into();
                    let took = i.finished.saturating_sub(i.added);
                    d.sub = if took > 0 { format!("{} {}", tr("DOWNLOADED IN", "DESCARGADO EN"), eta(took).to_uppercase()) } else { String::new() }.into();
                }
                3 => {
                    d.speed = tr("Failed", "Error").into();
                    d.sub = if i.total > 0 { format!("{}% {}", (p * 100.0).floor(), tr("WHEN IT STOPPED", "AL DETENERSE")) } else { String::new() }.into();
                    let e = error_text(&i.error);
                    d.error = if e.is_empty() { tr("The download failed.", "La descarga falló.") } else { e }.into();
                }
                _ => {
                    d.speed = format!("{}", (p * 100.0).floor() as u32).into();
                    d.unit = "%".into();
                    d.sub = if st == 2 { tr("PAUSED", "EN PAUSA") } else { tr("WAITING IN QUEUE", "ESPERANDO EN COLA") }.into();
                }
            }
            d.progress_text = if i.total > 0 {
                format!("{:.1}%  ·  {} {} {}", p * 100.0, human(i.done), tr("of", "de"), human(i.total))
            } else {
                tr("Size unknown", "Tamaño desconocido")
            }
            .into();
            d.size = if i.files.1 > 0 {
                format!("{} · {} {}", human(i.total), i.files.1, tr("files", "archivos"))
            } else if i.total > 0 {
                human(i.total)
            } else {
                String::new()
            }
            .into();
            let ext = i.name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
            d.r#type = if i.files.1 > 0 {
                format!("Torrent · {} {}", i.files.1, tr("files", "archivos"))
            } else if ext.is_empty() {
                kind_name(d.kind)
            } else {
                format!("{} (.{ext})", kind_name(d.kind))
            }
            .into();
            d.folder = i.dir.replace('/', "\\").into();
            d.via = source_of(i).into();
            d.added = long_date(i.added).into();
            d.finished = long_date(i.finished).into();
            let conns = if st == 0 {
                format!("{} {} {}", i.connections, tr("of", "de"), i.conns.max(1))
            } else {
                format!("{} {}", tr("up to", "hasta"), i.conns.max(1))
            };
            d.conns = if i.limit > 0 { format!("{conns} · ≤ {}", limit_text(i.limit)) } else { conns }.into();
            if i.torrent && (st == 0 || i.seeder) {
                let mut p = vec![format!("{} {}", i.connections, tr("connected", "conectados"))];
                if i.seeds > 0 {
                    p.push(format!("{} {}", i.seeds, tr("seeds", "semillas")));
                }
                if i.trackers > 0 {
                    p.push(format!("{} trackers", i.trackers));
                }
                d.peers = p.join(" · ").into();
            }
            if i.torrent && (i.up_len > 0 || i.seeder) {
                let ratio = if i.total > 0 { i.up_len as f64 / i.total as f64 } else { 0.0 };
                let mut u = format!("{} · ratio {ratio:.2}", human(i.up_len));
                if i.up_speed > 0 {
                    u.push_str(&format!(" · ↑ {}/s", human(i.up_speed)));
                }
                d.upload = u.into();
            }
            (d, Some(i.gid.clone()))
        }
        n => {
            let count = |want: i32| sel.iter().filter(|i| state_of(i) == want).count();
            let mut parts = vec![];
            for (st, en, es) in [(0, "active", "activas"), (2, "paused", "pausadas"), (1, "queued", "en cola"), (4, "done", "completas"), (3, "failed", "con error")] {
                let c = count(st);
                if c > 0 {
                    parts.push(format!("{c} {}", tr(en, es)));
                }
            }
            let speed: u64 = sel.iter().map(|i| i.speed).sum();
            d.mode = 2;
            d.count = n as i32;
            d.speed = n.to_string().into();
            d.unit = tr("downloads", "descargas").into();
            d.sub = if speed > 0 { format!("↓ {}/s", human(speed)) } else { String::new() }.into();
            d.size = human(sel.iter().map(|i| i.total).sum()).into();
            d.status = parts.join(" · ").into();
            (d, None)
        }
    }
}

/// Free and total bytes on the drive that holds `dir`.
#[cfg(windows)]
fn disk_space(dir: &str) -> Option<(u64, u64)> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    // Walk up until an existing folder is found (the download folder may not exist yet).
    let mut path = PathBuf::from(dir);
    while !path.exists() {
        if !path.pop() {
            return None;
        }
    }
    let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok != 0 && total > 0 { Some((avail, total)) } else { None }
}
#[cfg(not(windows))]
fn disk_space(_dir: &str) -> Option<(u64, u64)> {
    None
}

/// Disk line for the overview; read at most every 5 seconds.
fn update_disk(ui: &AppWindow, s: &mut UiState) {
    let dir = ui.get_default_dir().to_string();
    let fresh = matches!(&s.disk, Some((d, _, _, at)) if *d == dir && at.elapsed().as_secs() < 5);
    if !fresh {
        s.disk = disk_space(&dir).map(|(free, total)| (dir.clone(), free, total, std::time::Instant::now()));
    }
    let in_list: u64 = s.items.iter().map(|i| i.total).sum();
    match &s.disk {
        Some((d, free, total, _)) => {
            let drive: String = d.chars().take(2).collect::<String>().to_uppercase();
            ui.set_disk_free(format!("{} {}", human(*free), tr("free", "libres")).into());
            ui.set_disk_sub(format!("{drive} {}  ·  {} {}", human(*total), human(in_list), tr("in Ferry", "en Ferry")).into());
            ui.set_disk_used((1.0 - *free as f64 / *total as f64) as f32);
        }
        None => {
            ui.set_disk_free(SharedString::new());
            ui.set_disk_sub(SharedString::new());
            ui.set_disk_used(0.0);
        }
    }
}

/// Seconds left, or None when unknown.
fn secs_left(i: &Item) -> Option<u64> {
    (state_of(i) == 0 && i.speed > 0 && i.total > i.done).then(|| (i.total - i.done) / i.speed)
}

/// Column sort (stable, so equal rows keep the usual order). Unknown times
/// left always go last.
fn sort_items(v: &mut [&Item], col: i32, desc: bool) {
    use std::cmp::Ordering as O;
    if col == 0 {
        return;
    }
    v.sort_by(|a, b| {
        if col == 4 {
            return match (secs_left(a), secs_left(b)) {
                (Some(x), Some(y)) => if desc { y.cmp(&x) } else { x.cmp(&y) },
                (Some(_), None) => O::Less,
                (None, Some(_)) => O::Greater,
                (None, None) => O::Equal,
            };
        }
        let o = match col {
            1 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            2 => state_of(a).cmp(&state_of(b)),
            3 => a.speed.cmp(&b.speed),
            5 => a.added.cmp(&b.added),
            _ => O::Equal,
        };
        if desc { o.reverse() } else { o }
    });
}

fn refresh(ui: &AppWindow) {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let Some(s) = s.as_mut() else { return };
        let f = ui.get_filter();
        let cat = ui.get_category();
        let q = ui.get_search().to_lowercase();
        let present: HashSet<&String> = s.items.iter().map(|i| &i.gid).collect();
        s.selected.retain(|g| present.contains(g));

        let mut vis: Vec<&Item> = s
            .items
            .iter()
            .filter(|i| matches_category(cat, i) && matches_status(f, i))
            .filter(|i| q.is_empty() || i.name.to_lowercase().contains(&q) || i.url.to_lowercase().contains(&q))
            .collect();
        sort_items(&mut vis, ui.get_sort_col(), ui.get_sort_desc());
        let mut rows: Vec<TaskData> = vis.iter().map(|i| to_row(i, s.selected.contains(&i.gid))).collect();
        open_trees(s, &mut rows);
        let new_visible: Vec<String> = vis.iter().map(|i| i.gid.clone()).collect();

        // Update in place when the list shape is unchanged so the scroll position is kept.
        if new_visible == s.visible && s.model.row_count() == rows.len() {
            for (n, r) in rows.into_iter().enumerate() {
                if s.model.row_data(n).as_ref() != Some(&r) {
                    s.model.set_row_data(n, r);
                }
            }
        } else {
            s.model.set_vec(rows);
            s.visible = new_visible;
        }

        // Every category, in a fixed order (they are also download folders).
        let kinds: Vec<KindCount> = [1, 2, 3, 4, 5, 6, 7, 0]
            .iter()
            .map(|k| KindCount { kind: *k, count: s.items.iter().filter(|i| kind_of(&i.name) == *k).count() as i32 })
            .collect();
        // Tab counts inside the chosen category.
        let in_cat = |want: &dyn Fn(i32) -> bool| s.items.iter().filter(|i| matches_category(cat, i) && want(shown_state(i))).count() as i32;
        ui.set_tab_all(in_cat(&|_| true));
        ui.set_tab_down(in_cat(&|st| st == 0));
        ui.set_tab_queue(in_cat(&|st| st == 1 || st == 2));
        ui.set_tab_done(in_cat(&|st| st == 4));
        ui.set_tab_error(in_cat(&|st| st == 3));
        if s.kinds.iter().collect::<Vec<_>>() != kinds {
            s.kinds.set_vec(kinds);
        }

        // Last four finished downloads, newest first.
        let mut done_items: Vec<&Item> = s.items.iter().filter(|i| state_of(i) == 4).collect();
        done_items.sort_by_key(|i| std::cmp::Reverse(if i.finished > 0 { i.finished } else { i.added }));
        let recents: Vec<Recent> = done_items
            .iter()
            .take(4)
            .map(|i| {
                let when = added_text(if i.finished > 0 { i.finished } else { i.added });
                let size = if i.total > 0 { human(i.total) } else { String::new() };
                let sub = [size, when].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  ·  ");
                Recent { gid: i.gid.clone().into(), name: i.name.clone().into(), kind: kind_of(&i.name), sub: sub.into() }
            })
            .collect();
        if s.recents.iter().collect::<Vec<_>>() != recents {
            s.recents.set_vec(recents);
        }
        update_disk(ui, s);

        let count = |p: &dyn Fn(i32) -> bool| s.items.iter().filter(|i| p(shown_state(i))).count() as i32;
        let active = count(&|st| st == 0);
        let paused = count(&|st| st == 2);
        let done = count(&|st| st == 4);
        ui.set_n_all(s.items.len() as i32);
        ui.set_n_down(active);
        ui.set_n_queue(count(&|st| st == 1 || st == 2));
        ui.set_n_done(done);
        ui.set_n_error(count(&|st| st == 3));
        ui.set_n_selected(s.selected.len() as i32);
        ui.set_can_retry(s.items.iter().any(|i| s.selected.contains(&i.gid) && state_of(i) == 3));

        let mut parts = vec![format!("{} {}", s.items.len(), if s.items.len() == 1 { tr("ITEM", "ELEMENTO") } else { tr("ITEMS", "ELEMENTOS") })];
        if active > 0 {
            parts.push(format!("{active} {}", if active == 1 { tr("ACTIVE", "ACTIVA") } else { tr("ACTIVE", "ACTIVAS") }));
        }
        if paused > 0 {
            parts.push(format!("{paused} {}", tr("PAUSED", "EN PAUSA")));
        }
        if done > 0 {
            parts.push(format!("{done} {}", if done == 1 { tr("DONE", "COMPLETA") } else { tr("DONE", "COMPLETAS") }));
        }
        ui.set_footer_text(parts.join("  ·  ").into());

        let (d, gid) = details_of(s);
        let (line, area) = match &gid {
            Some(g) => spark(s.item_speeds.get(g)),
            None => spark(Some(&s.speeds)),
        };
        ui.set_details(d);
        ui.set_detail_line(line.into());
        ui.set_detail_area(area.into());
        popup::update(&s.items);
    });
}

fn push_speed(ui: &AppWindow, down: u64, up: u64) {
    ST.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            s.speeds.push_back(down);
            while s.speeds.len() > GRAPH_SAMPLES {
                s.speeds.pop_front();
            }
            let live: HashSet<&String> = s.items.iter().filter(|i| state_of(i) <= 2).map(|i| &i.gid).collect();
            s.item_speeds.retain(|g, _| live.contains(g));
            for i in s.items.iter().filter(|i| state_of(i) <= 2) {
                let h = s.item_speeds.entry(i.gid.clone()).or_default();
                h.push_back(i.speed);
                while h.len() > GRAPH_SAMPLES {
                    h.pop_front();
                }
            }
            let (line, area) = spark(Some(&s.speeds));
            ui.set_global_line(line.into());
            ui.set_global_area(area.into());
            let active = s.items.iter().filter(|i| state_of(i) == 0).count();
            let mut sub = format!("{active} {}", if active == 1 { tr("active", "activa") } else { tr("active", "activas") });
            if active == 0 && schedule::closed_now() {
                sub = match schedule::next_open() {
                    Some((0, _, m)) => tr(&format!("Paused until {}", schedule::fmt(m)), &format!("En pausa hasta las {}", schedule::fmt(m))),
                    Some((_, d, m)) => {
                        let en = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][d as usize % 7];
                        let es = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"][d as usize % 7];
                        tr(&format!("Paused until {en} {}", schedule::fmt(m)), &format!("En pausa hasta el {es} {}", schedule::fmt(m)))
                    }
                    None => tr("Paused by the schedule", "En pausa por el horario"),
                };
            }
            if up > 0 {
                sub.push_str(&format!("  ·  ↑ {}/s", human(up)));
            }
            match power::get() {
                1 => sub.push_str(&tr("  ·  then sleep", "  ·  luego suspender")),
                2 => sub.push_str(&tr("  ·  then shut down", "  ·  luego apagar")),
                _ => {}
            }
            #[cfg(windows)]
            TRAY.with(|t| {
                if let Some(t) = t.borrow_mut().as_mut() {
                    let tip = if active > 0 { format!("Ferry  ·  {}/s  ·  {sub}", human(down)) } else { "Ferry".to_string() };
                    t.set_tip(&tip);
                }
            });
            ui.set_speed_sub(sub.into());
        }
    });
}

fn selected_gids() -> Vec<String> {
    ST.with(|s| s.borrow().as_ref().map(|s| s.selected.iter().cloned().collect()).unwrap_or_default())
}

fn item_name(gid: &str) -> String {
    ST.with(|s| s.borrow().as_ref().and_then(|s| s.items.iter().find(|i| i.gid == gid).map(|i| i.name.clone())).unwrap_or_default())
}

fn item_path(gid: &str) -> Option<(String, String)> {
    ST.with(|s| {
        s.borrow().as_ref().and_then(|s| {
            s.items.iter().find(|i| i.gid == gid).map(|i| (i.path.replace('/', "\\"), i.dir.replace('/', "\\")))
        })
    })
}

thread_local! {
    /// Extracted folders of the downloads in the remove dialog.
    static EXTRACTED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The folder its archive was extracted to, if it's still there.
fn extracted_folder(gid: &str) -> Option<String> {
    ST.with(|s| {
        let s = s.borrow();
        let i = s.as_ref()?.items.iter().find(|i| i.gid == gid)?;
        let f = i.extract.strip_prefix("ok:")?.replace('/', "\\");
        Path::new(&f).is_dir().then_some(f)
    })
}

fn open_item(gid: &str) {
    if let Some(f) = extracted_folder(gid) {
        open_in_explorer(format!("\"{f}\""));
        return;
    }
    if let Some((path, dir)) = item_path(gid) {
        if !path.is_empty() && Path::new(&path).is_file() {
            open_in_explorer(format!("\"{path}\""));
        } else if !dir.is_empty() {
            open_in_explorer(format!("\"{dir}\""));
        }
    }
}

fn open_folder(gid: &str) {
    if let Some(f) = extracted_folder(gid) {
        open_in_explorer(format!("/select,\"{f}\""));
        return;
    }
    if let Some((path, dir)) = item_path(gid) {
        if !path.is_empty() && Path::new(&path).exists() {
            open_in_explorer(format!("/select,\"{path}\""));
        } else if !dir.is_empty() {
            open_in_explorer(format!("\"{dir}\""));
        }
    }
}

fn selected_with_state() -> Vec<(String, i32)> {
    ST.with(|s| {
        s.borrow()
            .as_ref()
            .map(|s| s.items.iter().filter(|i| s.selected.contains(&i.gid)).map(|i| (i.gid.clone(), state_of(i))).collect())
            .unwrap_or_default()
    })
}

fn selected_urls() -> Vec<String> {
    ST.with(|s| {
        s.borrow()
            .as_ref()
            .map(|s| {
                s.items
                    .iter()
                    .filter(|i| s.selected.contains(&i.gid) && !i.url.is_empty())
                    .map(|i| i.url.clone())
                    .collect()
            })
            .unwrap_or_default()
    })
}

fn select_only(gids: &[String]) {
    ST.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            s.selected = gids.iter().cloned().collect();
            s.anchor = gids.first().cloned();
        }
    });
}

/// Remove dialog (like Rayburst): remove from the list, optionally delete the files for good.
fn ask_remove(ui: &AppWindow, pending: &RefCell<Vec<String>>, sel: Vec<String>, trash: bool) {
    if sel.is_empty() {
        return;
    }
    let n = sel.len();
    *pending.borrow_mut() = sel;
    ui.set_confirm_title(if n == 1 { tr("Remove download", "Quitar descarga") } else { tr("Remove downloads", "Quitar descargas") }.into());
    ui.set_confirm_text(
        if n == 1 {
            tr("Remove the selected download from the list?", "¿Quitar la descarga seleccionada de la lista?")
        } else {
            tr(&format!("Remove the {n} selected downloads from the list?"), &format!("¿Quitar las {n} descargas seleccionadas de la lista?"))
        }
        .into(),
    );
    ui.set_confirm_check(
        if n == 1 {
            tr("Also delete the file from disk (can't be undone)", "Borrar también el archivo del disco (no se puede deshacer)")
        } else {
            tr("Also delete the files from disk (can't be undone)", "Borrar también los archivos del disco (no se puede deshacer)")
        }
        .into(),
    );
    ui.set_confirm_checked(trash);
    // Archives already extracted: their folder can go too, if asked (it
    // isn't something Ferry downloaded, so never by default).
    let folders: Vec<String> = pending.borrow().iter().filter_map(|g| extracted_folder(g)).collect();
    ui.set_confirm_check2(match folders.as_slice() {
        [] => String::new(),
        [one] => {
            let name = Path::new(one).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            tr(&format!("Also delete the extracted folder ({name})"), &format!("Borrar también la carpeta extraída ({name})"))
        }
        many => tr(&format!("Also delete the {} extracted folders", many.len()), &format!("Borrar también las {} carpetas extraídas", many.len())),
    }
    .into());
    ui.set_confirm_checked2(false);
    EXTRACTED.with(|e| *e.borrow_mut() = folders);
    ui.set_confirm_ok(tr("Remove", "Quitar").into());
    ui.set_confirm_ok_checked(tr("Remove and delete files", "Quitar y borrar archivos").into());
    ui.set_show_confirm(true);
}

/// File name aria2 will most likely use for a link.
fn guess_name(url: &str) -> String {
    if torrent::is_file(url) {
        return torrent::path_of(url).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    }
    if debrid::is_folder(url) {
        return debrid::folder_name(url);
    }
    let last = url.split(['?', '#']).next().unwrap_or(url);
    let last = last.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    // Minimal percent-decoding for spaces and common characters.
    let mut out = String::new();
    let b = last.as_bytes();
    let mut i = 0;
    let mut bytes = vec![];
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&last[i + 1..i + 3], 16) {
                bytes.push(v);
                i += 3;
                continue;
            }
        }
        bytes.push(b[i]);
        i += 1;
    }
    out.push_str(&String::from_utf8_lossy(&bytes));
    out
}

/// Shows the duplicate dialog for the next conflicting link.
fn ask_duplicate(ui: &AppWindow, p: &PendingAdd) {
    let Some((url, existing)) = p.conflicts.front() else { return };
    let name = if p.conflicts.len() == 1 { p.name.clone().unwrap_or_else(|| guess_name(url)) } else { guess_name(url) };
    // Long names would push the dialog's buttons out of its card.
    let name = if name.chars().count() > 60 { format!("{}…", name.chars().take(58).collect::<String>()) } else { name };
    let text = if p.conflicts.len() == 1 {
        tr(
            &format!("“{name}” is already in your list or in the download folder. What do you want to do?"),
            &format!("«{name}» ya está en tu lista o en la carpeta de descarga. ¿Qué quieres hacer?"),
        )
    } else {
        tr(
            &format!("{} links are already in your list or in the download folder, starting with “{name}”.", p.conflicts.len()),
            &format!("{} enlaces ya están en tu lista o en la carpeta de descarga, empezando por «{name}».", p.conflicts.len()),
        )
    };
    ui.set_dup_text(text.into());
    ui.set_dup_existing(existing.is_some());
    ui.set_dup_many(p.conflicts.len() > 1);
    ui.set_show_dup(true);
}

fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join("settings.json")
}

fn load_settings(data_dir: &Path) -> serde_json::Value {
    std::fs::read(settings_path(data_dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn save_settings(data_dir: &Path, v: &serde_json::Value) {
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(settings_path(data_dir), serde_json::to_vec_pretty(v).unwrap_or_default());
}

fn open_in_explorer(arg: String) {
    let mut cmd = std::process::Command::new("explorer.exe");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(arg);
    }
    #[cfg(not(windows))]
    cmd.arg(arg);
    let _ = cmd.spawn();
}

/// Windows' scale for this machine (1.0 = 100 %).
#[cfg(windows)]
fn system_scale() -> f32 {
    #[link(name = "user32")]
    extern "system" {
        fn SetProcessDpiAwarenessContext(value: isize) -> i32;
        fn GetDpiForSystem() -> u32;
    }
    // Per-monitor aware (v2), the same mode winit uses; then the DPI is real.
    unsafe {
        SetProcessDpiAwarenessContext(-4);
        GetDpiForSystem() as f32 / 96.0
    }
}
#[cfg(not(windows))]
fn system_scale() -> f32 {
    1.0
}

/// Usable screen area in pixels (without the taskbar).
#[cfg(windows)]
fn work_area() -> (f32, f32) {
    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
    }
    // SM_CXFULLSCREEN / SM_CYFULLSCREEN
    unsafe { (GetSystemMetrics(16) as f32, GetSystemMetrics(17) as f32) }
}
#[cfg(not(windows))]
fn work_area() -> (f32, f32) {
    (f32::MAX, f32::MAX)
}

/// Opening size: 1060×660 at Windows' scale (like Rayburst), at most about two thirds of the screen.
fn initial_size(ui: &AppWindow, scale: f32) {
    let (sw, sh) = work_area();
    let w = (1060.0 * scale).min(sw * 0.66).max((900.0 * scale).min(sw * 0.92));
    let h = (660.0 * scale).min(sh * 0.75).max((500.0 * scale).min(sh * 0.92));
    ui.window().set_size(slint::PhysicalSize::new(w as u32, h as u32));
    // Open in the middle of the screen (above the taskbar), like the popups.
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
        let mut wa: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0) != 0 {
            let x = wa.left as f32 + ((wa.right - wa.left) as f32 - w) / 2.0;
            let y = wa.top as f32 + ((wa.bottom - wa.top) as f32 - h) / 2.0;
            ui.window().set_position(slint::PhysicalPosition::new(x.max(wa.left as f32) as i32, y.max(wa.top as f32) as i32));
        }
    }
}

/// Windows runs its own move/resize loop after a drag starts, so Slint never
/// sees the mouse button go up and its touch area stays "pressed" (the next
/// drag then does nothing). Tell Slint the button is up, far off any control.
fn release_pointer(ui: &impl slint::ComponentHandle) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(-10_000.0, -10_000.0);
    ui.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
    ui.window().dispatch_event(WindowEvent::PointerExited);
}

/// Drags the files of these downloads out of Ferry (see drag.rs), from the
/// window `w`. Windows takes the mouse until they're dropped.
pub(crate) fn drag_out<T: slint::ComponentHandle + 'static>(w: slint::Weak<T>, gids: Vec<String>) {
    let paths = ST.with(|s| {
        let s = s.borrow();
        let Some(s) = s.as_ref() else { return vec![] };
        let found = s.items.iter().filter(|i| gids.contains(&i.gid));
        found.flat_map(|i| drag::paths(i, s.members.get(&i.gid).map(Vec::as_slice).unwrap_or_default())).collect::<Vec<_>>()
    });
    if paths.is_empty() {
        return;
    }
    // Out of the mouse event that asked for it.
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        drag::start(&paths);
        if let Some(w) = w.upgrade() {
            release_pointer(&w);
        }
    });
}

thread_local! {
    /// "Category folders" setting, for downloads that come from the browser.
    static SORT_FOLDERS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// The newer release found on GitHub, if any.
    static UPDATE: RefCell<Option<update::Release>> = const { RefCell::new(None) };
    /// A newer aria2-next, until it is installed.
    static ENGINE: RefCell<Option<engine::Release>> = const { RefCell::new(None) };
    /// Where Settings → Browser last wrote the extension.
    static EXT_DIR: RefCell<String> = const { RefCell::new(String::new()) };
}

/// "Check for new versions automatically".
static AUTO_UPDATE: AtomicBool = AtomicBool::new(true);

thread_local! {
    /// Show the update dialog the next time the window opens (it was in the tray).
    static UPDATE_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The last notification was about the update, not a download.
    static NOTICE_UPDATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A newer release was found (by the background check or "Check now"). With
/// `announce`, say so: the update dialog if the window is open, else a
/// notification from the tray that opens it.
fn found_update(ui: &AppWindow, r: update::Release, announce: bool) {
    ui.set_update_state(if r.setup.is_some() && update::installed() { 1 } else { 0 });
    ui.set_update_version(r.version.clone().into());
    let notes: Vec<SharedString> = r.notes.iter().map(|n| n.as_str().into()).collect();
    ui.set_update_notes(Rc::new(slint::VecModel::from(notes)).into());
    if announce {
        if ui.window().is_visible() {
            ui.set_show_update(true);
        } else {
            UPDATE_PENDING.with(|p| p.set(true));
            #[cfg(windows)]
            TRAY.with(|t| {
                if let Some(t) = t.borrow_mut().as_mut() {
                    t.notify(
                        &tr(&format!("Ferry {} is available", r.version), &format!("Ferry {} está disponible", r.version)),
                        &tr("Click to see what's new and update.", "Haz clic para ver lo nuevo y actualizar."),
                    );
                    NOTICE_UPDATE.with(|n| n.set(true));
                }
            });
        }
    }
    ui.set_upd_state(2);
    ui.set_upd_text(format!("{} {}", r.version, tr("is available", "está disponible")).into());
    UPDATE.with(|u| *u.borrow_mut() = Some(r));
}

/// Settings → Updates, the engine row. `eng-state`: 0 unknown · 1 up to date ·
/// 2 new version · 3 failed · 4 updating · 5 updated.
fn show_engine(ui: &AppWindow, state: i32, text: String) {
    ui.set_eng_state(state);
    ui.set_eng_text(text.into());
}

/// Looks for a newer aria2-next (off the UI thread); with `install`, puts it
/// in place right away.
fn check_engine(w: slint::Weak<AppWindow>, tx: Sender<Cmd>, install: bool) {
    std::thread::spawn(move || {
        let Some(bin) = engine::binary() else { return };
        let Some(current) = engine::version_of(&bin) else { return };
        let cur = current.clone();
        let w2 = w.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = w2.upgrade() {
                ui.set_eng_version(cur.into());
            }
        });
        let found = engine::check(&current);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            match found {
                Ok(Some(rel)) => {
                    show_engine(&ui, 2, format!("{} {}", rel.version, tr("is available", "está disponible")));
                    ENGINE.with(|e| *e.borrow_mut() = Some(rel));
                    if install {
                        install_engine(&ui, tx);
                    }
                }
                Ok(None) => show_engine(&ui, 1, tr("Up to date", "Al día")),
                Err(e) => show_engine(&ui, 3, format!("{}: {e}", tr("Could not check", "No se pudo comprobar"))),
            }
        });
    });
}

/// Downloads the new aria2-next found by `check_engine` and swaps it in; the
/// worker restarts it once nothing is downloading.
fn install_engine(ui: &AppWindow, tx: Sender<Cmd>) {
    if ui.get_eng_state() == 4 {
        return;
    }
    let Some(rel) = ENGINE.with(|e| e.borrow().clone()) else { return };
    let Some(bin) = engine::binary() else { return };
    show_engine(ui, 4, format!("{} {}…", tr("Updating to", "Actualizando a"), rel.version));
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let r = engine::install(&rel, &bin);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            match r {
                Ok(()) => {
                    ENGINE.with(|e| *e.borrow_mut() = None);
                    ui.set_eng_version(rel.version.clone().into());
                    show_engine(&ui, 5, format!("{} {}", tr("Updated to", "Actualizado a"), rel.version));
                    let _ = tx.send(Cmd::RestartEngine);
                }
                Err(e) => {
                    eprintln!("Ferry: engine update failed: {e}");
                    show_engine(&ui, 3, format!("{}: {e}", tr("Could not update", "No se pudo actualizar")));
                }
            }
        });
    });
}

/// Settings → Browser: is the extension talking to Ferry?
fn refresh_extension_status(ui: &AppWindow) {
    match browser::extension_seen() {
        Some((secs, name)) => {
            ui.set_ext_ok(true);
            let when = if secs < 90 {
                tr("just now", "ahora mismo")
            } else if secs < 3600 {
                format!("{} {}", secs / 60, tr("min ago", "min"))
            } else {
                format!("{} h", secs / 3600)
            };
            ui.set_ext_status(format!("{name}  ·  {} {when}", tr("last seen", "visto")).into());
        }
        None => {
            ui.set_ext_ok(false);
            ui.set_ext_status(
                tr("Install it below. If it is already installed, it shows up here when the browser starts.", "Instálala abajo. Si ya la tienes, aparece aquí cuando se abre el navegador.").into(),
            );
        }
    }
}

thread_local! {
    static APP_CTX: RefCell<Option<(slint::Weak<AppWindow>, Rc<Sender<Cmd>>)>> = const { RefCell::new(None) };
}
#[cfg(windows)]
thread_local! {
    static TRAY: RefCell<Option<tray::Tray>> = const { RefCell::new(None) };
}

/// Explorer restarted: put the tray icon back.
#[cfg(windows)]
pub(crate) fn tray_readd() {
    TRAY.with(|t| {
        if let Some(t) = t.borrow().as_ref() {
            t.readd();
        }
    });
}

#[cfg(windows)]
fn tray_labels() {
    tray::set_labels([
        tr("Show Ferry", "Mostrar Ferry"),
        tr("Pause all", "Pausar todo"),
        tr("Resume all", "Reanudar todo"),
        tr("Quit", "Salir"),
        tr("Speed limit", "Límite de velocidad"),
        tr("No limit", "Sin límite"),
        tr("Custom…", "Personalizado…"),
        tr("When downloads finish", "Al terminar las descargas"),
        tr("Do nothing", "No hacer nada"),
        tr("Sleep", "Suspender"),
        tr("Shut down", "Apagar"),
    ]);
}

// ---------- speed limit ----------

const MIB: u64 = 1024 * 1024;

/// "5 MB/s", "1.5 MB/s", "500 KB/s", or "No limit" for 0.
pub(crate) fn limit_text(bytes: u64) -> String {
    if bytes == 0 {
        tr("No limit", "Sin límite")
    } else if bytes >= MIB {
        let mb = bytes as f64 / MIB as f64;
        let s = format!("{mb:.1}");
        format!("{} MB/s", s.trim_end_matches(".0"))
    } else {
        format!("{} KB/s", (bytes / 1024).max(1))
    }
}

/// "2.5" or "2,5" MB/s → bytes per second. Empty or 0 = no limit.
fn parse_limit(s: &str) -> Option<u64> {
    let s = s.trim().replace(',', ".");
    if s.is_empty() {
        return Some(0);
    }
    let mb: f64 = s.parse().ok()?;
    (mb.is_finite() && mb >= 0.0).then(|| (mb * MIB as f64).round() as u64)
}

thread_local! {
    /// Sets the speed limit for everything and remembers it (made in main).
    static SET_LIMIT: RefCell<Option<Rc<dyn Fn(u64)>>> = const { RefCell::new(None) };
    /// What the Speed limit dialog is for: None = everything, else these downloads.
    static LIMIT_FOR: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

fn set_global_limit(bytes: u64) {
    if let Some(f) = SET_LIMIT.with(|s| s.borrow().clone()) {
        f(bytes);
    }
}

/// Opens the Speed limit dialog for everything (None) or for some downloads.
fn open_limit(ui: &AppWindow, gids: Option<Vec<String>>) {
    let (target, cur) = match &gids {
        None => (tr("All downloads", "Todas las descargas"), GLOBAL_LIMIT.load(Ordering::Relaxed)),
        Some(g) => {
            let items: Vec<Item> = ST.with(|s| s.borrow().as_ref().map(|s| s.items.iter().filter(|i| g.contains(&i.gid)).cloned().collect()).unwrap_or_default());
            let target = match items.as_slice() {
                [one] => one.name.clone(),
                _ => tr(&format!("{} downloads", g.len()), &format!("{} descargas", g.len())),
            };
            let cur = items.first().map(|i| i.limit).filter(|l| items.iter().all(|i| i.limit == *l)).unwrap_or(0);
            (target, cur)
        }
    };
    let value = if cur == 0 { String::new() } else { format!("{:.2}", cur as f64 / MIB as f64).trim_end_matches('0').trim_end_matches('.').to_string() };
    LIMIT_FOR.with(|l| *l.borrow_mut() = gids);
    ui.set_limit_target(target.into());
    ui.set_limit_value(value.into());
    ui.set_show_limit(true);
}

static GLOBAL_LIMIT: AtomicU64 = AtomicU64::new(0);

/// 0 = a control (or a dialog is open), 1 = top bar, 2 = sidebar. Logical pixels.
#[cfg(windows)]
pub(crate) fn drag_zone(x: f32, y: f32) -> i32 {
    APP_CTX.with(|a| {
        let a = a.borrow();
        let Some(ui) = a.as_ref().and_then(|a| a.0.upgrade()) else { return 0 };
        ui.invoke_drag_zone(x, y)
    })
}

/// The window was maximized or restored by Windows (double-click, Aero Snap).
#[cfg(windows)]
pub(crate) fn set_max_flag(m: bool) {
    APP_CTX.with(|a| {
        if let Some(ui) = a.borrow().as_ref().and_then(|a| a.0.upgrade()) {
            ui.set_win_max(m);
        }
    });
}

fn show_window(ui: &AppWindow) {
    // The pointer left through the close button while the window was hidden.
    release_pointer(ui);
    let _ = ui.show();
    native_setup(ui.as_weak(), false);
    with_winit(ui, |win| {
        win.set_minimized(false);
        win.focus_window();
    });
    // A new version was found while Ferry was in the tray.
    if UPDATE_PENDING.with(|p| p.replace(false)) {
        ui.set_show_update(true);
    }
    // The list may be up to 5 s old: poll now.
    if aria2::SLOW.swap(false, Ordering::Relaxed) {
        APP_CTX.with(|a| {
            if let Some((_, tx)) = a.borrow().as_ref() {
                let _ = tx.send(Cmd::Wake);
            }
        });
    }
}

thread_local! {
    /// What clicking the last notification opens.
    static LAST_NOTICE: RefCell<Option<notify::Notice>> = const { RefCell::new(None) };
}

/// Downloads just ended: a notification from the tray icon, unless their
/// progress popup already says so. Runs on the Slint event loop.
pub(crate) fn show_notice(list: Vec<notify::Notice>) {
    let list: Vec<notify::Notice> = list.into_iter().filter(|n| !popup::showing(&n.gid)).collect();
    if list.is_empty() {
        return;
    }
    let failed = list.iter().filter(|n| !n.ok).count();
    let (title, body) = if list.len() == 1 {
        let n = &list[0];
        if n.ok {
            (tr("Download complete", "Descarga completada"), n.name.clone())
        } else {
            let e = error_text(&n.error);
            let body = if e.is_empty() { n.name.clone() } else { format!("{}
{e}", n.name) };
            (tr("Download failed", "Error en la descarga"), body)
        }
    } else {
        let done = list.len() - failed;
        let title = match (done, failed) {
            (d, 0) => tr(&format!("{d} downloads complete"), &format!("{d} descargas completadas")),
            (0, f) => tr(&format!("{f} downloads failed"), &format!("{f} descargas con error")),
            (d, f) => tr(&format!("{d} complete, {f} failed"), &format!("{d} completadas, {f} con error")),
        };
        (title, list.iter().map(|n| n.name.as_str()).collect::<Vec<_>>().join(", "))
    };
    LAST_NOTICE.with(|l| *l.borrow_mut() = if list.len() == 1 { Some(list[0].clone()) } else { None });
    NOTICE_UPDATE.with(|n| n.set(false));
    #[cfg(windows)]
    TRAY.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            t.notify(&title, &body);
        }
    });
    #[cfg(not(windows))]
    let _ = (title, body);
}

/// The notification was clicked: show the file, or the failed download in Ferry.
#[cfg(windows)]
fn notice_clicked(ui: &AppWindow) {
    if NOTICE_UPDATE.with(|n| n.get()) {
        show_window(ui);
        return;
    }
    match LAST_NOTICE.with(|l| l.borrow().clone()) {
        Some(n) if n.ok && Path::new(&n.path).exists() => open_in_explorer(format!("/select,\"{}\"", n.path)),
        Some(n) => show_in_list(&n.gid),
        None => show_window(ui),
    }
}

/// Runs on the Slint event loop (see tray.rs).
#[cfg(windows)]
fn on_tray(ev: tray::TrayEvent) {
    APP_CTX.with(|a| {
        let a = a.borrow();
        let Some((w, tx)) = a.as_ref() else { return };
        let Some(ui) = w.upgrade() else { return };
        let gids = |want: &dyn Fn(i32) -> bool| -> Vec<String> {
            ST.with(|s| s.borrow().as_ref().map(|s| s.items.iter().filter(|i| want(state_of(i))).map(|i| i.gid.clone()).collect()).unwrap_or_default())
        };
        match ev {
            tray::TrayEvent::Show => show_window(&ui),
            tray::TrayEvent::NoticeClick => notice_clicked(&ui),
            tray::TrayEvent::Limit(b) => set_global_limit(b),
            tray::TrayEvent::WhenDone(v) => {
                power::set(v);
                ui.set_set_when_done(v);
            }
            tray::TrayEvent::LimitCustom => {
                show_window(&ui);
                open_limit(&ui, None);
            }
            tray::TrayEvent::PauseAll => {
                let g = gids(&|st| st == 0 || st == 1);
                if !g.is_empty() {
                    let _ = tx.send(Cmd::Pause(g));
                }
            }
            tray::TrayEvent::ResumeAll => {
                let g = gids(&|st| st == 2);
                if !g.is_empty() {
                    let _ = tx.send(Cmd::Resume(g));
                }
            }
            tray::TrayEvent::Quit => {
                let _ = slint::quit_event_loop();
            }
        }
    });
}

thread_local! {
    /// The settings and their folder, for code outside main().
    static SETTINGS: RefCell<Option<(Rc<RefCell<serde_json::Value>>, PathBuf)>> = const { RefCell::new(None) };
    /// Folders downloads went to lately, newest first (New download, Add download).
    static RECENT_DIRS: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
    /// Settings → Downloads → archive passwords, while the dialog is open.
    static PW_LIST: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
    /// The download "Extract with password…" is for.
    static PW_GID: RefCell<String> = const { RefCell::new(String::new()) };
    /// Links waiting to be asked their password.
    static PW_ASKS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Opens the password window for a link (or for an archive).
fn ask_password(ui: &AppWindow, gid: &str, link: bool) {
    let item = ST.with(|s| s.borrow().as_ref().and_then(|s| s.items.iter().chain(s.members.values().flatten()).find(|i| i.gid == gid).map(|i| (if link { short_url(&i.url) } else { i.name.clone() }, i.error.clone()))));
    let (name, error) = item.unwrap_or_default();
    PW_GID.with(|g| *g.borrow_mut() = gid.to_string());
    ui.set_pw_target(name.into());
    ui.set_pw_value("".into());
    ui.set_pw_link(link);
    ui.set_pw_wrong(link && error == debrid::BAD_PASSWORD);
    ui.set_show_pw(true);
}

/// Asks the password of the next link that needs one, unless the window is
/// showing something else.
fn next_password(ui: &AppWindow) {
    PW_ASKS.with(|q| q.borrow_mut().extend(aria2::password_asks()));
    if PW_ASKS.with(|q| q.borrow().is_empty()) || ui.invoke_dialog_open() {
        return;
    }
    // The list may still show one as "Getting the link…": it stays for the
    // next time. One already answered or removed is left out.
    let error = |gid: &str| ST.with(|s| s.borrow().as_ref().and_then(|s| s.items.iter().chain(s.members.values().flatten()).find(|i| i.gid == gid).map(|i| i.error.clone())));
    let next = PW_ASKS.with(|q| {
        let mut q = q.borrow_mut();
        q.retain(|g| error(g).is_some_and(|e| e == "resolving" || e.starts_with("link:")));
        let i = q.iter().position(|g| error(g).is_some_and(|e| e.starts_with("link:")))?;
        Some(q.remove(i))
    });
    if let Some(gid) = next {
        show_window(ui);
        ask_password(ui, &gid, true);
    }
}

/// The archive passwords saved in settings.json (DPAPI, like debrid keys).
fn archive_passwords(s: &serde_json::Value) -> Vec<String> {
    s.get("zip_passwords")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|p| p.as_str()).map(net::unprotect).filter(|p| !p.is_empty()).collect())
        .unwrap_or_default()
}

pub(crate) fn recent_dirs_model() -> ModelRc<SharedString> {
    RECENT_DIRS.with(|m| ModelRc::from(m.clone()))
}

/// Puts a folder at the top of the recent list (6 at most) and saves it.
pub(crate) fn remember_dir(dir: &str) {
    let dir = dir.trim().trim_end_matches('\\').to_string();
    if dir.is_empty() {
        return;
    }
    let list: Vec<String> = RECENT_DIRS.with(|m| {
        let mut v: Vec<String> = m.iter().map(|d| d.to_string()).filter(|d| !d.eq_ignore_ascii_case(&dir)).collect();
        v.insert(0, dir.clone());
        v.truncate(6);
        if m.iter().map(|d| d.to_string()).collect::<Vec<_>>() != v {
            m.set_vec(v.iter().map(|d| SharedString::from(d.as_str())).collect::<Vec<_>>());
        }
        v
    });
    SETTINGS.with(|s| {
        if let Some((s, dir)) = s.borrow().as_ref() {
            let mut s = s.borrow_mut();
            if s.get("recent_dirs") != Some(&serde_json::json!(list)) {
                s["recent_dirs"] = serde_json::json!(list);
                save_settings(dir, &s);
            }
        }
    });
}

/// Sends the links grouped by their target folder (category folders).
#[allow(clippy::too_many_arguments)]
pub(crate) fn send_adds(tx: &Sender<Cmd>, urls: Vec<String>, name: &Option<String>, conns: u32, base: &str, sort: bool, overwrite: bool, paused: bool) {
    let mut groups: Vec<(String, Vec<String>)> = vec![];
    for u in urls {
        let file = name.clone().unwrap_or_else(|| guess_name(&u));
        let dir = if torrent::is_file(&u) { base.to_string() } else { target_dir(base, &file, sort) };
        match groups.iter_mut().find(|(d, _)| *d == dir) {
            Some((_, v)) => v.push(u),
            None => groups.push((dir, vec![u])),
        }
    }
    let sort_base = sort.then(|| base.to_string());
    if !groups.is_empty() {
        remember_dir(base);
    }
    if !paused && !groups.is_empty() {
        sound::play(sound::Sound::Ready);
    }
    for (dir, urls) in groups {
        let _ = tx.send(Cmd::Add { urls, name: name.clone(), conns, dir, overwrite, paused, sort_base: sort_base.clone() });
    }
}

fn with_winit(ui: &AppWindow, f: impl FnOnce(&slint::winit_030::winit::window::Window)) {
    use slint::winit_030::WinitWindowAccessor;
    ui.window().with_winit_window(f);
}

/// Links and `--dir=` from the command line: `ferry.exe [--dir=FOLDER] URL...`
fn cli_links() -> (Vec<String>, Option<String>) {
    let (mut urls, mut dir) = (vec![], None);
    for a in std::env::args().skip(1) {
        if let Some(d) = a.strip_prefix("--dir=") {
            dir = Some(d.to_string());
        } else if a.contains("://") || a.starts_with("magnet:") || torrent::is_file(&a) {
            urls.push(a);
        }
    }
    (urls, dir)
}

/// A download from the browser extension (or a second ferry.exe).
// ---------- video from websites (see video.rs) ----------

/// A video page's link waiting for its options in the video dialog.
#[derive(Clone)]
struct VideoJob {
    url: String,
    dir: String,
    sort: bool,
    /// Asked for from the extension as video (false) or audio (true): its
    /// preset applies, or the dialog opens on that choice.
    audio: Option<bool>,
}

thread_local! {
    static VIDEO_Q: RefCell<VecDeque<VideoJob>> = const { RefCell::new(VecDeque::new()) };
    /// The link the dialog shows, and what yt-dlp found there once it answered.
    static VIDEO_CUR: RefCell<Option<(VideoJob, Option<video::Probe>)>> = const { RefCell::new(None) };
    static VD_ENTRIES: Rc<VecModel<VEntry>> = Rc::new(VecModel::default());
}

/// Settings → Video: is the add-on there, and which yt-dlp.
fn video_status(ui: &AppWindow) {
    if !video::installed() {
        ui.set_vid_state(0);
        ui.set_vid_text(tr("Not installed · about {} MB to download", "No instalado · unos {} MB de descarga").replace("{}", &video::DOWNLOAD_MB.to_string()).into());
        return;
    }
    ui.set_vid_state(2);
    ui.set_vid_text(tr("Installed", "Instalado").into());
    // Asking yt-dlp its version takes a moment: not on the UI thread.
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let v = video::version().unwrap_or_default();
        let _ = w.upgrade_in_event_loop(move |ui| {
            if ui.get_vid_state() == 2 && !v.is_empty() {
                ui.set_vid_text(format!("{} · yt-dlp {v}", tr("Installed", "Instalado")).into());
            }
        });
    });
}

pub(crate) fn saved_video_opts() -> video::Opts {
    SETTINGS.with(|s| {
        s.borrow().as_ref().and_then(|(s, _)| s.borrow().get("video").and_then(|v| v.as_str()).map(video::Opts::decode)).unwrap_or_default()
    })
}

pub(crate) fn save_video_opts(o: &video::Opts) {
    SETTINGS.with(|s| {
        if let Some((s, dir)) = s.borrow().as_ref() {
            let mut s = s.borrow_mut();
            s["video"] = serde_json::json!(o.encode());
            save_settings(dir, &s);
        }
    });
}

/// Video page links from New download or the extension: each one gets the
/// video dialog, one after the other.
fn queue_videos(ui: &AppWindow, jobs: Vec<VideoJob>) {
    VIDEO_Q.with(|q| q.borrow_mut().extend(jobs));
    if VIDEO_CUR.with(|c| c.borrow().is_none()) {
        next_video(ui);
    }
}

fn next_video(ui: &AppWindow) {
    let Some(job) = VIDEO_Q.with(|q| q.borrow_mut().pop_front()) else {
        VIDEO_CUR.with(|c| *c.borrow_mut() = None);
        ui.set_show_video(false);
        return;
    };
    ui.set_vd_loading(true);
    ui.set_vd_always(false);
    ui.set_vd_error("".into());
    ui.set_vd_link(job.url.clone().into());
    VD_ENTRIES.with(|m| m.set_vec(vec![]));
    ui.set_vd_entries(VD_ENTRIES.with(|m| ModelRc::from(m.clone())));
    ui.set_show_video(true);
    let url = job.url.clone();
    VIDEO_CUR.with(|c| *c.borrow_mut() = Some((job, None)));
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let r = match video::probe_cached(&url) {
            // No video, and a web page: say so instead of saving the page.
            Err(e) if e == "no video" && is_web_page(&url) => Err(tr("No video found on this page.", "No se encontró ningún vídeo en esta página.")),
            r => r,
        };
        let _ = w.upgrade_in_event_loop(move |ui| video_probed(&ui, &url, r));
    });
}

/// Does the link answer with a web page (not a file)?
fn is_web_page(url: &str) -> bool {
    net::probe(url, "", "", "").is_ok_and(|r| {
        r.headers.lines().any(|l| {
            let l = l.to_ascii_lowercase();
            l.starts_with("content-type:") && (l.contains("text/html") || l.contains("xhtml"))
        })
    })
}

fn duration_text(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// yt-dlp answered for the link in the dialog.
fn video_probed(ui: &AppWindow, url: &str, r: Result<video::Probe, String>) {
    let Some(job) = VIDEO_CUR.with(|c| c.borrow().as_ref().filter(|(j, _)| j.url == url).map(|(j, _)| j.clone())) else { return };
    let p = match r {
        Ok(p) => p,
        Err(e) if e == "no video" || e == "empty playlist" => {
            // Not a video page: a normal download, as before.
            video_as_file(ui, &job);
            next_video(ui);
            return;
        }
        Err(e) => {
            ui.set_vd_loading(false);
            ui.set_vd_error(e.into());
            return;
        }
    };
    // Video or audio asked for, with a preset for it: no dialog, it starts now.
    // An audio-only page asked for as video takes the audio preset.
    let preset = job.audio.and_then(|a| video_preset(a || p.audio_only));
    if let Some(o) = preset.filter(|_| p.entries.is_empty()) {
        let dir = target_dir(&job.dir, if o.audio { "audio.mp3" } else { "video.mp4" }, job.sort);
        send_video(&p, &o, &dir, &[]);
        next_video(ui);
        return;
    }
    let o = saved_video_opts();
    let (quals, sizes, pick) = quality_lists(&p, &o);
    let info = video_info(&p);
    ui.set_vd_title(if p.title.is_empty() { p.url.clone() } else { p.title.clone() }.into());
    ui.set_vd_info(info.into());
    ui.set_vd_qualities(ModelRc::new(VecModel::from(quals.into_iter().map(SharedString::from).collect::<Vec<_>>())));
    ui.set_vd_sizes(ModelRc::new(VecModel::from(sizes.into_iter().map(SharedString::from).collect::<Vec<_>>())));
    ui.set_vd_quality(pick as i32);
    ui.set_vd_has_video(!p.audio_only);
    let audio = job.audio.unwrap_or(o.audio) || p.audio_only;
    ui.set_vd_kind(audio as i32);
    ui.set_vd_vfmt(if o.container == "mkv" { 1 } else { 0 });
    ui.set_vd_afmt(match o.container.as_str() { "mp3" => 1, "opus" => 2, _ => 0 });
    ui.set_vd_subs(o.subs);
    ui.set_vd_has_subs(!p.subs.is_empty() || !p.entries.is_empty());
    ui.set_vd_audio_size(if p.audio > 0 { format!("≈ {}", human(p.audio)) } else { String::new() }.into());
    let (vdir, adir) = (target_dir(&job.dir, "video.mp4", job.sort), target_dir(&job.dir, "audio.mp3", job.sort));
    ui.set_vd_video_dir(vdir.clone().into());
    ui.set_vd_audio_dir(adir.clone().into());
    ui.set_vd_dir(if audio { adir } else { vdir }.into());
    VD_ENTRIES.with(|m| m.set_vec(p.entries.iter().map(|(_, _, t, d)| VEntry { title: t.clone().into(), info: duration_text(*d).into(), on: true }).collect::<Vec<_>>()));
    ui.set_vd_picked(p.entries.len() as i32);
    ui.set_vd_loading(false);
    VIDEO_CUR.with(|c| {
        if let Some(cur) = c.borrow_mut().as_mut() {
            cur.1 = Some(p);
        }
    });
}

/// The qualities to offer for what yt-dlp found (labels, sizes, the one
/// picked by the saved options).
pub(crate) fn quality_lists(p: &video::Probe, o: &video::Opts) -> (Vec<String>, Vec<String>, usize) {
    let mut quals = vec![tr("Best", "La mejor")];
    let mut sizes = vec![if p.best > 0 { format!("≈ {}", human(p.best)) } else { String::new() }];
    let mut pick = 0;
    for (h, sz) in p.heights.iter().filter(|(h, _)| *h >= 144) {
        quals.push(format!("{h}p"));
        sizes.push(if *sz > 0 { format!("≈ {}", human(*sz)) } else { String::new() });
        if o.height == *h {
            pick = quals.len() - 1;
        }
    }
    // Long lists don't fit: the best and the usual heights.
    if quals.len() > 7 {
        let keep: Vec<usize> = (0..quals.len()).filter(|&i| i == 0 || ["2160p", "1440p", "1080p", "720p", "480p", "360p"].contains(&quals[i].as_str())).collect();
        let picked = quals[pick].clone();
        quals = keep.iter().map(|&i| quals[i].clone()).collect();
        sizes = keep.iter().map(|&i| sizes[i].clone()).collect();
        pick = quals.iter().position(|q| *q == picked).unwrap_or(0);
    }
    (quals, sizes, pick)
}

/// "YouTube  ·  3:12" (or the playlist's size).
pub(crate) fn video_info(p: &video::Probe) -> String {
    let mut info = vec![];
    // yt-dlp's extractor names: "YoutubeTab" → "YouTube".
    let site = p.site.trim_end_matches("Tab").trim_end_matches("Playlist");
    if !site.is_empty() && site != "Generic" {
        info.push(if site.eq_ignore_ascii_case("youtube") { "YouTube".to_string() } else { site.to_string() });
    }
    if p.entries.is_empty() {
        let d = duration_text(p.duration);
        if !d.is_empty() {
            info.push(d);
        }
    } else {
        info.push(format!("{} {}", p.entries.len(), tr("videos", "vídeos")));
    }
    info.join("  ·  ")
}

/// The link goes on as a normal download (not a video page, or the user
/// asked for the file).
fn video_as_file(ui: &AppWindow, job: &VideoJob) {
    APP_CTX.with(|a| {
        if let Some((_, tx)) = a.borrow().as_ref() {
            send_adds(tx, vec![job.url.clone()], &None, ui.get_default_conns().clamp(1, 16) as u32, &job.dir, job.sort, false, false);
        }
    });
}

/// Download pressed in the video dialog.
fn video_download(ui: &AppWindow) {
    let Some((_, Some(p))) = VIDEO_CUR.with(|c| c.borrow().clone()) else { return };
    let audio = ui.get_vd_kind() == 1;
    // The quality list skips some heights when long: find it by its label.
    let label = ui.get_vd_qualities().row_data(ui.get_vd_quality().max(0) as usize).map(|s| s.to_string()).unwrap_or_default();
    let height: u32 = label.trim_end_matches('p').parse().unwrap_or(0);
    let o = video::Opts {
        audio,
        height: if audio { saved_video_opts().height } else { height },
        container: if audio { ["m4a", "mp3", "opus"][ui.get_vd_afmt().clamp(0, 2) as usize] } else { ["mp4", "mkv"][ui.get_vd_vfmt().clamp(0, 1) as usize] }.to_string(),
        subs: ui.get_vd_subs(),
        name: String::new(),
    };
    save_video_opts(&o);
    // "Download like this from now on": it becomes the preset.
    if ui.get_vd_always() {
        save_video_preset(o.audio, &o.encode());
    }
    let dir = ui.get_vd_dir().trim().to_string();
    remember_dir(&dir);
    let on: Vec<bool> = VD_ENTRIES.with(|m| m.iter().map(|e| e.on).collect());
    send_video(&p, &o, &dir, &on);
    next_video(ui);
}

/// Adds the downloads for what yt-dlp found: the video, or the picked
/// videos of a playlist (`on`, one per entry).
pub(crate) fn send_video(p: &video::Probe, o: &video::Opts, dir: &str, on: &[bool]) {
    let height = o.height;
    let size = if o.audio { p.audio } else if height == 0 { p.best } else { p.heights.iter().find(|(h, _)| *h <= height).map(|x| x.1).unwrap_or(0) };
    let mut cmds = vec![];
    if p.entries.is_empty() {
        cmds.push(Cmd::AddVideo { url: p.url.clone(), id: p.id.clone(), title: p.title.clone(), dir: dir.to_string(), opts: o.encode(), total: size, paused: false });
    } else {
        for (i, (link, id, title, _)) in p.entries.iter().enumerate() {
            if on.get(i).copied().unwrap_or(true) {
                cmds.push(Cmd::AddVideo { url: link.clone(), id: id.clone(), title: title.clone(), dir: dir.to_string(), opts: o.encode(), total: 0, paused: false });
            }
        }
    }
    if !cmds.is_empty() {
        sound::play(sound::Sound::Ready);
    }
    APP_CTX.with(|a| {
        if let Some((_, tx)) = a.borrow().as_ref() {
            for c in cmds {
                let _ = tx.send(c);
            }
        }
    });
}

/// Settings → Browser: "Files smaller than" in bytes, 0 when off.
fn keep_small_bytes(s: &serde_json::Value) -> u64 {
    if !s.get("keep_small").and_then(|v| v.as_bool()).unwrap_or(false) {
        return 0;
    }
    s.get("keep_small_mb").and_then(|v| v.as_u64()).unwrap_or(5).clamp(1, 1000) << 20
}

// ---------- video presets (Settings → Video) ----------

/// The presets offered for video and for audio, after "Ask every time".
const VIDEO_PRESETS: [&str; 3] = ["a=0;h=0;c=mp4;s=0", "a=0;h=1080;c=mp4;s=0", "a=0;h=720;c=mp4;s=0"];
const AUDIO_PRESETS: [&str; 2] = ["a=1;h=0;c=mp3;s=0", "a=1;h=0;c=m4a;s=0"];

fn presets_for(audio: bool) -> &'static [&'static str] {
    if audio { &AUDIO_PRESETS } else { &VIDEO_PRESETS }
}

fn preset_key(audio: bool) -> &'static str {
    if audio { "audio_preset" } else { "video_preset" }
}

pub(crate) fn preset_text(o: &video::Opts) -> String {
    if o.audio {
        return o.container.to_uppercase();
    }
    let q = if o.height == 0 { tr("Best quality", "La mejor calidad") } else { format!("{}p", o.height) };
    let mut t = format!("{q} · {}", o.container.to_uppercase());
    if o.subs {
        t.push_str(&tr(" · subtitles", " · subtítulos"));
    }
    t
}

/// The saved preset for video or audio ("" = ask every time). 0.4.0 had
/// one for both: an audio one there counts for audio.
fn preset_saved(s: &serde_json::Value, audio: bool) -> String {
    let key = match s.get(preset_key(audio)) {
        Some(_) => preset_key(audio),
        None => "video_preset",
    };
    let p = s.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();
    if p.is_empty() || video::Opts::decode(&p).audio == audio { p } else { String::new() }
}

pub(crate) fn video_preset(audio: bool) -> Option<video::Opts> {
    let p = SETTINGS.with(|s| s.borrow().as_ref().map(|(s, _)| preset_saved(&s.borrow(), audio))).unwrap_or_default();
    Some(p).filter(|p| !p.is_empty()).map(|p| video::Opts::decode(&p))
}

pub(crate) fn save_video_preset(audio: bool, p: &str) {
    SETTINGS.with(|s| {
        if let Some((s, dir)) = s.borrow().as_ref() {
            let mut s = s.borrow_mut();
            s[preset_key(audio)] = serde_json::json!(p);
            save_settings(dir, &s);
        }
    });
}

/// Settings → Video's choices and the one picked. One saved from the
/// dialog that isn't in the list shows as a choice of its own.
fn preset_choices(cur: &str, audio: bool) -> (Vec<SharedString>, i32) {
    let list = presets_for(audio);
    let mut v: Vec<SharedString> = vec![tr("Ask every time", "Preguntar cada vez").into()];
    v.extend(list.iter().map(|p| SharedString::from(preset_text(&video::Opts::decode(p)))));
    if cur.is_empty() {
        return (v, 0);
    }
    let c = video::Opts::decode(cur).encode();
    if let Some(i) = list.iter().position(|p| video::Opts::decode(p).encode() == c) {
        return (v, i as i32 + 1);
    }
    v.push(format!("{} ({})", preset_text(&video::Opts::decode(cur)), tr("yours", "el tuyo")).into());
    (v, list.len() as i32 + 1)
}

/// Settings → Video's pick back to a preset (None: the user's own, kept).
fn preset_picked(pick: i32, audio: bool) -> Option<String> {
    let list = presets_for(audio);
    match pick.max(0) as usize {
        0 => Some(String::new()),
        i if i <= list.len() => Some(list[i - 1].to_string()),
        _ => None,
    }
}

/// A tab's title without the site's name and the unread count:
/// "(3) Song - YouTube" → "Song".
pub(crate) fn tab_title(t: &str) -> String {
    let mut t = t.trim();
    if t.starts_with('(') {
        if let Some(i) = t.find(") ") {
            if t[1..i].chars().all(|c| c.is_ascii_digit() || c == '+') {
                t = &t[i + 2..];
            }
        }
    }
    for sep in [" - YouTube", " | TikTok", " - Twitch", " / X", " | Instagram", " - Dailymotion", " on Vimeo", " | Facebook"] {
        if let Some(s) = t.strip_suffix(sep) {
            t = s;
        }
    }
    t.trim().to_string()
}


fn on_browser_add(add: browser::BrowserAdd) {
    APP_CTX.with(|a| {
        let a = a.borrow();
        let Some((w, tx)) = a.as_ref() else { return };
        let Some(ui) = w.upgrade() else { return };
        let name = if add.urls.len() == 1 { add.filename.clone() } else { String::new() };
        let dir = if add.dir.is_empty() { ui.get_default_dir().to_string() } else { add.dir.clone() };
        // "Download video with Ferry" in the extension: the video dialog.
        if add.video {
            let sort = SORT_FOLDERS.with(|c| c.get()) && ui.get_default_dir().as_str() == dir;
            // Ferry's extension: a small window asks video or audio (and
            // the quality, without a preset), like Add download does.
            if video::installed() {
                let conns = ui.get_default_conns().clamp(1, 16) as u32;
                for u in &add.urls {
                    let title = match video::cached(u) {
                        Some(p) if !p.title.is_empty() => p.title,
                        _ if !add.title.is_empty() => tab_title(&add.title),
                        _ => aria2::name_from_url(u),
                    };
                    popup::video_window(u.clone(), title, dir.clone(), add.audio, conns, tx.clone());
                }
                return;
            }
            let urls = add.urls.clone();
            show_window(&ui);
            if !video::installed() {
                ui.invoke_open_settings();
                ui.set_settings_tab(5);
                ui.set_show_settings(true);
                return;
            }
            queue_videos(&ui, urls.into_iter().map(|url| VideoJob { url, dir: dir.clone(), sort, audio: add.audio }).collect());
            return;
        }
        // Magnets and .torrent files: an "Add torrent" window each, with
        // where to save them and which of their files.
        let conns = ui.get_default_conns().clamp(1, 16) as u32;
        let (torrents, urls): (Vec<String>, Vec<String>) = add.urls.iter().cloned().partition(|u| torrent_like(u));
        for u in torrents {
            popup::torrent_window(u, dir.clone(), conns, tx.clone());
        }
        if urls.is_empty() {
            return;
        }
        let add = browser::BrowserAdd { urls, ..add };
        if add.show {
            // A second ferry.exe with links: same as typing them in the link bar.
            show_window(&ui);
            ui.invoke_add_download(add.urls.join("\n").into(), name.into(), ui.get_default_conns(), dir.into());
            return;
        }
        // From the browser: a small window to check the folder and the name.
        // A file that already exists is saved as "name.1.ext", no questions.
        let sort = SORT_FOLDERS.with(|c| c.get());
        if add.urls.len() == 1 {
            let name = if name.is_empty() { guess_name(&add.urls[0]) } else { name };
            popup::confirm(add.urls[0].clone(), name, dir, sort, add.size, conns, tx.clone());
        } else {
            // Several links at once: no window per file, they just go in the list.
            let sort = sort && ui.get_default_dir().as_str() == dir;
            send_adds(tx, add.urls, &None, conns, &dir, sort, false, false);
        }
    });
}

/// A torrent's info hash (40 hex digits, lowercase) from a magnet (hex or
/// base32) or a .torrent file.
fn info_hash_of(url: &str) -> Option<String> {
    let magnet = if torrent::is_file(url) {
        std::fs::read(torrent::path_of(url)).ok().and_then(|d| torrent::parse(&d))?.magnet
    } else {
        url.to_string()
    };
    let h = magnet.split(['?', '&']).find_map(|p| p.get(..12).filter(|x| x.eq_ignore_ascii_case("xt=urn:btih:")).map(|_| &p[12..]))?;
    if h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(h.to_ascii_lowercase());
    }
    if h.len() == 32 {
        // Base32 (RFC 4648), 5 bits a letter.
        let mut bits: u64 = 0;
        let mut n = 0;
        let mut out = String::new();
        for c in h.chars() {
            let v = match c.to_ascii_uppercase() {
                c @ 'A'..='Z' => c as u64 - 'A' as u64,
                c @ '2'..='7' => c as u64 - '2' as u64 + 26,
                _ => return None,
            };
            bits = (bits << 5) | v;
            n += 5;
            while n >= 8 {
                n -= 8;
                out.push_str(&format!("{:02x}", (bits >> n) & 0xff));
            }
        }
        return Some(out);
    }
    None
}

/// The download in the list for this torrent, if it's there and not ended.
pub(crate) fn torrent_in_list(url: &str) -> Option<String> {
    let h = info_hash_of(url)?;
    ST.with(|s| {
        s.borrow()
            .as_ref()?
            .items
            .iter()
            .find(|i| i.info_hash.eq_ignore_ascii_case(&h) && !matches!(i.status.as_str(), "complete" | "error" | "removed"))
            .map(|i| i.gid.clone())
    })
}

/// A magnet or a .torrent file on this computer: these get "Add torrent".
fn torrent_like(u: &str) -> bool {
    u.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("magnet:")) || torrent::is_file(u)
}

/// Native folder picker; returns `current` when cancelled.
pub(crate) fn pick_folder(current: SharedString) -> SharedString {
    let mut d = rfd::FileDialog::new().set_title("Ferry");
    if !current.is_empty() {
        d = d.set_directory(current.as_str());
    }
    match d.pick_folder() {
        Some(p) => p.to_string_lossy().to_string().into(),
        None => current,
    }
}

/// Focus a window that was just shown (Windows only lets the foreground
/// app do that; Ferry usually is not, so this asks winit).
fn bring_to_front(w: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    let _ = w.with_winit_window(|win| win.focus_window());
}

/// Hands a command to the aria2 thread (used by the popups).
fn send_cmd(cmd: Cmd) {
    APP_CTX.with(|a| {
        if let Some((_, tx)) = a.borrow().as_ref() {
            let _ = tx.send(cmd);
        }
    });
}

fn gid_for_url(url: &str) -> Option<String> {
    ST.with(|s| s.borrow().as_ref().and_then(|s| s.items.iter().find(|i| i.url == url).map(|i| i.gid.clone())))
}

/// Bring the main window up with this download selected and visible.
fn show_in_list(gid: &str) {
    APP_CTX.with(|a| {
        let Some(ui) = a.borrow().as_ref().and_then(|a| a.0.upgrade()) else { return };
        show_window(&ui);
        ui.set_filter(0);
        ui.set_category(-1);
        ui.set_search("".into());
        select_only(&[gid.to_string()]);
        refresh(&ui);
    });
}

fn item_url(gid: &str) -> Option<String> {
    ST.with(|s| s.borrow().as_ref().and_then(|s| s.items.iter().find(|i| i.gid == gid).map(|i| i.url.clone())))
}

/// Minimizes a popup (it has a taskbar button to bring it back; set again
/// here in case the native window was not ready when it opened).
pub fn minimize_popup<T: ComponentHandle>(c: &T) {
    #[cfg(windows)]
    {
        use slint::winit_030::WinitWindowAccessor;
        c.window().with_winit_window(|win| {
            use slint::winit_030::winit::platform::windows::{IconExtWindows, WindowExtWindows};
            use slint::winit_030::winit::window::Icon;
            if let Ok(icon) = Icon::from_resource(1, None) {
                win.set_taskbar_icon(Some(icon));
            }
            win.set_skip_taskbar(false);
        });
    }
    c.window().set_minimized(true);
}

/// Native rounded corners and shadow for a frameless window (Windows 11), the
/// taskbar icon and the native hit test. The native window only exists once
/// the event loop has made it, so this retries every 50 ms until it is there.
fn native_setup<T: ComponentHandle + 'static>(weak: slint::Weak<T>, popup: bool) {
    #[cfg(windows)]
    {
        fn attempt<T: ComponentHandle + 'static>(weak: slint::Weak<T>, popup: bool, n: u32) {
            let Some(c) = weak.upgrade() else { return };
            use slint::winit_030::WinitWindowAccessor;
            let done = c
                .window()
                .with_winit_window(|win| {
                    use slint::winit_030::winit::platform::windows::{CornerPreference, IconExtWindows, WindowExtWindows};
                    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
                    use slint::winit_030::winit::window::Icon;
                    win.set_undecorated_shadow(true);
                    win.set_corner_preference(CornerPreference::Round);
                    // Taskbar and Alt+Tab icon, from the icon built into the exe
                    // (resource 1). Browser windows get one too: each is its own
                    // window ("file.zip — Ferry"), so one that ended up behind
                    // another app can be brought back from the taskbar.
                    if let Ok(icon) = Icon::from_resource(1, None) {
                        win.set_taskbar_icon(Some(icon));
                    }
                    win.set_skip_taskbar(false);
                    if let Ok(h) = win.window_handle() {
                        if let RawWindowHandle::Win32(h) = h.as_raw() {
                            let kind = if popup { chrome::Kind::Popup } else { chrome::Kind::Main };
                            chrome::install(h.hwnd.get() as _, kind);
                        }
                    }
                })
                .is_some();
            if !done && n < 100 {
                slint::Timer::single_shot(std::time::Duration::from_millis(50), move || attempt(weak, popup, n + 1));
            }
        }
        attempt(weak, popup, 0);
    }
    #[cfg(not(windows))]
    let _ = (weak, popup);
}

// ---------- debrid ----------

/// Accounts from settings.json, one per service in priority order. Keys are
/// stored encrypted for this Windows user (DPAPI).
fn debrid_from_settings(s: &serde_json::Value) -> Vec<debrid::Account> {
    debrid::ALL
        .iter()
        .map(|&svc| {
            let e = s
                .get("debrid")
                .and_then(|d| d.as_array())
                .and_then(|a| a.iter().find(|x| x.get("svc").and_then(|v| v.as_str()) == Some(svc.id())));
            let key = e.and_then(|x| x.get("key")).and_then(|v| v.as_str()).map(net::unprotect).unwrap_or_default();
            let on = e.and_then(|x| x.get("on")).and_then(|v| v.as_bool()).unwrap_or(true);
            debrid::Account { svc, key, on }
        })
        .collect()
}

fn debrid_to_settings(v: &[debrid::Account]) -> serde_json::Value {
    serde_json::json!(v
        .iter()
        .map(|a| serde_json::json!({ "svc": a.svc.id(), "key": net::protect(a.key.trim()), "on": a.on }))
        .collect::<Vec<_>>())
}

fn debrid_row(a: &debrid::Account) -> DebridRow {
    DebridRow { name: a.svc.name().into(), key: a.key.clone().into(), on: a.on, status: SharedString::new(), state: 0 }
}

/// Asks the service about the account in the background and shows the answer
/// on its row, unless the key was changed again meanwhile.
fn debrid_check(rows: &Rc<VecModel<DebridRow>>, i: usize, svc: debrid::Svc, key: String) {
    let Some(mut r) = rows.row_data(i) else { return };
    if key.trim().is_empty() {
        r.status = SharedString::new();
        r.state = 0;
        rows.set_row_data(i, r);
        return;
    }
    r.status = tr("Checking…", "Comprobando…").into();
    r.state = 1;
    rows.set_row_data(i, r);
    let weak = Rc::downgrade(rows);
    let (txr, rxr) = std::sync::mpsc::channel::<Result<String, String>>();
    let k = key.clone();
    std::thread::spawn(move || {
        let _ = txr.send(debrid::check(svc, &k));
        let _ = slint::invoke_from_event_loop(|| DEBRID_POLL.with(|f| if let Some(f) = f.borrow().as_ref() { f() }));
    });
    DEBRID_WAIT.with(|w| {
        w.borrow_mut().push((i, key, rxr, weak));
    });
}

thread_local! {
    /// Account checks still running: (row, key, answer, rows).
    static DEBRID_WAIT: RefCell<Vec<(usize, String, std::sync::mpsc::Receiver<Result<String, String>>, std::rc::Weak<VecModel<DebridRow>>)>> = const { RefCell::new(Vec::new()) };
    static DEBRID_POLL: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

fn debrid_collect() {
    DEBRID_WAIT.with(|w| {
        w.borrow_mut().retain(|(i, key, rx, weak)| {
            let Ok(res) = rx.try_recv() else { return true };
            if let Some(rows) = weak.upgrade() {
                if let Some(mut r) = rows.row_data(*i) {
                    if r.key.as_str() == key.as_str() {
                        match res {
                            Ok(t) => {
                                r.status = t.into();
                                r.state = 2;
                            }
                            Err(e) => {
                                r.status = e.into();
                                r.state = 3;
                            }
                        }
                        rows.set_row_data(*i, r);
                    }
                }
            }
            false
        });
    });
}

fn on_browser_show() {
    APP_CTX.with(|a| {
        if let Some(ui) = a.borrow().as_ref().and_then(|a| a.0.upgrade()) {
            show_window(&ui);
        }
    });
}

// ---------- when downloads finish ----------

thread_local! {
    /// Something was downloading or queued at the last snapshot.
    static BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Completed downloads at the last snapshot, and whether one finished
    /// while the action was set (removing the last download is not finishing).
    static COMPLETED: std::cell::Cell<(usize, bool)> = const { std::cell::Cell::new((0, false)) };
    static POWER_TIMER: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
}

/// After each snapshot: everything just finished and a "when done" action is
/// set → a minute's countdown, then sleep or shut down.
fn check_done(ui: &AppWindow) {
    let busy = ST.with(|s| {
        s.borrow().as_ref().map(|s| s.items.iter().any(|i| state_of(i) <= 1 || i.error == "retry" || extracting(i))).unwrap_or(false)
    });
    let was = BUSY.with(|b| b.replace(busy));
    let done = ST.with(|s| s.borrow().as_ref().map(|s| s.items.iter().filter(|i| state_of(i) == 4).count()).unwrap_or(0));
    let (before, mut seen) = COMPLETED.with(|c| c.get());
    seen = power::get() != 0 && (seen || done > before);
    // A schedule pause is not "finished".
    let fire = was && !busy && seen && !schedule::closed_now();
    COMPLETED.with(|c| c.set((done, seen && !fire)));
    if fire {
        start_power(ui);
    }
}

fn stop_power(ui: &AppWindow) {
    POWER_TIMER.with(|t| t.borrow_mut().take());
    ui.set_show_power(false);
}

fn start_power(ui: &AppWindow) {
    let what = power::get();
    power::set(0);
    ui.set_set_when_done(0);
    ui.set_power_what(what);
    ui.set_power_left(60);
    #[cfg(windows)]
    show_window(ui);
    ui.set_show_power(true);
    let w = ui.as_weak();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(1), move || {
        let Some(ui) = w.upgrade() else { return };
        let left = ui.get_power_left() - 1;
        ui.set_power_left(left.max(0));
        if left <= 0 {
            stop_power(&ui);
            power::act(what);
        }
    });
    POWER_TIMER.with(|t| *t.borrow_mut() = Some(timer));
}

// ---------- torrent files ----------

thread_local! {
    static FILES: RefCell<(String, Vec<aria2::TFile>)> = const { RefCell::new((String::new(), Vec::new())) };
    static FILE_ROWS: Rc<VecModel<FileRow>> = Rc::new(VecModel::default());
    /// What each row of the file list is, the folder its paths are under,
    /// and the folders folded away.
    static FILE_VIEW: RefCell<Vec<FRow>> = const { RefCell::new(Vec::new()) };
    static FILE_DIR: RefCell<String> = const { RefCell::new(String::new()) };
    static FOLDED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// A row of the file list: a folder (its path, "Pack\\Disc 1") or a file
/// (its place in FILES).
#[derive(Clone)]
enum FRow {
    Folder(String, usize),
    File(usize, usize),
}

/// A file's path inside the torrent, with "\\" between folders.
fn rel_path(f: &aria2::TFile, dir: &str) -> String {
    let p = f.path.replace('/', "\\");
    let d = dir.replace('/', "\\");
    let p = p.strip_prefix(&d).map(|x| x.trim_start_matches('\\').to_string()).unwrap_or(p);
    p.trim_start_matches('\\').to_string()
}

#[derive(Default)]
struct Folder {
    key: String,
    folders: Vec<Folder>,
    files: Vec<usize>,
}

/// The folder tree of a file list, folders before files, each in the
/// torrent's own order.
fn file_tree(list: &[aria2::TFile], dir: &str) -> Folder {
    let mut root = Folder::default();
    for (i, f) in list.iter().enumerate() {
        let rel = rel_path(f, dir);
        let parts: Vec<&str> = rel.split('\\').filter(|p| !p.is_empty()).collect();
        let mut node = &mut root;
        for p in parts.iter().take(parts.len().saturating_sub(1)) {
            let key = if node.key.is_empty() { p.to_string() } else { format!("{}\\{p}", node.key) };
            let at = match node.folders.iter().position(|x| x.key == key) {
                Some(at) => at,
                None => {
                    node.folders.push(Folder { key, ..Default::default() });
                    node.folders.len() - 1
                }
            };
            node = &mut node.folders[at];
        }
        node.files.push(i);
    }
    root
}

fn flatten(node: &Folder, depth: usize, folded: &HashSet<String>, out: &mut Vec<FRow>) {
    for sub in &node.folders {
        out.push(FRow::Folder(sub.key.clone(), depth));
        if !folded.contains(&sub.key) {
            flatten(sub, depth + 1, folded, out);
        }
    }
    for i in &node.files {
        out.push(FRow::File(*i, depth));
    }
}

/// Is this file inside that folder (at any depth)?
fn under(f: &aria2::TFile, dir: &str, key: &str) -> bool {
    rel_path(f, dir).starts_with(&format!("{key}\\"))
}

thread_local! {
    /// Folders folded away in the file trees of torrent rows (row gid + folder).
    static DETAIL_FOLDED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// A torrent row's files as a folder tree with how each one is doing:
/// the tree's shape (to fold by index) and the rows to show.
fn tree_of(s: &UiState, gid: &str) -> Option<(Vec<FRow>, Vec<DetailFile>)> {
    let members = s.members.get(gid)?;
    let dir = s.items.iter().find(|i| i.gid == gid).map(|i| i.dir.clone()).unwrap_or_default();
    // In folder order, whatever order they finished in.
    let mut members: Vec<&Item> = members.iter().collect();
    members.sort_by_key(|i| i.path.to_lowercase());
    let list: Vec<aria2::TFile> = members
        .iter()
        .enumerate()
        .map(|(n, i)| {
            let path = if i.path.is_empty() { format!("{}\\{}", i.dir, i.name) } else { i.path.clone() };
            aria2::TFile { index: n + 1, path, size: i.total, selected: false }
        })
        .collect();
    let view = DETAIL_FOLDED.with(|f| {
        let f = f.borrow();
        let folded: HashSet<String> = f.iter().filter_map(|k| k.strip_prefix(&format!("{gid}|")).map(str::to_string)).collect();
        let mut v = vec![];
        flatten(&file_tree(&list, &dir), 0, &folded, &mut v);
        v
    });
    let rows: Vec<DetailFile> = view
        .iter()
        .map(|r| match r {
            FRow::Folder(key, depth) => {
                let inside: Vec<&Item> = (0..list.len()).filter(|n| under(&list[*n], &dir, key)).map(|n| members[n]).collect();
                let done = inside.iter().filter(|i| state_of(i) == 4).count();
                let total: u64 = inside.iter().map(|i| i.total).sum();
                let got: u64 = inside.iter().map(|i| if state_of(i) == 4 { i.total } else { i.done }).sum();
                let open = DETAIL_FOLDED.with(|f| !f.borrow().contains(&format!("{gid}|{key}")));
                DetailFile {
                    gid: SharedString::new(),
                    name: key.rsplit('\\').next().unwrap_or(key).into(),
                    info: format!("{done}/{}", inside.len()).into(),
                    state: if done == inside.len() { 4 } else if inside.iter().any(|i| state_of(i) == 0) { 0 } else { 1 },
                    folder: true,
                    open,
                    depth: *depth as i32,
                    progress: if total > 0 { got as f32 / total as f32 } else { 0.0 },
                }
            }
            FRow::File(n, depth) => {
                let i = members[*n];
                let st = state_of(i);
                let info = match st {
                    0 => format!("{}%", (progress_of(i) * 100.0).floor() as u32),
                    1 if i.error == "resolving" => tr("link…", "enlace…"),
                    1 => tr("queued", "en cola"),
                    2 => tr("paused", "en pausa"),
                    3 => tr("failed", "error"),
                    _ => human(i.total),
                };
                let rel = rel_path(&list[*n], &dir);
                DetailFile {
                    gid: i.gid.clone().into(),
                    name: rel.rsplit('\\').next().unwrap_or(&rel).into(),
                    info: info.into(),
                    state: st,
                    folder: false,
                    open: false,
                    depth: *depth as i32,
                    progress: progress_of(i),
                }
            }
        })
        .collect();
    Some((view, rows))
}

/// Puts rows in a model, in place when the count is the same.
fn fill<T: Clone + PartialEq + 'static>(m: &VecModel<T>, rows: Vec<T>) {
    if m.row_count() == rows.len() {
        for (n, r) in rows.into_iter().enumerate() {
            if m.row_data(n).as_ref() != Some(&r) {
                m.set_row_data(n, r);
            }
        }
    } else {
        m.set_vec(rows);
    }
}

thread_local! {
    /// Torrent rows opened in the list, with their tree's shape and rows.
    static ROW_TREES: RefCell<HashMap<String, (Vec<FRow>, Rc<VecModel<DetailFile>>)>> = RefCell::new(HashMap::new());
}

/// Opens or closes a torrent row's file tree in the list.
fn row_expand(gid: &str) {
    ROW_TREES.with(|t| {
        let mut t = t.borrow_mut();
        if t.remove(gid).is_none() {
            t.insert(gid.to_string(), (vec![], Rc::new(VecModel::default())));
        }
    });
}

/// Folds or unfolds a folder of a row's tree in the list.
fn row_fold(gid: &str, i: usize) {
    let key = ROW_TREES.with(|t| match t.borrow().get(gid).and_then(|(v, _)| v.get(i).cloned()) {
        Some(FRow::Folder(key, _)) => Some(key),
        _ => None,
    });
    if let Some(key) = key {
        let k = format!("{gid}|{key}");
        DETAIL_FOLDED.with(|f| {
            let mut f = f.borrow_mut();
            if !f.remove(&k) {
                f.insert(k);
            }
        });
    }
}

/// Fills the open torrent rows with their file trees.
fn open_trees(s: &UiState, rows: &mut [TaskData]) {
    ROW_TREES.with(|t| {
        let mut t = t.borrow_mut();
        t.retain(|g, _| s.members.contains_key(g));
        for r in rows.iter_mut() {
            let Some((view, model)) = t.get_mut(r.gid.as_str()) else { continue };
            let Some((v, rows)) = tree_of(s, r.gid.as_str()) else { continue };
            *view = v;
            fill(model, rows);
            r.open = true;
            r.files = ModelRc::from(model.clone());
        }
    });
}

/// Shows FILES as a folder tree in the file list.
fn render_files() {
    let dir = FILE_DIR.with(|d| d.borrow().clone());
    let (view, rows) = FILES.with(|f| FOLDED.with(|fo| tree_rows(&f.borrow().1, &dir, &fo.borrow())));
    FILE_VIEW.with(|v| *v.borrow_mut() = view);
    FILE_ROWS.with(|m| sync_rows(m, rows));
}

/// A file list as a folder tree (folded folders hidden): what each row is,
/// and the rows to show.
fn tree_rows(list: &[aria2::TFile], dir: &str, folded: &HashSet<String>) -> (Vec<FRow>, Vec<FileRow>) {
    let mut view = vec![];
    flatten(&file_tree(list, dir), 0, folded, &mut view);
    let rows = view
        .iter()
        .map(|r| match r {
            FRow::Folder(key, depth) => {
                let inside: Vec<&aria2::TFile> = list.iter().filter(|f| under(f, dir, key)).collect();
                let on = inside.iter().filter(|f| f.selected).count();
                FileRow {
                    name: key.rsplit('\\').next().unwrap_or(key).into(),
                    size: human(inside.iter().map(|f| f.size).sum()).into(),
                    on: on > 0 && on == inside.len(),
                    part: on > 0 && on < inside.len(),
                    folder: true,
                    open: !folded.contains(key),
                    depth: *depth as i32,
                }
            }
            FRow::File(i, depth) => {
                let f = &list[*i];
                let rel = rel_path(f, dir);
                FileRow {
                    name: rel.rsplit('\\').next().unwrap_or(&rel).into(),
                    size: human(f.size).into(),
                    on: f.selected,
                    part: false,
                    folder: false,
                    open: false,
                    depth: *depth as i32,
                }
            }
        })
        .collect();
    (view, rows)
}

/// Puts new rows in a list model, touching only the rows that changed.
fn sync_rows(m: &VecModel<FileRow>, rows: Vec<FileRow>) {
    if m.row_count() == rows.len() {
        for (n, r) in rows.into_iter().enumerate() {
            if m.row_data(n).as_ref() != Some(&r) {
                m.set_row_data(n, r);
            }
        }
    } else {
        m.set_vec(rows);
    }
}

/// Ticks or unticks row `i` of a tree (a folder: everything in it), or
/// every file when `i` is None.
fn tree_toggle(list: &mut [aria2::TFile], view: &[FRow], dir: &str, i: Option<usize>, on: Option<bool>) {
    match i.map(|i| view.get(i).cloned()) {
        Some(Some(FRow::File(n, _))) => {
            if let Some(t) = list.get_mut(n) {
                t.selected = on.unwrap_or(!t.selected);
            }
        }
        Some(Some(FRow::Folder(key, _))) => {
            let all = list.iter().filter(|t| under(t, dir, &key)).all(|t| t.selected);
            for t in list.iter_mut().filter(|t| under(t, dir, &key)) {
                t.selected = on.unwrap_or(!all);
            }
        }
        None => list.iter_mut().for_each(|t| t.selected = on.unwrap_or(!t.selected)),
        Some(None) => {}
    }
}

/// Folds or unfolds folder row `i` of a tree, or every folder.
fn tree_fold(list: &[aria2::TFile], view: &[FRow], dir: &str, folded: &mut HashSet<String>, i: Option<usize>, open: bool) {
    match i {
        Some(i) => {
            let Some(FRow::Folder(key, _)) = view.get(i).cloned() else { return };
            if !folded.remove(&key) {
                folded.insert(key);
            }
        }
        None => {
            fn walk(n: &Folder, out: &mut Vec<String>) {
                for s in &n.folders {
                    out.push(s.key.clone());
                    walk(s, out);
                }
            }
            let mut keys = vec![];
            walk(&file_tree(list, dir), &mut keys);
            folded.clear();
            if !open {
                folded.extend(keys);
            }
        }
    }
}

/// A new file list: everything unfolded, paths shown under `dir`.
fn show_files(list: Vec<aria2::TFile>, dir: &str) {
    FILE_DIR.with(|d| *d.borrow_mut() = dir.to_string());
    FOLDED.with(|f| f.borrow_mut().clear());
    FILES.with(|f| f.borrow_mut().1 = list);
    render_files();
}

fn has_folders() -> bool {
    FILE_VIEW.with(|v| v.borrow().iter().any(|r| matches!(r, FRow::Folder(..))))
}

fn open_files(ui: &AppWindow, gid: String, tx: Sender<Cmd>) {
    let (name, dir) = ST.with(|s| {
        s.borrow().as_ref().and_then(|s| s.items.iter().find(|i| i.gid == gid).map(|i| (i.name.clone(), i.dir.clone()))).unwrap_or_default()
    });
    FILE_ROWS.with(|m| {
        m.set_vec(vec![]);
        ui.set_files(ModelRc::from(m.clone()));
    });
    FILES.with(|f| *f.borrow_mut() = (gid.clone(), vec![]));
    ui.set_files_folders(false);
    ui.set_files_name(name.into());
    ui.set_files_loading(true);
    ui.set_show_files(true);
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let (stx, srx) = channel();
        let _ = tx.send(Cmd::Files(gid.clone(), stx));
        let list = srx.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or_default();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            if FILES.with(|f| f.borrow().0 != gid) {
                return;
            }
            show_files(list, &dir);
            ui.set_files_folders(has_folders());
            ui.set_files_loading(false);
        });
    });
}

/// Ticks or unticks row `i` (a folder: everything in it), or every file.
fn files_set(i: Option<usize>, on: Option<bool>) {
    let dir = FILE_DIR.with(|d| d.borrow().clone());
    FILE_VIEW.with(|v| FILES.with(|f| tree_toggle(&mut f.borrow_mut().1, &v.borrow(), &dir, i, on)));
    render_files();
}

/// Folds or unfolds folder row `i`, or every folder.
fn files_fold(i: Option<usize>, open: bool) {
    let dir = FILE_DIR.with(|d| d.borrow().clone());
    FILE_VIEW.with(|v| FILES.with(|f| FOLDED.with(|fo| tree_fold(&f.borrow().1, &v.borrow(), &dir, &mut fo.borrow_mut(), i, open))));
    render_files();
}

/// A .torrent waiting for its files to be picked before it is added.
struct PrePick {
    url: String,
    name: Option<String>,
    conns: u32,
    dir: String,
    sort: bool,
}

thread_local! {
    static PRE_PICK: RefCell<VecDeque<PrePick>> = const { RefCell::new(VecDeque::new()) };
    /// Magnets paused after their metadata, waiting for their files to be
    /// picked: (gid, name). The front one is in the dialog while PICKING is set.
    static MAGNET_PICK: RefCell<VecDeque<(String, String)>> = const { RefCell::new(VecDeque::new()) };
    static PICKING: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn app_tx() -> Option<Sender<Cmd>> {
    APP_CTX.with(|a| a.borrow().as_ref().map(|(_, tx)| (**tx).clone()))
}

/// Shows the file list of the next magnet waiting for its files, unless
/// another file list is open.
fn next_magnet_pick(ui: &AppWindow) {
    if ui.invoke_dialog_open() || PICKING.with(|p| p.borrow().is_some()) || PRE_PICK.with(|q| !q.borrow().is_empty()) {
        return;
    }
    let Some((gid, name)) = MAGNET_PICK.with(|q| q.borrow().front().cloned()) else { return };
    let Some(tx) = app_tx() else { return };
    PICKING.with(|p| *p.borrow_mut() = Some(gid.clone()));
    open_files(ui, gid, tx);
    if !name.is_empty() {
        ui.set_files_name(name.into());
    }
    ui.set_files_pre(true);
}

/// The magnet's file list was answered: start it with the picked files. On
/// Cancel (or a click outside) it stays paused in the list, where Choose
/// files… and Resume still work.
fn magnet_pick_done(ui: &AppWindow, start: bool) {
    let Some(gid) = PICKING.with(|p| p.borrow_mut().take()) else { return };
    MAGNET_PICK.with(|q| q.borrow_mut().retain(|(g, _)| *g != gid));
    let (idx, all) = FILES.with(|f| {
        let f = f.borrow();
        (f.1.iter().filter(|t| t.selected).map(|t| t.index).collect::<Vec<_>>(), f.1.iter().all(|t| t.selected))
    });
    if let Some(tx) = app_tx() {
        if start && !idx.is_empty() {
            let _ = tx.send(Cmd::StartPicked(gid, if all { vec![] } else { idx }));
        } else {
            let _ = tx.send(Cmd::SkipPick(gid));
        }
    }
    ui.set_files_pre(false);
    FILES.with(|f| f.borrow_mut().1.clear());
    let w = ui.as_weak();
    // Let the dialog close before the next one opens.
    slint::Timer::single_shot(std::time::Duration::from_millis(150), move || {
        if let Some(ui) = w.upgrade() {
            next_magnet_pick(&ui);
        }
    });
}

/// Shows the file list of the next .torrent waiting to be added.
fn next_pre_pick(ui: &AppWindow) {
    let Some(url) = PRE_PICK.with(|q| q.borrow().front().map(|p| p.url.clone())) else { return };
    let path = torrent::path_of(&url);
    let t = std::fs::read(&path).ok().and_then(|d| torrent::parse(&d));
    let Some(t) = t else {
        // Unreadable: add it as it is and let aria2 say what's wrong.
        files_pre_done(ui, true);
        return;
    };
    // Several files sit in the torrent's own folder, as they will on disk.
    let root = if t.files.len() > 1 && !t.name.is_empty() { format!("{}\\", t.name) } else { String::new() };
    let list: Vec<aria2::TFile> = t
        .files
        .iter()
        .enumerate()
        .map(|(i, (p, size))| aria2::TFile { index: i + 1, path: format!("{root}{p}"), size: *size, selected: true })
        .collect();
    FILE_ROWS.with(|m| ui.set_files(ModelRc::from(m.clone())));
    FILES.with(|f| f.borrow_mut().0 = String::new());
    show_files(list, "");
    ui.set_files_folders(has_folders());
    ui.set_files_name(t.name.into());
    ui.set_files_loading(false);
    ui.set_files_pre(true);
    ui.set_show_files(true);
}

/// The file list of a waiting .torrent was answered: add it (with the
/// picked files) or skip it, then go on with the next one.
fn files_pre_done(ui: &AppWindow, add: bool) {
    let Some(p) = PRE_PICK.with(|q| q.borrow_mut().pop_front()) else { return };
    if add {
        let picked: Vec<(usize, (String, u64))> = FILES.with(|f| f.borrow().1.iter().filter(|t| t.selected).map(|t| (t.index, (t.path.clone(), t.size))).collect());
        let all = FILES.with(|f| f.borrow().1.iter().all(|t| t.selected));
        if picked.is_empty() {
            // Nothing picked is the same as skipping it.
        } else {
            if !all {
                torrent::set_selection(&torrent::path_of(&p.url), picked.iter().map(|x| x.0).collect(), picked.into_iter().map(|x| x.1).collect());
            }
            APP_CTX.with(|a| {
                if let Some((_, tx)) = a.borrow().as_ref() {
                    send_adds(tx, vec![p.url.clone()], &p.name, p.conns, &p.dir, p.sort, false, false);
                }
            });
        }
    }
    ui.set_files_pre(false);
    FILES.with(|f| f.borrow_mut().1.clear());
    if PRE_PICK.with(|q| !q.borrow().is_empty()) {
        let w = ui.as_weak();
        // Let the dialog close before the next one opens.
        slint::Timer::single_shot(std::time::Duration::from_millis(150), move || {
            if let Some(ui) = w.upgrade() {
                next_pre_pick(&ui);
            }
        });
    } else {
        let w = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(150), move || {
            if let Some(ui) = w.upgrade() {
                next_magnet_pick(&ui);
            }
        });
    }
}

// ---------- SHA-256 ----------

thread_local! {
    /// Stops the running hash when the dialog closes.
    static HASH_STOP: RefCell<Option<std::sync::Arc<AtomicBool>>> = const { RefCell::new(None) };
    /// The file being checked and the algorithm of the hash shown.
    static HASH_FILE: RefCell<(String, Option<checksum::Alg>)> = const { RefCell::new((String::new(), None)) };
}

fn hash_compare(ui: &AppWindow) {
    let want = checksum::clean(&ui.get_hash_expected());
    // A pasted MD5 or SHA-1: work that one out instead.
    if let Some(alg) = checksum::Alg::from_len(want.len()) {
        if HASH_FILE.with(|h| h.borrow().1) != Some(alg) {
            start_hash(ui, alg);
            return;
        }
    }
    let have = ui.get_hash_value().to_string();
    ui.set_hash_result(if want.is_empty() || have.is_empty() { 0 } else if want == have { 1 } else { 2 });
}

fn open_hash(ui: &AppWindow, gid: &str) {
    let Some((path, _)) = item_path(gid) else { return };
    if path.is_empty() || !Path::new(&path).is_file() {
        return;
    }
    let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    HASH_FILE.with(|h| *h.borrow_mut() = (path, None));
    ui.set_hash_name(name.into());
    ui.set_hash_expected("".into());
    ui.set_show_hash(true);
    start_hash(ui, checksum::Alg::Sha256);
}

fn start_hash(ui: &AppWindow, alg: checksum::Alg) {
    let path = HASH_FILE.with(|h| {
        let mut h = h.borrow_mut();
        h.1 = Some(alg);
        h.0.clone()
    });
    if let Some(old) = HASH_STOP.with(|h| h.borrow_mut().take()) {
        old.store(true, Ordering::Relaxed);
    }
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    HASH_STOP.with(|h| *h.borrow_mut() = Some(stop.clone()));
    ui.set_hash_alg(alg.label().into());
    ui.set_hash_value("".into());
    ui.set_hash_progress(0.0);
    ui.set_hash_result(0);
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let w2 = w.clone();
        let stop2 = stop.clone();
        let r = checksum::hash_file(Path::new(&path), alg, move |f| {
            let w = w2.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.set_hash_progress(f);
                }
            });
            !stop2.load(Ordering::Relaxed)
        });
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            match r {
                Ok(h) => ui.set_hash_value(h.into()),
                Err(e) => ui.set_hash_value(e.into()),
            }
            hash_compare(&ui);
        });
    });
}

fn main() {
    // Started by the browser as its native messaging host (see host.rs).
    if host::is_host_launch() {
        host::run();
        return;
    }
    // `ferry.exe --register`: only point the browsers at this ferry.exe.
    if std::env::args().any(|a| a == "--register") {
        host::register();
        return;
    }
    // Only one Ferry: a second one hands its links to the first and leaves.
    if browser::another_instance() {
        let (urls, dir) = cli_links();
        browser::forward(urls, dir);
        return;
    }
    let download_dir = std::env::var("USERPROFILE").map(|h| format!("{h}\\Downloads")).unwrap_or_else(|_| ".".into());
    let appdata = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    let data_dir = appdata.join(APP);
    // Carry over the data from the old "Nimbo" name.
    let old_dir = appdata.join("Nimbo");
    if !data_dir.exists() && old_dir.is_dir() {
        let _ = std::fs::rename(&old_dir, &data_dir);
    }

    let settings = load_settings(&data_dir);
    debrid::set_accounts(debrid_from_settings(&settings));
    {
        let s = &settings;
        browser::set_keep(keep_small_bytes(s), s.get("keep_sites").and_then(|v| v.as_str()).unwrap_or(""));
        debrid::set_rules(
            s.get("debrid_torrents").and_then(|v| v.as_bool()).unwrap_or(true),
            s.get("debrid_skip").and_then(|v| v.as_str()).unwrap_or(""),
        );
        debrid::set_limits(
            s.get("debrid_conns").and_then(|v| v.as_u64()).unwrap_or(8) as u32,
            s.get("debrid_at_once").and_then(|v| v.as_u64()).unwrap_or(4) as u32,
        );
    }
    let lang = settings.get("lang").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
    apply_language(lang);
    theme::set_mode(settings.get("theme").and_then(|v| v.as_i64()).unwrap_or(0) as i32);
    let scale = system_scale();
    let ui = AppWindow::new().expect("window");
    // Again now that Slint is running: picked before, its own texts stayed in
    // Windows' language (only Ferry's messages followed the setting).
    apply_language(lang);
    ui.global::<Theme>().set_light(theme::is_light());
    {
        // Picked in Settings: shown at once (saved with the rest on OK).
        let w = ui.as_weak();
        ui.on_theme_picked(move |m| {
            theme::set_mode(m);
            if let Some(ui) = w.upgrade() {
                retheme(&ui);
            }
        });
    }
    {
        // "System": follow Windows when its light/dark setting changes.
        let w = ui.as_weak();
        let t = slint::Timer::default();
        t.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(3), move || {
            if theme::mode() == 0 && theme::refresh() {
                if let Some(ui) = w.upgrade() {
                    retheme(&ui);
                }
            }
        });
        std::mem::forget(t);
    }
    initial_size(&ui, scale);
    let start_dir = settings
        .get("last_dir")
        .and_then(|d| d.as_str())
        .filter(|d| Path::new(d).is_dir())
        .map(str::to_string)
        .unwrap_or_else(|| download_dir.clone());
    let conns = settings.get("conns").and_then(|v| v.as_i64()).unwrap_or(16).clamp(1, 16) as i32;
    let parallel = settings.get("parallel").and_then(|v| v.as_i64()).unwrap_or(5).clamp(1, 10) as i32;
    ui.set_default_dir(start_dir.into());
    ui.set_default_conns(conns);
    let settings = Rc::new(RefCell::new(settings));
    let cfg_dir = data_dir.clone();
    // Close button: 0 ask the first time, 1 hide to the tray, 2 quit.
    // (Older versions saved "tray": true / false.)
    let close_mode = {
        let s = settings.borrow();
        let m = match (s.get("close").and_then(|v| v.as_i64()), s.get("tray").and_then(|v| v.as_bool())) {
            (Some(m), _) => m as i32,
            (None, Some(true)) => 1,
            (None, Some(false)) => 2,
            (None, None) => 0,
        };
        Rc::new(std::cell::Cell::new(m.clamp(0, 2)))
    };
    sound::set_enabled(settings.borrow().get("sounds").and_then(|v| v.as_bool()).unwrap_or(true));
    notify::set_enabled(settings.borrow().get("notify").and_then(|v| v.as_bool()).unwrap_or(true));
    AUTO_UPDATE.store(settings.borrow().get("auto_update").and_then(|v| v.as_bool()).unwrap_or(true), Ordering::Relaxed);
    {
        let s = settings.borrow();
        let t = |k: &str, d: u32| s.get(k).and_then(|v| v.as_str()).and_then(schedule::parse).unwrap_or(d);
        let days = s.get("sched_days").and_then(|v| v.as_u64()).unwrap_or(schedule::ALL_DAYS as u64) as u32;
        schedule::set(s.get("sched_on").and_then(|v| v.as_bool()).unwrap_or(false), t("sched_from", 60), t("sched_to", 420), days);
        let dirs: Vec<SharedString> = s
            .get("recent_dirs")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|d| d.as_str()).map(SharedString::from).collect())
            .unwrap_or_default();
        RECENT_DIRS.with(|m| m.set_vec(dirs));
        ui.set_sort_col(s.get("sort_col").and_then(|v| v.as_i64()).unwrap_or(0).clamp(0, 5) as i32);
        ui.set_sort_desc(s.get("sort_desc").and_then(|v| v.as_bool()).unwrap_or(false));
        aria2::set_retries(s.get("retries").and_then(|v| v.as_u64()).unwrap_or(3) as u32);
        extract::set(
            s.get("extract").and_then(|v| v.as_bool()).unwrap_or(true),
            s.get("extract_delete").and_then(|v| v.as_bool()).unwrap_or(false),
        );
        extract::set_passwords(archive_passwords(&s));
        extract::set_light(s.get("extract_mode").and_then(|v| v.as_str()) != Some("fast"));
        aria2::set_torrent(torrent_opts(&s));
    }
    // "0.1.7+1" (Cargo has no fourth number) shows as 0.1.7.1.
    ui.set_app_version(env!("CARGO_PKG_VERSION").replace('+', ".").into());
    {
        let w = ui.as_weak();
        std::thread::spawn(move || {
            let v = engine::binary().and_then(|b| engine::version_of(&b));
            let _ = slint::invoke_from_event_loop(move || {
                if let (Some(ui), Some(v)) = (w.upgrade(), v) {
                    ui.set_eng_version(v.into());
                }
            });
        });
    }
    let sort_folders = Rc::new(std::cell::Cell::new(settings.borrow().get("sort").and_then(|v| v.as_bool()).unwrap_or(true)));
    SORT_FOLDERS.with(|c| c.set(sort_folders.get()));

    ui.set_show_details(settings.borrow().get("details").and_then(|v| v.as_bool()).unwrap_or(true));
    ui.set_cats_open(settings.borrow().get("cats_open").and_then(|v| v.as_bool()).unwrap_or(false));
    let model = Rc::new(VecModel::<TaskData>::default());
    let kinds = Rc::new(VecModel::<KindCount>::default());
    let recents = Rc::new(VecModel::<Recent>::default());
    ui.set_rows(ModelRc::from(model.clone()));
    ui.set_kinds(ModelRc::from(kinds.clone()));
    ui.set_recents(ModelRc::from(recents.clone()));
    ST.with(|s| {
        *s.borrow_mut() = Some(UiState {
            items: vec![],
            selected: HashSet::new(),
            anchor: None,
            visible: vec![],
            model,
            kinds,
            recents,
            disk: None,
            speeds: VecDeque::new(),
            item_speeds: HashMap::new(),
            members: HashMap::new(),
        })
    });
    push_speed(&ui, 0, 0);
    refresh(&ui);

    // Engine thread
    let (tx, rx) = channel::<Cmd>();
    if let Some(b) = engine::binary() {
        engine::clean_up(&b);
    }
    let worker = match aria2::find_binary() {
        Some(bin) => {
            let weak = ui.as_weak();
            let me = tx.clone();
            Some(std::thread::spawn(move || {
                aria2::run_worker(bin, data_dir, download_dir, rx, me, move |snap: Snapshot| {
                    let weak = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = weak.upgrade() else { return };
                        if let Some(e) = snap.error {
                            ui.set_footer_text(e.into());
                            return;
                        }
                        ui.set_down_speed(format!("{}/s", human(snap.down)).into());
                        browser::ACTIVE.store(snap.items.iter().filter(|i| i.status == "active").count() as u32, Ordering::Relaxed);
                        browser::SPEED.store(snap.down, Ordering::Relaxed);
                        let pick = snap.pick;
                        ST.with(|s| {
                            if let Some(s) = s.borrow_mut().as_mut() {
                                s.items = snap.items;
                                s.members = snap.members;
                            }
                        });
                        // Those an "Add torrent" window is waiting for go there.
                        let pick = match app_tx() {
                            Some(tx) if !pick.is_empty() => ST.with(|s| popup::take_picks(pick, s.borrow().as_ref().map(|s| &s.items[..]).unwrap_or(&[]), &tx)),
                            _ => pick,
                        };
                        if !pick.is_empty() {
                            // A magnet's metadata arrived: ask which files.
                            MAGNET_PICK.with(|q| q.borrow_mut().extend(pick));
                            show_window(&ui);
                            next_magnet_pick(&ui);
                        }
                        push_speed(&ui, snap.down, snap.up);
                        refresh(&ui);
                        // Questions that waited for another window to close.
                        next_magnet_pick(&ui);
                        next_password(&ui);
                        check_done(&ui);
                        // Nobody is looking: poll less often.
                        aria2::SLOW.store(!ui.window().is_visible() && !popup::any_open(), Ordering::Relaxed);
                    });
                });
            }))
        }
        None => {
            ui.set_footer_text(
                tr(
                    "aria2 was not found. Put aria2c.exe next to Ferry or set FERRY_ARIA2.",
                    "No se encontró aria2. Pon aria2c.exe junto a Ferry o define FERRY_ARIA2.",
                )
                .into(),
            );
            None
        }
    };
    let _ = tx.send(Cmd::SetParallel(parallel as u32));
    {
        let s = settings.borrow();
        let p = if s.get("sys_proxy").and_then(|v| v.as_bool()).unwrap_or(false) {
            autostart::system_proxy().unwrap_or_default()
        } else {
            s.get("proxy").and_then(|v| v.as_str()).unwrap_or("").to_string()
        };
        if !p.is_empty() {
            let _ = tx.send(Cmd::SetProxy(p));
        }
    }
    ui.set_recent_dirs(recent_dirs_model());
    SETTINGS.with(|s| *s.borrow_mut() = Some((settings.clone(), cfg_dir.clone())));
    // Command line: ferry.exe [--dir=FOLDER] URL...
    {
        let (urls, dir) = cli_links();
        let dir = dir.unwrap_or_else(|| ui.get_default_dir().to_string());
        if !urls.is_empty() {
            // Same path as the "New download" dialog (including the duplicate check),
            // a moment after start so the list from aria2 has loaded.
            let w = ui.as_weak();
            slint::Timer::single_shot(std::time::Duration::from_millis(1200), move || {
                let Some(ui) = w.upgrade() else { return };
                // A magnet or .torrent opened with Ferry: "Add torrent".
                let (torrents, urls): (Vec<String>, Vec<String>) = urls.into_iter().partition(|u| torrent_like(u));
                if let Some(tx) = APP_CTX.with(|a| a.borrow().as_ref().map(|(_, tx)| tx.clone())) {
                    for u in torrents {
                        popup::torrent_window(u, dir.clone(), conns.clamp(1, 16) as u32, tx.clone());
                    }
                }
                if !urls.is_empty() {
                    ui.invoke_add_download(urls.join("\n").into(), "".into(), conns, dir.into());
                }
            });
        }
    }
    let tx: Rc<Sender<Cmd>> = Rc::new(tx);

    // ----- archive passwords -----
    {
        ui.set_set_passwords(PW_LIST.with(|m| ModelRc::from(m.clone())));
        ui.on_set_pw_add(|p: SharedString| {
            let p = p.to_string();
            if !p.is_empty() && !PW_LIST.with(|m| m.iter().any(|x| x.as_str() == p)) {
                PW_LIST.with(|m| m.push(p.into()));
            }
        });
        ui.on_set_pw_remove(|i: i32| {
            PW_LIST.with(|m| {
                if (i as usize) < m.row_count() {
                    m.remove(i as usize);
                }
            });
        });
        let tx = tx.clone();
        let settings = settings.clone();
        let cfg_dir = cfg_dir.clone();
        let w = ui.as_weak();
        ui.on_pw_apply(move |p: SharedString, remember: bool| {
            let p = p.to_string();
            if w.upgrade().is_some_and(|ui| ui.get_pw_link()) {
                let gid = PW_GID.with(|g| g.borrow().clone());
                let _ = tx.send(Cmd::LinkPassword(gid, p));
                return;
            }
            if remember {
                let mut s = settings.borrow_mut();
                let mut list = archive_passwords(&s);
                if !list.contains(&p) {
                    list.push(p.clone());
                    s["zip_passwords"] = serde_json::json!(list.iter().map(|x| net::protect(x)).collect::<Vec<_>>());
                    save_settings(&cfg_dir, &s);
                    extract::set_passwords(list);
                }
            }
            let gid = PW_GID.with(|g| g.borrow().clone());
            if !gid.is_empty() {
                let _ = tx.send(Cmd::Extract(gid, Some(p)));
            }
        });
    }

    // ----- speed limit -----
    {
        let w = ui.as_weak();
        let tx2 = tx.clone();
        let settings2 = settings.clone();
        let cfg_dir2 = cfg_dir.clone();
        let set: Rc<dyn Fn(u64)> = Rc::new(move |bytes: u64| {
            GLOBAL_LIMIT.store(bytes, Ordering::Relaxed);
            let _ = tx2.send(Cmd::SetLimit(bytes));
            #[cfg(windows)]
            tray::set_limit(bytes);
            if let Some(ui) = w.upgrade() {
                ui.set_limit_text(if bytes == 0 { String::new() } else { limit_text(bytes) }.into());
            }
            let mut s = settings2.borrow_mut();
            s["limit"] = serde_json::json!(bytes);
            save_settings(&cfg_dir2, &s);
        });
        SET_LIMIT.with(|s| *s.borrow_mut() = Some(set));
        let start = settings.borrow().get("limit").and_then(|v| v.as_u64()).unwrap_or(0);
        if start > 0 {
            set_global_limit(start);
        }
        let w = ui.as_weak();
        ui.on_open_global_limit(move || open_limit(&w.unwrap(), None));
        let tx = tx.clone();
        let w = ui.as_weak();
        ui.on_limit_apply(move |v: SharedString| {
            let ui = w.unwrap();
            let Some(bytes) = parse_limit(&v) else { return };
            ui.set_show_limit(false);
            match LIMIT_FOR.with(|l| l.borrow_mut().take()) {
                None => set_global_limit(bytes),
                Some(g) => {
                    let _ = tx.send(Cmd::LimitItems(g, bytes));
                }
            }
        });
    }

    // ----- window chrome (frameless window) -----
    {
        let w = ui.as_weak();
        ui.on_start_drag(move || {
            let ui = w.unwrap();
            with_winit(&ui, |win| {
                let _ = win.drag_window();
            });
            release_pointer(&ui);
        });
    }
    {
        let w = ui.as_weak();
        ui.on_toggle_max(move || {
            let ui = w.unwrap();
            let m = !ui.window().is_maximized();
            ui.window().set_maximized(m);
            ui.set_win_max(m);
        });
    }
    {
        let w = ui.as_weak();
        ui.on_minimize(move || w.unwrap().window().set_minimized(true));
    }
    {
        let w = ui.as_weak();
        let close_mode = close_mode.clone();
        ui.on_close_window(move || {
            let tray_up = {
                #[cfg(windows)]
                {
                    TRAY.with(|t| t.borrow().is_some())
                }
                #[cfg(not(windows))]
                {
                    false
                }
            };
            match close_mode.get() {
                0 if tray_up => w.unwrap().set_show_close(true),
                1 if tray_up => {
                    let _ = w.unwrap().hide();
                }
                _ => {
                    let _ = slint::quit_event_loop();
                }
            }
        });
    }
    {
        let w = ui.as_weak();
        let close_mode = close_mode.clone();
        let settings = settings.clone();
        let cfg_dir = cfg_dir.clone();
        ui.on_close_picked(move |quit, remember| {
            if remember {
                close_mode.set(if quit { 2 } else { 1 });
                let mut s = settings.borrow_mut();
                s["close"] = serde_json::json!(close_mode.get());
                if let Some(o) = s.as_object_mut() {
                    o.remove("tray");
                }
                save_settings(&cfg_dir, &s);
            }
            if quit {
                let _ = slint::quit_event_loop();
            } else {
                let _ = w.unwrap().hide();
            }
        });
    }
    // Keep an extension folder written by an older Ferry up to date, and
    // remove the installers earlier updates left in %TEMP% (one still
    // running can't be deleted and is left for next time).
    {
        let dir = cfg_dir.clone();
        std::thread::spawn(move || {
            extension::refresh(&dir);
            if let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) {
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().to_string();
                    if n.starts_with("Ferry-Setup-") && n.ends_with(".exe") {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        });
    }
    // Settings → Browser: write the extension, copy its folder, open the browser.
    {
        let w = ui.as_weak();
        let dir = cfg_dir.clone();
        // The installed browsers, three per row, then "Other …" for the rest.
        // (The last row is padded with empty slots, id -9, so columns line up.)
        let btns: Vec<ExtBrowser> = extension::installed().into_iter().map(|i| ExtBrowser { name: extension::ALL[i].name.into(), id: i as i32 }).collect();
        let rows: Vec<ExtRow> = btns
            .chunks(3)
            .map(|c| {
                let mut v = c.to_vec();
                v.resize(3, ExtBrowser { name: SharedString::new(), id: -9 });
                ExtRow { items: Rc::new(VecModel::from(v)).into() }
            })
            .collect();
        ui.set_ext_rows(Rc::new(VecModel::from(rows)).into());
        ui.on_ext_install(move |b| {
            let ui = w.unwrap();
            let known = usize::try_from(b).ok().and_then(|i| extension::ALL.get(i));
            let ff = known.map(|k| k.firefox).unwrap_or(b == -3);
            match extension::unpack(&dir, ff) {
                Ok(path) => {
                    // Firefox loads manifest.json (pasted in the file box);
                    // Chromium the folder.
                    let shown = if ff { path.join("manifest.json") } else { path.clone() };
                    let shown = shown.to_string_lossy().to_string();
                    // Ferry doesn't open the browser (Chromium ones block their
                    // internal pages from outside); the first thing to paste,
                    // the extensions page, gets copied and the guide shows the rest.
                    let page = match (ff, known) {
                        (true, _) => "about:debugging#/runtime/this-firefox".to_string(),
                        (false, k) => k.map(extension::page).unwrap_or("chrome://extensions").to_string(),
                    };
                    if !ff {
                        if let Ok(mut c) = arboard::Clipboard::new() {
                            let _ = c.set_text(if page.is_empty() { shown.clone() } else { page.clone() });
                        }
                    }
                    ui.set_ext_page(page.into());
                    ui.set_ext_path(shown.into());
                    EXT_DIR.with(|d| *d.borrow_mut() = path.to_string_lossy().to_string());
                    ui.set_ext_browser(b);
                    ui.set_ext_ff(ff);
                    ui.set_ext_opened(false);
                    // Firefox: the guide's button opens Ferry's page on
                    // addons.mozilla.org (see on_ext_open_store); the signed
                    // file from the release stays as a fallback.
                    if ff {
                        ui.set_ext_page(extension::AMO.into());
                        ui.set_ext_xpi(4);
                    }
                }
                Err(e) => {
                    ui.set_ext_browser(-1);
                    ui.set_ext_status(e.into());
                }
            }
        });
    }
    // Firefox: Ferry's page on addons.mozilla.org, in the browser picked
    // (a fork Ferry doesn't know: the default browser). From there the
    // browser keeps the extension up to date.
    {
        let w = ui.as_weak();
        ui.on_ext_open_store(move || {
            let ui = w.unwrap();
            match usize::try_from(ui.get_ext_browser()).ok().and_then(|i| extension::ALL.get(i)).and_then(extension::exe) {
                Some(exe) => {
                    let _ = std::process::Command::new(exe).arg(extension::AMO).spawn();
                }
                None => open_in_explorer(format!("\"{}\"", extension::AMO)),
            }
            ui.set_ext_opened(true);
        });
    }
    // Firefox, from a file instead of the store: the extension Mozilla
    // signed, from this version's release; the temporary guide if it can't.
    {
        let w = ui.as_weak();
        let dir = cfg_dir.clone();
        ui.on_ext_xpi_file(move || {
            let ui = w.unwrap();
            let exe = usize::try_from(ui.get_ext_browser()).ok().and_then(|i| extension::ALL.get(i)).and_then(extension::exe);
            ui.set_ext_page("about:debugging#/runtime/this-firefox".into());
            ui.set_ext_opened(false);
            ui.set_ext_xpi(1);
            let dir = dir.clone();
            let w = ui.as_weak();
            std::thread::spawn(move || {
                let got = extension::signed_xpi(&dir);
                if let Ok(x) = &got {
                    if let Some(exe) = &exe {
                        let _ = std::process::Command::new(exe).arg(x).spawn();
                    }
                }
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = w.upgrade() else { return };
                    if !ui.get_ext_ff() || ui.get_ext_xpi() != 1 {
                        return;
                    }
                    match got {
                        Ok(x) => {
                            EXT_DIR.with(|d| *d.borrow_mut() = x.to_string_lossy().to_string());
                            ui.set_ext_opened(exe.is_some());
                            ui.set_ext_xpi(2);
                        }
                        Err(e) => {
                            eprintln!("signed Firefox extension: {e}");
                            if let Ok(mut c) = arboard::Clipboard::new() {
                                let _ = c.set_text("about:debugging#/runtime/this-firefox");
                            }
                            ui.set_ext_xpi(3);
                        }
                    }
                });
            });
        });
    }
    {
        let w = ui.as_weak();
        ui.on_ext_copy_page(move || {
            let page = w.unwrap().get_ext_page().to_string();
            if let Ok(mut c) = arboard::Clipboard::new() {
                let _ = c.set_text(page);
            }
        });
    }
    {
        let w = ui.as_weak();
        ui.on_ext_copy(move || {
            let p = w.unwrap().get_ext_path().to_string();
            if let Ok(mut c) = arboard::Clipboard::new() {
                let _ = c.set_text(p);
            }
        });
    }
    {
        let w = ui.as_weak();
        ui.on_ext_folder(move || {
            let ui = w.unwrap();
            let p = EXT_DIR.with(|d| d.borrow().clone());
            if p.is_empty() {
                return;
            }
            if ui.get_ext_ff() && ui.get_ext_xpi() == 2 {
                open_in_explorer(format!("/select,\"{p}\""));
            } else if ui.get_ext_ff() {
                open_in_explorer(format!("/select,\"{}\"", ui.get_ext_path()));
            } else {
                open_in_explorer(format!("\"{p}\""));
            }
        });
    }
    // Settings → Video, and the video dialog.
    video_status(&ui);
    {
        let w = ui.as_weak();
        ui.on_vid_install(move || {
            let ui = w.unwrap();
            ui.set_vid_state(1);
            ui.set_vid_progress(0.0);
            ui.set_vid_text(tr("Downloading yt-dlp…", "Descargando yt-dlp…").into());
            let w = ui.as_weak();
            std::thread::spawn(move || {
                let wp = w.clone();
                let mut last = -1i32;
                let r = video::install(move |p, step| {
                    let pct = (p * 100.0) as i32;
                    if pct == last {
                        return;
                    }
                    last = pct;
                    let _ = wp.upgrade_in_event_loop(move |ui| {
                        ui.set_vid_progress(p);
                        let what = if step == 0 { tr("Downloading yt-dlp…", "Descargando yt-dlp…") } else { tr("Downloading ffmpeg…", "Descargando ffmpeg…") };
                        ui.set_vid_text(format!("{what} {pct} %").into());
                    });
                });
                let _ = w.upgrade_in_event_loop(move |ui| match r {
                    Ok(()) => video_status(&ui),
                    Err(e) => {
                        ui.set_vid_state(3);
                        ui.set_vid_text(format!("{}: {e}", tr("Couldn't install", "No se pudo instalar")).into());
                    }
                });
            });
        });
    }
    {
        let w = ui.as_weak();
        ui.on_vid_remove(move || {
            let ui = w.unwrap();
            if let Err(e) = video::remove() {
                ui.set_vid_state(3);
                ui.set_vid_text(format!("{}: {e}", tr("Couldn't remove it", "No se pudo quitar")).into());
                return;
            }
            video_status(&ui);
        });
    }
    // yt-dlp goes stale fast (sites change): check for a new nightly a
    // minute after start and then every 12 hours.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(60));
        loop {
            if video::installed() {
                if let Err(e) = video::update() {
                    eprintln!("Ferry: yt-dlp update: {e}");
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(12 * 3600));
        }
    });
    {
        let w = ui.as_weak();
        ui.on_vd_cancel(move || next_video(&w.unwrap()));
    }
    {
        let w = ui.as_weak();
        ui.on_vd_download(move || video_download(&w.unwrap()));
    }
    {
        let w = ui.as_weak();
        ui.on_vd_as_file(move || {
            let ui = w.unwrap();
            if let Some((job, _)) = VIDEO_CUR.with(|c| c.borrow().clone()) {
                video_as_file(&ui, &job);
            }
            next_video(&ui);
        });
    }
    {
        let w = ui.as_weak();
        ui.on_vd_toggle(move |i, v| {
            VD_ENTRIES.with(|m| {
                if let Some(mut e) = m.row_data(i as usize) {
                    e.on = v;
                    m.set_row_data(i as usize, e);
                }
                w.unwrap().set_vd_picked(m.iter().filter(|e| e.on).count() as i32);
            });
        });
    }
    {
        let w = ui.as_weak();
        ui.on_vd_all(move |v| {
            VD_ENTRIES.with(|m| {
                for i in 0..m.row_count() {
                    if let Some(mut e) = m.row_data(i) {
                        e.on = v;
                        m.set_row_data(i, e);
                    }
                }
                w.unwrap().set_vd_picked(if v { m.row_count() as i32 } else { 0 });
            });
        });
    }
    ui.on_ext_drag(|| {
        let p = EXT_DIR.with(|d| d.borrow().clone());
        if !p.is_empty() {
            extension::drag(std::path::Path::new(&p));
        }
    });
    // Settings → Updates: "Check now".
    {
        let w = ui.as_weak();
        let tx: Sender<Cmd> = (*tx).clone();
        ui.on_check_updates(move || {
            let ui = w.unwrap();
            ui.set_upd_busy(true);
            if ui.get_eng_state() != 4 && ui.get_eng_state() != 5 {
                show_engine(&ui, 0, tr("Checking…", "Comprobando…"));
                check_engine(ui.as_weak(), tx.clone(), false);
            }
            let w = ui.as_weak();
            std::thread::spawn(move || {
                let r = update::check();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = w.upgrade() else { return };
                    ui.set_upd_busy(false);
                    match r {
                        Ok(Some(rel)) => found_update(&ui, rel, false),
                        Ok(None) => {
                            ui.set_upd_state(1);
                            ui.set_upd_text(tr("You have the latest version", "Tienes la última versión").into());
                        }
                        Err(e) => {
                            ui.set_upd_state(3);
                            ui.set_upd_text(format!("{}: {e}", tr("Could not check", "No se pudo comprobar")).into());
                        }
                    }
                });
            });
        });
    }
    {
        let w = ui.as_weak();
        let tx: Sender<Cmd> = (*tx).clone();
        ui.on_engine_update(move || {
            let ui = w.unwrap();
            install_engine(&ui, tx.clone());
        });
    }
    // Keeps the extension status fresh while Settings is open.
    let ext_timer = slint::Timer::default();
    {
        let w = ui.as_weak();
        ext_timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(1500), move || {
            if let Some(ui) = w.upgrade() {
                if ui.get_show_settings() && ui.get_settings_tab() == 2 {
                    refresh_extension_status(&ui);
                }
            }
        });
    }
    {
        ui.on_update_page(|| {
            if let Some(page) = UPDATE.with(|u| u.borrow().as_ref().map(|r| r.url.clone())) {
                open_in_explorer(format!("\"{page}\""));
            }
        });
    }
    // Update card: an installed Ferry updates itself (see update.rs), any
    // other copy (or a failed attempt) opens the release page.
    {
        let w = ui.as_weak();
        ui.on_open_update(move || {
            let ui = w.unwrap();
            let Some((page, version, setup)) = UPDATE.with(|u| u.borrow().as_ref().map(|r| (r.url.clone(), r.version.clone(), r.setup.clone()))) else { return };
            match (ui.get_update_state(), setup) {
                (1, Some((setup, sums))) => {
                    ui.set_update_state(2);
                    let w = ui.as_weak();
                    std::thread::spawn(move || {
                        let r = update::download_and_run(&setup, &sums, &version);
                        let _ = slint::invoke_from_event_loop(move || match r {
                            // The installer closes and reopens Ferry.
                            Ok(()) => {
                                let _ = slint::quit_event_loop();
                            }
                            Err(e) => {
                                eprintln!("Ferry: update failed: {e}");
                                if let Some(ui) = w.upgrade() {
                                    ui.set_update_state(3);
                                }
                            }
                        });
                    });
                }
                (2, _) => {}
                _ => open_in_explorer(format!("\"{page}\"")),
            }
        });
    }
    {
        let w = ui.as_weak();
        ui.on_start_resize(move |dir| {
            use slint::winit_030::winit::window::ResizeDirection as R;
            let d = match dir {
                0 => R::North,
                1 => R::East,
                2 => R::South,
                3 => R::West,
                5 => R::SouthEast,
                _ => R::SouthWest,
            };
            let ui = w.unwrap();
            with_winit(&ui, |win| {
                let _ = win.drag_resize_window(d);
            });
            release_pointer(&ui);
        });
    }

    // ----- list -----
    {
        let w = ui.as_weak();
        ui.on_set_filter(move |_| refresh(&w.unwrap()));
    }
    {
        let w = ui.as_weak();
        ui.on_search_changed(move || refresh(&w.unwrap()));
    }
    {
        let w = ui.as_weak();
        ui.on_row_pressed(move |gid: SharedString, ctrl: bool, shift: bool| {
            let gid = gid.to_string();
            ST.with(|s| {
                let mut s = s.borrow_mut();
                let Some(s) = s.as_mut() else { return };
                // Several selected and one of them pressed: they may be
                // dragged together, so the rest go when it's let go.
                if !shift && !ctrl && s.selected.len() > 1 && s.selected.contains(&gid) {
                    return;
                }
                if shift {
                    let a = s.anchor.clone().unwrap_or(gid.clone());
                    let ia = s.visible.iter().position(|g| *g == a);
                    let ib = s.visible.iter().position(|g| *g == gid);
                    if let (Some(ia), Some(ib)) = (ia, ib) {
                        let (lo, hi) = if ia <= ib { (ia, ib) } else { (ib, ia) };
                        if !ctrl {
                            s.selected.clear();
                        }
                        let range: Vec<String> = s.visible[lo..=hi].to_vec();
                        s.selected.extend(range);
                    }
                } else if ctrl {
                    if !s.selected.remove(&gid) {
                        s.selected.insert(gid.clone());
                    }
                    s.anchor = Some(gid);
                } else {
                    s.selected.clear();
                    s.selected.insert(gid.clone());
                    s.anchor = Some(gid);
                }
            });
            refresh(&w.unwrap());
        });
    }
    {
        let w = ui.as_weak();
        ui.on_row_released(move |gid: SharedString| {
            let many = ST.with(|s| s.borrow().as_ref().is_some_and(|s| s.selected.len() > 1));
            if many {
                select_only(&[gid.to_string()]);
                refresh(&w.unwrap());
            }
        });
    }
    {
        let w = ui.as_weak();
        ui.on_row_drag(move |gid: SharedString| {
            let sel = selected_gids();
            let gids = if sel.iter().any(|g| *g == gid.as_str()) { sel } else { vec![gid.to_string()] };
            drag_out(w.clone(), gids);
        });
    }
    ui.on_row_activated(|gid| open_item(&gid));
    ui.on_act_open(|| {
        if let Some((gid, _)) = selected_with_state().first() {
            open_item(gid);
        }
    });
    {
        let w = ui.as_weak();
        ui.on_select_all(move || {
            ST.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    s.selected = s.visible.iter().cloned().collect();
                }
            });
            refresh(&w.unwrap());
        });
    }
    {
        // Space: pause what is running, otherwise resume what is paused.
        let tx = tx.clone();
        ui.on_act_toggle(move || {
            let sel = selected_with_state();
            let running: Vec<String> = sel.iter().filter(|(_, st)| *st == 0 || *st == 1).map(|(g, _)| g.clone()).collect();
            if !running.is_empty() {
                let _ = tx.send(Cmd::Pause(running));
            } else {
                let paused: Vec<String> = sel.iter().filter(|(_, st)| *st == 2).map(|(g, _)| g.clone()).collect();
                if !paused.is_empty() {
                    let _ = tx.send(Cmd::Resume(paused));
                }
            }
        });
    }

    // ----- remove / delete -----
    let pending: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec![]));
    {
        let tx = tx.clone();
        let pending = pending.clone();
        let w = ui.as_weak();
        ui.on_confirm_yes(move |trash: bool| {
            let gids = std::mem::take(&mut *pending.borrow_mut());
            if !gids.is_empty() {
                let _ = tx.send(Cmd::Remove(gids, trash));
            }
            // The extracted folders, when that was ticked (for good, like the files).
            let folders = EXTRACTED.with(|e| std::mem::take(&mut *e.borrow_mut()));
            if w.upgrade().is_some_and(|ui| ui.get_confirm_checked2()) && !folders.is_empty() {
                std::thread::spawn(move || {
                    for f in folders {
                        let _ = std::fs::remove_dir_all(&f);
                    }
                });
            }
        });
    }
    {
        let w = ui.as_weak();
        ui.on_row_context(move |gid: SharedString| {
            let gid = gid.to_string();
            ST.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    if !s.selected.contains(&gid) {
                        s.selected.clear();
                        s.selected.insert(gid.clone());
                        s.anchor = Some(gid);
                    }
                }
            });
            refresh(&w.unwrap());
        });
    }
    {
        let tx = tx.clone();
        let w = ui.as_weak();
        let pending = pending.clone();
        ui.on_row_menu(move |gid: SharedString, action: SharedString| {
            let gid = gid.to_string();
            let sel = selected_gids();
            match action.as_str() {
                "open" => open_item(&gid),
                "folder" => open_folder(&gid),
                "extract" => {
                    let _ = tx.send(Cmd::Extract(gid.clone(), None));
                }
                "extract-pw" => ask_password(&w.unwrap(), &gid, false),
                "link-pw" => ask_password(&w.unwrap(), &gid, true),
                "copy" => {
                    let urls = selected_urls();
                    if !urls.is_empty() {
                        if let Ok(mut c) = arboard::Clipboard::new() {
                            let _ = c.set_text(urls.join("\r\n"));
                        }
                    }
                }
                "resume" => {
                    let _ = tx.send(Cmd::Resume(sel));
                }
                "pause" => {
                    let _ = tx.send(Cmd::Pause(sel));
                }
                "prio1" | "prio0" | "prio-1" => {
                    let _ = tx.send(Cmd::SetPrio(sel, action["prio".len()..].parse().unwrap_or(0)));
                }
                "retry" => {
                    let _ = tx.send(Cmd::Retry(sel));
                }
                "remove" => {
                    let _ = tx.send(Cmd::Remove(sel, false));
                }
                "delete" => ask_remove(&w.unwrap(), &pending, sel, true),
                "limit" => open_limit(&w.unwrap(), Some(sel)),
                "files" => open_files(&w.unwrap(), gid, (*tx).clone()),
                "hash" => open_hash(&w.unwrap(), &gid),
                "inspect" => inspect::open(&w.unwrap(), &gid, &item_name(&gid), &tx),
                _ => {}
            }
        });
    }
    ui.on_ins_close(inspect::close);
    {
        let w = ui.as_weak();
        ui.on_ins_ask(move || inspect::headers(&w.unwrap()));
    }
    {
        let w = ui.as_weak();
        ui.on_ins_copy(move || {
            let ui = w.unwrap();
            let all = [ui.get_ins_url(), ui.get_ins_headers()].iter().filter(|t| !t.is_empty()).map(|t| t.replace('\n', "\r\n")).collect::<Vec<_>>().join("\r\n\r\n");
            if let Ok(mut c) = arboard::Clipboard::new() {
                let _ = c.set_text(all);
            }
        });
    }
    {
        let tx = tx.clone();
        ui.on_act_pause(move || {
            let _ = tx.send(Cmd::Pause(selected_gids()));
        });
    }
    {
        let tx = tx.clone();
        ui.on_act_resume(move || {
            let _ = tx.send(Cmd::Resume(selected_gids()));
        });
    }
    {
        let w = ui.as_weak();
        let pending = pending.clone();
        ui.on_act_remove(move || ask_remove(&w.unwrap(), &pending, selected_gids(), false));
    }
    {
        let tx = tx.clone();
        ui.on_act_retry(move || {
            let _ = tx.send(Cmd::Retry(selected_gids()));
        });
    }
    {
        let w = ui.as_weak();
        ui.on_clear_selection(move || {
            select_only(&[]);
            refresh(&w.unwrap());
        });
    }
    {
        // Buttons on a row act on that row only.
        let tx = tx.clone();
        let w = ui.as_weak();
        let pending = pending.clone();
        ui.on_row_quick(move |gid: SharedString, action: SharedString| {
            let g = vec![gid.to_string()];
            match action.as_str() {
                // One file of a grouped torrent: asked first, like any removal.
                "remove" => {
                    if let Some(ui) = w.upgrade() {
                        ask_remove(&ui, &pending, g, false);
                    }
                }
                "pause" => { let _ = tx.send(Cmd::Pause(g)); }
                "resume" => { let _ = tx.send(Cmd::Resume(g)); }
                "retry" => { let _ = tx.send(Cmd::Retry(g)); }
                "open" => open_item(&gid),
                "folder" => open_folder(&gid),
                _ => {}
            }
        });
    }
    ui.on_act_copy(|| {
        let urls = selected_urls();
        if !urls.is_empty() {
            if let Ok(mut c) = arboard::Clipboard::new() {
                let _ = c.set_text(urls.join("\r\n"));
            }
        }
    });
    {
        let tx = tx.clone();
        ui.on_clear_completed(move || {
            let gids: Vec<String> = ST.with(|s| {
                s.borrow().as_ref().map(|s| s.items.iter().filter(|i| state_of(i) == 4 && !extracting(i)).map(|i| i.gid.clone()).collect()).unwrap_or_default()
            });
            if !gids.is_empty() {
                let _ = tx.send(Cmd::Remove(gids, false));
            }
        });
    }
    {
        let settings = settings.clone();
        let cfg_dir = cfg_dir.clone();
        ui.on_details_toggled(move |on| {
            let mut s = settings.borrow_mut();
            s["details"] = serde_json::json!(on);
            save_settings(&cfg_dir, &s);
        });
    }
    {
        let settings = settings.clone();
        let cfg_dir = cfg_dir.clone();
        ui.on_cats_toggled(move |on| {
            let mut s = settings.borrow_mut();
            s["cats_open"] = serde_json::json!(on);
            save_settings(&cfg_dir, &s);
        });
    }
    {
        // Link bar: Enter adds right away with the default folder and connections.
        let w = ui.as_weak();
        ui.on_quick_add(move |text: SharedString| {
            let ui = w.unwrap();
            let links: Vec<&str> = text
                .split(|c: char| c.is_whitespace())
                .filter(|t| t.contains("://") || t.starts_with("magnet:") || torrent::is_file(t))
                .collect();
            if links.is_empty() {
                ui.set_new_urls(text.trim().into());
                ui.set_show_new(true);
                return;
            }
            let (conns, dir) = (ui.get_default_conns(), ui.get_default_dir());
            ui.invoke_add_download(links.join("\n").into(), "".into(), conns, dir);
        });
    }
    ui.on_act_open_folder(|| {
        if let Some((gid, _)) = selected_with_state().first() {
            open_folder(gid);
        }
    });

    // ----- adding downloads (with duplicate check) -----
    let dup: Rc<RefCell<Option<PendingAdd>>> = Rc::new(RefCell::new(None));
    {
        let tx = tx.clone();
        let w = ui.as_weak();
        let settings = settings.clone();
        let cfg_dir = cfg_dir.clone();
        let dup = dup.clone();
        let sort_folders = sort_folders.clone();
        ui.on_add_download(move |urls: SharedString, name: SharedString, conns: i32, dir: SharedString| {
            let urls: Vec<String> = urls.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
            if urls.is_empty() {
                return;
            }
            let name = name.trim();
            let name = if name.is_empty() || urls.len() > 1 { None } else { Some(name.to_string()) };
            let dir = dir.trim().to_string();
            let conns = conns.clamp(1, 16) as u32;
            let ui = w.unwrap();
            // Category subfolders only for the usual folder, not one picked for this download.
            let sort = sort_folders.get() && ui.get_default_dir().as_str() == dir;
            if ui.get_default_dir().as_str() != dir {
                ui.set_default_dir(dir.clone().into());
                let mut s = settings.borrow_mut();
                s["last_dir"] = serde_json::json!(dir);
                save_settings(&cfg_dir, &s);
            }

            // Video pages (with the video add-on): the video dialog asks what
            // to get. No duplicate check: the page's address says nothing
            // about the file ("watch"), and yt-dlp never overwrites.
            let (vids, urls): (Vec<String>, Vec<String>) =
                urls.into_iter().partition(|u| name.is_none() && video::installed() && video::candidate(u) && !aria2::debrid_candidate(u));
            if !vids.is_empty() {
                queue_videos(&ui, vids.into_iter().map(|url| VideoJob { url, dir: dir.clone(), sort, audio: None }).collect());
            }
            // Split into new links and links that were already downloaded.
            let mut fresh = vec![];
            let mut conflicts = VecDeque::new();
            ST.with(|s| {
                let s = s.borrow();
                let items = s.as_ref().map(|s| &s.items[..]).unwrap_or(&[]);
                for u in urls {
                    let existing = items.iter().find(|i| i.url == u).map(|i| i.gid.clone());
                    let file = name.clone().unwrap_or_else(|| guess_name(&u));
                    // A .torrent's own file name says nothing about what it downloads.
                    let on_disk = !torrent::is_file(&u) && !file.is_empty() && Path::new(&target_dir(&dir, &file, sort)).join(&file).is_file();
                    if existing.is_some() || on_disk {
                        conflicts.push_back((u, existing));
                    } else {
                        fresh.push(u);
                    }
                }
            });
            // A .torrent with several files: ask which ones first.
            let (multi, fresh): (Vec<String>, Vec<String>) = fresh.into_iter().partition(|u| {
                torrent::is_file(u)
                    && std::fs::read(torrent::path_of(u)).ok().and_then(|d| torrent::parse(&d)).is_some_and(|t| t.files.len() > 1)
            });
            if !fresh.is_empty() {
                send_adds(&tx, fresh, &name, conns, &dir, sort, false, false);
            }
            if !multi.is_empty() {
                let idle = PRE_PICK.with(|q| q.borrow().is_empty());
                PRE_PICK.with(|q| {
                    q.borrow_mut().extend(multi.into_iter().map(|url| PrePick { url, name: None, conns, dir: dir.clone(), sort }));
                });
                if idle {
                    next_pre_pick(&ui);
                }
            }
            if !conflicts.is_empty() {
                let p = PendingAdd { name, conns, dir, sort, conflicts };
                ask_duplicate(&ui, &p);
                *dup.borrow_mut() = Some(p);
            }
        });
    }
    {
        let tx = tx.clone();
        let w = ui.as_weak();
        let dup = dup.clone();
        ui.on_dup_resolve(move |choice: i32, all: bool| {
            let ui = w.unwrap();
            let mut slot = dup.borrow_mut();
            let Some(p) = slot.as_mut() else { return };
            let take = if all { p.conflicts.len() } else { 1 };
            let batch: Vec<(String, Option<String>)> = p.conflicts.drain(..take).collect();
            match choice {
                0 | 1 => {
                    let urls: Vec<String> = batch.iter().map(|(u, _)| u.clone()).collect();
                    send_adds(&tx, urls, &p.name, p.conns, &p.dir, p.sort, choice == 1, false);
                }
                2 => {
                    let gids: Vec<String> = batch.iter().filter_map(|(_, g)| g.clone()).collect();
                    if !gids.is_empty() {
                        ui.set_filter(0);
                        ui.set_category(-1);
                        ui.set_search("".into());
                        select_only(&gids);
                        refresh(&ui);
                    }
                }
                _ => {}
            }
            if p.conflicts.is_empty() {
                *slot = None;
            } else {
                ask_duplicate(&ui, p);
            }
        });
    }
    {
        let dup = dup.clone();
        ui.on_dup_cancel(move || {
            *dup.borrow_mut() = None;
        });
    }
    ui.on_paste_links(|| {
        let text = arboard::Clipboard::new().and_then(|mut c| c.get_text()).unwrap_or_default();
        let links: Vec<&str> = text
            .split(|c: char| c.is_whitespace())
            .filter(|t| t.contains("://") || t.starts_with("magnet:") || torrent::is_file(t))
            .collect();
        links.join(" ").into()
    });
    ui.on_browse_folder(pick_folder);
    ui.on_pick_torrents(|| {
        let files = rfd::FileDialog::new().set_title("Ferry").add_filter("Torrent", &["torrent"]).pick_files().unwrap_or_default();
        files.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>().join("\n").into()
    });

    // New download → Import list…: the links of a text file join the box,
    // and download as a queue (as many at once as Settings says).
    {
        let w = ui.as_weak();
        ui.on_import_list(move |now| {
            let ui = w.unwrap();
            let Some(f) = rfd::FileDialog::new()
                .set_title("Ferry")
                .add_filter(tr("Lists of links", "Listas de enlaces"), &["txt", "csv", "json", "list", "lst", "md", "urls"])
                .add_filter(tr("All files", "Todos los archivos"), &["*"])
                .pick_file()
            else {
                return now;
            };
            let have: HashSet<&str> = now.lines().map(str::trim).collect();
            let (text, note) = match links::from_file(&f) {
                Err(e) => (String::new(), e),
                Ok(l) if l.is_empty() => (String::new(), tr("There are no links in that file", "En ese archivo no hay enlaces")),
                Ok(l) => {
                    let new: Vec<String> = l.into_iter().filter(|u| !have.contains(u.as_str())).collect();
                    let note = match new.len() {
                        1 => tr("1 link added", "1 enlace añadido"),
                        n => tr("{} links added", "{} enlaces añadidos").replace("{}", &n.to_string()),
                    };
                    (new.join("\n"), note)
                }
            };
            ui.set_import_note(note.into());
            [now.trim_end(), &text].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n").into()
        });
    }

    // ----- settings -----
    // Debrid accounts being edited in Settings (saved when Settings closes).
    let debrid_draft: Rc<RefCell<Vec<debrid::Account>>> = Rc::new(RefCell::new(vec![]));
    let debrid_rows: Rc<VecModel<DebridRow>> = Rc::new(VecModel::default());
    ui.set_debrid_rows(ModelRc::from(debrid_rows.clone()));
    DEBRID_POLL.with(|f| *f.borrow_mut() = Some(Box::new(debrid_collect)));
    let debrid_gen: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(vec![0; debrid::ALL.len()]));
    {
        let draft = debrid_draft.clone();
        let rows = debrid_rows.clone();
        let gen = debrid_gen.clone();
        ui.on_debrid_key(move |i, k| {
            let i = i as usize;
            let svc = {
                let mut d = draft.borrow_mut();
                let Some(a) = d.get_mut(i) else { return };
                a.key = k.trim().to_string();
                a.svc
            };
            if let Some(mut r) = rows.row_data(i) {
                r.key = k.clone();
                r.status = SharedString::new();
                r.state = 0;
                rows.set_row_data(i, r);
            }
            // Check the key once the user stops typing.
            let g = {
                let mut gv = gen.borrow_mut();
                gv[i] += 1;
                gv[i]
            };
            let (rows, gen) = (rows.clone(), gen.clone());
            let key = k.trim().to_string();
            slint::Timer::single_shot(std::time::Duration::from_millis(900), move || {
                if gen.borrow()[i] == g {
                    debrid_check(&rows, i, svc, key);
                }
            });
        });
    }
    {
        let draft = debrid_draft.clone();
        let rows = debrid_rows.clone();
        ui.on_debrid_on(move |i, v| {
            let i = i as usize;
            if let Some(a) = draft.borrow_mut().get_mut(i) {
                a.on = v;
            }
            if let Some(mut r) = rows.row_data(i) {
                r.on = v;
                rows.set_row_data(i, r);
            }
        });
    }
    ui.on_debrid_page(|i| {
        if let Some(svc) = debrid::ALL.get(i as usize) {
            open_in_explorer(format!("\"{}\"", svc.key_page()));
        }
    });
    {
        let w = ui.as_weak();
        let settings = settings.clone();
        let draft = debrid_draft.clone();
        let rows = debrid_rows.clone();
        let close_mode = close_mode.clone();
        ui.on_open_settings(move || {
            let ui = w.unwrap();
            let s = settings.borrow();
            let accts = debrid_from_settings(&s);
            rows.set_vec(accts.iter().map(debrid_row).collect::<Vec<_>>());
            for (i, a) in accts.iter().enumerate() {
                if !a.key.is_empty() {
                    debrid_check(&rows, i, a.svc, a.key.clone());
                }
            }
            *draft.borrow_mut() = accts;
            ui.set_set_lang(s.get("lang").and_then(|v| v.as_i64()).unwrap_or(0) as i32);
            ui.set_set_theme(theme::mode());
            ui.set_set_folder(ui.get_default_dir());
            ui.set_set_conns(ui.get_default_conns());
            ui.set_set_parallel(s.get("parallel").and_then(|v| v.as_i64()).unwrap_or(5) as i32);
            ui.set_set_sort(s.get("sort").and_then(|v| v.as_bool()).unwrap_or(true));
            ui.set_set_close(close_mode.get());
            ui.set_set_auto_update(AUTO_UPDATE.load(Ordering::Relaxed));
            {
                let s = settings.borrow();
                ui.set_set_sounds(s.get("sounds").and_then(|v| v.as_bool()).unwrap_or(true));
                ui.set_set_notify(s.get("notify").and_then(|v| v.as_bool()).unwrap_or(true));
                ui.set_set_debrid_torrents(s.get("debrid_torrents").and_then(|v| v.as_bool()).unwrap_or(true));
                ui.set_set_debrid_skip(s.get("debrid_skip").and_then(|v| v.as_str()).unwrap_or("").into());
                ui.set_set_keep_small(s.get("keep_small").and_then(|v| v.as_bool()).unwrap_or(false));
                ui.set_set_keep_small_mb(s.get("keep_small_mb").and_then(|v| v.as_i64()).unwrap_or(5).clamp(1, 1000) as i32);
                ui.set_set_keep_sites(s.get("keep_sites").and_then(|v| v.as_str()).unwrap_or("").into());
                ui.set_set_debrid_conns(s.get("debrid_conns").and_then(|v| v.as_u64()).unwrap_or(8) as i32);
                ui.set_set_debrid_at_once(s.get("debrid_at_once").and_then(|v| v.as_u64()).unwrap_or(4) as i32);
                let t = |k: &str, d: u32| schedule::fmt(s.get(k).and_then(|v| v.as_str()).and_then(schedule::parse).unwrap_or(d));
                ui.set_set_sched_on(s.get("sched_on").and_then(|v| v.as_bool()).unwrap_or(false));
                ui.set_set_sched_from(t("sched_from", 60).into());
                ui.set_set_sched_to(t("sched_to", 420).into());
                ui.set_set_retries(s.get("retries").and_then(|v| v.as_u64()).unwrap_or(3) as i32);
                ui.set_set_extract(s.get("extract").and_then(|v| v.as_bool()).unwrap_or(true));
                ui.set_set_extract_delete(s.get("extract_delete").and_then(|v| v.as_bool()).unwrap_or(false));
                let (choices, pick) = preset_choices(&preset_saved(&s, false), false);
                ui.set_set_vid_presets(ModelRc::new(VecModel::from(choices)));
                ui.set_set_vid_preset(pick);
                let (choices, pick) = preset_choices(&preset_saved(&s, true), true);
                ui.set_set_aud_presets(ModelRc::new(VecModel::from(choices)));
                ui.set_set_aud_preset(pick);
                // The guides start folded each time.
                ui.set_ext_browser(-1);
                let t = torrent_opts(&s);
                ui.set_set_bt_dht(t.dht);
                ui.set_set_bt_pex(t.pex);
                ui.set_set_bt_crypto(t.crypto);
                ui.set_set_bt_seed(t.seed);
                ui.set_set_bt_ratio(t.ratio as i32);
                ui.set_set_bt_hours(t.hours as i32);
                ui.set_set_extract_mode(if s.get("extract_mode").and_then(|v| v.as_str()) == Some("fast") { 1 } else { 0 });
                PW_LIST.with(|m| m.set_vec(archive_passwords(&s).into_iter().map(SharedString::from).collect::<Vec<_>>()));
                ui.set_set_proxy(s.get("proxy").and_then(|v| v.as_str()).unwrap_or("").into());
                ui.set_set_when_done(power::get());
                ui.set_set_sched_days(s.get("sched_days").and_then(|v| v.as_u64()).unwrap_or(schedule::ALL_DAYS as u64) as i32);
                ui.set_set_sys_proxy(s.get("sys_proxy").and_then(|v| v.as_bool()).unwrap_or(false));
                ui.set_set_sys_proxy_text(autostart::system_proxy().unwrap_or_default().into());
                ui.set_set_autostart(autostart::enabled());
            }
            refresh_extension_status(&ui);
        });
    }
    {
        let w = ui.as_weak();
        let tx = tx.clone();
        let settings = settings.clone();
        let cfg_dir = cfg_dir.clone();
        let close_mode = close_mode.clone();
        let sort_folders = sort_folders.clone();
        let draft = debrid_draft.clone();
        ui.on_save_settings(move || {
            let ui = w.unwrap();
            let lang = ui.get_set_lang();
            let theme_mode = ui.get_set_theme();
            let folder = ui.get_set_folder().trim().to_string();
            let conns = ui.get_set_conns().clamp(1, 16);
            let parallel = ui.get_set_parallel().clamp(1, 10);
            let sort = ui.get_set_sort();
            let close = ui.get_set_close().clamp(0, 2);
            let auto_update = ui.get_set_auto_update();
            let sounds = ui.get_set_sounds();
            sound::set_enabled(sounds);
            let notify_on = ui.get_set_notify();
            notify::set_enabled(notify_on);
            let debrid_torrents = ui.get_set_debrid_torrents();
            let debrid_skip = debrid::skip_list(&ui.get_set_debrid_skip()).join(", ");
            let keep_sites = debrid::skip_list(&ui.get_set_keep_sites()).join(", ");
            let (keep_small, keep_mb) = (ui.get_set_keep_small(), ui.get_set_keep_small_mb().clamp(1, 1000));
            debrid::set_rules(debrid_torrents, &debrid_skip);
            let debrid_conns = ui.get_set_debrid_conns().clamp(1, 16);
            let debrid_at_once = ui.get_set_debrid_at_once().clamp(1, 16);
            debrid::set_limits(debrid_conns as u32, debrid_at_once as u32);
            let sched_on = ui.get_set_sched_on();
            let from = schedule::parse(&ui.get_set_sched_from()).unwrap_or(60);
            let to = schedule::parse(&ui.get_set_sched_to()).unwrap_or(420);
            let days = (ui.get_set_sched_days().max(0) as u32) & schedule::ALL_DAYS;
            schedule::set(sched_on, from, to, days);
            let autostart_on = ui.get_set_autostart();
            if autostart_on != autostart::enabled() {
                autostart::set(autostart_on);
            }
            let sys_proxy = ui.get_set_sys_proxy();
            let retries = ui.get_set_retries().clamp(0, 10);
            aria2::set_retries(retries as u32);
            // Settings → Video: the preset (a saved one of the user's own stays).
            let preset = preset_picked(ui.get_set_vid_preset(), false);
            let apreset = preset_picked(ui.get_set_aud_preset(), true);
            let (extract_on, extract_delete) = (ui.get_set_extract(), ui.get_set_extract_delete());
            extract::set(extract_on, extract_delete);
            let extract_fast = ui.get_set_extract_mode() == 1;
            extract::set_light(!extract_fast);
            let bt = aria2::TorrentOpts {
                dht: ui.get_set_bt_dht(),
                pex: ui.get_set_bt_pex(),
                crypto: ui.get_set_bt_crypto(),
                seed: ui.get_set_bt_seed(),
                ratio: ui.get_set_bt_ratio().clamp(1, 10) as u32,
                hours: ui.get_set_bt_hours().clamp(0, 72) as u32,
            };
            // aria2 takes these when it starts: restart it (downloads go on).
            if aria2::set_torrent(bt) {
                let _ = tx.send(Cmd::RestartEngine);
            }
            let passwords: Vec<String> = PW_LIST.with(|m| m.iter().map(|p| p.to_string()).collect());
            extract::set_passwords(passwords.clone());
            power::set(ui.get_set_when_done());
            let mut proxy = ui.get_set_proxy().trim().to_string();
            if !proxy.is_empty() && !proxy.contains("://") {
                proxy = format!("http://{proxy}");
            }
            {
                let mut s = settings.borrow_mut();
                let used = |s: &serde_json::Value| {
                    if s.get("sys_proxy").and_then(|v| v.as_bool()).unwrap_or(false) {
                        autostart::system_proxy().unwrap_or_default()
                    } else {
                        s.get("proxy").and_then(|v| v.as_str()).unwrap_or("").to_string()
                    }
                };
                let before = used(&s);
                s["proxy"] = serde_json::json!(proxy);
                s["sys_proxy"] = serde_json::json!(sys_proxy);
                s["sched_days"] = serde_json::json!(days);
                let now_used = used(&s);
                if now_used != before {
                    let _ = tx.send(Cmd::SetProxy(now_used));
                }
                if let Some(p) = &preset {
                    s["video_preset"] = serde_json::json!(p);
                }
                if let Some(p) = &apreset {
                    s["audio_preset"] = serde_json::json!(p);
                }
                s["sched_on"] = serde_json::json!(sched_on);
                s["sched_from"] = serde_json::json!(schedule::fmt(from));
                s["sched_to"] = serde_json::json!(schedule::fmt(to));
                s["retries"] = serde_json::json!(retries);
                s["extract"] = serde_json::json!(extract_on);
                s["extract_delete"] = serde_json::json!(extract_delete);
                s["extract_mode"] = serde_json::json!(if extract_fast { "fast" } else { "light" });
                s["torrent_dht"] = serde_json::json!(bt.dht);
                s["torrent_pex"] = serde_json::json!(bt.pex);
                s["torrent_crypto"] = serde_json::json!(bt.crypto);
                s["seed"] = serde_json::json!(bt.seed);
                s["seed_ratio"] = serde_json::json!(bt.ratio);
                s["seed_hours"] = serde_json::json!(bt.hours);
                s["zip_passwords"] = serde_json::json!(passwords.iter().map(|p| net::protect(p)).collect::<Vec<_>>());
                s["lang"] = serde_json::json!(lang);
                s["theme"] = serde_json::json!(theme_mode);
                s["conns"] = serde_json::json!(conns);
                s["parallel"] = serde_json::json!(parallel);
                s["sort"] = serde_json::json!(sort);
                s["close"] = serde_json::json!(close);
                s["auto_update"] = serde_json::json!(auto_update);
                s["sounds"] = serde_json::json!(sounds);
                s["notify"] = serde_json::json!(notify_on);
                s["debrid_torrents"] = serde_json::json!(debrid_torrents);
                s["debrid_skip"] = serde_json::json!(debrid_skip);
                s["keep_small"] = serde_json::json!(keep_small);
                s["keep_small_mb"] = serde_json::json!(keep_mb);
                s["keep_sites"] = serde_json::json!(keep_sites);
                browser::set_keep(keep_small_bytes(&s), &keep_sites);
                s["debrid_conns"] = serde_json::json!(debrid_conns);
                s["debrid_at_once"] = serde_json::json!(debrid_at_once);
                if let Some(o) = s.as_object_mut() {
                    o.remove("tray");
                }
                let accts = draft.borrow().clone();
                if accts.len() == debrid::ALL.len() {
                    s["debrid"] = debrid_to_settings(&accts);
                    debrid::set_accounts(accts);
                }
                if !folder.is_empty() {
                    s["last_dir"] = serde_json::json!(folder);
                }
                save_settings(&cfg_dir, &s);
            }
            if !folder.is_empty() {
                ui.set_default_dir(folder.into());
            }
            ui.set_default_conns(conns);
            apply_language(lang);
            #[cfg(windows)]
            tray_labels();
            close_mode.set(close);
            AUTO_UPDATE.store(auto_update, Ordering::Relaxed);
            sort_folders.set(sort);
            SORT_FOLDERS.with(|c| c.set(sort));
            let _ = tx.send(Cmd::SetParallel(parallel as u32));
            refresh(&ui);
        });
    }

    // When downloads finish / torrent files / SHA-256 dialogs.
    {
        let w = ui.as_weak();
        ui.on_power_cancel(move || stop_power(&w.unwrap()));
        let w = ui.as_weak();
        ui.on_power_now(move || {
            let ui = w.unwrap();
            let what = ui.get_power_what();
            stop_power(&ui);
            power::act(what);
        });
        ui.on_files_toggle(|i| files_set(Some(i as usize), None));
        ui.on_files_all(|on| files_set(None, Some(on)));
        ui.on_files_fold(|i| files_fold(Some(i as usize), false));
        ui.on_files_fold_all(|open| files_fold(None, open));
        let w = ui.as_weak();
        ui.on_row_expand(move |gid| {
            row_expand(&gid);
            refresh(&w.unwrap());
        });
        let w = ui.as_weak();
        ui.on_row_fold(move |gid, i| {
            row_fold(&gid, i as usize);
            refresh(&w.unwrap());
        });
        let w = ui.as_weak();
        ui.on_files_cancel(move || {
            let ui = w.unwrap();
            if PICKING.with(|p| p.borrow().is_some()) {
                magnet_pick_done(&ui, false);
            } else if ui.get_files_pre() {
                files_pre_done(&ui, false);
            }
        });
        let w = ui.as_weak();
        let settings2 = settings.clone();
        let cfg2 = cfg_dir.clone();
        ui.on_sort_by(move |c| {
            let ui = w.unwrap();
            // Speed and date start with the biggest/newest; the rest A→Z.
            let first_desc = c == 3 || c == 5;
            let (col, desc) = match (ui.get_sort_col() == c, ui.get_sort_desc() == first_desc) {
                (false, _) => (c, first_desc),
                (true, true) => (c, !first_desc),
                (true, false) => (0, false),
            };
            ui.set_sort_col(col);
            ui.set_sort_desc(desc);
            refresh(&ui);
            let mut s = settings2.borrow_mut();
            s["sort_col"] = serde_json::json!(col);
            s["sort_desc"] = serde_json::json!(desc);
            save_settings(&cfg2, &s);
        });
        ui.on_checksum_for(|urls, sum| {
            let urls: Vec<&str> = urls.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            if let ([u], Some(opt)) = (urls.as_slice(), checksum::aria2_option(&sum)) {
                aria2::set_checksum(u, opt);
            }
        });
        let tx = tx.clone();
        let w = ui.as_weak();
        ui.on_files_apply(move || {
            let ui = w.unwrap();
            if PICKING.with(|p| p.borrow().is_some()) {
                magnet_pick_done(&ui, true);
                return;
            }
            if ui.get_files_pre() {
                files_pre_done(&ui, true);
                return;
            }
            let (gid, idx) = FILES.with(|f| {
                let f = f.borrow();
                (f.0.clone(), f.1.iter().filter(|t| t.selected).map(|t| t.index).collect::<Vec<_>>())
            });
            if !gid.is_empty() && !idx.is_empty() {
                let _ = tx.send(Cmd::SelectFiles(gid, idx));
            }
        });
        let w = ui.as_weak();
        ui.on_hash_edited(move |_| hash_compare(&w.unwrap()));
        let w = ui.as_weak();
        ui.on_hash_copy(move || {
            if let Ok(mut c) = arboard::Clipboard::new() {
                let _ = c.set_text(w.unwrap().get_hash_value().to_string());
            }
        });
        ui.on_hash_close(|| {
            if let Some(s) = HASH_STOP.with(|h| h.borrow_mut().take()) {
                s.store(true, Ordering::Relaxed);
            }
        });
    }

    // Started by the extension (Ferry was closed): stay in the tray, the
    // download gets its popup.
    let background = std::env::args().any(|a| a == "--background") || host::take_hidden_flag();
    if !background {
        ui.show().expect("show");
        native_setup(ui.as_weak(), false);
    }
    APP_CTX.with(|a| *a.borrow_mut() = Some((ui.as_weak(), tx.clone())));
    browser::serve(on_browser_add, on_browser_show);
    // Lets the extension start Ferry when it is closed.
    std::thread::spawn(host::register);
    #[cfg(windows)]
    {
        tray_labels();
        let t = tray::Tray::new(on_tray, "Ferry");
        TRAY.with(|slot| *slot.borrow_mut() = t);
    }

    // Look for a new version right at start (off the UI thread), then twice
    // a day. With no connection yet (e.g. just signed in), try again every
    // minute for a while. The engine (aria2-next) updates itself when
    // automatic checks are on.
    {
        let w = ui.as_weak();
        let tx: Sender<Cmd> = (*tx).clone();
        std::thread::spawn(move || {
            let mut found = false;
            let mut failures = 0;
            loop {
                let mut wait = 12 * 3600;
                if AUTO_UPDATE.load(Ordering::Relaxed) {
                    if !found {
                        match update::check() {
                            Ok(Some(r)) => {
                                found = true;
                                let w = w.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(ui) = w.upgrade() {
                                        found_update(&ui, r, true);
                                    }
                                });
                            }
                            Ok(None) => failures = 0,
                            Err(_) if failures < 30 => {
                                failures += 1;
                                wait = 60;
                            }
                            Err(_) => {}
                        }
                    }
                    if wait > 60 {
                        check_engine(w.clone(), tx.clone(), true);
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(wait));
            }
        });
    }

    // Keeps running while the window is hidden in the tray.
    slint::run_event_loop_until_quit().expect("event loop");
    let _ = ui.hide();
    #[cfg(windows)]
    TRAY.with(|t| t.borrow_mut().take());

    let _ = tx.send(Cmd::Quit);
    if let Some(w) = worker {
        let _ = w.join();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn magnet_info_hash() {
        let hex = "acb47ba3958759fdf09f36eeb80fe51c45c1abc9";
        assert_eq!(super::info_hash_of(&format!("magnet:?xt=urn:btih:{}&dn=x", hex.to_uppercase())).as_deref(), Some(hex));
        assert_eq!(super::info_hash_of("magnet:?dn=x&xt=urn:btih:VS2HXI4VQ5M734E7G3XLQD7FDRC4DK6J").as_deref(), Some(hex));
        assert_eq!(super::info_hash_of("magnet:?xt=urn:btih:nope"), None);
    }
}
