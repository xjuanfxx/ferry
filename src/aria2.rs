//! aria2 engine: spawns the aria2 process and talks to it over JSON-RPC.

use serde_json::{json, Value};
use std::collections::hash_map::RandomState;
use crate::history::{now, History, Rec};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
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
    /// Connections open right now.
    pub connections: u32,
}

#[derive(Default)]
pub struct Snapshot {
    pub items: Vec<Item>,
    pub down: u64,
    pub up: u64,
    pub error: Option<String>,
}

pub enum Cmd {
    /// `paused`: put it on the list without starting it.
    Add { urls: Vec<String>, name: Option<String>, conns: u32, dir: String, overwrite: bool, paused: bool },
    /// How many downloads run at the same time.
    SetParallel(u32),
    Pause(Vec<String>),
    Resume(Vec<String>),
    /// Remove from the list; with `true` also send the files to the Recycle Bin.
    Remove(Vec<String>, bool),
    /// Add failed downloads again with the same URL, folder and name.
    Retry(Vec<String>),
    /// Stop unfinished downloads, remove them and delete their partial files.
    Cancel(Vec<String>),
    Quit,
}

pub struct Aria2 {
    child: Child,
    url: String,
    secret: String,
    agent: ureq::Agent,
}

/// Where to find the aria2 binary: aria2-next.exe ships next to ferry.exe
/// (see ROADMAP.md "Cómo compilar").
pub fn find_binary() -> Option<PathBuf> {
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
    }
}

const KEYS: [&str; 11] = [
    "gid", "status", "totalLength", "completedLength", "downloadSpeed",
    "files", "dir", "errorMessage", "bittorrent", "errorCode", "connections",
];

impl Aria2 {
    pub fn start(bin: &Path, data_dir: &Path, download_dir: &str) -> Result<Self, String> {
        std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        let session = data_dir.join("ferry.session");
        let old = data_dir.join("nimbo.session");
        if !session.exists() && old.exists() {
            let _ = std::fs::rename(&old, &session);
        }
        if !session.exists() {
            std::fs::write(&session, b"").map_err(|e| e.to_string())?;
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
            "--auto-file-renaming=true".to_string(),
            "--console-log-level=error".to_string(),
            "--summary-interval=0".to_string(),
        ]);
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
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = cmd.spawn().map_err(|e| format!("No se pudo iniciar aria2: {e}"))?;
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(5)).build();
        let mut a = Aria2 { child, url: format!("http://127.0.0.1:{port}/jsonrpc"), secret, agent };

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if a.call("aria2.getVersion", vec![]).is_ok() {
                return Ok(a);
            }
            if let Ok(Some(st)) = a.child.try_wait() {
                return Err(format!("aria2 se cerró al iniciar ({st})"));
            }
            if Instant::now() > deadline {
                a.kill();
                return Err("aria2 no respondió a tiempo".into());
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
            ("aria2.tellWaiting", vec![json!(0), json!(1000), keys.clone()]),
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

fn add_one(a: &Aria2, hist: &mut History, url: &str, dir: &str, out: &str, conns: u32, overwrite: bool, paused: bool) {
    let conns = conns.clamp(1, 16);
    let mut opts = json!({
        "dir": dir,
        "split": conns.to_string(),
        "max-connection-per-server": conns.to_string(),
    });
    if !out.is_empty() {
        opts["out"] = json!(out);
    }
    if overwrite {
        // Replace the existing file instead of saving as name.1.ext
        opts["allow-overwrite"] = json!("true");
    }
    if paused {
        opts["pause"] = json!("true");
    }
    // Sent by the browser extension: the browser's cookies, page and user agent.
    if let Some(x) = crate::browser::take_extra(url) {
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
    if let Ok(Value::String(gid)) = a.call("aria2.addUri", vec![json!([url]), opts]) {
        hist.insert(Rec {
            gid,
            url: url.to_string(),
            dir: dir.to_string(),
            out: out.to_string(),
            conns,
            added: now(),
            status: "waiting".into(),
            ..Default::default()
        });
    }
}

fn handle(a: &Aria2, hist: &mut History, status: &HashMap<String, String>, cmd: Cmd) {
    let st = |g: &String| status.get(g).map(|s| s.as_str()).unwrap_or("");
    match cmd {
        Cmd::Add { urls, name, conns, dir, overwrite, paused } => {
            let single = urls.len() == 1;
            for u in urls {
                let out = if single { name.clone().unwrap_or_default() } else { String::new() };
                add_one(a, hist, &u, &dir, &out, conns, overwrite, paused);
            }
        }
        Cmd::Pause(gids) => {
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
            let calls: Vec<_> = gids
                .iter()
                .filter(|g| st(g) == "paused")
                .map(|g| ("aria2.unpause", vec![json!(g)]))
                .collect();
            if !calls.is_empty() {
                let _ = a.multicall(calls);
            }
        }
        Cmd::Remove(gids, delete_files) => {
            let files: Vec<String> = if delete_files {
                gids.iter()
                    .filter_map(|g| hist.get(g))
                    .filter(|r| !r.path.is_empty())
                    .map(|r| r.path.replace('/', "\\"))
                    .collect()
            } else {
                vec![]
            };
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
            }
            if !files.is_empty() {
                std::thread::spawn(move || trash_files(files));
            }
        }
        Cmd::Cancel(gids) => {
            // Where the partial files are (aria2 knows even before our history does).
            let mut files = vec![];
            for g in &gids {
                if let Ok(v) = a.call("aria2.tellStatus", vec![json!(g), json!(["files", "status"])]) {
                    if v.get("status").and_then(Value::as_str) == Some("complete") {
                        continue; // finished meanwhile: keep it
                    }
                    if let Some(p) = v.pointer("/files/0/path").and_then(Value::as_str) {
                        if !p.is_empty() {
                            files.push(p.replace('/', "\\"));
                        }
                    }
                }
                let _ = a.call("aria2.forceRemove", vec![json!(g)]);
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
                add_one(a, hist, &r.url, &r.dir, &r.out, r.conns, false, false);
                hist.remove(&g);
            }
        }
        Cmd::SetParallel(n) => {
            let _ = a.call("aria2.changeGlobalOption", vec![json!({"max-concurrent-downloads": n.clamp(1, 10).to_string()})]);
        }
        Cmd::Quit => {}
    }
}

/// Sends finished or partial files (and aria2's `.aria2` control file) to the
/// Recycle Bin. aria2 may still hold them open for a moment after a remove.
fn trash_files(files: Vec<String>) {
    for f in files {
        for p in [f.clone(), format!("{f}.aria2")] {
            let path = Path::new(&p);
            for _ in 0..15 {
                if !path.exists() || trash::delete(path).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

fn name_from_url(url: &str) -> String {
    let last = url.split(['?', '#']).next().unwrap_or(url);
    let last = last.trim_end_matches('/').rsplit('/').next().unwrap_or(last);
    if last.is_empty() { url.to_string() } else { last.to_string() }
}

/// Moves finished downloads out of aria2 into our history and returns the
/// list the UI shows: live downloads first, then finished ones (newest first).
fn merge(a: &Aria2, hist: &mut History, snap: Snapshot) -> Snapshot {
    let t = now();
    let (down, up) = (snap.down, snap.up);
    let mut finished = vec![];
    let mut live = vec![];
    for mut it in snap.items {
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
        rec.status = it.status.clone();
        if it.status == "complete" || it.status == "error" {
            rec.error = it.error.clone();
            rec.finished = t;
            finished.push(it.gid.clone());
        } else {
            it.added = rec.added;
            it.conns = rec.conns;
            live.push(it);
        }
    }
    if !finished.is_empty() {
        hist.touch();
        let _ = a.multicall(finished.iter().map(|g| ("aria2.removeDownloadResult", vec![json!(g)])).collect());
    }
    // Anything we thought was in progress but aria2 no longer has was lost
    // (for example the app was killed before the session was saved).
    let present: HashSet<&str> = live.iter().map(|i| i.gid.as_str()).collect();
    let mut lost = false;
    for r in hist.recs.iter_mut() {
        if !r.is_final() && !present.contains(r.gid.as_str()) {
            r.status = "error".into();
            r.error = "interrupted".into();
            r.finished = t;
            lost = true;
        }
    }
    if lost {
        hist.touch();
    }

    let mut done: Vec<&Rec> = hist.recs.iter().filter(|r| r.is_final()).collect();
    done.sort_by(|x, y| y.finished.cmp(&x.finished));
    let mut items = live;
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
        url: r.url.clone(),
        added: r.added,
        finished: r.finished,
        conns: r.conns,
        connections: 0,
    }));
    Snapshot { items, down, up, error: None }
}

/// Background loop: applies commands and pushes a snapshot about once per second.
pub fn run_worker(
    bin: PathBuf,
    data_dir: PathBuf,
    download_dir: String,
    rx: Receiver<Cmd>,
    push: impl Fn(Snapshot) + Send + 'static,
) {
    let mut a = match Aria2::start(&bin, &data_dir, &download_dir) {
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
    let mut hist = History::load(data_dir.join("history.json"));
    let mut status: HashMap<String, String> = HashMap::new();
    let mut first = true;
    'outer: loop {
        // Poll right away on start so the list (and history) shows immediately.
        let wait = if first { Duration::ZERO } else { Duration::from_millis(1000) };
        first = false;
        match rx.recv_timeout(wait) {
            Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(c) => {
                handle(&a, &mut hist, &status, c);
                while let Ok(c) = rx.try_recv() {
                    if matches!(c, Cmd::Quit) {
                        break 'outer;
                    }
                    handle(&a, &mut hist, &status, c);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        match a.poll() {
            Ok(snap) => {
                status = snap.items.iter().map(|i| (i.gid.clone(), i.status.clone())).collect();
                let snap = merge(&a, &mut hist, snap);
                hist.save();
                push(snap);
            }
            Err(e) => push(Snapshot { error: Some(format!("aria2: {e}")), ..Default::default() }),
        }
    }
    hist.save();
    a.shutdown();
}
