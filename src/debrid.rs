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
    DebridLink,
}

pub const ALL: [Svc; 5] = [Svc::RealDebrid, Svc::AllDebrid, Svc::Premiumize, Svc::TorBox, Svc::DebridLink];

impl Svc {
    pub fn id(self) -> &'static str {
        match self {
            Svc::RealDebrid => "realdebrid",
            Svc::AllDebrid => "alldebrid",
            Svc::Premiumize => "premiumize",
            Svc::TorBox => "torbox",
            Svc::DebridLink => "debridlink",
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
            Svc::DebridLink => "Debrid-Link",
        }
    }
    /// Where the user finds their API key.
    pub fn key_page(self) -> &'static str {
        match self {
            Svc::RealDebrid => "https://real-debrid.com/apitoken",
            Svc::AllDebrid => "https://alldebrid.com/apikeys/",
            Svc::Premiumize => "https://www.premiumize.me/account",
            Svc::TorBox => "https://torbox.app/settings",
            Svc::DebridLink => "https://debrid-link.com/webapp/apikey",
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
            Svc::DebridLink => "https://debrid-link.com/api/v2",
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

/// The most connections the service allows for that link: Real-Debrid's
/// `chunks`, Debrid-Link's `chunk`.
fn chunks_of(v: &Value) -> u32 {
    v.get("chunks").or_else(|| v.get("chunk")).and_then(Value::as_i64).filter(|c| *c > 0).map(|c| c.min(16) as u32).unwrap_or(0)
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
        Svc::Premiumize | Svc::TorBox | Svc::DebridLink => {}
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
    if is_folder(url) {
        return resolve_folder(url, &accts);
    }
    if let Some(svc) = only_at(url) {
        accts.retain(|a| a.svc == svc);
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
        if !magnet && only_at(url).is_none() && !matches(&host, &hosts(a)) {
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
                errors.push((a.svc, crate::tr("packed in one archive", "empaquetado en un solo archivo")));
                packed.get_or_insert((v, a.svc));
            }
            Ok((v, _)) if !v.is_empty() => return Outcome::Links(v, a.svc, packed),
            Ok(_) => errors.push((a.svc, "no files".into())),
            Err(e) => errors.push((a.svc, e)),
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
        let e = join_errors(url, &errors);
        return Outcome::Failed(if e.starts_with("link:") { e } else { format!("{e} · {}", down_message(&name, &svcs)) });
    }
    if errors.is_empty() || magnet {
        if magnet && !errors.is_empty() {
            eprintln!("Ferry: not cached, going peer to peer: {}", join_errors(url, &errors));
        }
        Outcome::NotHandled
    } else {
        Outcome::Failed(join_errors(url, &errors))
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
        Svc::DebridLink => {
            let v = call(&a, "GET", "/account/infos", None)?;
            let d = v.get("value").cloned().unwrap_or(Value::Null);
            // Seconds of premium left.
            let left = d.get("premiumLeft").and_then(Value::as_i64).unwrap_or(0);
            let until = if left > 0 { date(chrono::Local::now().timestamp() + left) } else { String::new() };
            Ok(line(s(&d, "username"), left > 0, until))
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
        Svc::DebridLink => strings(call(a, "GET", "/downloader/domains", None)?.get("value")),
    })
}

/// The form for a link, with its password if the user gave one.
fn link_form(field: &str, url: &str) -> String {
    match link_password(url) {
        Some(p) => form(&[(field, url), ("password", &p)]),
        None => form(&[(field, url)]),
    }
}

fn unrestrict(a: &Account, url: &str) -> Result<Vec<Link>, String> {
    match a.svc {
        Svc::RealDebrid => {
            let v = call(a, "POST", "/unrestrict/link", Some(&link_form("link", url)))?;
            Ok(vec![Link { url: s(&v, "download"), name: s(&v, "filename"), size: n(&v, "filesize"), svc: None, path: String::new(), chunks: chunks_of(&v) }])
        }
        Svc::AllDebrid => alldebrid_unlock(a, url),
        Svc::Premiumize => premiumize_directdl(a, url),
        Svc::TorBox => {
            let v = call(a, "POST", "/webdl/createwebdownload", Some(&link_form("link", url)))?;
            let id = v.pointer("/data/webdownload_id").and_then(Value::as_i64).ok_or("no download id")?;
            torbox_files(a, "webdl", "web_id", id)
        }
        Svc::DebridLink => {
            let v = call(a, "POST", "/downloader/add", Some(&link_form("url", url)))?;
            let v = v.get("value").cloned().unwrap_or(Value::Null);
            let one = |x: &Value| Link { url: s(x, "downloadUrl"), name: s(x, "name"), size: n(x, "size"), svc: None, path: String::new(), chunks: chunks_of(x) };
            let mut out: Vec<Link> = match &v {
                Value::Array(l) => l.iter().map(one).collect(),
                x => vec![one(x)],
            };
            out.retain(|l| !l.url.is_empty());
            Ok(out)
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
        Svc::DebridLink => debridlink_magnet(a, magnet),
    }
}

/// Debrid-Link: a torrent it already has is at 100 % as soon as it's added.
fn debridlink_magnet(a: &Account, magnet: &str) -> Result<(Vec<Link>, bool), String> {
    let list = |path: &str| -> Result<Vec<Value>, String> { Ok(call(a, "GET", path, None)?.get("value").and_then(Value::as_array).cloned().unwrap_or_default()) };
    // The user's own torrents there, so none of them is ever taken off: only
    // one added here. If they don't all fit in the list, nothing is.
    let mine: Option<Vec<String>> = list("/seedbox/list?perPage=100").ok().filter(|l| l.len() < 100).map(|l| l.iter().map(|t| s(t, "id")).collect());
    let v = call(a, "POST", "/seedbox/add", Some(&form(&[("url", magnet), ("async", "true")])))?;
    let id = v.pointer("/value/id").and_then(Value::as_str).filter(|i| !i.is_empty()).ok_or("torrent not added")?.to_string();
    let start = Instant::now();
    loop {
        let t = list(&format!("/seedbox/list?ids={}", net::enc(&id)))?.into_iter().find(|t| s(t, "id") == id).unwrap_or(Value::Null);
        if n(&t, "downloadPercent") >= 100 {
            let files = t.get("files").and_then(Value::as_array).cloned().unwrap_or_default();
            let root = s(&t, "name");
            let many = files.len() > 1 && !root.is_empty();
            let out: Vec<Link> = files
                .iter()
                .map(|f| {
                    let name = s(f, "name");
                    let path = if many { format!("{root}/{name}") } else { String::new() };
                    Link { url: s(f, "downloadUrl"), name: name.rsplit('/').next().unwrap_or(&name).to_string(), size: n(f, "size"), svc: None, path, chunks: 0 }
                })
                .filter(|l| !l.url.is_empty())
                .collect();
            return Ok((out, t.get("isZip").and_then(Value::as_bool).unwrap_or(false)));
        }
        if start.elapsed() > Duration::from_secs(8) {
            if mine.is_some_and(|m| !m.contains(&id)) {
                let _ = call(a, "DELETE", &format!("/seedbox/{}/remove", net::enc(&id)), None);
            }
            return Err(not_cached());
        }
        std::thread::sleep(Duration::from_millis(1500));
    }
}

// ---------- folders and passwords ----------

/// The error of a link that needs its password, and of one whose password
/// was wrong: the window asks for it.
pub const NEEDS_PASSWORD: &str = "link:password";
pub const BAD_PASSWORD: &str = "link:badpassword";

/// Passwords given for links, while Ferry is open.
static PASSWORDS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

pub fn set_link_password(url: &str, password: &str) {
    if let Ok(mut p) = PASSWORDS.lock() {
        p.retain(|x| x.0 != url);
        if !password.is_empty() {
            p.push((url.to_string(), password.to_string()));
        }
    }
}

fn link_password(url: &str) -> Option<String> {
    PASSWORDS.lock().ok()?.iter().find(|x| x.0 == url).map(|x| x.1.clone())
}

/// A folder's password is tried on its files too.
pub fn share_password(folder: &str, file: &str) {
    if let Some(p) = link_password(folder) {
        set_link_password(file, &p);
    }
}

/// Hosters with folder links Ferry knows: without a service that reads them,
/// the link would only download a web page.
const FOLDER_HOSTS: [&str; 7] = ["mega.nz", "mega.co.nz", "1fichier.com", "mediafire.com", "rapidgator.net", "rg.to", "turbobit.net"];

/// A folder link of a hoster known to have them.
pub fn is_folder(url: &str) -> bool {
    let Some((_, path)) = url.split("://").nth(1).and_then(|r| r.split_once('/')) else { return false };
    let path = path.to_ascii_lowercase();
    // mega.nz/folder/ID#KEY/file/ID is one file of a folder.
    let shape = path.starts_with("#f!")
        || ["folder/", "folders/", "dir/", "download/folder/"].iter().any(|p| path.starts_with(p) && path.len() > p.len()) && !path.contains("/file/");
    let host = host_of(url);
    shape && FOLDER_HOSTS.iter().any(|h| matches(&host, &[h.to_string()]))
}

/// A folder's name in the list: the services give none.
pub fn folder_name(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or("");
    let path = rest.split_once('/').map_or("", |x| x.1).trim_start_matches("#F!");
    let id = path.split(['?', '#', '!']).next().unwrap_or("").trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let host = host_of(url);
    // "mega · ID": without the ".nz", which would look like a file type.
    format!("{} · {id}", host.split('.').next().unwrap_or(&host)).trim_end_matches([' ', '·']).to_string()
}

pub fn no_folder_service() -> String {
    crate::tr(
        "Ferry reads folder links through Real-Debrid or AllDebrid: add one in Settings → Debrid",
        "Ferry lee las carpetas con Real-Debrid o AllDebrid: añade uno en Ajustes → Debrid",
    )
}

/// The files of a folder: links of the hoster, each made direct on its own
/// once picked.
fn folder_links(a: &Account, url: &str) -> Result<Vec<Link>, String> {
    let strings = |v: Option<&Value>| -> Vec<String> { v.and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default() };
    let mut links = match a.svc {
        Svc::RealDebrid => strings(Some(&call(a, "POST", "/unrestrict/folder", Some(&link_form("link", url)))?)),
        Svc::AllDebrid => strings(call(a, "POST", "/link/redirector", Some(&link_form("link", url)))?.pointer("/data/links")),
        _ => return Err(no_folder_service()),
    };
    let mut seen = std::collections::HashSet::new();
    links.retain(|l| seen.insert(l.clone()));
    if links.is_empty() {
        return Err(crate::tr("the folder is empty or no longer exists", "la carpeta está vacía o ya no existe"));
    }
    let info = folder_info(a, &links);
    Ok(links
        .into_iter()
        .map(|l| {
            let (name, size) = info.get(&l).cloned().unwrap_or_default();
            Link { url: l, name, size, svc: None, path: String::new(), chunks: 0 }
        })
        .collect())
}

/// Names and sizes for the list of a folder's files. What can't be told is
/// left out: those files download the same.
fn folder_info(a: &Account, links: &[String]) -> HashMap<String, (String, u64)> {
    let mut out = HashMap::new();
    match a.svc {
        Svc::AllDebrid => {
            for part in links.chunks(50) {
                let body = part.iter().map(|l| form(&[("link[]", l)])).collect::<Vec<_>>().join("&");
                let Ok(v) = call(a, "POST", "/link/infos", Some(&body)) else { break };
                let infos = v.pointer("/data/infos").and_then(Value::as_array).cloned().unwrap_or_default();
                for (i, x) in infos.iter().enumerate() {
                    // The link it repeats; else, answered in the order asked.
                    let Some(l) = part.iter().find(|l| **l == s(x, "link")).or_else(|| (infos.len() == part.len()).then(|| &part[i])) else { continue };
                    out.insert(l.clone(), (s(x, "filename"), n(x, "size")));
                }
            }
        }
        Svc::RealDebrid => {
            // One call per link, four at a time, and no more than 120: it
            // allows 250 calls a minute.
            let found = Mutex::new(&mut out);
            let next = std::sync::atomic::AtomicUsize::new(0);
            std::thread::scope(|t| {
                for _ in 0..4 {
                    t.spawn(|| loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(l) = links.get(i).filter(|_| i < 120) else { break };
                        if let Ok(v) = call(a, "POST", "/unrestrict/check", Some(&form(&[("link", l)]))) {
                            if let Ok(mut f) = found.lock() {
                                f.insert(l.clone(), (s(&v, "filename"), n(&v, "filesize")));
                            }
                        }
                    });
                }
            });
        }
        _ => {}
    }
    out.retain(|_, v| !v.0.is_empty());
    out
}

/// Turns a folder link into its files, or says why it can't.
fn resolve_folder(url: &str, accts: &[Account]) -> Outcome {
    let mut errors = vec![];
    for a in accts.iter().filter(|a| matches!(a.svc, Svc::RealDebrid | Svc::AllDebrid)) {
        match folder_links(a, url) {
            Ok(v) => return Outcome::Links(v, a.svc, None),
            Err(e) => errors.push((a.svc, e)),
        }
    }
    Outcome::Failed(if errors.is_empty() { no_folder_service() } else { join_errors(url, &errors) })
}

/// What went wrong at each service; only that it needs a password, if one
/// said so.
fn join_errors(url: &str, errors: &[(Svc, String)]) -> String {
    if errors.iter().any(|e| e.1 == NEEDS_PASSWORD) {
        return if link_password(url).is_some() { BAD_PASSWORD } else { NEEDS_PASSWORD }.to_string();
    }
    errors.iter().map(|(s, e)| format!("{}: {e}", s.name())).collect::<Vec<_>>().join(" · ")
}

/// AllDebrid's links to a folder's files work only at AllDebrid.
fn only_at(url: &str) -> Option<Svc> {
    matches(&host_of(url), &["redirect.alldebrid.com".to_string()]).then_some(Svc::AllDebrid)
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
    let v = call(a, "POST", "/link/unlock", Some(&link_form("link", url)))?;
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
        Svc::DebridLink => (v.get("success").and_then(Value::as_bool) == Some(false)).then(|| {
            let (code, text) = (s(&v, "error"), s(&v, "error_description"));
            match code.as_str() {
                "badToken" | "expired_token" => "bad_token".into(),
                "fileNotFound" => crate::tr("the file no longer exists", "el archivo ya no existe"),
                _ if code.to_ascii_lowercase().contains("password") => code,
                _ if text.is_empty() => code,
                _ => text,
            }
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
    if l.contains("password") || l.contains("pass_protected") {
        NEEDS_PASSWORD.to_string()
    } else if l.contains("bad_token") || l.contains("bad token") || l.contains("apikey") && l.contains("invalid") || l.contains("auth") && l.contains("fail") {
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
    fn folders() {
        for u in ["https://mega.nz/folder/AbC123#k3y", "https://mega.nz/#F!AbC123!k3y", "https://1fichier.com/dir/XyZ", "https://www.mediafire.com/folder/abc/Pack", "https://turbobit.net/download/folder/123"] {
            assert!(is_folder(u), "{u}");
        }
        for u in ["https://mega.nz/file/AbC123#k3y", "https://mega.nz/folder/AbC123#k3y/file/Zz", "https://1fichier.com/?abc", "https://1fichier.com/dir/", "https://example.com/folder/a.zip", "magnet:?xt=urn:btih:abc"] {
            assert!(!is_folder(u), "{u}");
        }
        assert_eq!(folder_name("https://mega.nz/folder/AbC123#k3y"), "mega · AbC123");
        assert_eq!(folder_name("https://mega.nz/#F!AbC123!k3y"), "mega · AbC123");
        assert_eq!(folder_name("https://1fichier.com/dir/XyZ/"), "1fichier · XyZ");
    }

    #[test]
    fn passwords() {
        assert_eq!(friendly("Link is password protected"), NEEDS_PASSWORD);
        let u = "https://1fichier.com/?pw";
        let e = [(Svc::RealDebrid, "x".to_string()), (Svc::AllDebrid, NEEDS_PASSWORD.to_string())];
        assert_eq!(join_errors(u, &e), NEEDS_PASSWORD);
        set_link_password(u, "a b&c");
        assert_eq!(join_errors(u, &e), BAD_PASSWORD);
        assert!(link_form("link", u).contains("&password=a"));
        set_link_password(u, "");
        assert!(!link_form("link", u).contains("password"));
        assert_eq!(join_errors(u, &e[..1]), "Real-Debrid: x");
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
