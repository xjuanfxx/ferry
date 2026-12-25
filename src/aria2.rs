//! aria2 engine: spawns the aria2 process and talks to it over JSON-RPC.

use serde_json::{json, Value};
use std::collections::hash_map::RandomState;
use crate::history::{now, History, Rec};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub gid: String,
    pub name: String,
    pub status: String,
    pub total: u64,
    pub done: u64,
    pub speed: u64,
    pub path: String,
    pub dir: String,
    pub error: String,
    pub url: String,
    /// Unix seconds when it was added (from our history).
    pub added: u64,
    /// Unix seconds when it finished (0 while running).
    pub finished: u64,
    /// Maximum connections chosen for it.
    pub conns: u32,
    /// Its own speed limit in bytes per second (0 = none).
    pub limit: u64,
    /// Connections open right now.
    pub connections: u32,
    /// A magnet's metadata download hands over to the real one (aria2's followedBy).
    pub followed_by: Option<String>,
    /// aria2's error code when it failed ("" otherwise).
    pub code: String,
    /// Peer to peer (a torrent or magnet).
    pub torrent: bool,
    /// A torrent's info hash ("" otherwise).
    pub info_hash: String,
    /// The debrid service that gave the link (its id), empty = none.
    pub via: String,
    /// The torrent it came with (see Rec::group), empty = none.
    pub group: String,
    /// A torrent row: how many of its files (finished, all).
    pub files: (u32, u32),
    /// A finished archive (or a part of one), or a torrent row with one.
    pub archive: bool,
    /// Its extraction: "", "run:45", "ok:<folder>" or "err:<why>".
    pub extract: String,
    /// Torrents: sent to others so far, upload speed, seeders among the
    /// peers, trackers, and whether it is only sharing now (its files done).
    pub up_len: u64,
    pub up_speed: u64,
    pub seeds: u32,
    pub trackers: u32,
    pub seeder: bool,
    /// Its queue: 1 high, 0 normal, -1 low.
    pub prio: i8,
    /// A failed hoster link that a password might fix.
    pub hoster: bool,
}

#[derive(Default)]
pub struct Snapshot {
    pub items: Vec<Item>,
    pub down: u64,
    pub up: u64,
    pub error: Option<String>,
    /// Magnets whose metadata just arrived, paused until their files are
    /// picked (gid, name). Each one is sent once.
    pub pick: Vec<(String, String)>,
    /// The files behind each torrent row ("g:…" gid), for its Details.
    pub members: HashMap<String, Vec<Item>>,
}

pub enum Cmd {
    /// Extract this download's archive now (a "g:" row: its files' archives),
    /// with this password if one was typed.
    Extract(String, Option<String>),
    /// `paused`: put it on the list without starting it.
    /// `sort_base`: the download folder when category subfolders are on, so a
    /// name that only the debrid service knows still lands in the right one.
    Add { urls: Vec<String>, name: Option<String>, conns: u32, dir: String, overwrite: bool, paused: bool, sort_base: Option<String> },
    /// A video from a website, run by yt-dlp (see video.rs). `opts` as
    /// video::Opts::encode, `total` its approximate size (0 = unknown).
    AddVideo { url: String, id: String, title: String, dir: String, opts: String, total: u64, paused: bool },
    /// A debrid service answered for the placeholder `ph` (see debrid.rs).
    Resolved { ph: String, job: Job, outcome: crate::debrid::Outcome },
    /// How many downloads run at the same time.
    SetParallel(u32),
    /// Speed limit for everything, in bytes per second (0 = none).
    SetLimit(u64),
    /// Speed limit for these downloads, in bytes per second (0 = none).
    LimitItems(Vec<String>, u64),
    /// The queue for these downloads: 1 high, 0 normal, -1 low.
    SetPrio(Vec<String>, i8),
    /// The password of a failed hoster link: try it again with it.
    LinkPassword(String, String),
    Pause(Vec<String>),
    Resume(Vec<String>),
    /// Remove from the list; with `true` also delete the files for good.
    Remove(Vec<String>, bool),
    /// Add failed downloads again with the same URL, folder and name.
    Retry(Vec<String>),
    /// Stop unfinished downloads, remove them and delete their partial files.
    Cancel(Vec<String>),
    /// Proxy for every download ("" = none), e.g. http://host:8080.
    SetProxy(String),
    /// The files inside a torrent, answered on the channel.
    Files(String, Sender<Vec<TFile>>),
    /// What a download is doing right now, for "Connection details".
    Inspect(String, Sender<Inspect>),
    /// Download only these files of a torrent (1-based indexes, as aria2 counts).
    SelectFiles(String, Vec<usize>),
    /// A magnet paused after its metadata: download these files (all if
    /// empty) and start it.
    StartPicked(String, Vec<usize>),
    /// The file question for this magnet was dismissed: it stays paused and
    /// isn't asked again.
    SkipPick(String),
    /// A torrent waiting for its files to be picked goes to this folder
    /// instead (picked in the "Add torrent" window).
    SetDir(String, String),
    /// Nothing to do: just poll now (the window was shown again).
    Wake,
    /// A new aria2-next was put in place (engine.rs): restart it once
    /// nothing is downloading. Downloads resume from the saved session.
    RestartEngine,
    /// The PC is about to sleep: pause and save now, then answer.
    Sleep(Sender<()>),
    /// It woke up: go on once there is a connection (see `hold`).
    Woke,
    Quit,
}

#[derive(Default, Debug)]
pub struct Inspect {
    pub active: bool,
    pub done: bool,
    /// aria2's bitfield (hex), how many pieces and their size.
    pub bits: String,
    pub pieces: usize,
    pub piece: u64,
    pub connections: u32,
    pub max: u32,
    /// The link it was added with, or the one the debrid service gave.
    pub url: String,
    /// Where it comes from now, after redirects (address, speed).
    pub servers: Vec<(String, u64)>,
    /// A torrent's peers, the fastest first (address, speed).
    pub peers: Vec<(String, u64)>,
}

/// One file inside a torrent.
#[derive(Clone, Debug)]
pub struct TFile {
    pub index: usize,
    pub path: String,
    pub size: u64,
    pub selected: bool,
}

/// How many times a download that failed for a network reason is tried
/// again on its own (Settings → Downloads).
static RETRIES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(3);

/// The main window is hidden and no popup is open: poll every 5 s instead of
/// every second (commands still wake the worker at once).
pub static SLOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A proxy is set for the downloads (Settings → Downloads).
pub static PROXY_SET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The browser's headers for links it sent (by link), kept for this session
/// only so automatic tries and Retry still send its cookies. Never saved.
static KEPT: std::sync::Mutex<Vec<(String, crate::browser::Extra)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn browser_extra(url: &str) -> Option<crate::browser::Extra> {
    let mut k = KEPT.lock().ok()?;
    if let Some(x) = crate::browser::take_extra(url) {
        k.retain(|(u, _)| u != url);
        if k.len() >= 200 {
            k.remove(0);
        }
        k.push((url.to_string(), x.clone()));
        return Some(x);
    }
    k.iter().find(|(u, _)| u == url).map(|(_, x)| x.clone())
}

/// Magnets a debrid service had ready, with several files: the links it
/// gave, kept while the user picks which ones (placeholder gid, job, links).
/// Never saved: the links expire, so after a restart the service is asked
/// again (see run_worker).
static OFFERS: std::sync::Mutex<Vec<(String, Job, Vec<crate::debrid::Link>)>> = std::sync::Mutex::new(Vec::new());

/// Offers to ask about with the next snapshot (gid, name).
static ASK_NEXT: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Links that just failed because they need their password (gids).
static ASK_PASSWORD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn password_asks() -> Vec<String> {
    ASK_PASSWORD.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// Magnets opened in an "Add torrent" window: their files are always asked
/// (even just one), since the window also asks where to save them.
static HELD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn hold_magnet(url: &str) {
    if let Ok(mut h) = HELD.lock() {
        if !h.iter().any(|u| u == url) {
            h.push(url.to_string());
        }
    }
}

pub fn release_magnet(url: &str) {
    if let Ok(mut h) = HELD.lock() {
        h.retain(|u| u != url);
    }
    if let Ok(mut h) = HELD_GIDS.lock() {
        h.retain(|x| x.0 != url);
    }
}

fn held(url: &str) -> bool {
    HELD.lock().is_ok_and(|h| h.iter().any(|u| u == url))
}

/// Every download made for a held magnet so far (magnet, gid): what to take
/// out if its window is cancelled before the file list comes.
static HELD_GIDS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

fn note_held(url: &str, gid: &str) {
    if held(url) {
        if let Ok(mut h) = HELD_GIDS.lock() {
            h.push((url.to_string(), gid.to_string()));
        }
    }
}

/// The downloads made so far for a magnet in an "Add torrent" window.
pub fn held_gids(url: &str) -> Vec<String> {
    HELD_GIDS.lock().map(|h| h.iter().filter(|x| x.0 == url).map(|x| x.1.clone()).collect()).unwrap_or_default()
}

/// Downloads whose files are being asked for a held magnet: (gid, magnet).
static HELD_PICKS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

fn note_pick(gid: &str, url: &str) {
    if held(url) {
        if let Ok(mut p) = HELD_PICKS.lock() {
            p.retain(|x| x.0 != gid);
            p.push((gid.to_string(), url.to_string()));
        }
    }
}

/// The magnet an "Add torrent" window is waiting on, if this file question
/// is for one.
pub fn take_held(gid: &str) -> Option<String> {
    let mut p = HELD_PICKS.lock().ok()?;
    let i = p.iter().position(|x| x.0 == gid)?;
    Some(p.remove(i).1)
}

/// Magnets added with pause-metadata whose files haven't been asked yet (gids).
static META: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Checksums typed in New download, by link: (link, aria2 option "sha-256=…").
static CHECKSUMS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

pub fn set_checksum(url: &str, opt: String) {
    if let Ok(mut c) = CHECKSUMS.lock() {
        c.retain(|(u, _)| u != url);
        c.push((url.to_string(), opt));
    }
}

fn take_checksum(url: &str, origin: &str) -> Option<String> {
    let mut c = CHECKSUMS.lock().ok()?;
    let i = c.iter().position(|(u, _)| u == url || (!origin.is_empty() && u == origin))?;
    Some(c.remove(i).1)
}

pub fn set_retries(n: u32) {
    RETRIES.store(n.min(10), std::sync::atomic::Ordering::Relaxed);
}

/// After sleeping or shutting down: go on with what was downloading
/// (Settings → Downloads), or leave it paused.
static GO_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// The PC sleeps, or it just woke up and there is no connection yet.
static ASLEEP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// When it last woke up (Unix seconds).
static WOKE_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The worker, for what the system tells Ferry (see `sleep`, `goodbye`).
static WORKER: std::sync::OnceLock<Sender<Cmd>> = std::sync::OnceLock::new();
/// Set once the worker has saved everything and closed aria2.
static DONE: (std::sync::Mutex<bool>, std::sync::Condvar) = (std::sync::Mutex::new(false), std::sync::Condvar::new());

pub fn set_go_on(on: bool) {
    GO_ON.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Everything waits for the connection to come back after sleeping.
pub fn asleep() -> bool {
    ASLEEP.load(std::sync::atomic::Ordering::Relaxed)
}

/// The system is about to sleep: returns once the downloads are paused and
/// saved. Windows gives two seconds for it.
pub fn sleep() {
    let (tx, rx) = std::sync::mpsc::channel();
    if WORKER.get().is_some_and(|w| w.send(Cmd::Sleep(tx)).is_ok()) {
        let _ = rx.recv_timeout(Duration::from_millis(1800));
    }
}

pub fn woke() {
    if let Some(w) = WORKER.get() {
        let _ = w.send(Cmd::Woke);
    }
}

/// The session ends: returns once everything is saved and aria2 is closed.
/// Windows gives five seconds for it.
pub fn goodbye() {
    if WORKER.get().is_some_and(|w| w.send(Cmd::Quit).is_ok()) {
        if let Ok(d) = DONE.0.lock() {
            let _ = DONE.1.wait_timeout_while(d, Duration::from_millis(4500), |d| !*d);
        }
    }
}

/// Is there a way out to the internet? Only asks the system for the route:
/// nothing is sent.
fn online() -> bool {
    [("0.0.0.0:0", "1.1.1.1:53"), ("[::]:0", "[2606:4700:4700::1111]:53")]
        .iter()
        .any(|(from, to)| std::net::UdpSocket::bind(from).and_then(|s| s.connect(to)).is_ok())
}

/// Did the PC wake up a moment ago? What was asked over the old connection
/// fails then, without meaning anything.
fn just_woke() -> bool {
    asleep() || now().saturating_sub(WOKE_AT.load(std::sync::atomic::Ordering::Relaxed)) < 90
}

/// aria2 error codes worth another try: unknown, timeout, network problem,
/// name resolution, bad HTTP response (often 5xx) and server overloaded.
fn retryable(code: &str) -> bool {
    matches!(code, "1" | "2" | "6" | "19" | "22" | "29")
}

/// The server answered "no" (HTTP 4xx such as 403 or 404): trying again
/// won't change that, except for "timeout" (408) and "too many" (429).
fn refused(error: &str) -> bool {
    let e = error.trim();
    e.strip_prefix("HTTP ")
        .and_then(|c| c.get(..3))
        .and_then(|c| c.parse::<u32>().ok())
        .is_some_and(|c| (400..500).contains(&c) && c != 408 && c != 429)
}

/// What to do with a link once the debrid service has answered.
#[derive(Clone)]
pub struct Job {
    pub url: String,
    pub dir: String,
    pub out: String,
    pub conns: u32,
    pub overwrite: bool,
    pub paused: bool,
    pub sort_base: Option<String>,
    /// A .torrent file: downloaded peer to peer if no debrid service has it.
    pub torrent: Option<PathBuf>,
    /// Only these files of what the service gives (name, size; 0 = any size).
    pub want: Vec<(String, u64)>,
    /// The debrid service whose links these are (its id), empty = none.
    pub via: String,
    /// The same torrent packed in one archive by another service: downloaded
    /// instead when every file is picked (one file instead of many).
    pub packed: Option<(Vec<crate::debrid::Link>, crate::debrid::Svc)>,
    /// The torrent row its files go under (id, name), see Rec::group.
    pub group: Option<(String, String)>,
}

pub struct Aria2 {
    child: Child,
    url: String,
    secret: String,
    agent: ureq::Agent,
}

/// Where to find the aria2 binary: aria2-next.exe ships next to ferry.exe
/// (see ROADMAP.md "Cómo compilar"), unless a newer one was downloaded for an
/// AppImage.
pub fn find_binary() -> Option<PathBuf> {
    if let Some(p) = crate::engine::home_copy() {
        return Some(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for n in ["aria2-next.exe", "aria2c.exe", "aria2-next", "aria2c"] {
                let p = dir.join(n);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    if let Ok(p) = std::env::var("FERRY_ARIA2").or_else(|_| std::env::var("NIMBO_ARIA2")) {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(path) = std::env::var("PATH") {
        for d in std::env::split_paths(&path) {
            for n in ["aria2c.exe", "aria2c"] {
                let p = d.join(n);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn random_hex() -> String {
    let mut s = String::new();
    for _ in 0..2 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(Instant::now().elapsed().as_nanos() ^ std::process::id() as u128);
        s.push_str(&format!("{:016x}", h.finish()));
    }
    s
}

fn num(v: &Value) -> u64 {
    v.as_str().and_then(|s| s.parse().ok()).unwrap_or(0)
}

fn parse_item(v: &Value) -> Item {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let file0 = v.get("files").and_then(|f| f.get(0));
    let path = file0
        .and_then(|f| f.get("path"))
        .and_then(|p| p.as_str())
        .unwrap_or("")
        .to_string();
    let uri = file0
        .and_then(|f| f.get("uris"))
        .and_then(|u| u.get(0))
        .and_then(|u| u.get("uri"))
        .and_then(|u| u.as_str())
        .unwrap_or("");
    let bt_name = v
        .get("bittorrent")
        .and_then(|b| b.get("info"))
        .and_then(|i| i.get("name"))
        .and_then(|n| n.as_str());
    let name = if let Some(n) = bt_name {
        n.to_string()
    } else if !path.is_empty() {
        path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string()
    } else if !uri.is_empty() {
        let last = uri.split(['?', '#']).next().unwrap_or(uri);
        let last = last.trim_end_matches('/').rsplit('/').next().unwrap_or(last);
        if last.is_empty() { uri.to_string() } else { last.to_string() }
    } else {
        s("gid")
    };
    Item {
        gid: s("gid"),
        name,
        status: s("status"),
        total: num(&v["totalLength"]),
        done: num(&v["completedLength"]),
        speed: num(&v["downloadSpeed"]),
        path,
        dir: s("dir"),
        error: s("errorMessage"),
        url: uri.to_string(),
        added: 0,
        finished: 0,
        conns: 0,
        connections: num(&v["connections"]) as u32,
        followed_by: v.get("followedBy").and_then(|f| f.get(0)).and_then(|g| g.as_str()).map(str::to_string),
        limit: 0,
        code: s("errorCode"),
        torrent: v.get("bittorrent").is_some(),
        info_hash: s("infoHash"),
        via: String::new(),
        group: String::new(),
        files: (0, 0),
        archive: false,
        extract: String::new(),
        up_len: num(&v["uploadLength"]),
        up_speed: num(&v["uploadSpeed"]),
        seeds: num(&v["numSeeders"]) as u32,
        trackers: v
            .pointer("/bittorrent/announceList")
            .and_then(|l| l.as_array())
            .map(|l| l.iter().filter_map(|t| t.as_array()).map(|t| t.len() as u32).sum())
            .unwrap_or(0),
        seeder: s("seeder") == "true",
        prio: 0,
        hoster: false,
    }
}

const KEYS: [&str; 17] = [
    "gid", "status", "totalLength", "completedLength", "downloadSpeed",
    "files", "dir", "errorMessage", "bittorrent", "errorCode", "connections", "followedBy", "infoHash",
    "uploadLength", "uploadSpeed", "numSeeders", "seeder",
];

/// Settings → Downloads → Torrents.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TorrentOpts {
    /// Find peers without trackers (DHT) and through other peers (PEX).
    pub dht: bool,
    pub pex: bool,
    /// Only encrypted connections with peers.
    pub crypto: bool,
    /// Keep sharing once the files are done, until this ratio (uploaded ÷
    /// size) or for these hours (0 = no time limit), whichever comes first.
    pub seed: bool,
    pub ratio: u32,
    pub hours: u32,
}

impl Default for TorrentOpts {
    fn default() -> Self {
        TorrentOpts { dht: true, pex: true, crypto: false, seed: false, ratio: 1, hours: 0 }
    }
}

static TORRENT: std::sync::Mutex<TorrentOpts> = std::sync::Mutex::new(TorrentOpts { dht: true, pex: true, crypto: false, seed: false, ratio: 1, hours: 0 });

/// New torrent settings; true when they differ (aria2 needs a restart to
/// use them, see Cmd::RestartEngine).
pub fn set_torrent(o: TorrentOpts) -> bool {
    TORRENT.lock().map(|mut t| std::mem::replace(&mut *t, o) != o).unwrap_or(false)
}

/// aria2's options for them.
fn torrent_args() -> Vec<String> {
    let o = TORRENT.lock().map(|t| *t).unwrap_or_default();
    let mut v = vec![
        format!("--enable-dht={}", o.dht),
        format!("--enable-dht6={}", o.dht),
        format!("--enable-peer-exchange={}", o.pex),
    ];
    if o.crypto {
        v.push("--bt-require-crypto=true".into());
        v.push("--bt-min-crypto-level=arc4".into());
    }
    if o.seed {
        v.push(format!("--seed-ratio={}.0", o.ratio.max(1)));
        if o.hours > 0 {
            v.push(format!("--seed-time={}", o.hours * 60));
        }
    } else {
        // Done when the files are complete (nothing shared afterwards).
        v.push("--seed-time=0".into());
    }
    v
}

/// Torrents sharing after they finished: their upload, by gid (they show
/// as done in the list, see merge).
static SHARING: std::sync::Mutex<Option<HashMap<String, (u64, u64, u32)>>> = std::sync::Mutex::new(None);

impl Aria2 {
    /// `failed`: downloads that failed and are only kept to go on from there
    /// if the user tries again (see `keeps_partial`).
    pub fn start(bin: &Path, data_dir: &Path, download_dir: &str, failed: &[String]) -> Result<Self, String> {
        std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        let session = data_dir.join("ferry.session");
        let old = data_dir.join("nimbo.session");
        if !session.exists() && old.exists() {
            let _ = std::fs::rename(&old, &session);
        }
        if !session.exists() {
            std::fs::write(&session, b"").map_err(|e| e.to_string())?;
        }
        if let Some(text) = std::fs::read_to_string(&session).ok().and_then(|s| pause_failed(&s, failed)) {
            let _ = std::fs::write(&session, text);
        }
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map_err(|e| e.to_string())?
            .port();
        let secret = random_hex();
        let session = session.to_string_lossy().to_string();

        let mut cmd = Command::new(bin);
        cmd.args([
            "--enable-rpc=true".to_string(),
            "--rpc-listen-all=false".to_string(),
            format!("--rpc-listen-port={port}"),
            format!("--rpc-secret={secret}"),
            format!("--input-file={session}"),
            format!("--save-session={session}"),
            "--save-session-interval=30".to_string(),
            format!("--stop-with-process={}", std::process::id()),
            format!("--dir={download_dir}"),
            "--continue=false".to_string(),
            "--max-concurrent-downloads=5".to_string(),
            "--split=16".to_string(),
            "--max-connection-per-server=16".to_string(),
            "--min-split-size=1M".to_string(),
            "--file-allocation=none".to_string(),
            // Retry a dropped connection a few times before giving up.
            "--max-tries=5".to_string(),
            "--retry-wait=3".to_string(),
            "--auto-file-renaming=true".to_string(),
            "--console-log-level=error".to_string(),
            "--summary-interval=0".to_string(),
            // Keep .torrent links in memory.
            "--follow-torrent=mem".to_string(),
        ]);
        // Torrents: DHT, PEX, encryption, and sharing or not once done.
        cmd.args(torrent_args());
        // aria2-next keeps resume data in a state folder instead of .aria2
        // files next to each download; keep it with Ferry's own data.
        let is_next = bin.file_name().map(|n| n.to_string_lossy().contains("aria2-next")).unwrap_or(false);
        if is_next {
            cmd.arg(format!("--state-dir={}", data_dir.join("state").to_string_lossy()));
        }
        cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        crate::sys::hide_console(&mut cmd);
        let child = cmd.spawn().map_err(|e| format!("aria2 did not start: {e}"))?;
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(5)).build();
        let mut a = Aria2 { child, url: format!("http://127.0.0.1:{port}/jsonrpc"), secret, agent };

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if a.call("aria2.getVersion", vec![]).is_ok() {
                return Ok(a);
            }
            if let Ok(Some(st)) = a.child.try_wait() {
                return Err(crate::i18n::trf("aria2 closed as it started ({})", &[&st]));
            }
            if Instant::now() > deadline {
                a.kill();
                return Err(crate::tr("aria2 didn't answer in time"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn token(&self) -> Value {
        json!(format!("token:{}", self.secret))
    }

    fn post(&self, body: Value) -> Result<Value, String> {
        let resp: Value = match self.agent.post(&self.url).send_json(body) {
            Ok(r) => r.into_json().map_err(|e| e.to_string())?,
            Err(ureq::Error::Status(_, r)) => r.into_json().map_err(|e| e.to_string())?,
            Err(e) => return Err(e.to_string()),
        };
        if let Some(err) = resp.get("error") {
            return Err(err.get("message").and_then(|m| m.as_str()).unwrap_or("error").to_string());
        }
        Ok(resp["result"].clone())
    }

    pub fn call(&self, method: &str, params: Vec<Value>) -> Result<Value, String> {
        let mut p = vec![self.token()];
        p.extend(params);
        self.post(json!({"jsonrpc": "2.0", "id": "n", "method": method, "params": p}))
    }

    /// Runs several calls in one HTTP request. Each result is Ok(value) or Err(message).
    pub fn multicall(&self, calls: Vec<(&str, Vec<Value>)>) -> Result<Vec<Result<Value, String>>, String> {
        let list: Vec<Value> = calls
            .into_iter()
            .map(|(m, ps)| {
                let mut p = vec![self.token()];
                p.extend(ps);
                json!({"methodName": m, "params": p})
            })
            .collect();
        let res = self.post(json!({"jsonrpc": "2.0", "id": "m", "method": "system.multicall", "params": [list]}))?;
        Ok(res
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|r| match r.as_array().and_then(|a| a.first()) {
                Some(v) => Ok(v.clone()),
                None => Err(r.get("faultString").and_then(|s| s.as_str()).unwrap_or("error").to_string()),
            })
            .collect())
    }

    pub fn poll(&self) -> Result<Snapshot, String> {
        let keys = json!(KEYS);
        let r = self.multicall(vec![
            ("aria2.tellActive", vec![keys.clone()]),
            ("aria2.tellWaiting", vec![json!(0), json!(20000), keys.clone()]),
            ("aria2.tellStopped", vec![json!(0), json!(1000), keys]),
            ("aria2.getGlobalStat", vec![]),
        ])?;
        let list = |i: usize| -> Vec<Item> {
            r.get(i)
                .and_then(|x| x.as_ref().ok())
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(parse_item).collect())
                .unwrap_or_default()
        };
        let mut items = list(0);
        items.extend(list(1));
        let mut stopped = list(2);
        stopped.reverse(); // most recently finished first
        // Clean up results of downloads the user removed.
        let removed: Vec<String> = stopped.iter().filter(|i| i.status == "removed").map(|i| i.gid.clone()).collect();
        if !removed.is_empty() {
            let _ = self.multicall(removed.iter().map(|g| ("aria2.removeDownloadResult", vec![json!(g)])).collect());
        }
        items.extend(stopped.into_iter().filter(|i| i.status != "removed"));
        let stat = r.get(3).and_then(|x| x.as_ref().ok()).cloned().unwrap_or(Value::Null);
        Ok(Snapshot {
            items,
            down: num(&stat["downloadSpeed"]),
            up: num(&stat["uploadSpeed"]),
            error: None,
            pick: vec![],
            members: HashMap::new(),
        })
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    pub fn shutdown(&mut self) {
        let _ = self.call("aria2.saveSession", vec![]);
        let _ = self.call("aria2.forceShutdown", vec![]);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.kill();
    }
}

/// A file name from outside (a server, a debrid service, a torrent, the
/// browser) made safe to save inside the download folder: subfolders stay
/// ("Disc 1/cover.jpg") but not "..", drives, absolute paths, streams
/// (":") or characters Windows doesn't allow.
pub(crate) fn safe_out(out: &str) -> String {
    out.split(['/', '\\'])
        .map(|part| {
            let p: String = part.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')).collect();
            p.trim().trim_end_matches(['.', ' ']).to_string()
        })
        .filter(|p| !p.is_empty() && p != "." && p != "..")
        .collect::<Vec<_>>()
        .join("/")
}

/// Hands a link to aria2 and puts it in the list.
///
/// `partial`: the file an earlier try left half done, to go on from there. Only
/// one that aria2 still remembers (see `add_again`): of any other it would
/// take the missing pieces for good ones.
#[allow(clippy::too_many_arguments)]
fn add_one(a: &Aria2, hist: &mut History, url: &str, dir: &str, out: &str, conns: u32, overwrite: bool, paused: bool, origin: &str, partial: Option<&Path>) -> Option<String> {
    let conns = conns.clamp(1, 16);
    let out = &safe_out(out);
    let mut opts = json!({
        "dir": dir,
        "split": conns.to_string(),
        "max-connection-per-server": conns.to_string(),
    });
    if !out.is_empty() {
        opts["out"] = json!(out);
    }
    let partial = partial.and_then(|p| Some((p.parent()?.to_str()?, p.file_name()?.to_str()?)));
    if let Some((folder, name)) = partial {
        opts["dir"] = json!(folder);
        opts["out"] = json!(name);
        opts["continue"] = json!("true");
    }
    if overwrite {
        // Replace the existing file instead of saving as name.1.ext
        opts["allow-overwrite"] = json!("true");
    }
    if paused {
        opts["pause"] = json!("true");
    } else if url.starts_with("magnet:") {
        // Stop once the metadata is in, so the files can be picked first.
        opts["pause-metadata"] = json!("true");
    }
    // A checksum typed in New download: aria2 checks the file when it ends.
    if let Some(c) = take_checksum(url, origin) {
        opts["checksum"] = json!(c);
        // With a checksum aria2 checks an existing file of that name and
        // writes into it instead of saving as name.1.ext, so pick the free
        // name here when the old file must be kept.
        if !overwrite && partial.is_none() {
            let name = if out.is_empty() { name_from_url(url) } else { out.to_string() };
            if let Some(free) = free_name(dir, &name) {
                opts["out"] = json!(free);
            }
        }
    }
    // Sent by the browser extension: the browser's cookies, page and user agent.
    if let Some(x) = browser_extra(url) {
        if !x.cookie.is_empty() {
            opts["header"] = json!([format!("Cookie: {}", x.cookie)]);
        }
        if !x.referer.is_empty() {
            opts["referer"] = json!(x.referer);
        }
        if !x.user_agent.is_empty() {
            opts["user-agent"] = json!(x.user_agent);
        }
    }
    let meta = opts.get("pause-metadata").is_some();
    if let Ok(Value::String(gid)) = a.call("aria2.addUri", vec![json!([url]), opts]) {
        if meta {
            if let Ok(mut m) = META.lock() {
                m.push(gid.clone());
            }
            note_held(url, &gid);
        }
        hist.insert(Rec {
            gid: gid.clone(),
            url: url.to_string(),
            dir: dir.to_string(),
            out: out.to_string(),
            conns,
            added: now(),
            status: "waiting".into(),
            origin: origin.to_string(),
            ask: meta,
            tries: if origin.is_empty() { 0 } else { debrid_tries(origin) },
            ..Default::default()
        });
        return Some(gid);
    }
    None
}

/// Adds a .torrent file (peer to peer).
fn add_torrent(a: &Aria2, hist: &mut History, path: &Path, dir: &str, conns: u32, paused: bool) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut opts = json!({ "dir": dir });
    if paused {
        opts["pause"] = json!("true");
    }
    // Files picked before adding it; the rest are not downloaded.
    let select = crate::torrent::take_selection(path).map(|(idx, _)| idx.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")).unwrap_or_default();
    if !select.is_empty() {
        opts["select-file"] = json!(select);
    }
    let name = crate::torrent::parse(&data).map(|t| t.name).unwrap_or_default();
    let gid = a.call("aria2.addTorrent", vec![json!(crate::net::b64(&data)), json!([]), opts])?;
    let gid = gid.as_str().ok_or("no gid")?.to_string();
    hist.insert(Rec {
        gid,
        url: path.to_string_lossy().to_string(),
        dir: dir.to_string(),
        conns: conns.clamp(1, 16),
        added: now(),
        name,
        status: "waiting".into(),
        select,
        ..Default::default()
    });
    Ok(())
}

/// A download that could not even start: shown as failed with the reason.
fn failed(hist: &mut History, gid: String, url: &str, dir: &str, name: String, conns: u32, error: String) {
    let t = now();
    hist.insert(Rec {
        gid,
        url: url.to_string(),
        dir: dir.to_string(),
        conns,
        added: t,
        finished: t,
        name,
        status: "error".into(),
        error,
        ..Default::default()
    });
}

/// Is this a link a debrid service might handle?
pub(crate) fn debrid_candidate(url: &str) -> bool {
    let l = url.to_ascii_lowercase();
    crate::debrid::active() && (l.starts_with("http://") || l.starts_with("https://") || l.starts_with("magnet:")) && crate::debrid::wants(url)
}

/// An id for a row aria2 doesn't know. With the time in it: one from before
/// a restart may still be in the list, and the same id would replace it.
fn own_id(prefix: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!("{prefix}{:08x}{:05x}", now() & 0xffff_ffff, NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) & 0xfffff)
}

/// A name for a link until the service gives one.
fn link_name(url: &str) -> String {
    if crate::debrid::is_folder(url) { crate::debrid::folder_name(url) } else { name_from_url(url) }
}

/// Shows the link as "Getting link…" and asks the services in the background.
fn start_resolve(hist: &mut History, me: &Sender<Cmd>, job: Job) {
    let ph = own_id("dbr");
    note_held(&job.url, &ph);
    hist.insert(Rec {
        gid: ph.clone(),
        url: job.url.clone(),
        origin: job.url.clone(),
        dir: job.dir.clone(),
        out: job.out.clone(),
        conns: job.conns,
        added: now(),
        name: if job.out.is_empty() { link_name(&job.url) } else { job.out.clone() },
        status: "resolving".into(),
        group: job.group.as_ref().map(|g| g.0.clone()).unwrap_or_default(),
        group_name: job.group.as_ref().map(|g| g.1.clone()).unwrap_or_default(),
        ..Default::default()
    });
    resolve_again(me, ph, job);
}

/// Debrid links being tried again: (hoster link, tries so far, the service
/// to ask last this time).
static DEBRID_TRIES: std::sync::Mutex<Vec<(String, u32, String)>> = std::sync::Mutex::new(Vec::new());

/// Tries so far for a debrid link being tried again (0 if it isn't).
fn debrid_tries(origin: &str) -> u32 {
    DEBRID_TRIES.lock().ok().and_then(|d| d.iter().find(|x| x.0 == origin).map(|x| x.1)).unwrap_or(0)
}

/// What the group of a hoster folder's files starts with. Each of them has a
/// link of its own, unlike the files of a torrent.
const FOLDER: &str = "folder-";

/// Can this debrid download be tried again with a new link? A hoster's link,
/// not one file of a torrent (that would bring the whole torrent back).
fn debrid_retry_ok(r: &Rec) -> bool {
    !r.origin.is_empty() && (r.group.is_empty() || r.group.starts_with(FOLDER)) && !r.origin.to_ascii_lowercase().starts_with("magnet:") && !crate::torrent::is_file(&r.origin)
}

/// Asks the services in the background for the link behind `ph`.
fn resolve_again(me: &Sender<Cmd>, ph: String, job: Job) {
    let me = me.clone();
    let last = DEBRID_TRIES.lock().ok().and_then(|d| d.iter().find(|x| x.0 == job.url).map(|x| x.2.clone())).unwrap_or_default();
    std::thread::spawn(move || {
        // A long list or a big folder: the services refuse too many calls
        // at once, so the rest wait their turn.
        static ASKING: (std::sync::Mutex<u32>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());
        struct Turn;
        impl Drop for Turn {
            fn drop(&mut self) {
                *ASKING.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
                ASKING.1.notify_one();
            }
        }
        let mut n = ASKING.0.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= 6 {
            n = ASKING.1.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        drop(n);
        let _turn = Turn;
        let outcome = crate::debrid::resolve_with(&job.url, crate::debrid::Svc::from_id(&last));
        let _ = me.send(Cmd::Resolved { ph, job, outcome });
    });
}

/// The job to ask the services again for a download in the list.
fn job_of(r: &Rec) -> Job {
    Job {
        url: if r.origin.is_empty() { r.url.clone() } else { r.origin.clone() },
        // The service gives the torrent's folders again: start from the base.
        dir: if r.base.is_empty() { r.dir.clone() } else { r.base.clone() },
        out: r.out.clone(),
        conns: r.conns,
        overwrite: false,
        paused: false,
        sort_base: None,
        torrent: None,
        want: vec![],
        via: String::new(),
        packed: None,
        group: r.group.starts_with(FOLDER).then(|| (r.group.clone(), r.group_name.clone())),
    }
}

/// Is this link from the service one of the files wanted? Same file name,
/// and the same size when both sizes are known. When both sides know the
/// file's folders, those must match too (two cover.jpg in Disc 1 and Disc 2).
fn wanted(l: &crate::debrid::Link, want: &[(String, u64)]) -> bool {
    let norm = |n: &str| n.replace('\\', "/").trim_matches('/').to_lowercase();
    let base = |n: &str| norm(n).rsplit('/').next().unwrap_or("").to_string();
    let name = base(&l.name);
    let path = norm(&l.path);
    want.iter().any(|(n, size)| {
        let w = norm(n);
        let same_place = !path.contains('/') || !w.contains('/') || path.ends_with(&w) || w.ends_with(&path);
        base(n) == name && same_place && (*size == 0 || l.size == 0 || *size == l.size)
    })
}

/// Links some of which aren't direct yet (see debrid::finish): shows `ph`
/// as "Getting link…" while the service makes them direct, then they come
/// back as Resolved, wanting just these files (so nothing is asked again).
fn finish_links(hist: &mut History, me: &Sender<Cmd>, ph: String, mut job: Job, links: Vec<crate::debrid::Link>, name: String, added: u64) {
    hist.insert(Rec {
        gid: ph.clone(),
        url: job.url.clone(),
        origin: job.url.clone(),
        dir: job.dir.clone(),
        out: job.out.clone(),
        conns: job.conns,
        added,
        name,
        status: "resolving".into(),
        via: job.via.clone(),
        ..Default::default()
    });
    job.want = links.iter().map(|l| (if l.path.is_empty() { l.name.clone() } else { l.path.clone() }, l.size)).collect();
    job.torrent = None;
    let me = me.clone();
    let svc = links.iter().find_map(|l| l.svc).or_else(|| crate::debrid::Svc::from_id(&job.via));
    std::thread::spawn(move || {
        let outcome = match (crate::debrid::finish(links), svc) {
            (Ok(v), Some(svc)) if !v.is_empty() => crate::debrid::Outcome::Links(v, svc, None),
            (Ok(v), None) if !v.is_empty() => crate::debrid::Outcome::Failed(crate::tr("no service")),
            (Ok(_), _) => crate::debrid::Outcome::Failed(crate::tr("no files")),
            (Err(e), _) => crate::debrid::Outcome::Failed(e),
        };
        let _ = me.send(Cmd::Resolved { ph, job, outcome });
    });
}

/// Hands the service's links to aria2.
fn add_links(a: &Aria2, hist: &mut History, job: &Job, links: Vec<crate::debrid::Link>) {
    // The name typed in the Add window wins over the service's,
    // unless it was only guessed from the hoster link.
    let typed = !job.out.is_empty() && job.out != crate::guess_name(&job.url);
    let single = links.len() == 1;
    for l in links {
        let out = if single && typed { job.out.clone() } else { l.name.clone() };
        let dir = match &job.sort_base {
            Some(base) if !out.is_empty() => crate::target_dir(base, &out, true),
            _ => job.dir.clone(),
        };
        // Files of a torrent go in its folders, as peer to peer.
        let base = dir.clone();
        let dir = match folder_of(&l.path) {
            Some(sub) => std::path::Path::new(&dir).join(sub).to_string_lossy().to_string(),
            None => dir,
        };
        // The service's limits: connections for this file, and downloads at
        // once (the rest wait, paused, for a free slot).
        let conns = crate::debrid::conns_for(job.conns, l.chunks);
        let wait = !job.paused && crate::debrid::slot(&job.via, &job.url).is_some_and(|(key, n)| busy(hist, &key) >= n as usize);
        add_one(a, hist, &l.url, &dir, &out, conns, job.overwrite, job.paused || wait, &job.url, None);
        // Size from the service, so the list shows it before aria2 knows.
        if let Some(r) = hist.recs.last_mut().filter(|r| r.url == l.url) {
            if r.total == 0 {
                r.total = l.size;
            }
            r.via = job.via.clone();
            r.slot = wait;
            if base != dir {
                r.base = base.clone();
            }
            if let Some((id, name)) = &job.group {
                r.group = id.clone();
                r.group_name = name.clone();
            }
        }
    }
}

/// Several files of one torrent: they go under one row in the list.
fn group_job(job: &mut Job, ph: &str, name: &str, links: usize) {
    if job.group.is_none() && links > 1 {
        job.group = Some((format!("{ph}-{:x}", now()), name.to_string()));
    }
}

/// The folders of a file's path inside a torrent ("Pack/Disc 1/a.jpg" ->
/// "Pack\Disc 1"), safe to join to the download folder: no "..", no
/// drive, no characters Windows refuses.
fn folder_of(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = path.split(['/', '\\']).collect();
    parts.pop();
    let clean: Vec<String> = parts
        .into_iter()
        .map(|p| p.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect::<String>())
        .map(|p| p.trim().trim_end_matches('.').to_string())
        .filter(|p| !p.is_empty() && p != "." && p != "..")
        .collect();
    (!clean.is_empty()).then(|| clean.join(crate::sys::SEP))
}

/// Keeps a cached magnet's links in the list as "choosing" (shown paused)
/// and, with `ask`, asks which files to download.
fn offer(hist: &mut History, ph: String, job: Job, links: Vec<crate::debrid::Link>, old: &Rec, ask: bool) {
    let name = if old.name.is_empty() { name_from_url(&job.url) } else { old.name.clone() };
    hist.insert(Rec {
        gid: ph.clone(),
        url: job.url.clone(),
        origin: job.url.clone(),
        dir: job.dir.clone(),
        out: job.out.clone(),
        conns: job.conns,
        added: if old.added > 0 { old.added } else { now() },
        name: name.clone(),
        total: links.iter().map(|l| l.size).sum(),
        status: "choosing".into(),
        ask,
        via: job.via.clone(),
        ..Default::default()
    });
    if ask {
        note_pick(&ph, &job.url);
        if let Ok(mut q) = ASK_NEXT.lock() {
            q.push((ph.clone(), name));
        }
    }
    if let Ok(mut o) = OFFERS.lock() {
        o.retain(|x| x.0 != ph);
        o.push((ph, job, links));
    }
}

/// Downloads these files of a hoster's folder, each by its own link, under
/// one row in the list.
fn start_folder(hist: &mut History, me: &Sender<Cmd>, gid: &str, job: &Job, links: Vec<crate::debrid::Link>, name: &str) {
    let group = (links.len() > 1).then(|| (format!("{FOLDER}{gid}-{:x}", now()), name.to_string()));
    for l in links {
        crate::debrid::share_password(&job.url, &l.url);
        let dir = match &job.sort_base {
            Some(base) if !l.name.is_empty() => crate::target_dir(base, &l.name, true),
            _ => job.dir.clone(),
        };
        let one = Job { url: l.url, dir, out: l.name, conns: job.conns, overwrite: job.overwrite, paused: job.paused, sort_base: job.sort_base.clone(), torrent: None, want: vec![], via: String::new(), packed: None, group: group.clone() };
        start_resolve(hist, me, one);
        if let Some(r) = hist.recs.last_mut() {
            r.total = l.size;
        }
    }
}

fn take_offer(gid: &str) -> Option<(Job, Vec<crate::debrid::Link>)> {
    let mut o = OFFERS.lock().ok()?;
    let i = o.iter().position(|x| x.0 == gid)?;
    let (_, job, links) = o.remove(i);
    Some((job, links))
}

/// The files of an offer, as the file list shows them.
fn offer_files(gid: &str) -> Vec<TFile> {
    let o = OFFERS.lock().map(|o| o.iter().find(|x| x.0 == gid).map(|x| x.2.clone())).ok().flatten();
    o.unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, l)| TFile { index: i + 1, path: if !l.path.is_empty() { l.path } else if !l.name.is_empty() { l.name } else { name_from_url(&l.url) }, size: l.size, selected: true })
        .collect()
}

/// The torrent packed in one archive, for when every file is picked: one
/// download instead of many. Its service becomes the job's.
fn take_packed(job: &mut Job) -> Option<Vec<crate::debrid::Link>> {
    let (links, svc) = job.packed.take()?;
    job.via = svc.id().to_string();
    Some(links)
}

/// Downloads the picked files of an offer (all if `idx` is empty). False
/// when `gid` isn't an offer.
fn start_offered(a: &Aria2, hist: &mut History, me: &Sender<Cmd>, gid: &str, idx: &[usize]) -> bool {
    let Some((mut job, links)) = take_offer(gid) else { return false };
    if crate::debrid::is_folder(&job.url) {
        let name = hist.get(gid).map(|r| r.name.clone()).unwrap_or_default();
        hist.remove(gid);
        let links = links.into_iter().enumerate().filter(|(i, _)| idx.is_empty() || idx.contains(&(i + 1))).map(|(_, l)| l).collect();
        start_folder(hist, me, gid, &job, links, &name);
        return true;
    }
    let all = idx.is_empty() || (1..=links.len()).all(|i| idx.contains(&i));
    let packed = if all && links.len() > 1 { take_packed(&mut job) } else { None };
    let links: Vec<_> = if let Some(p) = packed {
        p
    } else if idx.is_empty() {
        links
    } else {
        links.into_iter().enumerate().filter(|(i, _)| idx.contains(&(i + 1))).map(|(_, l)| l).collect()
    };
    let old = hist.get(gid).cloned().unwrap_or_default();
    hist.remove(gid);
    if crate::debrid::unfinished(&links) {
        finish_links(hist, me, gid.to_string(), job, links, old.name, old.added);
    } else {
        group_job(&mut job, gid, &old.name, links.len());
        add_links(a, hist, &job, links);
    }
    true
}

fn handle(a: &Aria2, hist: &mut History, status: &HashMap<String, String>, me: &Sender<Cmd>, cmd: Cmd) {
    let st = |g: &String| status.get(g).map(|s| s.as_str()).unwrap_or("");
    // A torrent row acts on all its files.
    let cmd = match cmd {
        Cmd::Pause(g) => Cmd::Pause(expand(hist, g)),
        Cmd::Resume(g) => Cmd::Resume(expand(hist, g)),
        Cmd::Remove(g, files) => Cmd::Remove(expand(hist, g), files),
        Cmd::Retry(g) => Cmd::Retry(expand(hist, g)),
        Cmd::Cancel(g) => Cmd::Cancel(expand(hist, g)),
        Cmd::LimitItems(g, l) => Cmd::LimitItems(expand(hist, g), l),
        Cmd::SetPrio(g, p) => Cmd::SetPrio(expand(hist, g), p),
        c => c,
    };
    // Video downloads are yt-dlp's, not aria2's.
    let Some(cmd) = crate::video::handle(hist, cmd) else { return };
    match cmd {
        Cmd::AddVideo { url, id, title, dir, opts, total, paused } => {
            crate::video::add(hist, &url, &id, &title, &dir, &crate::video::Opts::decode(&opts), total, paused);
        }
        Cmd::Add { urls, name, conns, dir, overwrite, paused, sort_base } => {
            let single = urls.len() == 1;
            for u in urls {
                let out = if single { name.clone().unwrap_or_default() } else { String::new() };
                if crate::torrent::is_file(&u) {
                    // A .torrent: a debrid service that already has it gives
                    // direct links; otherwise it goes peer to peer.
                    let path = crate::torrent::path_of(&u);
                    let parsed = std::fs::read(&path).ok().and_then(|d| crate::torrent::parse(&d));
                    match parsed {
                        Some(t) if crate::debrid::active() && crate::debrid::torrents() => {
                            let job = Job { url: t.magnet, dir: dir.clone(), out: String::new(), conns, overwrite, paused, sort_base: sort_base.clone(), torrent: Some(path), want: vec![], via: String::new(), packed: None, group: None };
                            start_resolve(hist, me, job);
                            if let Some(r) = hist.recs.last_mut() {
                                r.name = t.name;
                            }
                        }
                        _ => {
                            if let Err(e) = add_torrent(a, hist, &path, &dir, conns, paused) {
                                let gid = own_id("bad");
                                failed(hist, gid, &u, &dir, name_from_url(&u), conns, e);
                            }
                        }
                    }
                } else if crate::debrid::is_folder(&u) && !crate::debrid::active() {
                    // Without a service it would only download a web page.
                    let gid = own_id("fol");
                    failed(hist, gid, &u, &dir, link_name(&u), conns, crate::debrid::no_folder_service());
                } else if debrid_candidate(&u) {
                    let job = Job { url: u, dir: dir.clone(), out, conns, overwrite, paused, sort_base: sort_base.clone(), torrent: None, want: vec![], via: String::new(), packed: None, group: None };
                    start_resolve(hist, me, job);
                } else {
                    add_one(a, hist, &u, &dir, &out, conns, overwrite, paused, "", None);
                }
            }
        }
        Cmd::Resolved { ph, job, outcome } => {
            // Removed from the list while we waited: forget it.
            let Some(old) = hist.get(&ph).cloned() else { return };
            hist.remove(&ph);
            use crate::debrid::Outcome;
            // A new link for one that came from a service, and none answered:
            // the hoster's page itself is not the file.
            let unanswered = matches!(outcome, Outcome::NotHandled) && !old.via.is_empty() && job.torrent.is_none() && !job.url.to_ascii_lowercase().starts_with("magnet:");
            // Asked over a connection that sleeping cut.
            let cut = just_woke() && matches!(&outcome, Outcome::Failed(e) if e != crate::debrid::NEEDS_PASSWORD && e != crate::debrid::BAD_PASSWORD);
            if cut || (unanswered && (just_woke() || old.tries < RETRIES.load(std::sync::atomic::Ordering::Relaxed))) {
                let t = now();
                let tries = old.tries + u32::from(!just_woke());
                hist.insert(Rec { status: "error".into(), error: "retry".into(), finished: t, retry_at: t + (5u64 << tries.min(6)), tries, ..old });
                return;
            }
            let outcome = if unanswered { Outcome::Failed(crate::tr("no service")) } else { outcome };
            match outcome {
                Outcome::NotHandled => match &job.torrent {
                    Some(path) => {
                        if let Err(e) = add_torrent(a, hist, path, &job.dir, job.conns, job.paused) {
                            let url = path.to_string_lossy().to_string();
                            failed(hist, ph, &url, &job.dir, name_from_url(&url), job.conns, e);
                        }
                    }
                    None => {
                        add_one(a, hist, &job.url, &job.dir, &job.out, job.conns, job.overwrite, job.paused, "", None);
                    }
                },
                Outcome::Links(mut links, svc, packed) => {
                    let mut job = job;
                    job.via = svc.id().to_string();
                    job.packed = packed;
                    // Only some files wanted (picked in a .torrent, or the one
                    // being tried again): keep those, all of them if none match.
                    let mut want = job.want.clone();
                    if let Some((_, files)) = job.torrent.as_deref().and_then(crate::torrent::take_selection) {
                        want.extend(files);
                    }
                    if !want.is_empty() {
                        let kept: Vec<_> = links.iter().filter(|l| wanted(l, &want)).cloned().collect();
                        if kept.len() == links.len() && links.len() > 1 {
                            // Every file of a .torrent picked: its archive, if a service packed one.
                            if let Some(p) = take_packed(&mut job) {
                                links = p;
                            }
                        } else if !kept.is_empty() {
                            links = kept;
                        }
                    }
                    let magnet = job.url.to_ascii_lowercase().starts_with("magnet:");
                    if crate::debrid::is_folder(&job.url) {
                        // A hoster's folder: ask which of its files.
                        if links.len() > 1 {
                            let ask = old.status == "resolving" || old.ask;
                            offer(hist, ph, job, links, &old, ask);
                        } else {
                            start_folder(hist, me, &ph, &job, links, &old.name);
                        }
                    } else if magnet && job.torrent.is_none() && want.is_empty() && (links.len() > 1 || held(&job.url)) {
                        // A magnet the service had ready, with several files:
                        // ask which ones first, as for one going peer to peer.
                        // A question dismissed before a restart stays dismissed.
                        let ask = old.status == "resolving" || old.ask;
                        offer(hist, ph, job, links, &old, ask);
                    } else if crate::debrid::unfinished(&links) {
                        finish_links(hist, me, ph, job, links, old.name.clone(), old.added);
                    } else if links.len() != 1 || !go_on_with(a, hist, &job, &old, &links[0]) {
                        let name = if old.name.is_empty() { name_from_url(&job.url) } else { old.name.clone() };
                        group_job(&mut job, &ph, &name, links.len());
                        add_links(a, hist, &job, links);
                    }
                }
                Outcome::Failed(e) => {
                    if let Ok(mut d) = DEBRID_TRIES.lock() {
                        d.retain(|x| x.0 != job.url);
                    }
                    if e == crate::debrid::NEEDS_PASSWORD || e == crate::debrid::BAD_PASSWORD {
                        if let Ok(mut q) = ASK_PASSWORD.lock() {
                            q.push(ph.clone());
                        }
                    }
                    let (group, group_name) = job.group.clone().unwrap_or_default();
                    crate::notify::finished(vec![crate::notify::Notice {
                        gid: ph.clone(),
                        name: if job.out.is_empty() { link_name(&job.url) } else { job.out.clone() },
                        path: String::new(),
                        ok: false,
                        error: e.clone(),
                    }]);
                    let t = now();
                    hist.insert(Rec {
                        gid: ph,
                        url: job.url.clone(),
                        origin: job.url.clone(),
                        dir: job.dir,
                        out: job.out.clone(),
                        conns: job.conns,
                        added: t,
                        finished: t,
                        name: if job.out.is_empty() { link_name(&job.url) } else { job.out },
                        status: "error".into(),
                        error: e,
                        group,
                        group_name,
                        ..Default::default()
                    });
                }
            }
        }
        Cmd::Pause(gids) => {
            for g in &gids {
                // Paused by hand: nothing else starts it again.
                if let Some(r) = hist.get_mut(g).filter(|r| r.slot || r.held) {
                    r.slot = false;
                    r.held = false;
                    hist.touch();
                }
            }
            let calls: Vec<_> = gids
                .iter()
                .filter(|g| matches!(st(g), "active" | "waiting"))
                .map(|g| ("aria2.forcePause", vec![json!(g)]))
                .collect();
            if !calls.is_empty() {
                let _ = a.multicall(calls);
            }
        }
        Cmd::Resume(gids) => {
            // A cached magnet whose files weren't picked: ask now (asking the
            // service again first if its links are gone).
            for g in &gids {
                let Some(r) = hist.get_mut(g).filter(|r| r.status == "choosing") else { continue };
                r.ask = true;
                if OFFERS.lock().is_ok_and(|o| o.iter().any(|x| &x.0 == g)) {
                    if let Ok(mut q) = ASK_NEXT.lock() {
                        q.push((g.clone(), r.name.clone()));
                    }
                } else {
                    r.status = "resolving".into();
                    let job = job_of(r);
                    resolve_again(me, g.clone(), job);
                }
                hist.touch();
            }
            // A magnet still stopped by pause-metadata (its question was
            // dismissed) with no files picked: see select_all.
            for g in gids.iter().filter(|g| st(g) == "paused") {
                if hist.get(g).is_some_and(|r| r.url.starts_with("magnet:") && r.select.is_empty()) {
                    select_all(a, g);
                }
            }
            let calls: Vec<_> = gids
                .iter()
                .filter(|g| st(g) == "paused" && !hist.get(g).is_some_and(|r| r.slot))
                .map(|g| ("aria2.unpause", vec![json!(g)]))
                .collect();
            if !calls.is_empty() {
                let _ = a.multicall(calls);
            }
        }
        Cmd::Extract(gid, pw) => crate::extract::by_hand(hist, &gid, pw),
        Cmd::Remove(gids, delete_files) => {
            let files: Vec<String> = if delete_files {
                gids.iter()
                    .filter_map(|g| {
                        let known = hist.get(g).map(|r| r.path.clone()).filter(|p| !p.is_empty());
                        // An unfinished download may not have its path in our history yet.
                        known.or_else(|| file_of(a, g)).map(|p| crate::sys::native(&p))
                    })
                    .collect()
            } else {
                vec![]
            };
            // The torrent's own folders, emptied once its files are gone.
            let folders: Vec<(String, String)> = if delete_files {
                gids.iter().filter_map(|g| hist.get(g)).filter(|r| !r.base.is_empty() && r.base != r.dir).map(|r| (r.dir.clone(), r.base.clone())).collect()
            } else {
                vec![]
            };
            forget_removed(&gids);
            let calls: Vec<_> = gids
                .iter()
                .filter_map(|g| match st(g) {
                    "active" | "waiting" | "paused" => Some(("aria2.forceRemove", vec![json!(g)])),
                    "" => None, // only in our history
                    _ => Some(("aria2.removeDownloadResult", vec![json!(g)])),
                })
                .collect();
            if !calls.is_empty() {
                let _ = a.multicall(calls);
            }
            for g in &gids {
                hist.remove(g);
                take_offer(g);
            }
            if !files.is_empty() {
                std::thread::spawn(move || {
                    erase_files(files);
                    drop_empty(folders);
                });
            }
        }
        Cmd::Cancel(gids) => {
            forget_removed(&gids);
            for g in &gids {
                take_offer(g);
            }
            // Where the partial files are (aria2 knows even before our history does).
            let mut files = vec![];
            for g in &gids {
                if let Ok(v) = a.call("aria2.tellStatus", vec![json!(g), json!(["files", "status"])]) {
                    if v.get("status").and_then(Value::as_str) == Some("complete") {
                        continue; // finished meanwhile: keep it
                    }
                    if let Some(p) = v.pointer("/files/0/path").and_then(Value::as_str) {
                        if !p.is_empty() {
                            files.push(crate::sys::native(&p));
                        }
                    }
                }
                let _ = a.call("aria2.forceRemove", vec![json!(g)]);
                let _ = a.call("aria2.removeDownloadResult", vec![json!(g)]);
                hist.remove(g);
            }
            if !files.is_empty() {
                std::thread::spawn(move || {
                    for f in files {
                        for p in [f.clone(), format!("{f}.aria2")] {
                            // aria2 may still hold the file for a moment.
                            for _ in 0..25 {
                                if !Path::new(&p).exists() || std::fs::remove_file(&p).is_ok() {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(200));
                            }
                        }
                    }
                });
            }
        }
        Cmd::Retry(gids) => {
            for g in gids {
                let Some(r) = hist.get(&g).cloned() else { continue };
                if r.status != "error" || r.url.is_empty() {
                    continue;
                }
                hist.remove(&g);
                if crate::torrent::is_file(&r.url) {
                    // The same files as before.
                    if !r.select.is_empty() {
                        let idx = r.select.split(',').filter_map(|x| x.parse().ok()).collect();
                        crate::torrent::set_selection(&crate::torrent::path_of(&r.url), idx, vec![]);
                    }
                    handle(a, hist, status, me, Cmd::Add { urls: vec![r.url.clone()], name: None, conns: r.conns, dir: r.dir.clone(), overwrite: false, paused: false, sort_base: None });
                    continue;
                }
                // A folder that had no service to read it.
                if r.origin.is_empty() && crate::debrid::is_folder(&r.url) {
                    handle(a, hist, status, me, Cmd::Add { urls: vec![r.url.clone()], name: None, conns: r.conns, dir: r.dir.clone(), overwrite: false, paused: false, sort_base: None });
                    continue;
                }
                // Debrid links expire: ask the service again for a fresh one
                // (for one file of a magnet, only that file).
                if !r.origin.is_empty() && debrid_candidate(&r.origin) {
                    renew(hist, me, Rec { tries: 0, ..r });
                } else if let Some(gid) = add_again(a, hist, &r) {
                    if let Some(n) = hist.get_mut(&gid) {
                        n.group = r.group.clone();
                        n.group_name = r.group_name.clone();
                        n.base = r.base.clone();
                    }
                }
            }
        }
        Cmd::SetParallel(n) => {
            let _ = a.call("aria2.changeGlobalOption", vec![json!({"max-concurrent-downloads": n.clamp(1, 10).to_string()})]);
        }
        Cmd::SetLimit(n) => {
            let _ = a.call("aria2.changeGlobalOption", vec![json!({"max-overall-download-limit": n.to_string()})]);
        }
        Cmd::LimitItems(gids, n) => {
            let calls: Vec<_> = gids
                .iter()
                .filter(|g| matches!(st(g), "active" | "waiting" | "paused"))
                .map(|g| ("aria2.changeOption", vec![json!(g), json!({"max-download-limit": n.to_string()})]))
                .collect();
            if !calls.is_empty() {
                let _ = a.multicall(calls);
            }
            for g in &gids {
                if let Some(r) = hist.get_mut(g) {
                    r.limit = n;
                }
            }
            hist.touch();
        }
        Cmd::LinkPassword(gid, p) => {
            // The files of one folder share it.
            let group = hist.get(&gid).map(|r| r.group.clone()).filter(|g| !g.is_empty()).or_else(|| gid.strip_prefix("g:").map(str::to_string));
            let again: Vec<String> = hist
                .recs
                .iter()
                .filter(|r| r.status == "error" && (r.gid == gid || group.as_ref().is_some_and(|g| *g == r.group && r.error.starts_with("link:"))))
                .map(|r| {
                    crate::debrid::set_link_password(r.source(), &p);
                    r.gid.clone()
                })
                .collect();
            handle(a, hist, status, me, Cmd::Retry(again));
        }
        Cmd::SetPrio(gids, p) => {
            let p = p.clamp(-1, 1);
            if let Ok(mut map) = PRIO.lock() {
                for g in &gids {
                    if let Some(r) = hist.get_mut(g) {
                        r.prio = p;
                        map.insert(r.source().to_string(), p);
                    }
                }
            }
            hist.touch();
        }
        Cmd::SetProxy(p) => {
            PROXY_SET.store(!p.is_empty(), std::sync::atomic::Ordering::Relaxed);
            let _ = a.call("aria2.changeGlobalOption", vec![json!({"all-proxy": p})]);
        }
        Cmd::Files(gid, reply) => {
            if hist.get(&gid).is_some_and(|r| r.status == "choosing") {
                let _ = reply.send(offer_files(&gid));
                return;
            }
            let files = a
                .call("aria2.getFiles", vec![json!(gid)])
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .map(|f| TFile {
                    index: f.get("index").and_then(Value::as_str).and_then(|s| s.parse().ok()).unwrap_or(0),
                    path: f.get("path").and_then(Value::as_str).unwrap_or("").to_string(),
                    size: num(&f["length"]),
                    selected: f.get("selected").and_then(Value::as_str) != Some("false"),
                })
                .filter(|f| f.index > 0 && !f.path.starts_with("[METADATA]"))
                .collect();
            let _ = reply.send(files);
        }
        Cmd::Inspect(gid, reply) => {
            let mut i = Inspect::default();
            if let Some(r) = hist.get(&gid) {
                i.url = r.url.clone();
                i.max = r.conns;
                i.done = r.status == "complete";
            }
            if let Ok(v) = a.call("aria2.tellStatus", vec![json!(gid), json!(["status", "bitfield", "numPieces", "pieceLength", "connections"])]).and_then(|v| if v.is_object() { Ok(v) } else { Err(String::new()) }) {
                let st = v.get("status").and_then(Value::as_str).unwrap_or("");
                i.active = st == "active";
                i.done = i.done || st == "complete";
                i.bits = v.get("bitfield").and_then(Value::as_str).unwrap_or("").to_string();
                i.pieces = num(&v["numPieces"]) as usize;
                i.piece = num(&v["pieceLength"]);
                i.connections = num(&v["connections"]) as u32;
                let list = |m: &str| a.call(m, vec![json!(gid)]).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
                let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                if i.active {
                    for f in list("aria2.getServers") {
                        for s in f.get("servers").and_then(Value::as_array).into_iter().flatten() {
                            let u = text(s, "currentUri");
                            if !u.is_empty() && !i.servers.iter().any(|x| x.0 == u) {
                                i.servers.push((u, num(&s["downloadSpeed"])));
                            }
                        }
                    }
                    i.peers = list("aria2.getPeers").iter().map(|p| (format!("{}:{}", text(p, "ip"), text(p, "port")), num(&p["downloadSpeed"]))).collect();
                    i.peers.sort_by_key(|p| std::cmp::Reverse(p.1));
                }
            }
            let _ = reply.send(i);
        }
        Cmd::SelectFiles(gid, idx) => {
            if idx.is_empty() || start_offered(a, hist, me, &gid, &idx) {
                return;
            }
            // aria2 only takes a new file choice while the download is paused.
            let running = matches!(st(&gid), "active" | "waiting");
            if running {
                let _ = a.call("aria2.forcePause", vec![json!(gid)]);
                for _ in 0..40 {
                    let s = a.call("aria2.tellStatus", vec![json!(gid), json!(["status"])]).ok();
                    if s.as_ref().and_then(|v| v.get("status")).and_then(Value::as_str) != Some("active") {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            let list = idx.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            // aria2-next keeps the pieces of files left out in a hidden
            // .<hash>.parts file, removed when it finishes (see merge).
            let _ = a.call("aria2.changeOption", vec![json!(gid), json!({"select-file": list.clone()})]);
            if let Some(r) = hist.get_mut(&gid) {
                r.select = list;
            }
            hist.touch();
            if running {
                let _ = a.call("aria2.unpause", vec![json!(gid)]);
            }
        }
        Cmd::StartPicked(gid, idx) => {
            if start_offered(a, hist, me, &gid, &idx) {
                return;
            }
            if idx.is_empty() {
                select_all(a, &gid);
            } else {
                let list = idx.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
                let _ = a.call("aria2.changeOption", vec![json!(gid), json!({"select-file": list})]);
                if let Some(r) = hist.get_mut(&gid) {
                    r.select = list;
                }
            }
            let _ = a.call("aria2.unpause", vec![json!(gid)]);
            if let Some(r) = hist.get_mut(&gid) {
                r.ask = false;
            }
            hist.touch();
        }
        Cmd::SkipPick(gid) => {
            if let Some(r) = hist.get_mut(&gid) {
                r.ask = false;
            }
            hist.touch();
        }
        Cmd::SetDir(gid, dir) => {
            if dir.trim().is_empty() {
                return;
            }
            if hist.get(&gid).is_some_and(|r| r.status == "choosing") {
                // A debrid service's links: they'll be added in that folder.
                if let Ok(mut o) = OFFERS.lock() {
                    for x in o.iter_mut().filter(|x| x.0 == gid) {
                        x.1.dir = dir.clone();
                        x.1.sort_base = None;
                    }
                }
            } else {
                // Peer to peer, paused after its metadata: nothing is written yet.
                let _ = a.call("aria2.changeOption", vec![json!(gid), json!({"dir": dir.clone()})]);
            }
            if let Some(r) = hist.get_mut(&gid) {
                r.dir = dir;
            }
            hist.touch();
        }
        Cmd::Wake | Cmd::RestartEngine | Cmd::Sleep(_) | Cmd::Woke | Cmd::Quit => {}
    }
}

/// The queue picked for each link. A download changes id when it's tried
/// again, resolved by a debrid service or handed over by its magnet; its
/// link doesn't.
static PRIO: std::sync::Mutex<std::collections::BTreeMap<String, i8>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// What to move so the waiting downloads go high, normal, low, each queue in
/// the order it had: (gid, its new position), to apply one after another.
fn moves(now: &[(String, i8)]) -> Vec<(String, usize)> {
    let mut want: Vec<&(String, i8)> = now.iter().collect();
    want.sort_by_key(|x| -x.1);
    let mut cur: Vec<&str> = now.iter().map(|x| x.0.as_str()).collect();
    let mut out = vec![];
    for (i, w) in want.iter().enumerate() {
        if cur[i] != w.0 {
            let from = i + cur[i..].iter().position(|g| *g == w.0).unwrap_or(0);
            let g = cur.remove(from);
            cur.insert(i, g);
            out.push((w.0.clone(), i));
        }
    }
    out
}

/// High, normal and low: keeps aria2's waiting list in that order, so the
/// next one to start is always from the highest queue with something in it.
/// Nothing already running is stopped.
fn queues(a: &Aria2, hist: &mut History, items: &[Item]) {
    let Ok(mut map) = PRIO.lock() else { return };
    if map.is_empty() {
        return;
    }
    let mut live = HashSet::new();
    let mut changed = false;
    for r in hist.recs.iter_mut().filter(|r| r.status != "complete") {
        if let Some(p) = map.get(r.source()) {
            live.insert(r.source().to_string());
            changed |= r.prio != *p;
            r.prio = *p;
        }
    }
    if changed {
        hist.touch();
    }
    // Finished or removed: the same link added again starts as normal.
    map.retain(|k, _| live.contains(k));
    let now: Vec<(String, i8)> = items
        .iter()
        .filter(|i| matches!(i.status.as_str(), "waiting" | "paused"))
        .map(|i| (i.gid.clone(), hist.get(&i.gid).map_or(0, |r| r.prio)))
        .collect();
    let calls: Vec<_> = moves(&now).into_iter().map(|(g, i)| ("aria2.changePosition", vec![json!(g), json!(i), json!("POS_SET")])).collect();
    if !calls.is_empty() {
        let _ = a.multicall(calls);
    }
}

/// Downloads of this limit (see debrid::slot) running or about to.
fn busy(hist: &History, key: &str) -> usize {
    hist.recs
        .iter()
        .filter(|r| !r.slot && !r.is_final() && matches!(r.status.as_str(), "active" | "waiting"))
        .filter(|r| crate::debrid::slot(&r.via, &r.origin).is_some_and(|(k, _)| k == key))
        .count()
}

/// Debrid downloads waiting for a slot: start them, high priority and then oldest first, as the
/// service's downloads at once allow.
fn slots(a: &Aria2, hist: &mut History, status: &HashMap<String, String>) {
    if crate::schedule::closed_now() || asleep() || !hist.recs.iter().any(|r| r.slot) {
        return;
    }
    let mut free: HashMap<String, usize> = HashMap::new();
    let mut start = vec![];
    let mut order: Vec<usize> = (0..hist.recs.len()).collect();
    order.sort_by_key(|i| -hist.recs[*i].prio);
    for i in order {
        let r = &hist.recs[i];
        if !r.slot {
            continue;
        }
        let Some((key, n)) = crate::debrid::slot(&r.via, &r.origin) else {
            start.push(i);
            continue;
        };
        let left = free.entry(key.clone()).or_insert_with(|| (n as usize).saturating_sub(busy(hist, &key)));
        if *left > 0 {
            *left -= 1;
            start.push(i);
        }
    }
    if start.is_empty() {
        return;
    }
    let calls: Vec<_> = start
        .iter()
        .map(|&i| hist.recs[i].gid.clone())
        .filter(|g| status.get(g).is_some_and(|s| s == "paused"))
        .map(|g| ("aria2.unpause", vec![json!(g)]))
        .collect();
    if !calls.is_empty() {
        let _ = a.multicall(calls);
    }
    for i in start {
        hist.recs[i].slot = false;
        hist.recs[i].status = "waiting".into();
    }
    hist.touch();
}

/// The schedule and sleep: outside the schedule's window (see schedule.rs),
/// and while the PC sleeps or has no connection yet, pause what runs and mark
/// it held; then resume what was held. The mark is saved, so it also goes on
/// if the PC was turned off in between.
fn hold(a: &Aria2, hist: &mut History, status: &HashMap<String, String>) {
    let videos = |hist: &History, on: fn(&Rec) -> bool| -> Vec<String> { hist.recs.iter().filter(|r| crate::video::is_video(&r.gid) && on(r)).map(|r| r.gid.clone()).collect() };
    if crate::schedule::closed_now() || asleep() {
        let vids = videos(hist, |r| matches!(r.status.as_str(), "active" | "waiting"));
        let mut run: Vec<String> = status.iter().filter(|(_, s)| matches!(s.as_str(), "active" | "waiting")).map(|(g, _)| g.clone()).collect();
        if run.is_empty() && vids.is_empty() {
            return;
        }
        if !run.is_empty() {
            let _ = a.multicall(run.iter().map(|g| ("aria2.forcePause", vec![json!(g)])).collect());
        }
        if !vids.is_empty() {
            crate::video::handle(hist, Cmd::Pause(vids.clone()));
            run.extend(vids);
        }
        for g in &run {
            if let Some(r) = hist.get_mut(g) {
                r.held = true;
            }
        }
        hist.touch();
    } else {
        let held: Vec<String> = hist.recs.iter().filter(|r| r.held).map(|r| r.gid.clone()).collect();
        if held.is_empty() {
            return;
        }
        let calls: Vec<_> = held
            .iter()
            .filter(|g| status.get(*g).map(|s| s == "paused").unwrap_or(false))
            .map(|g| ("aria2.unpause", vec![json!(g)]))
            .collect();
        if !calls.is_empty() {
            let _ = a.multicall(calls);
        }
        let vids = videos(hist, |r| r.held);
        if !vids.is_empty() {
            crate::video::handle(hist, Cmd::Resume(vids));
        }
        for r in hist.recs.iter_mut() {
            r.held = false;
        }
        hist.touch();
    }
}

/// aria2's saved session with those downloads paused: it starts by itself
/// everything it finds there, also what had failed. None if nothing changes.
fn pause_failed(session: &str, failed: &[String]) -> Option<String> {
    let mut out = String::with_capacity(session.len());
    let mut changed = false;
    for line in session.lines() {
        out.push_str(line);
        out.push('\n');
        if line.trim().strip_prefix("gid=").is_some_and(|g| failed.iter().any(|f| f == g)) {
            out.push_str(" pause=true\n");
            changed = true;
        }
    }
    changed.then_some(out)
}

/// The failed downloads, for `Aria2::start`.
fn failed_gids(hist: &History) -> Vec<String> {
    hist.recs.iter().filter(|r| r.status == "error").map(|r| r.gid.clone()).collect()
}

/// Did this download fail with part of it done, that another try can go on
/// from? Then its result stays in aria2, that forgets which pieces it has as
/// soon as the result goes. (Also with the new link a debrid service gives.)
fn keeps_partial(it: &Item, origin: &str) -> bool {
    it.status == "error" && it.done > 0 && !it.torrent && (!origin.is_empty() || retryable(&it.code) || it.code == "9")
}

/// Saves aria2's list of downloads for good: also written to the disk, for a
/// power cut.
fn save_session(a: &Aria2, file: &Path) {
    if a.call("aria2.saveSession", vec![]).is_ok() {
        let _ = std::fs::OpenOptions::new().write(true).open(file).and_then(|f| f.sync_all());
    }
}

/// What the saved session depends on: the downloads aria2 has and which are
/// paused.
fn session_mark(items: &[Item]) -> Vec<(String, bool)> {
    let mut v: Vec<_> = items.iter().filter(|i| matches!(i.status.as_str(), "active" | "waiting" | "paused")).map(|i| (i.gid.clone(), i.status == "paused")).collect();
    v.sort();
    v
}

/// The PC is about to sleep and every connection will be cut: pause what
/// runs and save.
fn before_sleep(a: &Aria2, hist: &mut History, session: &Path) {
    let status: HashMap<String, String> = a.poll().map(|s| s.items.iter().map(|i| (i.gid.clone(), i.status.clone())).collect()).unwrap_or_default();
    if GO_ON.load(std::sync::atomic::Ordering::Relaxed) {
        ASLEEP.store(true, std::sync::atomic::Ordering::Relaxed);
        hold(a, hist, &status);
    } else {
        let run: Vec<_> = status.iter().filter(|(_, s)| matches!(s.as_str(), "active" | "waiting")).map(|(g, _)| ("aria2.forcePause", vec![json!(g)])).collect();
        if !run.is_empty() {
            let _ = a.multicall(run);
        }
        leave_paused(hist);
    }
    save_session(a, session);
    hist.save();
}

/// Settings say not to go on by itself: what was running stays paused. Gives
/// the downloads that aria2 has to pause too.
fn leave_paused(hist: &mut History) -> Vec<String> {
    let vids = hist.recs.iter().filter(|r| crate::video::is_video(&r.gid) && matches!(r.status.as_str(), "active" | "waiting")).map(|r| r.gid.clone()).collect();
    crate::video::handle(hist, Cmd::Pause(vids));
    let mut out = vec![];
    for r in hist.recs.iter_mut().filter(|r| matches!(r.status.as_str(), "active" | "waiting" | "paused")) {
        r.slot = false;
        // Held by the schedule: it still opens at its time.
        r.held &= crate::schedule::on();
        out.push(r.gid.clone());
    }
    hist.touch();
    out
}

/// Asks the service again for a download in the list, under the same row:
/// aria2 still knows its pieces by that gid (see `go_on_with`).
fn renew(hist: &mut History, me: &Sender<Cmd>, r: Rec) {
    let mut job = job_of(&r);
    if r.origin.to_ascii_lowercase().starts_with("magnet:") {
        // One file of a torrent: only that file.
        if !r.name.is_empty() {
            job.want = vec![(r.name.clone(), r.total)];
        }
    } else {
        job.dir = r.dir.clone();
    }
    job.group = (!r.group.is_empty()).then(|| (r.group.clone(), r.group_name.clone()));
    let ph = r.gid.clone();
    hist.insert(Rec { status: "resolving".into(), error: String::new(), retry_at: 0, finished: 0, ..r });
    resolve_again(me, ph, job);
}

/// The service gave a new link for `old`: go on with its file from where it
/// stopped. False if there's nothing to go on with.
fn go_on_with(a: &Aria2, hist: &mut History, job: &Job, old: &Rec, l: &crate::debrid::Link) -> bool {
    let st = a.call("aria2.tellStatus", vec![json!(old.gid), json!(["status", "completedLength", "files"])]).unwrap_or(Value::Null);
    let path = st.pointer("/files/0/path").and_then(Value::as_str).filter(|p| !p.is_empty()).map(|p| PathBuf::from(crate::sys::native(p))).filter(|p| p.is_file());
    // Another size: not the same file any more.
    let same = l.size == 0 || old.total == 0 || l.size == old.total;
    let some = num(&st["completedLength"]) > 0;
    let conns = crate::debrid::conns_for(job.conns, l.chunks);
    let paused = st["status"] == "paused";
    if paused && same && some && path.is_some() {
        // From an earlier run of Ferry (see `pause_failed`): it only needs
        // the new link.
        let uris: Vec<&str> = st.pointer("/files/0/uris").and_then(Value::as_array).map(|u| u.iter().filter_map(|x| x["uri"].as_str()).collect()).unwrap_or_default();
        if a.call("aria2.changeUri", vec![json!(old.gid), json!(1), json!(uris), json!([l.url])]).is_ok() && a.call("aria2.unpause", vec![json!(old.gid)]).is_ok() {
            let tries = debrid_tries(&job.url);
            hist.insert(Rec { url: l.url.clone(), status: "waiting".into(), error: String::new(), finished: 0, retry_at: 0, tries, added: now(), via: job.via.clone(), ..old.clone() });
            return true;
        }
    }
    let gid = path
        .filter(|_| st["status"] == "error" && same && some)
        .and_then(|p| add_one(a, hist, &l.url, &old.dir, &old.out, conns, false, false, &job.url, Some(&p)));
    // Now the new one has the pieces.
    if !st.is_null() {
        forget_removed(std::slice::from_ref(&old.gid));
        if paused {
            let _ = a.call("aria2.forceRemove", vec![json!(old.gid)]);
        }
        let _ = a.call("aria2.removeDownloadResult", vec![json!(old.gid)]);
    }
    let Some(r) = gid.and_then(|g| hist.get_mut(&g)) else { return false };
    r.name = old.name.clone();
    r.total = old.total;
    r.via = job.via.clone();
    r.limit = old.limit;
    r.base = old.base.clone();
    r.group = old.group.clone();
    r.group_name = old.group_name.clone();
    if r.limit > 0 {
        let _ = a.call("aria2.changeOption", vec![json!(r.gid), json!({"max-download-limit": r.limit.to_string()})]);
    }
    true
}

/// A failed download, once more: from where it stopped if it can be.
fn add_again(a: &Aria2, hist: &mut History, r: &Rec) -> Option<String> {
    let old = a.call("aria2.tellStatus", vec![json!(r.gid), json!(["status", "completedLength", "files"])]).unwrap_or(Value::Null);
    let path = old.pointer("/files/0/path").and_then(Value::as_str).filter(|p| !p.is_empty()).map(|p| PathBuf::from(crate::sys::native(p)));
    let path = path.or_else(|| (!r.path.is_empty()).then(|| PathBuf::from(&r.path))).filter(|p| p.is_file());
    // From an earlier run of Ferry: aria2 has it paused (see `pause_failed`).
    if old["status"] == "paused" && path.is_some() && a.call("aria2.unpause", vec![json!(r.gid)]).is_ok() {
        hist.insert(Rec { status: "waiting".into(), error: String::new(), finished: 0, retry_at: 0, tries: 0, ..r.clone() });
        return Some(r.gid.clone());
    }
    let partial = path.filter(|_| old["status"] == "error" && num(&old["completedLength"]) > 0);
    let forget = || {
        forget_removed(std::slice::from_ref(&r.gid));
        if old["status"] == "paused" {
            let _ = a.call("aria2.forceRemove", vec![json!(r.gid)]);
        }
        let _ = a.call("aria2.removeDownloadResult", vec![json!(r.gid)]);
    };
    if partial.is_none() {
        forget(); // no file to go on with: its pieces are worth nothing
    }
    let gid = add_one(a, hist, &r.url, &r.dir, &r.out, r.conns, false, false, &r.origin, partial.as_deref());
    if partial.is_some() {
        forget(); // now the new one has the pieces
    }
    // Now, not in half a minute: the old one must not come back if Ferry is
    // killed before that.
    let _ = a.call("aria2.saveSession", vec![]);
    gid
}

/// Failed downloads whose next automatic try is due: add them again, keeping
/// their place in the list and counting the tries.
fn retry_due(a: &Aria2, hist: &mut History, me: &Sender<Cmd>) {
    let t = now();
    let due: Vec<Rec> = hist.recs.iter().filter(|r| r.retry_at > 0 && r.retry_at <= t && r.status == "error").cloned().collect();
    for r in due {
        hist.remove(&r.gid);
        if !r.origin.is_empty() {
            // A debrid link that failed (a 503 while the service makes the
            // file, say): its old link is likely dead, so ask for a new one,
            // another service first from the second try on.
            if let Ok(mut d) = DEBRID_TRIES.lock() {
                d.retain(|x| x.0 != r.origin);
                d.push((r.origin.clone(), r.tries + 1, if r.tries >= 1 { r.via.clone() } else { String::new() }));
            }
            renew(hist, me, r);
            continue;
        }
        if let Some(gid) = add_again(a, hist, &r) {
            if let Some(n) = hist.get_mut(&gid) {
                n.tries = r.tries + 1;
                n.added = r.added;
                n.limit = r.limit;
            }
            if r.limit > 0 {
                let _ = a.call("aria2.changeOption", vec![json!(gid), json!({"max-download-limit": r.limit.to_string()})]);
            }
        }
        hist.touch();
    }
}

thread_local! {
    /// Downloads just removed: aria2 may still list them as active for a poll
    /// or two while it stops them, and they must not come back into the list.
    static REMOVED: std::cell::RefCell<HashSet<String>> = std::cell::RefCell::new(HashSet::new());
}

fn forget_removed(gids: &[String]) {
    REMOVED.with(|r| r.borrow_mut().extend(gids.iter().cloned()));
}

/// The first file of a download, as aria2 knows it.
fn file_of(a: &Aria2, gid: &str) -> Option<String> {
    let v = a.call("aria2.tellStatus", vec![json!(gid), json!(["files"])]).ok()?;
    v.pointer("/files/0/path").and_then(Value::as_str).filter(|p| !p.is_empty()).map(str::to_string)
}

/// Deletes finished or partial files (and aria2's `.aria2` control file) for
/// good, not to the Recycle Bin (the user asked; the dialog says it can't be
/// undone). aria2 may still hold them open for a moment after a remove.
fn erase_files(files: Vec<String>) {
    for f in files {
        for p in [f.clone(), format!("{f}.aria2")] {
            let path = Path::new(&p);
            for _ in 0..15 {
                // Only files: a path that turned out to be a folder is left alone.
                if !path.is_file() || std::fs::remove_file(path).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

/// Removes the torrent's folders left empty after its files were deleted, from the deepest up, never the download folder itself.
/// `remove_dir` only removes empty folders, so nothing else is lost.
fn drop_empty(folders: Vec<(String, String)>) {
    let mut dirs: Vec<std::path::PathBuf> = vec![];
    for (dir, base) in folders {
        let base = Path::new(&base);
        let mut d = Path::new(&dir).to_path_buf();
        while d.starts_with(base) && d != base {
            if !dirs.contains(&d) {
                dirs.push(d.clone());
            }
            if !d.pop() {
                break;
            }
        }
    }
    // Deepest first, so a parent is empty by the time its turn comes.
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let _ = std::fs::remove_dir(&d);
    }
}

pub(crate) fn name_from_url(url: &str) -> String {
    // A magnet: its display name (dn=), if it has one.
    if url.to_ascii_lowercase().starts_with("magnet:") {
        let dn = url.split(['?', '&']).find_map(|p| p.strip_prefix("dn=")).unwrap_or("");
        let mut out = Vec::new();
        let b = dn.as_bytes();
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'+' => out.push(b' '),
                b'%' if dn.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()).is_some() => {
                    out.push(u8::from_str_radix(&dn[i + 1..i + 3], 16).unwrap_or(b'?'));
                    i += 2;
                }
                c => out.push(c),
            }
            i += 1;
        }
        let name = String::from_utf8_lossy(&out).trim().to_string();
        return if name.is_empty() { "magnet".into() } else { name };
    }
    let last = url.split(['?', '#']).next().unwrap_or(url);
    let last = last.trim_end_matches('/').rsplit('/').next().unwrap_or(last);
    if last.is_empty() { url.to_string() } else { last.to_string() }
}

/// Before starting a magnet that pause-metadata stopped: set its files
/// explicitly. aria2-next 3.1 never marks such a download complete (it stays
/// "active" at 100 %) unless select-file changed before it was unpaused.
fn select_all(a: &Aria2, gid: &str) {
    let n = a
        .call("aria2.getFiles", vec![json!(gid)])
        .ok()
        .and_then(|v| v.as_array().map(|f| f.iter().filter(|x| !x.get("path").and_then(Value::as_str).unwrap_or("").starts_with("[METADATA]")).count()))
        .unwrap_or(0);
    if n > 0 {
        let list = (1..=n).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        let _ = a.call("aria2.changeOption", vec![json!(gid), json!({"select-file": list})]);
    }
}

/// "name.1.ext", "name.2.ext"… like aria2's own renaming, if `name` is taken
/// in `dir`. None when the name is free (or not a usable file name).
fn free_name(dir: &str, name: &str) -> Option<String> {
    if name.is_empty() || name.contains(['/', '\\', ':', '?', '*', '"', '<', '>', '|']) {
        return None;
    }
    let d = std::path::Path::new(dir);
    let taken = |n: &str| d.join(n).exists() || d.join(format!("{n}.aria2")).exists();
    if !taken(name) {
        return None;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (1..10000).map(|i| format!("{stem}.{i}{ext}")).find(|n| !taken(n))
}

/// Moves finished downloads out of aria2 into our history and returns the
/// list the UI shows: live downloads first, then finished ones (newest first).
fn merge(a: &Aria2, hist: &mut History, snap: Snapshot) -> Snapshot {
    let t = now();
    let (down, up) = (snap.down, snap.up);
    let mut finished = vec![];
    let mut live = vec![];
    // Downloads that ended in this poll, for the sound and the notification.
    let mut ended: Vec<crate::notify::Notice> = vec![];
    // Downloads that completed in this poll (for extracting archives).
    let mut completed: Vec<String> = vec![];
    // Extractions that ended since the last poll go in the history.
    if crate::extract::collect(hist) {
        hist.touch();
    }
    // A magnet first downloads its metadata, then aria2 starts the real
    // download under a new gid: keep the same entry and follow it.
    let mut items = snap.items;
    // Drop downloads being removed; forget them once aria2 lets them go.
    REMOVED.with(|r| {
        let mut r = r.borrow_mut();
        if !r.is_empty() {
            r.retain(|g| items.iter().any(|i| &i.gid == g));
            items.retain(|i| !r.contains(&i.gid));
        }
    });
    let mut handed: Vec<String> = vec![];
    let mut pick: Vec<(String, String)> = vec![];
    let mut shares: HashMap<String, (u64, u64, u32)> = HashMap::new();
    for it in &items {
        if let (Some(next), "complete") = (&it.followed_by, it.status.as_str()) {
            if let Some(rec) = hist.get_mut(&it.gid) {
                rec.gid = next.clone();
                rec.status = "waiting".into();
            }
            if let Ok(mut m) = META.lock() {
                for g in m.iter_mut().filter(|g| **g == it.gid) {
                    *g = next.clone();
                }
            }
            handed.push(it.gid.clone());
        }
    }
    // Magnets added with pause-metadata: once paused with the real files in
    // (not just the metadata), ask which files when there are several,
    // otherwise go on.
    if let Ok(mut m) = META.lock() {
        m.retain(|g| {
            let Some(it) = items.iter().find(|i| &i.gid == g && !handed.contains(&i.gid)) else { return true };
            match it.status.as_str() {
                "paused" => {
                    let Ok(v) = a.call("aria2.tellStatus", vec![json!(g), json!(["files", "bittorrent"])]) else { return true };
                    let files: Vec<&str> = v.get("files").and_then(Value::as_array).map(|f| f.iter().filter_map(|x| x.get("path").and_then(Value::as_str)).collect()).unwrap_or_default();
                    if files.is_empty() || files.iter().any(|p| p.starts_with("[METADATA]")) {
                        return true; // paused by the user while getting the metadata
                    }
                    if files.len() > 1 || hist.get(g).is_some_and(|r| held(&r.url)) {
                        if let Some(r) = hist.get(g) {
                            note_pick(g, &r.url);
                        }
                        let name = v.pointer("/bittorrent/info/name").and_then(Value::as_str).unwrap_or(&it.name).to_string();
                        pick.push((g.clone(), name));
                    } else {
                        let _ = a.call("aria2.changeOption", vec![json!(g), json!({"select-file": "1"})]);
                        let _ = a.call("aria2.unpause", vec![json!(g)]);
                        if let Some(r) = hist.get_mut(g) {
                            r.ask = false;
                        }
                    }
                    false
                }
                "active" | "waiting" => true,
                _ => false,
            }
        });
    }
    if !handed.is_empty() {
        hist.touch();
        let _ = a.multicall(handed.iter().map(|g| ("aria2.removeDownloadResult", vec![json!(g)])).collect());
        items.retain(|i| !handed.contains(&i.gid));
    }
    for mut it in items {
        if hist.get(&it.gid).is_none() {
            // Not added through Nimbo (e.g. an older session): start tracking it.
            hist.insert(Rec {
                gid: it.gid.clone(),
                url: it.url.clone(),
                dir: it.dir.clone(),
                conns: 16,
                added: t,
                ..Default::default()
            });
        }
        let Some(rec) = hist.get_mut(&it.gid) else { continue };
        if !it.name.is_empty() {
            rec.name = it.name.clone();
        }
        if !it.path.is_empty() {
            rec.path = it.path.clone();
        }
        if it.total > 0 {
            rec.total = it.total;
        }
        if rec.url.is_empty() {
            rec.url = it.url.clone();
        }
        if !rec.origin.is_empty() {
            it.url = rec.origin.clone();
        }
        // A torrent whose files are done and that only shares now: done for
        // Ferry (notified, extracted), while aria2 keeps it to upload.
        let sharing = it.torrent && it.seeder && it.status == "active";
        if sharing {
            it.status = "complete".into();
            shares.insert(it.gid.clone(), (it.up_speed, it.up_len, it.connections));
        }
        // Its failed try, kept while the service gives a new link.
        if rec.status == "resolving" {
            continue;
        }
        let was_final = rec.is_final();
        let before = std::mem::replace(&mut rec.status, it.status.clone());
        let keep = keeps_partial(&it, &rec.origin);
        if was_final && before == "error" && (keep || (it.status == "paused" && !it.torrent)) {
            rec.status = before;
            continue; // seen already, kept for another try
        }
        if it.status == "complete" && !was_final {
            completed.push(it.gid.clone());
        }
        // A finished torrent: aria2-next's hidden file with the pieces of
        // the files left out is no longer needed (nothing is seeded).
        if it.status == "complete" && !was_final && it.torrent && !it.info_hash.is_empty() {
            let parts = Path::new(&it.dir).join(format!(".{}.parts", it.info_hash));
            if parts.is_file() {
                let _ = std::fs::remove_file(parts);
            }
        }
        if it.status == "complete" || it.status == "error" {
            // A network failure on a plain link: try again on its own a few
            // times (5 s, 10 s, 20 s…) before telling anyone it failed.
            let tries = RETRIES.load(std::sync::atomic::Ordering::Relaxed);
            let again = it.status == "error"
                && !was_final
                && retryable(&it.code)
                && !refused(&it.error)
                && !it.torrent
                && (rec.origin.is_empty() || debrid_retry_ok(rec))
                && !crate::torrent::is_file(&rec.url)
                && rec.tries < tries;
            // A debrid link that no longer works: they expire after some
            // hours (the PC slept or was off). The service gives a new one.
            let expired = it.status == "error"
                && !was_final
                && refused(&it.error)
                && tries > 0
                && debrid_candidate(&rec.origin)
                && (rec.tries == 0 || t.saturating_sub(rec.added) > 600);
            let again = again || expired;
            if again {
                rec.retry_at = t + (5u64 << rec.tries.min(6));
            } else if !rec.origin.is_empty() {
                if let Ok(mut d) = DEBRID_TRIES.lock() {
                    d.retain(|x| x.0 != rec.origin);
                }
            }
            if !was_final && !again {
                ended.push(crate::notify::Notice {
                    gid: it.gid.clone(),
                    name: if rec.name.is_empty() { name_from_url(&rec.url) } else { rec.name.clone() },
                    path: rec.path.clone(),
                    ok: it.status == "complete",
                    error: it.error.clone(),
                });
            }
            rec.error = if again {
                "retry".into()
            } else if it.code == "32" {
                "checksum".into()
            } else {
                it.error.clone()
            };
            if !(sharing && was_final) {
                rec.finished = t;
            }
            // Still in aria2 while it shares; its result goes once it stops.
            if !sharing && !keep {
                finished.push(it.gid.clone());
            } else if !was_final {
                hist.touch();
            }
        } else {
            it.added = rec.added;
            it.conns = rec.conns;
            it.limit = rec.limit;
            it.prio = rec.prio;
            it.via = via_of(rec);
            it.group = rec.group.clone();
            if rec.slot && it.status == "paused" {
                it.status = "waiting".into();
                it.error = format!("slot:{}", crate::debrid::Svc::from_id(&rec.via).map(|s| s.name()).unwrap_or("debrid"));
            }
            live.push(it);
        }
    }
    ended.extend(crate::video::tick(hist));
    crate::notify::finished(group_notices(ended, hist));
    // Archives whose last part just finished: extract them (on their own thread).
    crate::extract::check(hist, &completed);
    if !finished.is_empty() {
        hist.touch();
        let _ = a.multicall(finished.iter().map(|g| ("aria2.removeDownloadResult", vec![json!(g)])).collect());
        // Now, not in half a minute: if Ferry was killed before that, aria2
        // would download them again the next time.
        let _ = a.call("aria2.saveSession", vec![]);
    }
    // Anything we thought was in progress but aria2 no longer has was lost
    // (for example the app was killed before the session was saved).
    let present: HashSet<&str> = live.iter().map(|i| i.gid.as_str()).collect();
    let mut lost = false;
    for r in hist.recs.iter_mut() {
        if !r.is_final() && r.status != "resolving" && r.status != "choosing" && !crate::video::is_video(&r.gid) && !present.contains(r.gid.as_str()) {
            r.status = "error".into();
            r.error = "interrupted".into();
            r.finished = t;
            lost = true;
        }
    }
    if lost {
        hist.touch();
    }

    if let Ok(mut s) = SHARING.lock() {
        *s = Some(shares);
    }
    let share = |g: &str| SHARING.lock().ok().and_then(|s| s.as_ref().and_then(|m| m.get(g).copied()));
    let mut done: Vec<&Rec> = hist.recs.iter().filter(|r| r.is_final()).collect();
    done.sort_by(|x, y| y.finished.cmp(&x.finished));
    let mut items = live;
    let videos = crate::video::items(hist);
    // Video downloads count in the total speed too.
    let down = down + videos.iter().map(|v| v.speed).sum::<u64>();
    items.extend(videos);
    // Links a debrid service is still working on.
    items.extend(hist.recs.iter().filter(|r| r.status == "resolving").map(|r| Item {
        gid: r.gid.clone(),
        name: r.name.clone(),
        status: "waiting".into(),
        dir: r.dir.clone(),
        error: "resolving".into(),
        url: r.origin.clone(),
        via: r.via.clone(),
        prio: r.prio,
        group: r.group.clone(),
        added: r.added,
        conns: r.conns,
        ..Default::default()
    }));
    // Cached magnets waiting for their files to be picked.
    items.extend(hist.recs.iter().filter(|r| r.status == "choosing").map(|r| Item {
        gid: r.gid.clone(),
        name: r.name.clone(),
        status: "paused".into(),
        total: r.total,
        dir: r.dir.clone(),
        url: r.origin.clone(),
        added: r.added,
        conns: r.conns,
        torrent: true,
        via: r.via.clone(),
        prio: r.prio,
        ..Default::default()
    }));
    items.extend(done.into_iter().map(|r| Item {
        gid: r.gid.clone(),
        name: if r.name.is_empty() { name_from_url(&r.url) } else { r.name.clone() },
        status: r.status.clone(),
        total: r.total,
        done: if r.status == "complete" { r.total } else { 0 },
        speed: 0,
        path: r.path.clone(),
        dir: r.dir.clone(),
        error: r.error.clone(),
        url: if r.origin.is_empty() { r.url.clone() } else { r.origin.clone() },
        added: r.added,
        finished: r.finished,
        conns: r.conns,
        limit: 0,
        followed_by: None,
        code: String::new(),
        torrent: crate::torrent::is_file(&r.url) || r.url.starts_with("magnet:") || r.origin.starts_with("magnet:"),
        info_hash: String::new(),
        via: via_of(r),
        prio: r.prio,
        hoster: r.status == "error" && r.origin.starts_with("http"),
        group: r.group.clone(),
        files: (0, 0),
        archive: r.status == "complete" && crate::extract::is_archive(&r.name),
        extract: crate::extract::state(r),
        up_speed: share(&r.gid).map(|s| s.0).unwrap_or(0),
        up_len: share(&r.gid).map(|s| s.1).unwrap_or(0),
        connections: share(&r.gid).map(|s| s.2).unwrap_or(0),
        seeder: share(&r.gid).is_some(),
        seeds: 0,
        trackers: 0,
    }));
    if let Ok(mut q) = ASK_NEXT.lock() {
        pick.append(&mut q);
    }
    let (items, members) = group_items(items, hist);
    Snapshot { items, down, up, error: None, pick, members }
}

/// The service a download came from; "debrid" for ones saved before
/// Ferry kept track of it.
fn via_of(r: &Rec) -> String {
    if r.via.is_empty() && !r.origin.is_empty() { "debrid".into() } else { r.via.clone() }
}

/// The folder every one of these folders is in ("" if none is shared).
fn common_dir<'a>(dirs: impl Iterator<Item = &'a str>) -> String {
    let mut common: Option<Vec<String>> = None;
    for d in dirs {
        let mut parts: Vec<String> = d.split(['/', '\\']).filter(|p| !p.is_empty()).map(str::to_string).collect();
        if crate::sys::SEP == "/" && d.starts_with('/') {
            // From the root ("/home/…"): keep it when they're joined again.
            parts.insert(0, String::new());
        }
        common = Some(match common {
            None => parts,
            Some(c) => c.into_iter().zip(parts).take_while(|(x, y)| x.eq_ignore_ascii_case(y)).map(|(x, _)| x).collect(),
        });
    }
    common.unwrap_or_default().join(crate::sys::SEP)
}

/// The files of one torrent, as one row: summed sizes and speed, and the
/// state that matters most (downloading, then waiting, paused, failed, done).
fn group_row(key: &str, m: &[Item], hist: &History) -> Item {
    let id = &key[2..];
    let name = hist.recs.iter().find(|r| r.group == id).map(|r| r.group_name.clone()).unwrap_or_default();
    let has = |s: &str| m.iter().any(|i| i.status == s);
    let status = if has("active") {
        "active"
    } else if has("waiting") {
        "waiting"
    } else if has("paused") {
        "paused"
    } else if has("error") {
        "error"
    } else {
        "complete"
    };
    let error = match status {
        "error" => m.iter().find(|i| i.status == "error").map(|i| i.error.clone()).unwrap_or_default(),
        "waiting" if m.iter().filter(|i| i.status == "waiting").all(|i| i.error == "resolving") => "resolving".into(),
        _ => String::new(),
    };
    let dir = common_dir(m.iter().map(|i| i.dir.as_str()));
    Item {
        gid: key.to_string(),
        name: if name.is_empty() { m[0].name.clone() } else { name },
        status: status.into(),
        total: m.iter().map(|i| i.total).sum(),
        done: m.iter().map(|i| i.done).sum(),
        speed: m.iter().map(|i| i.speed).sum(),
        path: dir.clone(),
        dir,
        error,
        url: m[0].url.clone(),
        added: m.iter().map(|i| i.added).filter(|a| *a > 0).min().unwrap_or(0),
        finished: if status == "complete" { m.iter().map(|i| i.finished).max().unwrap_or(0) } else { 0 },
        conns: m.iter().map(|i| i.conns).max().unwrap_or(0),
        limit: m[0].limit,
        prio: m.iter().map(|i| i.prio).max().unwrap_or(0),
        hoster: m.iter().any(|i| i.hoster),
        connections: m.iter().map(|i| i.connections).sum(),
        via: m.iter().map(|i| i.via.clone()).find(|v| !v.is_empty()).unwrap_or_default(),
        group: id.to_string(),
        files: (m.iter().filter(|i| i.status == "complete").count() as u32, m.len() as u32),
        archive: m.iter().any(|i| i.archive),
        // The busiest state among its files: extracting, then failed, then done.
        extract: ["run:", "err:", "ok:"]
            .iter()
            .find_map(|p| m.iter().find(|i| i.extract.starts_with(p)).map(|i| i.extract.clone()))
            .unwrap_or_default(),
        ..Default::default()
    }
}

/// Puts the files of each torrent under one row (gid "g:<group>"), where
/// its first file was; the files themselves go to `members`.
fn group_items(items: Vec<Item>, hist: &History) -> (Vec<Item>, HashMap<String, Vec<Item>>) {
    let mut members: HashMap<String, Vec<Item>> = HashMap::new();
    let mut slots: Vec<Result<Item, String>> = vec![];
    for it in items {
        if it.group.is_empty() {
            slots.push(Ok(it));
            continue;
        }
        let key = format!("g:{}", it.group);
        if !members.contains_key(&key) {
            slots.push(Err(key.clone()));
        }
        members.entry(key).or_default().push(it);
    }
    let out = slots
        .into_iter()
        .map(|s| match s {
            Ok(it) => it,
            Err(key) => group_row(&key, &members[&key], hist),
        })
        .collect();
    (out, members)
}

/// One notice per torrent, once all its files are done (instead of one per
/// file).
fn group_notices(ended: Vec<crate::notify::Notice>, hist: &History) -> Vec<crate::notify::Notice> {
    let mut out = vec![];
    let mut groups: Vec<String> = vec![];
    for n in ended {
        match hist.get(&n.gid).filter(|r| !r.group.is_empty()) {
            Some(r) => {
                if !groups.contains(&r.group) {
                    groups.push(r.group.clone());
                }
            }
            None => out.push(n),
        }
    }
    for g in groups {
        let m: Vec<&Rec> = hist.recs.iter().filter(|r| r.group == g).collect();
        if m.iter().any(|r| !r.is_final() || r.error == "retry") {
            continue;
        }
        let bad = m.iter().find(|r| r.status == "error");
        out.push(crate::notify::Notice {
            gid: format!("g:{g}"),
            name: m.first().map(|r| r.group_name.clone()).unwrap_or_default(),
            path: common_dir(m.iter().map(|r| r.dir.as_str())),
            ok: bad.is_none(),
            error: bad.map(|r| r.error.clone()).unwrap_or_default(),
        });
    }
    out
}

/// The downloads behind these gids: a torrent row ("g:…") stands for all its files.
fn expand(hist: &History, gids: Vec<String>) -> Vec<String> {
    let mut out = vec![];
    for g in gids {
        match g.strip_prefix("g:") {
            Some(id) => out.extend(hist.recs.iter().filter(|r| r.group == id).map(|r| r.gid.clone())),
            None => out.push(g),
        }
    }
    out
}

/// Background loop: applies commands and pushes a snapshot about once per second.
pub fn run_worker(
    mut bin: PathBuf,
    data_dir: PathBuf,
    download_dir: String,
    rx: Receiver<Cmd>,
    me: Sender<Cmd>,
    push: impl Fn(Snapshot) + Send + 'static,
) {
    let _ = WORKER.set(me.clone());
    let mut hist = History::load(data_dir.join("history.json"));
    let session = data_dir.join("ferry.session");
    let mut stay = failed_gids(&hist);
    if !GO_ON.load(std::sync::atomic::Ordering::Relaxed) {
        stay.extend(leave_paused(&mut hist));
    }
    let mut a = match Aria2::start(&bin, &data_dir, &download_dir, &stay) {
        Ok(a) => a,
        Err(e) => {
            push(Snapshot { error: Some(e), ..Default::default() });
            for c in rx {
                if matches!(c, Cmd::Quit) {
                    break;
                }
            }
            return;
        }
    };
    crate::video::restore(&mut hist);
    if let Ok(mut m) = PRIO.lock() {
        m.extend(hist.recs.iter().filter(|r| r.prio != 0 && r.status != "complete").map(|r| (r.source().to_string(), r.prio)));
    }
    // Magnets still waiting for their files from the last run: ask again.
    if let Ok(mut m) = META.lock() {
        m.extend(hist.recs.iter().filter(|r| r.ask && !r.is_final() && r.status != "choosing").map(|r| r.gid.clone()));
    }
    // Links a debrid service was still working on, and cached magnets whose
    // files weren't picked yet: ask the service again (its links expire).
    for r in hist.recs.iter().filter(|r| r.status == "resolving" || r.status == "choosing") {
        resolve_again(&me, r.gid.clone(), job_of(r));
    }
    let mut status: HashMap<String, String> = HashMap::new();
    let mut first = true;
    let mut polled = false;
    let mut parallel: Option<u32> = None;
    let mut limit: Option<u64> = None;
    let mut proxy: Option<String> = None;
    let mut restart = false;
    // What the saved session has (see session_mark).
    let mut saved: Option<Vec<(String, bool)>> = None;
    // Since the PC went to sleep: times around this loop, and when it woke up.
    let (mut turns, mut awake): (u32, Option<Instant>) = (0, None);
    'outer: loop {
        if asleep() {
            turns += 1;
            // Running for a while without hearing that it woke up: it did.
            if awake.is_none() && turns > 60 {
                awake = Some(Instant::now());
            }
            if awake.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) && online() {
                ASLEEP.store(false, std::sync::atomic::Ordering::Relaxed);
                WOKE_AT.store(now(), std::sync::atomic::Ordering::Relaxed);
                first = true; // go on right now
            }
        }
        // Poll right away on start so the list (and history) shows immediately.
        let slow = SLOW.load(std::sync::atomic::Ordering::Relaxed);
        let wait = if first { Duration::ZERO } else { Duration::from_millis(if slow && !asleep() { 5000 } else { 1000 }) };
        first = false;
        match rx.recv_timeout(wait) {
            Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(c) => {
                let mut next = Some(c);
                while let Some(c) = next.take().or_else(|| rx.try_recv().ok()) {
                    match c {
                        Cmd::Quit => break 'outer,
                        Cmd::RestartEngine => restart = true,
                        Cmd::Sleep(done) => {
                            (turns, awake) = (0, None);
                            before_sleep(&a, &mut hist, &session);
                            let _ = done.send(());
                        }
                        Cmd::Woke => {
                            WOKE_AT.store(now(), std::sync::atomic::Ordering::Relaxed);
                            awake.get_or_insert_with(Instant::now);
                        }
                        c => {
                            if let Cmd::SetParallel(n) = c {
                                parallel = Some(n);
                            }
                            if let Cmd::SetLimit(n) = c {
                                limit = Some(n);
                                crate::video::set_limit(n);
                            }
                            if let Cmd::SetProxy(p) = &c {
                                proxy = Some(p.clone());
                            }
                            // By hand: without waiting for the connection.
                            if matches!(c, Cmd::Resume(_)) {
                                ASLEEP.store(false, std::sync::atomic::Ordering::Relaxed);
                            }
                            handle(&a, &mut hist, &status, &me, c);
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        // Not before knowing what aria2 has: what was held when Ferry closed
        // is paused there, and has to be resumed.
        if polled {
            hold(&a, &mut hist, &status);
        }
        slots(&a, &mut hist, &status);
        if !asleep() {
            retry_due(&a, &mut hist, &me);
        }
        match a.poll() {
            Ok(snap) => {
                polled = true;
                status = snap.items.iter().map(|i| (i.gid.clone(), i.status.clone())).collect();
                queues(&a, &mut hist, &snap.items);
                let mark = session_mark(&snap.items);
                let snap = merge(&a, &mut hist, snap);
                hist.save();
                // Something was added, paused or resumed: aria2 only saves
                // its list every half a minute, and forgets what came in
                // between if it is closed by force.
                if saved.as_ref() != Some(&mark) {
                    save_session(&a, &session);
                    saved = Some(mark);
                }
                push(snap);
            }
            Err(e) => push(Snapshot { error: Some(format!("aria2: {e}")), ..Default::default() }),
        }
        // Swap to the updated engine while nothing is downloading.
        if restart && !status.values().any(|s| s == "active") {
            restart = false;
            hist.save();
            a.shutdown();
            bin = find_binary().unwrap_or(bin);
            a = match Aria2::start(&bin, &data_dir, &download_dir, &failed_gids(&hist)) {
                Ok(n) => n,
                Err(e) => {
                    eprintln!("Ferry: the updated engine did not start ({e}); going back");
                    crate::engine::roll_back(&bin);
                    bin = find_binary().unwrap_or(bin);
                    match Aria2::start(&bin, &data_dir, &download_dir, &failed_gids(&hist)) {
                        Ok(n) => n,
                        Err(e) => {
                            push(Snapshot { error: Some(e), ..Default::default() });
                            break;
                        }
                    }
                }
            };
            if let Some(n) = parallel {
                handle(&a, &mut hist, &status, &me, Cmd::SetParallel(n));
            }
            if let Some(n) = limit {
                handle(&a, &mut hist, &status, &me, Cmd::SetLimit(n));
            }
            if let Some(p) = proxy.clone() {
                handle(&a, &mut hist, &status, &me, Cmd::SetProxy(p));
            }
        }
    }
    // The downloads first: if the PC is shutting down there's little time.
    hist.save();
    a.shutdown();
    crate::video::stop_all();
    if let Ok(mut d) = DONE.0.lock() {
        *d = true;
        DONE.1.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names() {
        assert_eq!(safe_out("..\\..\\AppData\\Roaming\\Microsoft\\x.exe"), "AppData/Roaming/Microsoft/x.exe");
        assert_eq!(safe_out("C:\\Windows\\evil.dll"), "C/Windows/evil.dll");
        assert_eq!(safe_out("/etc/passwd"), "etc/passwd");
        assert_eq!(safe_out("Disc 1/cover.jpg"), "Disc 1/cover.jpg");
        assert_eq!(safe_out("file.txt:stream"), "file.txtstream");
        assert_eq!(safe_out("name. "), "name");
        assert_eq!(safe_out("normal.zip"), "normal.zip");
    }

    #[test]
    fn left_paused() {
        let mut h = History::load(std::env::temp_dir().join("ferry-no-such-history.json"));
        for (gid, status, slot) in [("aa", "active", false), ("bb", "paused", true), ("cc", "complete", false), ("vid1", "active", false), ("dd", "resolving", false)] {
            h.insert(Rec { gid: gid.into(), status: status.into(), slot, held: true, ..Default::default() });
        }
        assert_eq!(leave_paused(&mut h), ["aa", "bb", "vid1"]);
        assert_eq!(h.get("vid1").unwrap().status, "paused");
        // No schedule: nothing brings them back but the user.
        assert!(h.recs.iter().filter(|r| r.status != "resolving" && !r.is_final()).all(|r| !r.slot && !r.held));
    }

    #[test]
    fn failed_stay_put() {
        let s = "http://a/1\n gid=aa\n dir=/x\nhttp://a/2\n gid=bb\n split=16\n";
        assert_eq!(pause_failed(s, &["bb".into()]).as_deref(), Some("http://a/1\n gid=aa\n dir=/x\nhttp://a/2\n gid=bb\n pause=true\n split=16\n"));
        assert_eq!(pause_failed(s, &["cc".into()]), None);
    }

    #[test]
    fn free_names() {
        let d = std::env::temp_dir().join("ferry-free-name-test");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let dir = d.to_string_lossy().to_string();
        assert_eq!(free_name(&dir, "a.bin"), None);
        std::fs::write(d.join("a.bin"), b"x").unwrap();
        assert_eq!(free_name(&dir, "a.bin").as_deref(), Some("a.1.bin"));
        std::fs::write(d.join("a.1.bin"), b"x").unwrap();
        assert_eq!(free_name(&dir, "a.bin").as_deref(), Some("a.2.bin"));
        std::fs::write(d.join("noext"), b"x").unwrap();
        assert_eq!(free_name(&dir, "noext").as_deref(), Some("noext.1"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn own_ids() {
        let (a, b) = (own_id("dbr"), own_id("dbr"));
        assert_ne!(a, b);
        assert_eq!(a.len(), 16);
        // Not the plain counter, which starts again with each run.
        assert!(!a.starts_with("dbr00000000"));
    }

    #[test]
    fn queue_order() {
        let q = |s: &str| -> Vec<(String, i8)> { s.split(' ').map(|x| (x.to_string(), match x.as_bytes()[0] { b'h' => 1, b'l' => -1, _ => 0 })).collect() };
        // Applying the moves one by one, as aria2 does.
        let after = |s: &str| {
            let mut v: Vec<String> = q(s).into_iter().map(|x| x.0).collect();
            for (g, i) in moves(&q(s)) {
                let from = v.iter().position(|x| *x == g).unwrap();
                let x = v.remove(from);
                v.insert(i, x);
            }
            v.join(" ")
        };
        assert_eq!(after("l1 n1 h1 n2 l2 h2"), "h1 h2 n1 n2 l1 l2");
        assert_eq!(after("n1 l1 n2"), "n1 n2 l1");
        assert_eq!(moves(&q("n1 n2 n3 h1")).len(), 1);
        assert!(moves(&q("h1 h2 n1 l1")).is_empty());
        assert!(moves(&[]).is_empty());
    }

    #[test]
    fn refused_answers() {
        assert!(refused("HTTP 404"));
        assert!(refused("HTTP 403 Forbidden"));
        assert!(!refused("HTTP 429"));
        assert!(!refused("HTTP 503"));
        assert!(!refused("Timeout"));
    }

    #[test]
    fn wanted_files() {
        let link = |name: &str, size| crate::debrid::Link { url: String::new(), name: name.into(), size, svc: None, path: String::new(), chunks: 0 };
        let want = vec![("Disc 1/Cover.jpg".to_string(), 100), ("movie.mkv".to_string(), 0)];
        assert!(wanted(&link("cover.jpg", 100), &want));
        assert!(!wanted(&link("cover.jpg", 200), &want)); // Disc 2's cover
        assert!(wanted(&link("cover.jpg", 0), &want)); // size unknown
        assert!(wanted(&link("Movie.mkv", 5), &want));
        assert!(!wanted(&link("sample.mkv", 100), &want));
        // Same name and size, told apart by folder.
        let at = |path: &str| crate::debrid::Link { url: String::new(), name: "cover.jpg".into(), size: 100, svc: None, path: path.into(), chunks: 0 };
        let want = vec![("Pack/Disc 1/Cover.jpg".to_string(), 100)];
        assert!(wanted(&at("Disc 1/cover.jpg"), &want));
        assert!(!wanted(&at("Pack/Disc 2/cover.jpg"), &want));
        assert!(wanted(&at(""), &want)); // service gave no folders
    }

    #[test]
    fn empty_folders_go() {
        let base = std::env::temp_dir().join(format!("ferry-drop-{}", std::process::id()));
        let deep = base.join("Album").join("Disc 1").join("Extras");
        let kept = base.join("Album").join("Disc 2");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(kept.join("left.txt"), b"x").unwrap();
        let b = base.to_string_lossy().to_string();
        drop_empty(vec![(deep.to_string_lossy().to_string(), b.clone()), (kept.to_string_lossy().to_string(), b.clone())]);
        assert!(!base.join("Album").join("Disc 1").exists());
        assert!(kept.join("left.txt").exists());
        assert!(base.exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn torrent_folders() {
        assert_eq!(folder_of("Pack/Disc 1/a.jpg"), Some(crate::sys::native("Pack/Disc 1")));
        assert_eq!(folder_of("a.jpg"), None);
        assert_eq!(folder_of("../../x/a.jpg").as_deref(), Some("x"));
        assert_eq!(folder_of("C:/Windows/a.dll"), Some(crate::sys::native("C_/Windows")));
        assert_eq!(folder_of("Bad: name?/ end. /a"), Some(crate::sys::native("Bad_ name_/end")));
    }

    #[test]
    fn magnet_names() {
        assert_eq!(name_from_url("magnet:?xt=urn:btih:abc&dn=Test+Pack%20%C3%B1&tr=x"), "Test Pack ñ");
        assert_eq!(name_from_url("magnet:?xt=urn:btih:abc"), "magnet");
        assert_eq!(name_from_url("magnet:?dn=100%25"), "100%");
        assert_eq!(name_from_url("https://x.com/a/file.zip?k=1"), "file.zip");
    }
}
