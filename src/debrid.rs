//! Debrid services (Real-Debrid, AllDebrid, Premiumize, TorBox): a link to a
//! file hoster, or a magnet the service already has, is swapped for a direct
//! premium link before aria2 gets it, the way JDownloader's multihosters work.
//!
//! The API keys stay on this PC (encrypted with DPAPI in settings.json) and
//! only go to the service they belong to.

use crate::net::{self, form};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Svc {
    RealDebrid,
    AllDebrid,
    Premiumize,
    TorBox,
}

pub const ALL: [Svc; 4] = [Svc::RealDebrid, Svc::AllDebrid, Svc::Premiumize, Svc::TorBox];

impl Svc {
    pub fn id(self) -> &'static str {
        match self {
            Svc::RealDebrid => "realdebrid",
            Svc::AllDebrid => "alldebrid",
            Svc::Premiumize => "premiumize",
            Svc::TorBox => "torbox",
        }
    }
    pub fn from_id(s: &str) -> Option<Svc> {
        ALL.into_iter().find(|v| v.id() == s)
    }
    pub fn name(self) -> &'static str {
        match self {
            Svc::RealDebrid => "Real-Debrid",
            Svc::AllDebrid => "AllDebrid",
            Svc::Premiumize => "Premiumize",
            Svc::TorBox => "TorBox",
        }
    }
    /// Where the user finds their API key.
    pub fn key_page(self) -> &'static str {
        match self {
            Svc::RealDebrid => "https://real-debrid.com/apitoken",
            Svc::AllDebrid => "https://alldebrid.com/apikeys/",
            Svc::Premiumize => "https://www.premiumize.me/account",
            Svc::TorBox => "https://torbox.app/settings",
        }
    }
    fn base(self) -> String {
        // FERRY_DEBRID_TEST=http://127.0.0.1:PORT points every service at a local mock.
        if let Ok(t) = std::env::var("FERRY_DEBRID_TEST") {
            return format!("{}/{}", t.trim_end_matches('/'), self.id());
        }
        match self {
            Svc::RealDebrid => "https://api.real-debrid.com/rest/1.0",
            Svc::AllDebrid => "https://api.alldebrid.com/v4",
            Svc::Premiumize => "https://www.premiumize.me/api",
            Svc::TorBox => "https://api.torbox.app/v1/api",
        }
        .to_string()
    }
}

#[derive(Clone, Debug)]
pub struct Account {
    pub svc: Svc,
    pub key: String,
    pub on: bool,
}

/// A direct link from the service.
#[derive(Clone, Debug)]
pub struct Link {
    pub url: String,
    pub name: String,
    pub size: u64,
    /// Not direct yet: the service's own link for this file, made direct
    /// with `finish` only once the file is picked (saves one call per file
    /// left out).
    pub svc: Option<Svc>,
    /// Where the file sits inside the torrent ("Disc 1/cover.jpg"), so files
    /// of the same name in different folders can be told apart. Empty when
    /// the service doesn't say.
    pub path: String,
    /// The most connections the service allows for this file (Real-Debrid
    /// says it with each link), 0 = it doesn't say.
    pub chunks: u32,
}

pub enum Outcome {
    /// No enabled service handles this link: download it as it is.
    NotHandled,
    /// The links, the service that gave them, and the torrent packed in one
    /// archive by a service tried before (used when every file is picked).
    Links(Vec<Link>, Svc, Option<(Vec<Link>, Svc)>),
    Failed(String),
}

static ACCOUNTS: Mutex<Vec<Account>> = Mutex::new(Vec::new());
/// Connections per file and downloads at once for links from a service
/// (Settings > Debrid). The services' terms give no numbers, so these are
/// kept modest; the limits a service's API states are followed on top.
static LIMITS: Mutex<(u32, u32)> = Mutex::new((8, 4));
/// AllDebrid's own limit of downloads at once for some hosters (its
/// /user/hosts `limitSimuDl`), by domain.
static HOST_SLOTS: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);

pub fn set_limits(conns: u32, at_once: u32) {
    if let Ok(mut l) = LIMITS.lock() {
        *l = (conns.clamp(1, 16), at_once.clamp(1, 16));
    }
}

/// Connections for one file from a service: what was asked, no more than
/// the setting, and no more than the service allows for that file.
pub fn conns_for(asked: u32, chunks: u32) -> u32 {
    let cap = LIMITS.lock().map(|l| l.0).unwrap_or(8);
    let mut n = asked.clamp(1, 16).min(cap);
    if chunks > 0 {
        n = n.min(chunks);
    }
    n.max(1)
}

/// Which downloads share a limit, and how many of them may run at once:
/// all the links of one service, or, where AllDebrid limits a hoster on its
/// own, the links of that hoster.
pub fn slot(via: &str, origin: &str) -> Option<(String, u32)> {
    let svc = Svc::from_id(via)?;
    let n = LIMITS.lock().map(|l| l.1).unwrap_or(4);
    if svc == Svc::AllDebrid {
        let host = host_of(origin);
        let own = HOST_SLOTS.lock().ok().and_then(|m| {
            m.as_ref()?.iter().find(|(d, _)| matches(&host, std::slice::from_ref(d))).map(|(_, v)| *v)
        });
        if let Some(h) = own.filter(|h| *h > 0) {
            if h < n {
                return Some((format!("{}:{host}", svc.id()), h));
            }
        }
    }
    Some((svc.id().to_string(), n))
}

/// Real-Debrid's `chunks` (the most connections it allows for that link).
fn chunks_of(v: &Value) -> u32 {
    v.get("chunks").and_then(Value::as_i64).filter(|c| *c > 0).map(|c| c.min(16) as u32).unwrap_or(0)
}
static HOSTS: Mutex<Option<HashMap<Svc, (Vec<String>, Instant)>>> = Mutex::new(None);

/// Accounts in priority order (the first that can handle a link is used).
pub fn set_accounts(v: Vec<Account>) {
    if let Ok(mut a) = ACCOUNTS.lock() {
        *a = v;
    }
}

fn enabled() -> Vec<Account> {
    ACCOUNTS.lock().map(|a| a.iter().filter(|x| x.on && !x.key.trim().is_empty()).cloned().collect()).unwrap_or_default()
}

/// Torrents and magnets go through the services too (to use their cache).
static TORRENTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Hosts the user never wants sent to a service.
static SKIP: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Links the browser was already downloading: they are direct, no service needed.
static DIRECT: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn set_rules(torrents: bool, skip: &str) {
    TORRENTS.store(torrents, std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut s) = SKIP.lock() {
        *s = skip_list(skip);
    }
}

/// "bzzhr.to, https://www.example.com/x" -> ["bzzhr.to", "example.com"]
pub fn skip_list(text: &str) -> Vec<String> {
    text.split([',', ' ', ';', '\n'])
        .map(|h| if h.contains("://") { host_of(h) } else { host_of(&format!("x://{h}")) })
        .filter(|h| !h.is_empty())
        .collect()
}

pub fn torrents() -> bool {
    TORRENTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The browser extension caught this download: the browser could fetch it
/// as it is, so it goes straight to aria2.
pub fn mark_direct(url: &str) {
    if let Ok(mut d) = DIRECT.lock() {
        if d.len() > 200 {
            d.drain(..100);
        }
        d.push(url.to_string());
    }
}

/// Should this link be offered to the services at all?
pub fn wants(url: &str) -> bool {
    if url.to_ascii_lowercase().starts_with("magnet:") {
        return torrents();
    }
    if DIRECT.lock().is_ok_and(|d| d.iter().any(|u| u == url)) {
        return false;
    }
    let skip = SKIP.lock().map(|s| s.clone()).unwrap_or_default();
    !matches(&host_of(url), &skip)
}

/// Is any service set up? (Links then go through `resolve` first.)
pub fn active() -> bool {
    !enabled().is_empty()
}

fn host_of(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or("");
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    host.trim_start_matches("www.").to_ascii_lowercase()
}

/// Is this link on one of these sites (subdomains count)?
pub fn on_sites(url: &str, list: &[String]) -> bool {
    matches(&host_of(url), list)
}

fn matches(host: &str, list: &[String]) -> bool {
    !host.is_empty()
        && list.iter().any(|d| {
            let d = d.trim().trim_start_matches("www.").to_ascii_lowercase();
            !d.is_empty() && (host == d || host.ends_with(&format!(".{d}")))
        })
}

/// Hosters the service supports (cached for 6 hours).
fn hosts(a: &Account) -> Vec<String> {
    if let Ok(g) = HOSTS.lock() {
        if let Some((list, at)) = g.as_ref().and_then(|m| m.get(&a.svc)) {
            if at.elapsed() < Duration::from_secs(6 * 3600) && !list.is_empty() {
                return list.clone();
            }
        }
    }
    let list = fetch_hosts(a).unwrap_or_default();
    if !list.is_empty() {
        if let Ok(mut g) = HOSTS.lock() {
            g.get_or_insert_with(HashMap::new).insert(a.svc, (list.clone(), Instant::now()));
        }
    }
    list
}

/// Hosters a service says are down right now, by domain (name to show),
/// asked again after 10 minutes.
static DOWN: Mutex<Option<HashMap<Svc, (Vec<(String, String)>, Instant)>>> = Mutex::new(None);

/// The hosters a service reports as down: (domain, name). Real-Debrid's
/// /hosts/status and AllDebrid's /hosts; the others say nothing here
/// (TorBox leaves hosters that are down out of its list already).
fn fetch_down(a: &Account) -> Vec<(String, String)> {
    let mut out = vec![];
    match a.svc {
        Svc::RealDebrid => {
            if let Ok(Value::Object(m)) = call(a, "GET", "/hosts/status", None) {
                for (domain, h) in m {
                    if h.get("status").and_then(Value::as_str) == Some("down") {
                        let name = h.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).unwrap_or(&domain).to_string();
                        out.push((domain.to_ascii_lowercase(), name));
                    }
                }
            }
        }
        Svc::AllDebrid => {
            if let Ok(v) = call(a, "GET", "/hosts?hostsOnly=true", None) {
                if let Some(Value::Object(hs)) = v.pointer("/data/hosts") {
                    for h in hs.values() {
                        if h.get("status").and_then(Value::as_bool) == Some(false) {
                            let name = s(h, "name");
                            for d in h.get("domains").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                                out.push((d.to_ascii_lowercase(), name.clone()));
                            }
                        }
                    }
                }
            }
        }
        Svc::Premiumize | Svc::TorBox => {}
    }
    out
}

/// Is this link's hoster down at that service right now? Its name if so.
fn hoster_down(a: &Account, host: &str) -> Option<String> {
    // Several links at once: one asks the service, the others wait for it.
    static ASKING: Mutex<()> = Mutex::new(());
    let _one = ASKING.lock();
    let cached = DOWN.lock().ok().and_then(|g| g.as_ref().and_then(|m| m.get(&a.svc)).filter(|(_, at)| at.elapsed() < Duration::from_secs(600)).map(|(l, _)| l.clone()));
    let list = match cached {
        Some(l) => l,
        None => {
            let l = fetch_down(a);
            if let Ok(mut g) = DOWN.lock() {
                g.get_or_insert_with(HashMap::new).insert(a.svc, (l.clone(), Instant::now()));
            }
            l
        }
    };
    list.into_iter().find(|(d, _)| matches(host, std::slice::from_ref(d))).map(|(_, n)| n)
}

/// "ClicknUpload is down at Real-Debrid right now. Try again later."
fn down_message(hoster: &str, svcs: &[Svc]) -> String {
    let names = svcs.iter().map(|s| s.name()).collect::<Vec<_>>().join(", ");
    crate::tr(
        &format!("{hoster} is down at {names} right now. Try again later."),
        &format!("{hoster} está caído en {names} ahora mismo. Prueba más tarde."),
    )
}

/// Turns a hoster link or magnet into direct links. Services are tried in
/// order, only those that support the link's host, and the next one is asked
/// when one fails. A magnet that no service has ready (cached) is left to
/// aria2, peer to peer. Blocking: call it off the UI thread.
/// `last`: a service to ask only after the others (it just gave a link
/// that failed).
pub fn resolve_with(url: &str, last: Option<Svc>) -> Outcome {
    let mut accts = enabled();
    if accts.is_empty() {
        return Outcome::NotHandled;
    }
    if let Some(l) = last {
        accts.sort_by_key(|a| a.svc == l);
    }
    // Hosters down at the services that support them: (hoster, services).
    let mut down: Option<(String, Vec<Svc>)> = None;
    let magnet = url.to_ascii_lowercase().starts_with("magnet:");
    let host = host_of(url);
    let mut errors = vec![];
    // A torrent a service only has packed in one archive: used if no other
    // service has its files one by one (those can be picked).
    let mut packed: Option<(Vec<Link>, Svc)> = None;
    for a in &accts {
        if !magnet && !matches(&host, &hosts(a)) {
            continue;
        }
        if !magnet {
            if let Some(name) = hoster_down(a, &host) {
                let d = down.get_or_insert((name, vec![]));
                d.1.push(a.svc);
                continue;
            }
        }
        let r = if magnet { magnet_links(a, url) } else { unrestrict(a, url).map(|v| (v, false)) };
        match r {
            Ok((v, true)) if !v.is_empty() => {
                errors.push(format!("{}: {}", a.svc.name(), crate::tr("packed in one archive", "empaquetado en un solo archivo")));
                packed.get_or_insert((v, a.svc));
            }
            Ok((v, _)) if !v.is_empty() => return Outcome::Links(v, a.svc, packed),
            Ok(_) => errors.push(format!("{}: no files", a.svc.name())),
            Err(e) => errors.push(format!("{}: {e}", a.svc.name())),
        }
    }
    if let Some((v, svc)) = packed {
        return Outcome::Links(v, svc, None);
    }
    // Only skipped because the hoster is down: say so plainly.
    if let Some((name, svcs)) = down {
        if errors.is_empty() {
            return Outcome::Failed(down_message(&name, &svcs));
        }
        errors.push(down_message(&name, &svcs));
    }
    if errors.is_empty() || magnet {
        if magnet && !errors.is_empty() {
            eprintln!("Ferry: not cached, going peer to peer: {}", errors.join(" · "));
        }
        Outcome::NotHandled
    } else {
        Outcome::Failed(errors.join(" · "))
    }
}

/// Are some of these links not direct yet (see Link::svc)?
pub fn unfinished(links: &[Link]) -> bool {
    links.iter().any(|l| l.svc.is_some())
}

/// Makes every link direct, asking its service for the ones that aren't
/// yet. Blocking: call it off the UI thread.
pub fn finish(links: Vec<Link>) -> Result<Vec<Link>, String> {
    let accts = enabled();
    let mut out = vec![];
    for l in links {
        let Some(svc) = l.svc else {
            out.push(l);
            continue;
        };
        let a = accts
            .iter()
            .find(|a| a.svc == svc)
            .ok_or_else(|| format!("{}: {}", svc.name(), crate::tr("not set up", "sin configurar")))?;
        for mut d in unrestrict(a, &l.url).map_err(|e| format!("{}: {e}", svc.name()))? {
            if d.name.is_empty() {
                d.name = l.name.clone();
            }
            if d.size == 0 {
                d.size = l.size;
            }
            d.path = l.path.clone();
            out.push(d);
        }
    }
    Ok(out)
}

/// Account summary for Settings, e.g. "user · until 2027-01-03".
pub fn check(svc: Svc, key: &str) -> Result<String, String> {
    let a = Account { svc, key: key.trim().to_string(), on: true };
    let line = |user: String, premium: bool, until: String| {
        let tail = if !premium {
            crate::tr("free account", "cuenta gratuita")
        } else if until.is_empty() {
            "premium".to_string()
        } else {
            format!("{} {until}", crate::tr("until", "hasta"))
        };
        if user.is_empty() { tail } else { format!("{user} · {tail}") }
    };
    match svc {
        Svc::RealDebrid => {
            let v = call(&a, "GET", "/user", None)?;
            Ok(line(s(&v, "username"), s(&v, "type") == "premium", s(&v, "expiration").chars().take(10).collect()))
        }
        Svc::AllDebrid => {
            let v = call(&a, "GET", "/user", None)?;
            let u = v.pointer("/data/user").cloned().unwrap_or(Value::Null);
            let premium = u.get("isPremium").and_then(Value::as_bool).unwrap_or(false);
            Ok(line(s(&u, "username"), premium, date(u.get("premiumUntil").and_then(Value::as_i64).unwrap_or(0))))
        }
        Svc::Premiumize => {
            let v = call(&a, "GET", "/account/info", None)?;
            let id = v.get("customer_id").map(|c| c.to_string().trim_matches('"').to_string()).unwrap_or_default();
            let until = v.get("premium_until").and_then(Value::as_i64).unwrap_or(0);
            Ok(line(format!("#{id}"), until > 0, date(until)))
        }
        Svc::TorBox => {
            let v = call(&a, "GET", "/user/me", None)?;
            let d = v.get("data").cloned().unwrap_or(Value::Null);
            let plan = d.get("plan").and_then(Value::as_i64).unwrap_or(0);
            Ok(line(s(&d, "email"), plan != 0, s(&d, "premium_expires_at").chars().take(10).collect()))
        }
    }
}

// ---------- per service ----------

fn fetch_hosts(a: &Account) -> Result<Vec<String>, String> {
    let strings = |v: Option<&Value>| -> Vec<String> {
        v.and_then(Value::as_array).map(|x| x.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
    };
    Ok(match a.svc {
        Svc::RealDebrid => strings(Some(&call(a, "GET", "/hosts/domains", None)?)),
        Svc::AllDebrid => {
            alldebrid_slots(a);
            let v = call(a, "GET", "/hosts/domains", None)?;
            let mut l = strings(v.pointer("/data/hosts"));
            l.extend(strings(v.pointer("/data/streams")));
            l.extend(strings(v.pointer("/data/redirectors")));
            l
        }
        Svc::Premiumize => {
            let v = call(a, "GET", "/services/list", None)?;
            let mut l = strings(v.get("directdl"));
            if let Some(Value::Object(m)) = v.get("aliases") {
                for (k, al) in m {
                    if l.iter().any(|x| x == k) {
                        l.extend(strings(Some(al)));
                    }
                }
            }
            l
        }
        Svc::TorBox => {
            let v = call(a, "GET", "/webdl/hosters", None)?;
            v.get("data")
                .and_then(Value::as_array)
                .map(|hs| {
                    hs.iter()
                        .filter(|h| h.get("status").and_then(Value::as_bool).unwrap_or(true))
                        .flat_map(|h| strings(h.get("domains")))
                        .collect()
                })
                .unwrap_or_default()
        }
    })
}

fn unrestrict(a: &Account, url: &str) -> Result<Vec<Link>, String> {
    match a.svc {
        Svc::RealDebrid => {
            let v = call(a, "POST", "/unrestrict/link", Some(&form(&[("link", url)])))?;
            Ok(vec![Link { url: s(&v, "download"), name: s(&v, "filename"), size: n(&v, "filesize"), svc: None, path: String::new(), chunks: chunks_of(&v) }])
        }
        Svc::AllDebrid => alldebrid_unlock(a, url),
        Svc::Premiumize => premiumize_directdl(a, url),
        Svc::TorBox => {
            let v = call(a, "POST", "/webdl/createwebdownload", Some(&form(&[("link", url)])))?;
            let id = v.pointer("/data/webdownload_id").and_then(Value::as_i64).ok_or("no download id")?;
            torbox_files(a, "webdl", "web_id", id)
        }
    }
}

/// The files of a cached magnet. `true` with them: the service gave one
/// archive (.rar) for a torrent of several files, so they can't be picked.
fn magnet_links(a: &Account, magnet: &str) -> Result<(Vec<Link>, bool), String> {
    match a.svc {
        Svc::RealDebrid => {
            let v = call(a, "POST", "/torrents/addMagnet", Some(&form(&[("magnet", magnet)])))?;
            let id = s(&v, "id");
            if id.is_empty() {
                return Err("magnet not added".into());
            }
            let mut selected = false;
            let start = Instant::now();
            loop {
                let info = call(a, "GET", &format!("/torrents/info/{id}"), None)?;
                match s(&info, "status").as_str() {
                    "waiting_files_selection" if !selected => {
                        call(a, "POST", &format!("/torrents/selectFiles/{id}"), Some(&form(&[("files", "all")])))?;
                        selected = true;
                    }
                    "downloaded" => {
                        let links: Vec<String> = info
                            .get("links")
                            .and_then(Value::as_array)
                            .map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect())
                            .unwrap_or_default();
                        // One link per kept file, in the same order: name and
                        // size come from the file list, and the link is made
                        // direct only if the file is picked (see finish).
                        let files: Vec<(String, u64, String)> = info
                            .get("files")
                            .and_then(Value::as_array)
                            .map(|f| {
                                f.iter()
                                    .filter(|x| x.get("selected").and_then(Value::as_i64) == Some(1))
                                    .map(|x| {
                                        let path = s(x, "path").trim_start_matches('/').to_string();
                                        (path.rsplit('/').next().unwrap_or(&path).to_string(), n(x, "bytes"), path)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        // Real-Debrid's paths leave out the torrent's own folder
                        // (other services and P2P keep it): put it back.
                        let root = s(&info, "filename");
                        let files: Vec<_> = if files.len() > 1 && !root.is_empty() {
                            files.into_iter().map(|(n, b, p)| (n, b, format!("{root}/{p}"))).collect()
                        } else {
                            files
                        };
                        if !links.is_empty() && files.len() == links.len() && files.iter().all(|f| !f.0.is_empty()) {
                            let out = links
                                .into_iter()
                                .zip(files)
                                .map(|(url, (name, size, path))| Link { url, name, size, svc: Some(a.svc), path, chunks: 0 })
                                .collect();
                            return Ok((out, false));
                        }
                        // Fewer links than files: Real-Debrid packed them in
                        // one .rar. Made direct now, kept as a last resort.
                        let mut out = vec![];
                        for l in &links {
                            out.extend(unrestrict(a, l)?);
                        }
                        return Ok((out, files.len() > links.len()));
                    }
                    st @ ("magnet_error" | "error" | "virus" | "dead") => return Err(format!("torrent {st}")),
                    _ => {}
                }
                // Cached torrents are ready at once; anything else would make
                // the service download it first: take it off the account and
                // let Ferry fetch it peer to peer instead.
                if start.elapsed() > Duration::from_secs(10) {
                    let _ = call(a, "DELETE", &format!("/torrents/delete/{id}"), None);
                    return Err(not_cached());
                }
                std::thread::sleep(Duration::from_millis(1500));
            }
        }
        Svc::AllDebrid => {
            let v = call(a, "POST", "/magnet/upload", Some(&form(&[("magnets[]", magnet)])))?;
            let m = v.pointer("/data/magnets/0").cloned().unwrap_or(Value::Null);
            if let Some(e) = m.pointer("/error/message").and_then(Value::as_str) {
                return Err(e.to_string());
            }
            if !m.get("ready").and_then(Value::as_bool).unwrap_or(false) {
                if let Some(id) = m.get("id").and_then(Value::as_i64) {
                    let _ = call(a, "POST", "/magnet/delete", Some(&form(&[("id", &id.to_string())])));
                }
                return Err(not_cached());
            }
            let id = m.get("id").and_then(Value::as_i64).ok_or("no magnet id")?.to_string();
            let files = call(a, "POST", "/magnet/files", Some(&form(&[("id[]", &id)])))?;
            let mut found = vec![];
            collect_links(&files, &mut found);
            let mut out = vec![];
            for (l, name, size, path) in found {
                match alldebrid_unlock(a, &l) {
                    Ok(v) => out.extend(v.into_iter().map(|mut x| {
                        x.path = path.clone();
                        x
                    })),
                    Err(_) => out.push(Link { url: l, name, size, svc: None, path: path.clone(), chunks: 0 }),
                }
            }
            Ok((out, false))
        }
        Svc::Premiumize => premiumize_directdl(a, magnet).map(|v| (v, false)),
        Svc::TorBox => {
            let v = call(a, "POST", "/torrents/createtorrent", Some(&form(&[("magnet", magnet), ("add_only_if_cached", "true")])))?;
            let id = v.pointer("/data/torrent_id").and_then(Value::as_i64).ok_or("no torrent id")?;
            torbox_files(a, "torrents", "torrent_id", id).map(|v| (v, false))
        }
    }
}

/// AllDebrid's limits of downloads at once per hoster, where it has one.
fn alldebrid_slots(a: &Account) {
    let Ok(v) = call(a, "GET", "/user/hosts", None) else { return };
    let mut m = HashMap::new();
    if let Some(Value::Object(hs)) = v.pointer("/data/hosts") {
        for h in hs.values() {
            let lim = h.get("limitSimuDl").and_then(Value::as_u64).unwrap_or(0) as u32;
            if lim == 0 {
                continue;
            }
            for d in h.get("domains").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                m.insert(d.to_ascii_lowercase(), lim);
            }
        }
    }
    if let Ok(mut g) = HOST_SLOTS.lock() {
        *g = Some(m);
    }
}

fn not_cached() -> String {
    crate::tr("not cached", "no está en caché")
}

fn alldebrid_unlock(a: &Account, url: &str) -> Result<Vec<Link>, String> {
    let v = call(a, "POST", "/link/unlock", Some(&form(&[("link", url)])))?;
    let d = v.get("data").cloned().unwrap_or(Value::Null);
    let (name, size) = (s(&d, "filename"), n(&d, "filesize"));
    let mut link = s(&d, "link");
    if link.is_empty() {
        // Some hosters take a while: ask again every 5 s.
        let id = d.get("delayed").and_then(Value::as_i64).ok_or("no link")?.to_string();
        let start = Instant::now();
        while link.is_empty() {
            if start.elapsed() > Duration::from_secs(60) {
                return Err("the service is still preparing the link, try again later".into());
            }
            std::thread::sleep(Duration::from_secs(5));
            let r = call(a, "POST", "/link/delayed", Some(&form(&[("id", &id)])))?;
            match r.pointer("/data/status").and_then(Value::as_i64) {
                Some(2) => link = r.pointer("/data/link").and_then(Value::as_str).unwrap_or("").to_string(),
                Some(3) => return Err("could not generate the link".into()),
                _ => {}
            }
        }
    }
    Ok(vec![Link { url: link, name, size, svc: None, path: String::new(), chunks: 0 }])
}

/// AllDebrid file trees: nodes with `n` (name), `s` (size), `l` (link), `e`
/// (children). Gives (link, name, size, path inside the torrent).
fn collect_links(v: &Value, out: &mut Vec<(String, String, u64, String)>) {
    walk_links(v, "", out);
}

fn walk_links(v: &Value, dir: &str, out: &mut Vec<(String, String, u64, String)>) {
    match v {
        Value::Object(m) => {
            let name = s(v, "n");
            if let Some(l) = m.get("l").and_then(Value::as_str) {
                out.push((l.to_string(), name.clone(), n(v, "s"), format!("{dir}{name}")));
            }
            // A folder: its children sit under its name.
            let sub = if m.contains_key("e") && !name.is_empty() { format!("{dir}{name}/") } else { dir.to_string() };
            for x in m.values() {
                walk_links(x, &sub, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| walk_links(x, dir, out)),
        _ => {}
    }
}

fn premiumize_directdl(a: &Account, src: &str) -> Result<Vec<Link>, String> {
    let v = call(a, "POST", "/transfer/directdl", Some(&form(&[("src", src)])))?;
    Ok(v.get("content")
        .and_then(Value::as_array)
        .map(|c| {
            c.iter()
                .map(|f| {
                    let path = s(f, "path").trim_start_matches('/').to_string();
                    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                    Link { url: s(f, "link"), name, size: n(f, "size"), svc: None, path, chunks: 0 }
                })
                .filter(|l| !l.url.is_empty())
                .collect()
        })
        .unwrap_or_default())
}

/// TorBox: wait until the item is on its servers, then one link per file.
fn torbox_files(a: &Account, kind: &str, id_param: &str, id: i64) -> Result<Vec<Link>, String> {
    let start = Instant::now();
    let item = loop {
        let v = call(a, "GET", &format!("/{kind}/mylist?id={id}&bypass_cache=true"), None)?;
        let d = match v.get("data") {
            Some(Value::Array(x)) => x.first().cloned().unwrap_or(Value::Null),
            Some(x) => x.clone(),
            None => Value::Null,
        };
        let ready = d.get("download_present").and_then(Value::as_bool).unwrap_or(false)
            || d.get("download_finished").and_then(Value::as_bool).unwrap_or(false);
        if ready {
            break d;
        }
        if start.elapsed() > Duration::from_secs(60) {
            return Err("TorBox is still fetching this file, try again in a moment".into());
        }
        std::thread::sleep(Duration::from_secs(2));
    };
    let files = item.get("files").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = vec![];
    for f in files {
        let fid = f.get("id").and_then(Value::as_i64).unwrap_or(0);
        let name = {
            let short = s(&f, "short_name");
            if short.is_empty() { s(&f, "name").rsplit('/').next().unwrap_or("").to_string() } else { short }
        };
        let q = format!("/{kind}/requestdl?token={}&{id_param}={id}&file_id={fid}", net::enc(&a.key));
        let v = call(a, "GET", &q, None)?;
        let url = v.get("data").and_then(Value::as_str).unwrap_or("").to_string();
        if !url.is_empty() {
            out.push(Link { url, name, size: n(&f, "size"), svc: None, path: s(&f, "name"), chunks: 0 });
        }
    }
    Ok(out)
}

// ---------- helpers ----------

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn n(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_u64().or_else(|| x.as_f64().map(|f| f as u64)).or_else(|| x.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0)
}

fn date(ts: i64) -> String {
    use chrono::TimeZone;
    if ts <= 0 {
        return String::new();
    }
    chrono::Local.timestamp_opt(ts, 0).single().map(|t| t.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// One API call; turns each service's error format into a message.
fn call(a: &Account, method: &str, path: &str, body: Option<&str>) -> Result<Value, String> {
    let url = format!("{}{path}", a.svc.base());
    let r = net::request(method, &url, Some(a.key.trim()), body)?;
    if r.status == 204 {
        return Ok(Value::Null);
    }
    let v = r.json().unwrap_or(Value::Null);
    let msg = match a.svc {
        Svc::RealDebrid => v.get("error").and_then(Value::as_str).map(str::to_string),
        Svc::AllDebrid => (s(&v, "status") == "error")
            .then(|| v.pointer("/error/message").and_then(Value::as_str).unwrap_or("error").to_string()),
        Svc::Premiumize => (s(&v, "status") == "error").then(|| {
            let m = s(&v, "message");
            if m.is_empty() { "error".into() } else { m }
        }),
        Svc::TorBox => (v.get("success").and_then(Value::as_bool) == Some(false)).then(|| {
            let d = s(&v, "detail");
            if d.is_empty() { s(&v, "error") } else { d }
        }),
    };
    if let Some(m) = msg {
        return Err(friendly(&m));
    }
    match r.status {
        200..=299 => Ok(v),
        401 | 403 => Err(crate::tr("the API key was refused", "la clave de API fue rechazada")),
        429 => Err(crate::tr("too many requests, try again in a minute", "demasiadas peticiones, prueba en un minuto")),
        st => Err(format!("HTTP {st}")),
    }
}

fn friendly(m: &str) -> String {
    let l = m.to_ascii_lowercase();
    if l.contains("bad_token") || l.contains("bad token") || l.contains("apikey") && l.contains("invalid") || l.contains("auth") && l.contains("fail") {
        crate::tr("the API key was refused", "la clave de API fue rechazada")
    } else if l.contains("too_many") || l.contains("too many") {
        // Real-Debrid's error 21, AllDebrid's LINK_TOO_MANY_DOWNLOADS.
        crate::tr("the service has too many downloads of yours at once; try again when some end", "el servicio tiene demasiadas descargas tuyas a la vez; prueba cuando terminen algunas")
    } else if l.contains("failed_generation") || l.contains("hoster_unavailable") || l.contains("hoster_not_free") {
        crate::tr("the file host isn't answering the service right now; try again later", "el servidor del archivo no responde al servicio ahora mismo; prueba más tarde")
    } else if !m.contains(' ') && m.contains('_') {
        // Codes such as "hoster_unavailable" or "LINK_DOWN".
        m.replace('_', " ").to_lowercase()
    } else {
        m.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_caps() {
        set_limits(8, 4);
        assert_eq!(conns_for(16, 0), 8);
        assert_eq!(conns_for(16, 4), 4);
        assert_eq!(conns_for(2, 16), 2);
        assert_eq!(chunks_of(&serde_json::json!({"chunks": 16})), 16);
        assert_eq!(chunks_of(&serde_json::json!({"chunks": -1})), 0);
        if let Ok(mut g) = HOST_SLOTS.lock() {
            *g = Some(HashMap::from([("1fichier.com".to_string(), 2)]));
        }
        assert_eq!(slot("alldebrid", "https://1fichier.com/?abc"), Some(("alldebrid:1fichier.com".into(), 2)));
        assert_eq!(slot("alldebrid", "https://rapidgator.net/file/x"), Some(("alldebrid".into(), 4)));
        assert_eq!(slot("realdebrid", "https://1fichier.com/?abc"), Some(("realdebrid".into(), 4)));
        assert_eq!(slot("", "https://x"), None);
    }

    #[test]
    fn host_matching() {
        let l = vec!["rapidgator.net".to_string(), "1fichier.com".to_string()];
        assert!(matches(&host_of("https://rapidgator.net/file/abc"), &l));
        assert!(matches(&host_of("https://www.rapidgator.net/file/abc"), &l));
        assert!(matches(&host_of("https://dl.1fichier.com/?x"), &l));
        assert!(!matches(&host_of("https://evil-rapidgator.net/x"), &l));
        assert!(!matches(&host_of("https://example.com/rapidgator.net"), &l));
    }

    #[test]
    fn skipping_hosts() {
        assert_eq!(skip_list("bzzhr.to, https://www.Example.com/x ;"), vec!["bzzhr.to", "example.com"]);
        set_rules(true, "bzzhr.to");
        assert!(!wants("https://bzzhr.to/abc/download"));
        assert!(wants("https://rapidgator.net/file/abc"));
        mark_direct("https://rapidgator.net/file/direct");
        assert!(!wants("https://rapidgator.net/file/direct"));
        set_rules(false, "");
        assert!(!wants("magnet:?xt=urn:btih:abc"));
        set_rules(true, "");
    }

    #[test]
    fn base64_roundtrip() {
        for s in ["", "a", "ab", "abc", "abcd", "key-123_XYZ"] {
            assert_eq!(super::net::unprotect(&super::net::protect(s)), s);
        }
    }
}
