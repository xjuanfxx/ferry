//! Video from websites: an optional add-on made of yt-dlp (nightly builds,
//! the ones its authors recommend for sites that change often) and ffmpeg
//! (to join video and audio, convert audio and embed subtitles).
//!
//! Neither ships with Ferry: Settings → Video downloads them to
//! `%LOCALAPPDATA%\Ferry\tools`, checked against their checksums files, and
//! yt-dlp is kept up to date. Without the add-on nothing here runs.
//!
//! A video download is a record in the history like any other (its gid
//! starts with "vid"), run by a yt-dlp process of its own instead of aria2:
//! pausing stops the process and resuming starts it again (yt-dlp carries on
//! from its partial files).

use crate::history::{now, History, Rec};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

const YTDLP_REPO: &str = "yt-dlp/yt-dlp-nightly-builds";
const FFMPEG_ZIP: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl-shared.zip";
const FFMPEG_SUMS: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/checksums.sha256";
const FFMPEG_ASSET: &str = "ffmpeg-master-latest-win64-gpl-shared.zip";
const DENO_REPO: &str = "denoland/deno";
const DENO_ZIP: &str = "deno-x86_64-pc-windows-msvc.zip";
/// Roughly what the add-on downloads (yt-dlp + ffmpeg + Deno), for Settings.
pub const DOWNLOAD_MB: u32 = 160;
/// Video downloads running at the same time (the others wait).
const PARALLEL: usize = 2;

fn quiet(bin: &Path) -> Command {
    let mut c = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

pub fn tools_dir() -> PathBuf {
    // A test copy keeps its own add-on, away from the installed one's.
    if let Some(d) = std::env::var_os("FERRY_TOOLS").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join(crate::APP).join("tools")
}

/// yt-dlp: FERRY_YTDLP, else the add-on's.
pub fn ytdlp() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("FERRY_YTDLP").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    // The folder build (starts in about a second: the one-file exe unpacks
    // itself on every run, 2–3 s). Each version in its own folder, named in
    // yt-dlp.txt, so updating never touches files a running yt-dlp uses.
    let dir = tools_dir();
    let cur = std::fs::read_to_string(dir.join("yt-dlp.txt")).unwrap_or_default();
    let cur = cur.trim();
    if cur.strip_prefix("yt-dlp-").is_some_and(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.') && !v.contains("..")) {
        let exe = dir.join(cur).join("yt-dlp.exe");
        if exe.is_file() {
            return Some(exe);
        }
    }
    // Ferry 0.4.0's one-file exe, until the next update replaces it.
    Some(dir.join("yt-dlp.exe")).filter(|p| p.is_file())
}

/// Still the one-file exe of Ferry 0.4.0?
fn old_build() -> bool {
    ytdlp().is_some_and(|p| p.parent() == Some(tools_dir().as_path()))
}

/// Deletes the yt-dlp folders and files no longer in use (one still
/// running stays until next time).
fn clean_old_ytdlp() {
    // With FERRY_YTDLP the one in use isn't the add-on's: nothing here is
    // known to be old.
    if std::env::var_os("FERRY_YTDLP").is_some() {
        return;
    }
    if let Some(cur) = ytdlp().and_then(|p| p.parent().map(Path::to_path_buf)) {
        clean_old(&tools_dir(), &cur);
    }
}

/// Deletes the yt-dlp builds in `dir` other than the one in `cur`. Nothing
/// when `cur` isn't one of them.
fn clean_old(dir: &Path, cur: &Path) {
    if cur != dir && cur.parent() != Some(dir) {
        return;
    }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let path = e.path();
            if e.file_name().to_string_lossy().starts_with("yt-dlp-") && path.is_dir() && path != cur {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
    if cur != dir {
        for f in ["yt-dlp.exe", "yt-dlp.exe.old", "yt-dlp.exe.new"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
    }
}

fn ffmpeg_dir() -> Option<PathBuf> {
    Some(tools_dir().join("ffmpeg")).filter(|d| d.join("ffmpeg.exe").is_file())
}

/// Deno, which runs the JavaScript YouTube asks yt-dlp to solve. Without it
/// yt-dlp still works, with fewer formats and only for now.
fn deno() -> Option<PathBuf> {
    Some(tools_dir().join("deno").join("deno.exe")).filter(|p| p.is_file())
}

/// Tells yt-dlp to use the add-on's Deno. If it isn't there yt-dlp looks
/// for one installed on the PC by itself.
fn js_args() -> Vec<std::ffi::OsString> {
    let Some(d) = deno() else { return vec![] };
    let mut v = std::ffi::OsString::from("deno:");
    v.push(d);
    vec!["--js-runtimes".into(), v]
}

pub fn installed() -> bool {
    ytdlp().is_some() && ffmpeg_dir().is_some()
}

static VERSION: Mutex<Option<String>> = Mutex::new(None);

/// yt-dlp's version ("2026.12.10.232943"), asked once and then remembered.
pub fn version() -> Option<String> {
    let mut v = VERSION.lock().ok()?;
    if v.is_none() {
        let out = quiet(&ytdlp()?).arg("--version").output().ok()?;
        *v = Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty());
    }
    v.clone()
}

fn forget_version() {
    // The next version() asks the new exe.
    let _ = VERSION.lock().map(|mut v| *v = None);
}

/// Downloads `url` into `path`, telling how far it got (0…1).
fn fetch_to(url: &str, path: &Path, progress: impl FnMut(f32)) -> Result<(), String> {
    if !crate::update::from_github(url) {
        return Err("unexpected download address".into());
    }
    crate::net::download_to(url, path, progress)
}

fn check_sum(path: &Path, sums_url: &str, asset: &str) -> Result<(), String> {
    if !crate::update::from_github(sums_url) {
        return Err("unexpected download address".into());
    }
    let sums = crate::net::fetch(sums_url, 256 << 10)?;
    let want = crate::update::checksum_for(&String::from_utf8_lossy(&sums), asset).ok_or("no checksum")?;
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    if crate::update::sha256_hex(&data).as_deref() != Some(want.as_str()) {
        return Err("the download is damaged (checksum mismatch)".into());
    }
    Ok(())
}

/// The latest nightly yt-dlp: (version, exe link, checksums link).
fn latest_ytdlp() -> Result<(String, String, String), String> {
    let r = crate::net::request("GET", &format!("https://api.github.com/repos/{YTDLP_REPO}/releases/latest"), None, None)?;
    if r.status != 200 {
        return Err(format!("HTTP {}", r.status));
    }
    let v = r.json().ok_or("bad answer")?;
    let tag = v.get("tag_name").and_then(|t| t.as_str()).ok_or("no version")?.to_string();
    let base = format!("https://github.com/{YTDLP_REPO}/releases/download/{tag}");
    Ok((tag, format!("{base}/{YTDLP_ZIP}"), format!("{base}/SHA2-256SUMS")))
}

const YTDLP_ZIP: &str = "yt-dlp_win.zip";

fn put_ytdlp(tag: &str, zip_url: &str, sums_url: &str, progress: &mut dyn FnMut(f32)) -> Result<(), String> {
    let tag: String = tag.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
    if tag.is_empty() || tag.contains("..") {
        return Err("bad version".into());
    }
    let dir = tools_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join(YTDLP_ZIP);
    let name = format!("yt-dlp-{tag}");
    let part = dir.join(format!("{name}.part"));
    let out = dir.join(&name);
    let r = (|| {
        fetch_to(zip_url, &zip, |p| progress(p))?;
        check_sum(&zip, sums_url, YTDLP_ZIP)?;
        let _ = std::fs::remove_dir_all(&part);
        std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
        let ok = quiet(&tar_exe()).arg("-xf").arg(&zip).arg("-C").arg(&part).status().map_err(|e| e.to_string())?.success();
        if !ok || !part.join("yt-dlp.exe").is_file() {
            return Err("could not unpack yt-dlp".to_string());
        }
        if out.is_dir() {
            std::fs::remove_dir_all(&out).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("yt-dlp.txt"), &name).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_file(&zip);
    let _ = std::fs::remove_dir_all(&part);
    r?;
    forget_version();
    clean_old_ytdlp();
    Ok(())
}

/// The hash in Deno's checksum file: PowerShell's "Hash : 1234…", or the
/// usual "1234…  name".
fn deno_hash(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric()).find(|w| w.len() == 64 && w.chars().all(|c| c.is_ascii_hexdigit())).map(str::to_lowercase)
}

/// Is it time to look for a newer Deno? Monthly: each one is 40 MB, and
/// yt-dlp works with old ones.
fn deno_due() -> bool {
    if deno().is_none() {
        return true;
    }
    let age = std::fs::metadata(tools_dir().join("deno.txt")).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    age.is_none_or(|a| a.as_secs() > 30 * 24 * 3600)
}

/// Puts in the latest Deno, if it isn't there yet.
fn put_deno(progress: impl FnMut(f32)) -> Result<(), String> {
    let r = crate::net::request("GET", &format!("https://api.github.com/repos/{DENO_REPO}/releases/latest"), None, None)?;
    if r.status != 200 {
        return Err(format!("HTTP {}", r.status));
    }
    let v = r.json().ok_or("bad answer")?;
    let tag = v.get("tag_name").and_then(|t| t.as_str()).unwrap_or("").to_string();
    if !tag.starts_with('v') || !tag[1..].chars().all(|c| c.is_ascii_digit() || c == '.') {
        return Err("no stable version".into());
    }
    let dir = tools_dir();
    let note = dir.join("deno.txt");
    if deno().is_some() && std::fs::read_to_string(&note).is_ok_and(|t| t.trim() == tag) {
        // Already the latest: look again in a month.
        return std::fs::write(&note, &tag).map_err(|e| e.to_string());
    }
    let url = format!("https://github.com/{DENO_REPO}/releases/download/{tag}/{DENO_ZIP}");
    let (zip, part, out) = (dir.join("deno.zip"), dir.join("deno.part"), dir.join("deno"));
    let r = (|| {
        fetch_to(&url, &zip, progress)?;
        let sums = crate::net::fetch(&format!("{url}.sha256sum"), 64 << 10)?;
        let want = deno_hash(&String::from_utf8_lossy(&sums)).ok_or("no checksum")?;
        let data = std::fs::read(&zip).map_err(|e| e.to_string())?;
        if crate::update::sha256_hex(&data).as_deref() != Some(want.as_str()) {
            return Err("the download is damaged (checksum mismatch)".to_string());
        }
        drop(data);
        let _ = std::fs::remove_dir_all(&part);
        std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
        let ok = quiet(&tar_exe()).arg("-xf").arg(&zip).arg("-C").arg(&part).arg("deno.exe").status().map_err(|e| e.to_string())?.success();
        if !ok || !part.join("deno.exe").is_file() {
            return Err("could not unpack Deno".into());
        }
        // The add-on was removed meanwhile.
        if ytdlp().is_none() {
            return Ok(());
        }
        // One running can't be replaced: the old one stays until next time.
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        std::fs::rename(part.join("deno.exe"), out.join("deno.exe")).map_err(|e| e.to_string())?;
        std::fs::write(&note, &tag).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_file(&zip);
    let _ = std::fs::remove_dir_all(&part);
    r
}

/// Windows' own tar (it reads zip files).
fn tar_exe() -> PathBuf {
    std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("System32").join("tar.exe")
}

/// Installs the add-on. `progress(fraction, step)`; step 0 = yt-dlp,
/// 1 = ffmpeg, 2 = Deno.
pub fn install(mut progress: impl FnMut(f32, u8)) -> Result<(), String> {
    let (tag, zip, sums) = latest_ytdlp()?;
    put_ytdlp(&tag, &zip, &sums, &mut |p| progress(p * 0.13, 0))?;
    let dir = tools_dir();
    let zip = dir.join("ffmpeg.zip");
    fetch_to(FFMPEG_ZIP, &zip, |p| progress(0.13 + p * 0.6, 1))?;
    let unpack = || -> Result<(), String> {
        check_sum(&zip, FFMPEG_SUMS, FFMPEG_ASSET)?;
        let out = dir.join("ffmpeg");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let ok = quiet(&tar_exe())
            .arg("-xf")
            .arg(&zip)
            .arg("-C")
            .arg(&out)
            .args(["--strip-components", "2", "*/bin/*.exe", "*/bin/*.dll"])
            .status()
            .map_err(|e| e.to_string())?
            .success();
        let _ = std::fs::remove_file(out.join("ffplay.exe"));
        if !ok || !out.join("ffmpeg.exe").is_file() {
            let _ = std::fs::remove_dir_all(&out);
            return Err("could not unpack ffmpeg".into());
        }
        Ok(())
    };
    let r = unpack();
    let _ = std::fs::remove_file(&zip);
    r?;
    // Not fatal: the rest works without it, and `update` tries again.
    if let Err(e) = put_deno(|p| progress(0.73 + p * 0.26, 2)) {
        eprintln!("Ferry: Deno: {e}");
    }
    progress(1.0, 2);
    Ok(())
}

/// Removes the add-on (videos already downloaded stay).
pub fn remove() -> Result<(), String> {
    let dir = tools_dir();
    let _ = std::fs::remove_dir_all(dir.join("ffmpeg"));
    let _ = std::fs::remove_dir_all(dir.join("deno"));
    for f in ["deno.txt", "deno.zip", "yt-dlp.exe", "yt-dlp.exe.old", "yt-dlp.exe.new", "ffmpeg.zip", "yt-dlp.txt", YTDLP_ZIP] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("yt-dlp-") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    forget_version();
    if ytdlp().is_some() && std::env::var_os("FERRY_YTDLP").is_none() {
        return Err("yt-dlp is in use".into());
    }
    Ok(())
}

/// Gets Deno for an add-on installed before it came with it, and a newer one
/// now and then.
pub fn update_deno() -> Result<(), String> {
    if ytdlp().is_none() || std::env::var_os("FERRY_YTDLP").is_some() || !deno_due() {
        return Ok(());
    }
    put_deno(|_| {})
}

/// Puts in a newer nightly yt-dlp if there is one: Some(new version).
pub fn update() -> Result<Option<String>, String> {
    if ytdlp().is_none() || std::env::var_os("FERRY_YTDLP").is_some() {
        return Ok(None);
    }
    let (tag, zip, sums) = latest_ytdlp()?;
    let have = version().unwrap_or_default();
    clean_old_ytdlp();
    // Nightly versions are dates ("2026.12.10.232943"): compare as numbers.
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    // 0.4.0's one-file exe moves to the faster folder build even when current.
    if parts(&tag) <= parts(&have) && !old_build() {
        return Ok(None);
    }
    put_ytdlp(&tag, &zip, &sums, &mut |_| {})?;
    Ok(Some(tag))
}

// ---------------------------------------------------------------- probing

/// What yt-dlp found behind a link.
#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub url: String,
    /// The site's id for the video (yt-dlp puts it in the file name).
    pub id: String,
    pub title: String,
    /// The site, as yt-dlp names it ("Vimeo", "generic"…).
    pub site: String,
    pub duration: u64,
    /// Heights available, highest first, each with its approximate size
    /// (video + best audio, 0 = unknown).
    pub heights: Vec<(u32, u64)>,
    /// Size of the best quality (0 = unknown) and of the best audio alone.
    pub best: u64,
    pub audio: u64,
    /// Only sound there (music sites): no video to offer.
    pub audio_only: bool,
    /// Subtitle languages it has (not automatic captions).
    pub subs: Vec<String>,
    /// A playlist: its videos (link, id, title, seconds).
    pub entries: Vec<(String, String, String, u64)>,
    /// yt-dlp's whole answer (one video): the download reads it back with
    /// --load-info-json instead of asking the site again.
    pub info: std::sync::Arc<Vec<u8>>,
}

/// Answers from yt-dlp of the last minutes, by link (the dialog, the
/// download and a prefetch from the extension share them), and links being
/// asked right now.
static CACHE: Mutex<Vec<(String, std::time::Instant, Probe)>> = Mutex::new(Vec::new());
static ASKING: Mutex<Vec<String>> = Mutex::new(Vec::new());
const FRESH: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// What yt-dlp said about this link a moment ago, if it did.
pub fn cached(url: &str) -> Option<Probe> {
    let mut c = CACHE.lock().ok()?;
    c.retain(|(_, t, _)| t.elapsed() < FRESH);
    c.iter().find(|(u, _, _)| u == url).map(|(_, _, p)| p.clone())
}

/// Like `probe`, but reuses a recent answer, and waits for one already on
/// its way (a prefetch) instead of asking twice.
pub fn probe_cached(url: &str) -> Result<Probe, String> {
    let start = std::time::Instant::now();
    loop {
        if let Some(p) = cached(url) {
            return Ok(p);
        }
        let Ok(mut a) = ASKING.lock() else { break };
        if !a.iter().any(|u| u == url) {
            a.push(url.to_string());
            break;
        }
        drop(a);
        if start.elapsed() > std::time::Duration::from_secs(90) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let r = probe(url);
    if let Ok(p) = &r {
        if let Ok(mut c) = CACHE.lock() {
            c.retain(|(u, t, _)| u != url && t.elapsed() < FRESH);
            // A few, each up to a few hundred KB.
            if c.len() >= 12 {
                c.remove(0);
            }
            c.push((url.to_string(), std::time::Instant::now(), p.clone()));
        }
    }
    if let Ok(mut a) = ASKING.lock() {
        a.retain(|u| u != url);
    }
    r
}

/// The extension saw the pointer on a video's button: ask yt-dlp now, so
/// the answer is ready when the click comes. At most two at a time.
pub fn prefetch(url: &str) {
    if !installed() || !candidate(url) || cached(url).is_some() {
        return;
    }
    if ASKING.lock().map(|a| a.len() >= 2 || a.iter().any(|u| u == url)).unwrap_or(true) {
        return;
    }
    let url = url.to_string();
    std::thread::spawn(move || {
        let _ = probe_cached(&url);
    });
}

/// Where a download's saved yt-dlp answer goes.
fn info_file(gid: &str) -> PathBuf {
    tools_dir().join("info").join(format!("{gid}.json"))
}

/// Saved answers older than this aren't used: the sites' links in them expire.
const INFO_AGE: std::time::Duration = std::time::Duration::from_secs(2 * 3600);

/// What the browser sent with the link, for yt-dlp: page, user agent and
/// cookies. Cookies go in a temporary cookies file when the extension sent
/// them with their domains (sites check them per domain); the file is
/// deleted when this is dropped.
struct Session {
    args: Vec<String>,
    file: Option<PathBuf>,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(f) = &self.file {
            let _ = std::fs::remove_file(f);
        }
    }
}

fn session(url: &str) -> Session {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut s = Session { args: vec![], file: None };
    let Some(x) = crate::aria2::browser_extra(url) else { return s };
    if !x.jar.is_empty() {
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let f = std::env::temp_dir().join(format!("ferry-cookies-{}-{n}.txt", std::process::id()));
        if std::fs::write(&f, &x.jar).is_ok() {
            s.args.extend(["--cookies".to_string(), f.to_string_lossy().to_string()]);
            s.file = Some(f);
        }
    }
    if s.file.is_none() && !x.cookie.is_empty() {
        s.args.extend(["--add-headers".to_string(), format!("Cookie:{}", x.cookie)]);
    }
    if !x.referer.is_empty() {
        s.args.extend(["--referer".to_string(), x.referer]);
    }
    if !x.user_agent.is_empty() {
        s.args.extend(["--user-agent".to_string(), x.user_agent]);
    }
    s
}

/// A link worth asking yt-dlp about: a web page, not a file, a magnet or a
/// torrent (those go to aria2 as always).
pub fn candidate(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return false;
    }
    let path = u.split(['?', '#']).next().unwrap_or("");
    let last = path.rsplit('/').next().unwrap_or("");
    // A streaming playlist is video; any other file name with an extension
    // is a plain file.
    if last.ends_with(".m3u8") || last.ends_with(".mpd") {
        return true;
    }
    match last.rsplit_once('.') {
        Some((_, ext)) => !(1..=5).contains(&ext.len()) || ext.chars().any(|c| !c.is_ascii_alphanumeric()) || matches!(ext, "html" | "htm" | "php" | "aspx" | "asp" | "jsp"),
        None => true,
    }
}

fn num(v: &serde_json::Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_f64()).map(|f| f.max(0.0) as u64).unwrap_or(0)
}

/// Asks yt-dlp what is behind the link. Err when it found no video there
/// (the link then goes on as a normal download) or yt-dlp failed.
pub fn probe(url: &str) -> Result<Probe, String> {
    let bin = ytdlp().ok_or("no yt-dlp")?;
    let mut cmd = quiet(&bin);
    let sess = session(url);
    cmd.args(["--ignore-config", "--encoding", "utf-8", "-J", "--flat-playlist", "--no-warnings", "--no-colors"]).args(js_args()).args(&sess.args).arg("--").arg(url);
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    drop(sess);
    // When it fails, yt-dlp prints "null": its error is the answer.
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)
        .ok()
        .filter(|v: &serde_json::Value| v.is_object())
        .ok_or_else(|| error_text(&String::from_utf8_lossy(&out.stderr)))?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let mut p = Probe { url: url.to_string(), id: s("id"), title: s("title"), site: s("extractor_key"), duration: num(&v, "duration"), ..Default::default() };
    if s("_type") == "playlist" {
        for e in v.get("entries").and_then(|e| e.as_array()).into_iter().flatten() {
            let es = |k: &str| e.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let link = if es("url").starts_with("http") { es("url") } else { es("webpage_url") };
            if !link.is_empty() {
                p.entries.push((link, es("id"), es("title"), num(e, "duration")));
            }
        }
        if p.entries.is_empty() {
            return Err("empty playlist".into());
        }
        return Ok(p);
    }
    let formats = v.get("formats").and_then(|f| f.as_array()).cloned().unwrap_or_default();
    let size = |f: &serde_json::Value| num(f, "filesize").max(num(f, "filesize_approx"));
    let has = |f: &serde_json::Value, k: &str| f.get(k).and_then(|x| x.as_str()).is_some_and(|c| c != "none");
    // Some sites (archive.org) don't say the codec: a video extension or a
    // height is video too.
    let is_video = |f: &serde_json::Value| has(f, "vcodec") || has(f, "video_ext") || num(f, "height") > 0;
    p.audio = formats.iter().filter(|f| has(f, "acodec") && !is_video(f)).map(size).max().unwrap_or(0);
    let mut by_h: HashMap<u32, u64> = HashMap::new();
    for f in formats.iter().filter(|f| is_video(f)) {
        let h = num(f, "height") as u32;
        if h == 0 {
            continue;
        }
        let audio = if has(f, "acodec") { 0 } else { p.audio };
        let e = by_h.entry(h).or_default();
        *e = (*e).max(size(f).saturating_add(if size(f) > 0 { audio } else { 0 }));
    }
    let mut hs: Vec<(u32, u64)> = by_h.into_iter().collect();
    hs.sort_by(|a, b| b.0.cmp(&a.0));
    p.best = hs.first().map(|h| h.1).unwrap_or_else(|| num(&v, "filesize").max(num(&v, "filesize_approx")));
    p.heights = hs;
    if let Some(subs) = v.get("subtitles").and_then(|x| x.as_object()) {
        p.subs = subs.keys().filter(|k| *k != "live_chat").cloned().collect();
        p.subs.sort();
    }
    p.audio_only = !formats.is_empty() && !formats.iter().any(|f| is_video(f));
    // A plain file the generic extractor found is no video page.
    let video = formats.iter().any(|f| has(f, "vcodec") || has(f, "acodec")) || !p.heights.is_empty() || p.site != "Generic";
    if !video || formats.is_empty() {
        return Err("no video".into());
    }
    if p.title.is_empty() {
        p.title = crate::aria2::name_from_url(url);
    }
    p.info = std::sync::Arc::new(out.stdout);
    Ok(p)
}

/// yt-dlp's error, in words where we know it.
pub fn error_text(stderr: &str) -> String {
    // Ferry's own progress lines (FERRYPP…) say nothing about the error.
    let mut lines = stderr.lines().filter(|l| !l.starts_with("FERRY") && !l.trim().is_empty());
    let line = stderr.lines().rev().find(|l| l.starts_with("ERROR:")).or_else(|| lines.next_back()).unwrap_or("").trim_start_matches("ERROR:").trim();
    let l = line.to_ascii_lowercase();
    let known: [(&str, &str); 12] = [
        ("private video", crate::i18n::mark("This video is private.")),
        ("confirm your age", crate::i18n::mark("This video is age-restricted: send it from the extension while signed in.")),
        ("not available in your country", crate::i18n::mark("This video is not available in your country.")),
        ("geo restriction", crate::i18n::mark("This video is not available in your country.")),
        ("not a bot", crate::i18n::mark("The site wants you signed in to prove you're not a bot: send it from the extension while signed in.")),
        ("members-only", crate::i18n::mark("This video is for channel members only.")),
        ("sign in", crate::i18n::mark("This video needs you signed in: send it from the extension while signed in.")),
        ("video unavailable", crate::i18n::mark("This video is unavailable.")),
        ("unsupported url", crate::i18n::mark("No video found at this link.")),
        ("requested format is not available", crate::i18n::mark("That quality isn't available for this video.")),
        ("http error 403", crate::i18n::mark("The site refused the download (HTTP 403). Updating the video add-on may help.")),
        ("unable to download", crate::i18n::mark("The download failed (network or site problem).")),
    ];
    for (k, en) in known {
        if l.contains(k) {
            return crate::tr(en);
        }
    }
    if line.is_empty() { "yt-dlp".into() } else { line.chars().take(300).collect() }
}
// ---------------------------------------------------------------- options

/// A file name typed by the user, safe as a name (no folders, no
/// characters Windows refuses) and for the settings line (no ; or =).
pub fn clean_name(n: &str) -> String {
    let n: String = n.chars().filter(|c| !c.is_control() && !"<>:\"/\\|?*;=".contains(*c)).take(150).collect();
    n.trim().trim_end_matches(['.', ' ']).to_string()
}

/// What to download, saved in the record as "a=0;h=1080;c=mp4;s=1".
#[derive(Clone, Debug, PartialEq)]
pub struct Opts {
    pub audio: bool,
    /// Highest height (0 = the best there is).
    pub height: u32,
    /// mp4 or mkv for video; m4a, mp3 or opus for audio.
    pub container: String,
    pub subs: bool,
    /// The file's name (no extension) when the user wrote one; else the title.
    pub name: String,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { audio: false, height: 0, container: "mp4".into(), subs: false, name: String::new() }
    }
}

impl Opts {
    pub fn encode(&self) -> String {
        let mut s = format!("a={};h={};c={};s={}", self.audio as u8, self.height, self.container, self.subs as u8);
        if !self.name.is_empty() {
            s.push_str(&format!(";n={}", clean_name(&self.name)));
        }
        s
    }

    pub fn decode(s: &str) -> Opts {
        let mut o = Opts::default();
        for kv in s.split(';') {
            match kv.split_once('=') {
                Some(("a", v)) => o.audio = v == "1",
                Some(("h", v)) => o.height = v.parse().unwrap_or(0),
                // Only the formats Ferry offers (it becomes a yt-dlp argument).
                Some(("c", v)) if ["mp4", "mkv", "m4a", "mp3", "opus"].contains(&v) => o.container = v.to_string(),
                Some(("s", v)) => o.subs = v == "1",
                Some(("n", v)) => o.name = clean_name(v),
                _ => {}
            }
        }
        o
    }

    fn args(&self) -> Vec<String> {
        let mut a: Vec<String> = vec![];
        let s = |x: &str| x.to_string();
        if self.audio {
            let fmt = match self.container.as_str() {
                "mp3" | "opus" => self.container.clone(),
                _ => s("m4a"),
            };
            a.extend([s("-f"), s("ba/b"), s("-x"), s("--audio-format"), fmt, s("--audio-quality"), s("0"), s("--embed-thumbnail")]);
        } else {
            let h = if self.height > 0 { format!("[height<={}]", self.height) } else { String::new() };
            a.extend([s("-f"), format!("bv*{h}+ba/b{h}/bv*+ba/b")]);
            let mkv = self.container == "mkv";
            if !mkv {
                // Resolution first, then H.264 (every Windows player has it; AV1
                // needs an add-on) and what fits an .mp4.
                a.extend([s("-S"), s("res,vcodec:h264,ext:mp4:m4a")]);
            }
            a.extend([s("--merge-output-format"), s(if mkv { "mkv" } else { "mp4" })]);
            if self.subs {
                let lang = match crate::i18n::code().split('_').next() {
                    None | Some("en") => s("en.*"),
                    Some(c) => format!("{c}.*,en.*"),
                };
                a.extend([s("--write-subs"), s("--sub-langs"), lang, s("--embed-subs")]);
            }
        }
        a.push(s("--embed-metadata"));
        a
    }
}

// ---------------------------------------------------------------- running

/// A running download, as its yt-dlp process reports it.
#[derive(Clone, Debug, Default)]
struct Live {
    pid: u32,
    /// Bytes of the parts already finished (video, then audio), the current
    /// part's bytes and size, and the speed.
    base: u64,
    done: u64,
    size: u64,
    speed: u64,
    /// ffmpeg is joining or converting.
    merging: bool,
    /// The site's id and title, as yt-dlp says when it starts.
    found: Option<(String, String)>,
    /// Last speed sample (when, total bytes): the speed is worked out
    /// here, since yt-dlp's jumps when it picks up a partial file.
    mark: Option<(std::time::Instant, u64)>,
}

enum End {
    Done(String),
    Failed(String),
    /// Stopped on purpose (pause, cancel, quit): nothing to report.
    Stopped,
}

static LIVE: Mutex<Vec<(String, Live)>> = Mutex::new(Vec::new());
static ENDED: Mutex<Vec<(String, End)>> = Mutex::new(Vec::new());
static STOPPING: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Speed limit for video downloads, bytes per second (0 = none).
static LIMIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn set_limit(bps: u64) {
    LIMIT.store(bps, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_video(gid: &str) -> bool {
    gid.starts_with("vid")
}

fn live_of(gid: &str) -> Option<Live> {
    LIVE.lock().ok()?.iter().find(|(g, _)| g == gid).map(|(_, l)| l.clone())
}

fn running(gid: &str) -> bool {
    live_of(gid).is_some()
}

/// Ends the process and everything it started (ffmpeg).
fn kill(gid: &str) {
    let Some(l) = live_of(gid) else { return };
    if let Ok(mut s) = STOPPING.lock() {
        s.push(gid.to_string());
    }
    let tk = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("System32").join("taskkill.exe");
    let _ = quiet(&tk).args(["/T", "/F", "/PID", &l.pid.to_string()]).status();
}

/// Stops every video download (Ferry is closing); they resume next time.
pub fn stop_all() {
    let gids: Vec<String> = LIVE.lock().map(|l| l.iter().map(|(g, _)| g.clone()).collect()).unwrap_or_default();
    for g in gids {
        kill(&g);
    }
}

fn start(r: &Rec) {
    let Some(bin) = ytdlp() else { return };
    // Lives until yt-dlp ends (its cookies file with it).
    let sess = session(&r.url);
    let opts = Opts::decode(&r.video);
    let mut cmd = quiet(&bin);
    // UTF-8 out: otherwise names come in the console's code page and a
    // title with "•" or an emoji breaks the file name Ferry reads back.
    cmd.args(["--ignore-config", "--encoding", "utf-8", "--no-colors", "--newline", "--no-simulate", "--progress", "--no-playlist", "--continue", "--no-overwrites"])
        .args(["--print", "after_move:FERRYFILE %(filepath)s"])
        // The id and title, for downloads started without asking first.
        .args(["--print", "before_dl:FERRYINFO %(id)s\t%(title)s"])
        .args(["--progress-template", "download:FERRYP %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(progress.status)s"])
        .args(["--progress-template", "postprocess:FERRYPP %(progress.status)s"])
        .args(["-N", "4", "--http-chunk-size", "10M", "--retries", "10", "--fragment-retries", "10"])
        .arg("-P")
        .arg(&r.dir)
        // The name written in the confirmation window, else the title.
        .args(["-o", &if opts.name.is_empty() { "%(title).150B [%(id)s].%(ext)s".to_string() } else { format!("{}.%(ext)s", opts.name.replace('%', "%%")) }])
        .args(opts.args())
        .args(&sess.args);
    cmd.args(js_args());
    if let Some(ff) = ffmpeg_dir() {
        cmd.arg("--ffmpeg-location").arg(ff);
    }
    let limit = if r.limit > 0 { r.limit } else { LIMIT.load(std::sync::atomic::Ordering::Relaxed) };
    if limit > 0 {
        cmd.args(["--limit-rate", &limit.to_string()]);
    }
    // The page's answer from the dialog, if fresh: no second trip to the site.
    let info = info_file(&r.gid);
    let fresh = std::fs::metadata(&info).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < INFO_AGE);
    if fresh {
        cmd.arg("--load-info-json").arg(&info);
    } else {
        let _ = std::fs::remove_file(&info);
        cmd.arg("--").arg(&r.url);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let gid = r.gid.clone();
    let (out_id, out_dir) = (r.out.clone(), r.dir.clone());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            if let Ok(mut e2) = ENDED.lock() {
                e2.push((gid, End::Failed(e.to_string())));
            }
            return;
        }
    };
    if let Ok(mut l) = LIVE.lock() {
        l.push((gid.clone(), Live { pid: child.id(), ..Default::default() }));
    }
    let out = child.stdout.take();
    let err = child.stderr.take();
    std::thread::spawn(move || {
        let errs = std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut e) = err {
                let _ = e.read_to_string(&mut s);
            }
            s
        });
        let mut file = String::new();
        if let Some(o) = out {
            // Lossy: one odd byte must not stop the reading (and with it
            // the progress and the file name).
            let mut rd = BufReader::new(o);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match rd.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
                if let Some(p) = line.strip_prefix("FERRYINFO ") {
                    if let Some((id, title)) = p.split_once('\t') {
                        let (id, title) = (id.trim().to_string(), title.trim().to_string());
                        set_live(&gid, |l| l.found = Some((id, title)));
                    }
                } else if let Some(p) = line.strip_prefix("FERRYFILE ") {
                    file = p.trim().to_string();
                } else if line.starts_with("FERRYPP ") {
                    // Joining, converting, embedding: until the end (or
                    // until another part starts downloading).
                    set_live(&gid, |l| l.merging = true);
                } else if let Some(p) = line.strip_prefix("FERRYP ") {
                    let f: Vec<u64> = p.split_whitespace().map(|x| x.parse::<f64>().map(|v| v.max(0.0) as u64).unwrap_or(0)).collect();
                    let (done, total, est) = (f.first().copied().unwrap_or(0), f.get(1).copied().unwrap_or(0), f.get(2).copied().unwrap_or(0));
                    // A part done: ffmpeg works next (joining, converting),
                    // unless another part starts. yt-dlp says nothing more
                    // when it prints (--print makes it quiet).
                    if p.trim_end().ends_with("finished") {
                        set_live(&gid, |l| l.merging = true);
                        continue;
                    }
                    set_live(&gid, |l| {
                        // A new part (the audio after the video) starts again from 0.
                        if done < l.done && l.done > 0 {
                            l.base += l.size.max(l.done);
                        }
                        l.done = done;
                        l.size = if total > 0 { total } else { est };
                        let now = std::time::Instant::now();
                        let all = l.base + l.done;
                        match l.mark {
                            Some((t, b)) => {
                                let dt = now.duration_since(t).as_secs_f64();
                                if dt >= 0.5 {
                                    let v = all.saturating_sub(b) as f64 / dt;
                                    // Smoothed, like aria2's.
                                    l.speed = if l.speed == 0 { v as u64 } else { (l.speed as f64 * 0.6 + v * 0.4) as u64 };
                                    l.mark = Some((now, all));
                                }
                            }
                            None => l.mark = Some((now, all)),
                        }
                        l.merging = false;
                    });
                }
            }
        }
        let status = child.wait();
        drop(sess);
        let stderr = errs.join().unwrap_or_default();
        let stopped = STOPPING.lock().map(|mut s| {
            let was = s.iter().any(|g| g == &gid);
            s.retain(|g| g != &gid);
            was
        });
        // Finished but its name didn't come through: the file with the
        // site's id in its name.
        if file.is_empty() && status.as_ref().is_ok_and(|s| s.success()) && !out_id.is_empty() {
            let tag = format!("[{out_id}].");
            if let Ok(rd) = std::fs::read_dir(&out_dir) {
                file = rd
                    .filter_map(|e| e.ok())
                    .filter(|e| {
                        let n = e.file_name().to_string_lossy().to_string();
                        n.contains(&tag) && !n.ends_with(".part") && !n.ends_with(".ytdl") && !n.contains(".temp.")
                    })
                    .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
                    .map(|e| e.path().to_string_lossy().to_string())
                    .unwrap_or_default();
            }
        }
        let end = if stopped.unwrap_or(false) {
            End::Stopped
        } else if status.is_ok_and(|s| s.success()) && !file.is_empty() {
            End::Done(file)
        } else {
            End::Failed(error_text(&stderr))
        };
        if let Ok(mut l) = LIVE.lock() {
            l.retain(|(g, _)| g != &gid);
        }
        if let Ok(mut e) = ENDED.lock() {
            e.push((gid, end));
        }
    });
}

fn set_live(gid: &str, f: impl FnOnce(&mut Live)) {
    if let Ok(mut l) = LIVE.lock() {
        if let Some((_, x)) = l.iter_mut().find(|(g, _)| g == gid) {
            f(x);
        }
    }
}

/// Adds a video download (waiting; `tick` starts it).
/// `id`: the site's id for it (found in the file names), may be empty.
#[allow(clippy::too_many_arguments)]
pub fn add(hist: &mut History, url: &str, id: &str, title: &str, dir: &str, opts: &Opts, total: u64, paused: bool) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let gid = format!("vid{:x}{:05x}", now(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) & 0xfffff);
    let _ = std::fs::create_dir_all(dir);
    // yt-dlp already answered for this link: keep its answer for the download.
    if let Some(p) = cached(url).filter(|p| !p.info.is_empty()) {
        let f = info_file(&gid);
        if f.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) {
            let _ = std::fs::write(&f, &*p.info);
        }
    }
    hist.insert(Rec {
        gid,
        url: url.to_string(),
        dir: dir.to_string(),
        name: title.to_string(),
        out: id.to_string(),
        total,
        added: now(),
        conns: 1,
        status: if paused { "paused" } else { "waiting" }.into(),
        via: "video".into(),
        video: opts.encode(),
        ..Default::default()
    });
}

/// Starts waiting downloads, takes in the ones that ended. Returns the
/// notices for the ones that finished or failed.
pub fn tick(hist: &mut History) -> Vec<crate::notify::Notice> {
    let mut notices = vec![];
    let ended: Vec<(String, End)> = ENDED.lock().map(|mut e| std::mem::take(&mut *e)).unwrap_or_default();
    for (gid, end) in ended {
        let Some(r) = hist.get_mut(&gid) else { continue };
        match end {
            End::Stopped => {
                if r.status == "active" {
                    r.status = "paused".into();
                }
            }
            End::Done(path) => {
                r.status = "complete".into();
                r.finished = now();
                r.total = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(r.total);
                r.name = Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| r.name.clone());
                r.path = path;
                r.error.clear();
            }
            End::Failed(e) => {
                r.status = "error".into();
                r.finished = now();
                r.error = e;
            }
        }
        if r.is_final() {
            let _ = std::fs::remove_file(info_file(&r.gid));
            notices.push(crate::notify::Notice { gid: r.gid.clone(), name: r.name.clone(), path: r.path.clone(), ok: r.status == "complete", error: r.error.clone() });
        }
        hist.touch();
    }
    // Downloads started without asking yt-dlp first: their id (for the
    // partial files) and the real title, once it says them.
    let found: Vec<(String, (String, String))> = LIVE.lock().map(|l| l.iter().filter_map(|(g, x)| x.found.clone().map(|f| (g.clone(), f))).collect()).unwrap_or_default();
    for (gid, (id, title)) in found {
        if let Some(r) = hist.get_mut(&gid) {
            if r.out.is_empty() && !id.is_empty() && id != "NA" {
                r.out = id;
                if !title.is_empty() && title != "NA" {
                    r.name = title;
                }
                hist.touch();
            }
        }
    }
    if ytdlp().is_none() {
        return notices;
    }
    let mut active = hist.recs.iter().filter(|r| is_video(&r.gid) && r.status == "active").count();
    let mut waiting: Vec<(i8, String)> = hist.recs.iter().filter(|r| is_video(&r.gid) && r.status == "waiting").map(|r| (r.prio, r.gid.clone())).collect();
    waiting.sort_by_key(|x| -x.0);
    for (_, g) in waiting {
        if active >= PARALLEL {
            break;
        }
        if let Some(r) = hist.get_mut(&g) {
            // The extension's look-up of this page is still on its way:
            // wait for it (a moment) instead of asking the site again.
            if ASKING.lock().is_ok_and(|a| a.iter().any(|u| *u == r.url)) {
                continue;
            }
            let info = info_file(&r.gid);
            if !info.is_file() {
                if let Some(p) = cached(&r.url).filter(|p| !p.info.is_empty() && p.entries.is_empty()) {
                    if info.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) {
                        let _ = std::fs::write(&info, &*p.info);
                    }
                }
            }
            r.status = "active".into();
            let r = r.clone();
            start(&r);
            active += 1;
            hist.touch();
        }
    }
    notices
}

/// Rows for the list: video downloads still going (finished ones show like
/// any other finished download).
pub fn items(hist: &History) -> Vec<crate::aria2::Item> {
    hist.recs
        .iter()
        .filter(|r| is_video(&r.gid) && !r.is_final())
        .map(|r| {
            let l = live_of(&r.gid).unwrap_or_default();
            let done = l.base + l.done;
            let total = r.total.max(done).max(l.base + l.size);
            let o = Opts::decode(&r.video);
            // The title with the extension it will have: the right icon and
            // category while it downloads.
            let ext = format!(".{}", o.container);
            let name = if r.name.to_lowercase().ends_with(&ext) { r.name.clone() } else { format!("{}{ext}", r.name) };
            crate::aria2::Item {
                gid: r.gid.clone(),
                name,
                status: if r.status == "active" && l.pid == 0 { "waiting".into() } else { r.status.clone() },
                total,
                done: if l.merging { total } else { done },
                speed: if l.merging { 0 } else { l.speed },
                dir: r.dir.clone(),
                url: r.url.clone(),
                added: r.added,
                conns: 1,
                limit: r.limit,
                prio: r.prio,
                via: "video".into(),
                error: match (l.merging, o.audio) {
                    (false, _) => String::new(),
                    (true, false) => "merging".into(),
                    (true, true) => "converting".into(),
                },
                ..Default::default()
            }
        })
        .collect()
}

/// After a restart: downloads that were running wait to start again.
pub fn restore(hist: &mut History) {
    // yt-dlp versions left behind by an update (one was still in use).
    clean_old_ytdlp();
    // Saved answers of downloads that are gone or too old.
    if let Ok(rd) = std::fs::read_dir(tools_dir().join("info")) {
        for e in rd.flatten() {
            let gid = e.path().file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|a| a > INFO_AGE);
            if old || hist.get(&gid).is_none_or(|r| r.is_final()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    // Cookies files left by a Ferry that didn't close normally.
    if let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("ferry-cookies-") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    for r in hist.recs.iter_mut().filter(|r| is_video(&r.gid) && r.status == "active") {
        r.status = "waiting".into();
    }
}

/// Partial files of a video download (yt-dlp names them "<title> [<id>]…").
fn partials(r: &Rec) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(&r.dir) else { return vec![] };
    // The site's id is in every file name ("<title> [<id>].f137.mp4.part").
    if r.out.is_empty() {
        return vec![];
    }
    let tag = format!("[{}]", r.out);
    rd.filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let temp = n.ends_with(".part") || n.ends_with(".ytdl") || n.contains(".part-Frag") || n.contains(".temp.") || n.split('.').any(|x| x.starts_with('f') && x[1..].chars().all(|c| c.is_ascii_digit()) && x.len() > 1);
            temp && n.contains(&tag)
        })
        .collect()
}

/// Takes the video downloads out of a command and does it for them; the
/// rest of the command goes on to aria2 (None = nothing left).
pub fn handle(hist: &mut History, cmd: crate::aria2::Cmd) -> Option<crate::aria2::Cmd> {
    use crate::aria2::Cmd;
    let split = |g: Vec<String>| -> (Vec<String>, Vec<String>) { g.into_iter().partition(|g| is_video(g)) };
    let rest = |g: Vec<String>, f: fn(Vec<String>) -> Cmd| if g.is_empty() { None } else { Some(f(g)) };
    match cmd {
        Cmd::Pause(g) => {
            let (v, g) = split(g);
            for id in v {
                if let Some(r) = hist.get_mut(&id).filter(|r| !r.is_final()) {
                    r.status = "paused".into();
                    hist.touch();
                }
                kill(&id);
            }
            rest(g, Cmd::Pause)
        }
        Cmd::Resume(g) => {
            let (v, g) = split(g);
            for id in v {
                if let Some(r) = hist.get_mut(&id).filter(|r| r.status == "paused") {
                    r.status = "waiting".into();
                    hist.touch();
                }
            }
            rest(g, Cmd::Resume)
        }
        Cmd::Retry(g) => {
            let (v, g) = split(g);
            for id in v {
                if let Some(r) = hist.get_mut(&id).filter(|r| r.status == "error") {
                    r.status = "waiting".into();
                    r.error.clear();
                    r.finished = 0;
                    hist.touch();
                }
            }
            rest(g, Cmd::Retry)
        }
        Cmd::Cancel(g) => {
            let (v, g) = split(g);
            for id in v {
                let Some(r) = hist.get(&id).cloned() else { continue };
                if r.status == "complete" {
                    continue;
                }
                kill(&id);
                hist.remove(&id);
                let _ = std::fs::remove_file(info_file(&id));
                std::thread::spawn(move || {
                    // Give the process a moment to let go of its files.
                    for _ in 0..20 {
                        if !running(&r.gid) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(150));
                    }
                    for p in partials(&r) {
                        let _ = std::fs::remove_file(p);
                    }
                });
            }
            rest(g, Cmd::Cancel)
        }
        Cmd::Remove(g, files) => {
            let (v, g) = split(g);
            for id in v {
                let Some(r) = hist.get(&id).cloned() else { continue };
                kill(&id);
                hist.remove(&id);
                let _ = std::fs::remove_file(info_file(&id));
                if files {
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                        if !r.path.is_empty() {
                            let _ = std::fs::remove_file(&r.path);
                        }
                        for p in partials(&r) {
                            let _ = std::fs::remove_file(p);
                        }
                    });
                }
            }
            if g.is_empty() { None } else { Some(Cmd::Remove(g, files)) }
        }
        Cmd::LimitItems(g, bps) => {
            let (v, g) = split(g);
            for id in v {
                let Some(r) = hist.get_mut(&id) else { continue };
                r.limit = bps;
                // Takes effect when it starts again.
                let restart = r.status == "active";
                if restart {
                    r.status = "waiting".into();
                }
                hist.touch();
                if restart {
                    kill(&id);
                }
            }
            if g.is_empty() { None } else { Some(Cmd::LimitItems(g, bps)) }
        }
        c => Some(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deno_checksums() {
        let h = "EFDEB5D780FABA02B4AF2DDDAAAE6B360C188F97F0E43774DF56E0240B7AEADE";
        assert_eq!(deno_hash(&format!("\r\nAlgorithm : SHA256\r\nHash      : {h}\r\nPath      : C:\\a\\deno.zip\r\n")), Some(h.to_lowercase()));
        assert_eq!(deno_hash(&format!("{}  deno.zip\n", h.to_lowercase())), Some(h.to_lowercase()));
        assert_eq!(deno_hash("Hash : 1234"), None);
    }

    /// The real add-on, from the internet, in a folder of its own:
    /// FERRY_TOOLS=folder cargo test real_addon -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_addon() {
        let dir = PathBuf::from(std::env::var_os("FERRY_TOOLS").expect("set FERRY_TOOLS"));
        assert!(!dir.exists(), "FERRY_TOOLS must be a new folder");
        let mut steps = vec![];
        install(|_, s| if steps.last() != Some(&s) { steps.push(s) }).unwrap();
        assert_eq!(steps, [0, 1, 2]);
        assert!(installed() && deno().is_some() && !deno_due());
        println!("deno {:?}, {} MB", std::fs::read_to_string(dir.join("deno.txt")), std::fs::metadata(deno().unwrap()).unwrap().len() >> 20);
        // yt-dlp takes this one, not another on the PC.
        let out = quiet(&ytdlp().unwrap()).args(["--ignore-config", "-v"]).args(js_args()).output().unwrap();
        let log = String::from_utf8_lossy(&out.stderr).to_string();
        println!("{}", log.lines().find(|l| l.contains("JS runtimes")).unwrap_or("?"));
        // Installed before Deno came with it.
        std::fs::remove_dir_all(dir.join("deno")).unwrap();
        assert!(installed() && deno_due() && js_args().is_empty());
        update_deno().unwrap();
        assert!(deno().is_some());
        let p = probe("https://www.youtube.com/watch?v=aqz-KE-bpKQ").unwrap();
        println!("{}: {:?}", p.title, p.heights);
        remove().unwrap();
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        println!("left: {left:?}");
        assert!(!installed() && deno().is_none());
    }

    #[test]
    fn cleaning_keeps_the_one_in_use() {
        let dir = std::env::temp_dir().join(format!("ferry-clean-{}", std::process::id()));
        let (old, cur) = (dir.join("yt-dlp-1"), dir.join("yt-dlp-2"));
        for d in [&old, &cur, &dir.join("ffmpeg")] {
            std::fs::create_dir_all(d).unwrap();
        }
        // A yt-dlp from somewhere else says nothing about these.
        clean_old(&dir, Path::new(r"C:\Windows\System32"));
        assert!(old.is_dir() && cur.is_dir());
        clean_old(&dir, &cur);
        assert!(!old.exists() && cur.is_dir() && dir.join("ffmpeg").is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn candidates() {
        assert!(candidate("https://vimeo.com/76979871"));
        assert!(candidate("https://example.com/watch?v=abc"));
        assert!(candidate("https://cdn.example.com/live/index.m3u8?token=1"));
        assert!(candidate("https://example.com/page.html"));
        assert!(!candidate("https://example.com/file.zip"));
        assert!(!candidate("https://example.com/movie.mp4"));
        assert!(!candidate("magnet:?xt=urn:btih:abc"));
        assert!(!candidate("C:\\a.torrent"));
    }

    #[test]
    fn opts_round_trip() {
        let o = Opts { audio: true, height: 720, container: "mp3".into(), subs: true, name: String::new() };
        assert_eq!(Opts::decode(&o.encode()), o);
        // A typed name: kept, without what would break the line or the path.
        let o = Opts { name: "My song; =x".into(), ..Opts::default() };
        assert_eq!(Opts::decode(&o.encode()).name, "My song x");
        assert_eq!(clean_name("..\\..\\evil: name?."), "....evil name");
        assert_eq!(Opts::decode(""), Opts::default());
    }

    #[test]
    fn errors_in_words() {
        assert_eq!(error_text("WARNING: x\nERROR: [youtube] abc: Private video. Sign in"), "This video is private.");
        assert_eq!(error_text("ERROR: something odd"), "something odd");
        assert_eq!(error_text("Traceback\nUnicodeEncodeError: x\nFERRYPP finished\n"), "UnicodeEncodeError: x");
    }
}
