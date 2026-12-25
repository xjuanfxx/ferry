//! Our own record of every download: URL, folder, date added, and the final
//! result of finished ones. aria2 forgets finished downloads on restart, so
//! completed and failed ones live only here (`history.json`).

use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct Rec {
    pub gid: String,
    pub url: String,
    pub dir: String,
    /// File name the user chose (empty = automatic).
    pub out: String,
    pub conns: u32,
    pub added: u64,
    pub finished: u64,
    pub name: String,
    pub path: String,
    pub total: u64,
    /// "waiting"/"active"/"paused" while aria2 has it, then "complete" or "error".
    pub status: String,
    pub error: String,
    /// Hoster link or magnet the direct `url` came from (debrid), else empty.
    pub origin: String,
    /// Its own speed limit in bytes per second (0 = none).
    pub limit: u64,
    /// Paused by the schedule (not by the user): resumed when the window opens.
    pub held: bool,
    /// From a debrid service that already has as many downloads running as
    /// it allows: kept paused until one of them ends (see aria2::slots).
    pub slot: bool,
    /// Automatic tries after a network failure, and when the next one is due
    /// (Unix seconds, 0 = none).
    pub tries: u32,
    pub retry_at: u64,
    /// A torrent's picked files ("1,3", aria2's indexes), empty = all.
    pub select: String,
    /// A magnet whose files haven't been picked yet (asked again after a restart).
    pub ask: bool,
    /// The debrid service that gave the link (its id), empty = none.
    pub via: String,
    /// The torrent this file came with (one debrid torrent gives several
    /// downloads, shown as one row), and that torrent's name. Empty = none.
    pub group: String,
    pub group_name: String,
    /// The download folder before the torrent's own folders were added
    /// ("D:\Music" for "D:\Music\Album\Disc 1"). Empty = same as `dir`.
    pub base: String,
    /// Its archive, extracted: "ok:<folder>" or "err:<why>" (see extract.rs).
    pub extract: String,
    /// A video download (see video.rs): what to get, "a=0;h=1080;c=mp4;s=0".
    pub video: String,
    /// Its queue: 1 high, 0 normal, -1 low (see aria2::queues).
    pub prio: i8,
}

impl Rec {
    /// The link the user gave: the same for every try and for what a debrid
    /// service turned it into.
    pub fn source(&self) -> &str {
        if self.origin.is_empty() { &self.url } else { &self.origin }
    }
    pub fn is_final(&self) -> bool {
        self.status == "complete" || self.status == "error"
    }
}

pub struct History {
    path: PathBuf,
    pub recs: Vec<Rec>,
    dirty: bool,
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn rec_from(v: &Value) -> Option<Rec> {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let n = |k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let gid = s("gid");
    if gid.is_empty() {
        return None;
    }
    Some(Rec {
        gid,
        url: s("url"),
        dir: s("dir"),
        out: s("out"),
        conns: n("conns").clamp(1, 16) as u32,
        added: n("added"),
        finished: n("finished"),
        name: s("name"),
        path: s("path"),
        total: n("total"),
        status: s("status"),
        error: s("error"),
        origin: s("origin"),
        limit: n("limit"),
        held: v.get("held").and_then(|x| x.as_bool()).unwrap_or(false),
        slot: v.get("slot").and_then(|x| x.as_bool()).unwrap_or(false),
        tries: n("tries") as u32,
        retry_at: n("retry_at"),
        select: s("select"),
        ask: v.get("ask").and_then(|x| x.as_bool()).unwrap_or(false),
        via: s("via"),
        group: s("group"),
        group_name: s("group_name"),
        base: s("base"),
        extract: s("extract"),
        video: s("video"),
        prio: v.get("prio").and_then(|x| x.as_i64()).unwrap_or(0).clamp(-1, 1) as i8,
    })
}

fn rec_to(r: &Rec) -> Value {
    json!({
        "gid": r.gid, "url": r.url, "dir": r.dir, "out": r.out, "conns": r.conns,
        "added": r.added, "finished": r.finished, "name": r.name, "path": r.path,
        "total": r.total, "status": r.status, "error": r.error, "origin": r.origin,
        "limit": r.limit, "held": r.held, "slot": r.slot, "tries": r.tries, "retry_at": r.retry_at, "select": r.select, "ask": r.ask, "via": r.via, "group": r.group, "group_name": r.group_name, "base": r.base, "extract": r.extract, "video": r.video, "prio": r.prio,
    })
}

impl History {
    pub fn load(path: PathBuf) -> Self {
        let recs = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.get("downloads").and_then(|d| d.as_array()).cloned())
            .map(|a| a.iter().filter_map(rec_from).collect())
            .unwrap_or_default();
        History { path, recs, dirty: false }
    }

    pub fn get(&self, gid: &str) -> Option<&Rec> {
        self.recs.iter().find(|r| r.gid == gid)
    }

    pub fn get_mut(&mut self, gid: &str) -> Option<&mut Rec> {
        self.recs.iter_mut().find(|r| r.gid == gid)
    }

    pub fn insert(&mut self, r: Rec) {
        self.recs.retain(|x| x.gid != r.gid);
        self.recs.push(r);
        self.dirty = true;
    }

    pub fn remove(&mut self, gid: &str) {
        let before = self.recs.len();
        self.recs.retain(|r| r.gid != gid);
        if self.recs.len() != before {
            self.dirty = true;
        }
    }

    pub fn touch(&mut self) {
        self.dirty = true;
    }

    /// Writes the file only when something worth keeping changed.
    pub fn save(&mut self) {
        if !self.dirty {
            return;
        }
        let list: Vec<Value> = self.recs.iter().map(rec_to).collect();
        let body = serde_json::to_vec_pretty(&json!({ "version": 1, "downloads": list })).unwrap_or_default();
        let tmp = self.path.with_extension("json.tmp");
        // On the disk before it replaces the old one: a power cut right after
        // could leave an empty file.
        let written = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(&body).and_then(|_| f.sync_all()));
        if written.is_ok() && std::fs::rename(&tmp, &self.path).is_ok() {
            self.dirty = false;
        }
    }
}
