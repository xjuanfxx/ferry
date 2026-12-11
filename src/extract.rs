//! Automatic extraction with the 7-Zip that ships next to Ferry (7z.exe and
//! 7z.dll, which also open RAR). An archive is extracted once every one of
//! its parts in the list is downloaded, into a new folder named after it;
//! the archive files can be deleted afterwards.
//!
//! The state of each download's archive travels as a short string:
//! "run:wait" while waiting its turn, "run:45" while 7-Zip works, then
//! "ok:<folder>" or "err:<why>" (kept in the history, see `Rec::extract`).
//!
//! Two ways to extract (Settings → Downloads): light, the default, one
//! archive at a time with 7-Zip on two threads and below-normal priority
//! (about a quarter of the memory, the PC stays usable); fast, every archive
//! at once with all the threads 7-Zip wants.
//!
//! An extraction cut short (Ferry closed or the PC went off) starts again
//! the next time Ferry opens: the half-written folder carries a marker file
//! and is replaced.
//!
//! An archive with a password: first without one, then each password saved
//! in Settings, or the one typed in "Extract with password…". Passwords go
//! to 7-Zip on its input, never on the command line (other programs can
//! read that).

use crate::history::{History, Rec};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

static ON: AtomicBool = AtomicBool::new(true);
static DELETE: AtomicBool = AtomicBool::new(false);
/// Light extraction (see above); false = fast.
static LIGHT: AtomicBool = AtomicBool::new(true);
/// Held by the extraction running in light mode: the next one waits.
static ONE: Mutex<()> = Mutex::new(());
/// Extractions cut short last time were looked for (once per run).
static RESUMED: AtomicBool = AtomicBool::new(false);
/// In a folder 7-Zip is still writing; gone once it came out right.
const PARTIAL: &str = ".ferry-extracting";
/// Settings → Downloads → passwords to try, in order.
static PASSWORDS: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| Mutex::new(Vec::new()));
/// States set by the extraction threads, by gid, until the aria2 thread
/// saves the final ones in the history (`collect`).
static STATE: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Settings → Downloads: extract when done, and delete the archive after.
pub fn set(on: bool, delete: bool) {
    ON.store(on, Ordering::Relaxed);
    DELETE.store(delete, Ordering::Relaxed);
}

/// Settings → Downloads → how to extract: light (true) or fast.
pub fn set_light(light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
}

pub fn set_passwords(list: Vec<String>) {
    if let Ok(mut p) = PASSWORDS.lock() {
        *p = list;
    }
}

/// The 7-Zip Ferry uses: the one next to ferry.exe, else FERRY_7Z, else an
/// installed 7-Zip.
pub fn find_7z() -> Option<PathBuf> {
    let mut list = vec![];
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        list.push(dir.join("7z.exe"));
    }
    if let Some(p) = std::env::var_os("FERRY_7Z") {
        list.push(PathBuf::from(p));
    }
    for v in ["ProgramFiles", "ProgramW6432"] {
        if let Some(p) = std::env::var_os(v) {
            list.push(PathBuf::from(p).join("7-Zip").join("7z.exe"));
        }
    }
    list.into_iter().find(|p| p.is_file())
}

/// One volume of an archive: the archive it belongs to (lower case, the same
/// for all its parts), its place (0 = the volume 7-Zip opens) and the length
/// of the archive's name without extensions (for the folder).
pub fn volume(name: &str) -> Option<(String, u32, usize)> {
    let l = name.to_ascii_lowercase();
    let (stem, ext) = l.rsplit_once('.')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match ext {
        // name.part1.rar, name.part01.rar … or a plain name.rar
        "rar" => {
            if let Some(i) = stem.rfind(".part") {
                let n = &stem[i + 5..];
                if digits(n) {
                    let n: u32 = n.parse().ok()?;
                    return Some((format!("{}.rar", &stem[..i]), n.saturating_sub(1), i));
                }
            }
            Some((l.clone(), 0, stem.len()))
        }
        "7z" | "zip" | "tar" => Some((l.clone(), 0, stem.len())),
        // name.tar.gz / .tgz … (the folder is "name"), and a loose name.gz.
        "gz" | "bz2" | "xz" | "tgz" | "tbz" | "tbz2" | "txz" => Some((l.clone(), 0, stem.strip_suffix(".tar").unwrap_or(stem).len())),
        // Old RAR volumes after name.rar (name.r00…), and split ZIP volumes
        // before name.zip (name.z01…): 7-Zip opens the .rar / .zip.
        _ if ext.len() == 3 && (ext.starts_with('r') || ext.starts_with('z')) && digits(&ext[1..]) => {
            let n: u32 = ext[1..].parse().ok()?;
            let kind = if ext.starts_with('r') { "rar" } else { "zip" };
            Some((format!("{stem}.{kind}"), n + 1, stem.len()))
        }
        // name.7z.001, name.zip.001, name.rar.001, name.tar.001
        _ if ext.len() == 3 && digits(ext) => {
            let (inner, kind) = stem.rsplit_once('.')?;
            if !matches!(kind, "7z" | "zip" | "rar" | "tar") {
                return None;
            }
            let n: u32 = ext.parse().ok()?;
            Some((stem.to_string(), n.saturating_sub(1), inner.len()))
        }
        _ => None,
    }
}

fn file_name(r: &Rec) -> String {
    let p = if r.path.is_empty() { &r.name } else { &r.path };
    Path::new(p).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
}

fn folder_of(r: &Rec) -> String {
    Path::new(&r.path).parent().map(|d| d.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Is this download an archive (or a part of one) Ferry can extract?
pub fn is_archive(name: &str) -> bool {
    volume(name).is_some()
}

/// The state shown for a download: 7-Zip working right now, else the
/// saved one.
pub fn state(r: &Rec) -> String {
    STATE.lock().ok().and_then(|m| m.get(&r.gid).cloned()).unwrap_or_else(|| r.extract.clone())
}

/// Saves the extractions in the history: the finished ones, and "run:" for
/// those under way (so one cut short is known next time). True when
/// something changed.
pub fn collect(hist: &mut History) -> bool {
    let mut changed = resume(hist);
    let (done, running): (Vec<(String, String)>, Vec<String>) = match STATE.lock() {
        Ok(mut m) => {
            let running = m.iter().filter(|(_, v)| v.starts_with("run:")).map(|(k, _)| k.clone()).collect();
            let keys: Vec<String> = m.iter().filter(|(_, v)| !v.starts_with("run:")).map(|(k, _)| k.clone()).collect();
            (keys.into_iter().filter_map(|k| m.remove(&k).map(|v| (k, v))).collect(), running)
        }
        Err(_) => return changed,
    };
    for (gid, st) in &done {
        if let Some(r) = hist.get_mut(gid) {
            r.extract = st.clone();
            changed = true;
        }
    }
    for gid in &running {
        if let Some(r) = hist.get_mut(gid).filter(|r| r.extract != "run:") {
            r.extract = "run:".into();
            changed = true;
        }
    }
    changed
}

/// The first time round: archives whose extraction was cut short (the
/// history still says "run:" but no 7-Zip is on them) go again.
fn resume(hist: &mut History) -> bool {
    if RESUMED.swap(true, Ordering::Relaxed) {
        return false;
    }
    let cut: Vec<String> = hist.recs.iter().filter(|r| r.extract.starts_with("run:")).map(|r| r.gid.clone()).collect();
    if cut.is_empty() {
        return false;
    }
    for r in hist.recs.iter_mut().filter(|r| r.extract.starts_with("run:")) {
        r.extract.clear();
    }
    for g in cut {
        if let Some(r) = hist.recs.iter().find(|r| r.gid == g) {
            start(hist, r, false, None);
        }
    }
    true
}

/// Downloads that just finished: extract each archive whose parts are now
/// all downloaded (if the setting is on).
pub fn check(hist: &History, finished: &[String]) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    for gid in finished {
        if let Some(r) = hist.recs.iter().find(|r| &r.gid == gid) {
            start(hist, r, false, None);
        }
    }
}

/// "Extract" from a row's menu: its archive (or, for a torrent's row, every
/// archive among its files), even if extracting failed before. With a
/// password, only that one is tried.
pub fn by_hand(hist: &mut History, gid: &str, password: Option<String>) {
    let group = gid.strip_prefix("g:");
    let picked: Vec<String> = hist
        .recs
        .iter()
        .filter(|r| match group {
            Some(g) => r.group == g,
            None => r.gid == gid,
        })
        .filter(|r| r.status == "complete" && is_archive(&file_name(r)))
        .map(|r| r.gid.clone())
        .collect();
    // Forget the old result of those archives, so they can go again.
    let keys: Vec<(String, String)> = picked
        .iter()
        .filter_map(|g| hist.recs.iter().find(|r| &r.gid == g))
        .filter_map(|r| volume(&file_name(r)).map(|v| (folder_of(r), v.0)))
        .collect();
    for r in hist.recs.iter_mut() {
        if let Some(v) = volume(&file_name(r)) {
            if keys.contains(&(folder_of(r), v.0)) && !r.extract.starts_with("run:") {
                r.extract.clear();
            }
        }
    }
    hist.touch();
    for g in picked {
        if let Some(r) = hist.recs.iter().find(|r| r.gid == g) {
            start(hist, r, true, password.clone());
        }
    }
}

/// Starts extracting `r`'s archive if every part of it in the list is
/// downloaded and its first part is there. False when it can't yet.
fn start(hist: &History, r: &Rec, by_hand: bool, password: Option<String>) -> bool {
    if r.status != "complete" {
        return false;
    }
    let Some((key, _, _)) = volume(&file_name(r)) else { return false };
    let folder = folder_of(r);
    let set: Vec<&Rec> = hist
        .recs
        .iter()
        .filter(|x| folder_of(x) == folder && volume(&file_name(x)).is_some_and(|v| v.0 == key))
        .collect();
    // Some part still downloading or failed: wait for it.
    if set.iter().any(|x| x.status != "complete") {
        return false;
    }
    // 7-Zip already on it. (An old row of the same archive that failed or
    // was extracted before doesn't count: this is a new download of it.)
    if !state(r).is_empty() || set.iter().any(|x| state(x).starts_with("run:")) {
        return false;
    }
    let Some(first) = set.iter().min_by_key(|x| volume(&file_name(x)).map(|v| v.1).unwrap_or(u32::MAX)) else {
        return false;
    };
    let Some((_, place, stem_len)) = volume(&file_name(first)) else { return false };
    let paths: Vec<PathBuf> = set.iter().map(|x| PathBuf::from(&x.path)).collect();
    if place != 0 || paths.iter().any(|p| !p.is_file()) {
        return false;
    }
    let gids: Vec<String> = set.iter().map(|x| x.gid.clone()).collect();
    let Some(exe) = find_7z() else {
        if by_hand {
            put(&gids, "err:no7z");
        }
        return false;
    };
    let target = PathBuf::from(&first.path);
    let name = file_name(first);
    let stem = name[..stem_len.min(name.len())].to_string();
    put(&gids, "run:0");
    // None = no password; then the saved ones (or only the typed one).
    let tries: Vec<Option<String>> = match password {
        Some(p) => vec![Some(p)],
        None => std::iter::once(None).chain(PASSWORDS.lock().map(|p| p.clone()).unwrap_or_default().into_iter().map(Some)).collect(),
    };
    std::thread::spawn(move || {
        let multi = paths.len() > 1;
        // Light: one archive at a time, the others wait their turn here.
        let _turn = if LIGHT.load(Ordering::Relaxed) {
            put(&gids, "run:wait");
            Some(ONE.lock().unwrap_or_else(|e| e.into_inner()))
        } else {
            None
        };
        let mut result: Result<(PathBuf, bool), String> = Err("password".to_string());
        for pw in &tries {
            put(&gids, "run:0");
            result = run(&exe, &target, &stem, multi, &gids, pw.as_deref());
            if !matches!(&result, Err(e) if e == "password") {
                break;
            }
        }
        let st = match result {
            Ok((out, clean)) => {
                crate::sound::play(crate::sound::Sound::Extracted);
                // Only when 7-Zip checked every file (CRC) and had nothing
                // to warn about: otherwise the archive stays, just in case.
                let _ = std::fs::remove_file(out.join(PARTIAL));
                if clean && DELETE.load(Ordering::Relaxed) {
                    for p in &paths {
                        let _ = std::fs::remove_file(p);
                    }
                }
                format!("ok:{}", out.display().to_string().replace('/', "\\"))
            }
            Err(why) => {
                crate::sound::play(crate::sound::Sound::ExtractFailed);
                format!("err:{why}")
            }
        };
        put(&gids, &st);
    });
    true
}

fn put(gids: &[String], st: &str) {
    if let Ok(mut m) = STATE.lock() {
        for g in gids {
            m.insert(g.clone(), st.to_string());
        }
    }
}

/// A new folder next to the archive, named after it ("Name", "Name (2)"…).
/// Hides the marker file in Explorer.
#[cfg(windows)]
fn hide(p: &Path) {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        windows_sys::Win32::Storage::FileSystem::SetFileAttributesW(w.as_ptr(), windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN);
    }
}

fn new_folder(target: &Path, stem: &str) -> PathBuf {
    let dir = target.parent().unwrap_or(Path::new("."));
    let stem = if stem.trim().is_empty() { "Extracted" } else { stem.trim_end_matches(['.', ' ']) };
    let mut out = dir.join(stem);
    let mut n = 2;
    // A folder left half-written by an extraction cut short: replace it.
    if out.join(PARTIAL).is_file() {
        let _ = std::fs::remove_dir_all(&out);
    }
    while out.exists() && n < 1000 {
        out = dir.join(format!("{stem} ({n})"));
        n += 1;
    }
    out
}

/// Runs 7-Zip on the archive's first volume (it finds the others), with the
/// progress in the row: the folder, and whether it came out clean (every
/// file's checksum fine, no warnings). On failure the new folder is removed.
fn run(exe: &Path, target: &Path, stem: &str, multi: bool, gids: &[String], password: Option<&str>) -> Result<(PathBuf, bool), String> {
    let out = new_folder(target, stem);
    if std::fs::create_dir_all(&out).is_ok() {
        let _ = std::fs::write(out.join(PARTIAL), b"Ferry is extracting into this folder.\r\n");
        #[cfg(windows)]
        hide(&out.join(PARTIAL));
    }
    let res = seven(exe, target, &out, multi, gids, password).and_then(|clean| {
        // name.tar.gz and the like: 7-Zip gives the .tar, which is opened too.
        match inner_tar(target, &out) {
            Some(tar) => {
                let again = seven(exe, &tar, &out, false, gids, None)?;
                let _ = std::fs::remove_file(&tar);
                Ok(clean && again)
            }
            None => Ok(clean),
        }
    });
    match res {
        Ok(clean) => Ok((out, clean)),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&out);
            Err(e)
        }
    }
}

/// The .tar that came out of a compressed tar (name.tar.gz, .tgz…), when it
/// is the only thing in the folder.
fn inner_tar(archive: &Path, out: &Path) -> Option<PathBuf> {
    let name = archive.file_name()?.to_string_lossy().to_ascii_lowercase();
    let (stem, ext) = name.rsplit_once('.')?;
    let tarred = matches!(ext, "tgz" | "tbz" | "tbz2" | "txz") || (matches!(ext, "gz" | "bz2" | "xz") && stem.ends_with(".tar"));
    if !tarred {
        return None;
    }
    let files: Vec<PathBuf> = std::fs::read_dir(out).ok()?.flatten().map(|e| e.path()).filter(|p| !p.ends_with(PARTIAL)).collect();
    match files.as_slice() {
        [one] if one.is_file() && one.extension().is_some_and(|e| e.eq_ignore_ascii_case("tar")) => Some(one.clone()),
        _ => None,
    }
}

/// One 7-Zip run: `archive` into `out`. True when it came out clean.
fn seven(exe: &Path, target: &Path, out: &Path, multi: bool, gids: &[String], password: Option<&str>) -> Result<bool, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let light = LIGHT.load(Ordering::Relaxed);
    let mut cmd = Command::new(exe);
    // x: keep the folders inside; -bsp1: progress on stdout.
    cmd.arg("x").arg("-y").arg("-bso0").arg("-bsp1");
    if light {
        // Two threads: decompressing LZMA2 needs memory per thread.
        cmd.arg("-mmt2");
    }
    match password {
        // A made-up password, so an encrypted archive fails ("Wrong
        // password") instead of waiting for one.
        None => {
            cmd.arg("-pferry-has-no-password").stdin(Stdio::null());
        }
        // 7-Zip asks for it and reads it from its input (UTF-8, so ñ and €
        // work too).
        Some(_) => {
            cmd.arg("-sccUTF-8").stdin(Stdio::piped());
        }
    }
    cmd.arg(format!("-o{}", out.display()))
        .arg("--")
        .arg(target)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW, and BELOW_NORMAL_PRIORITY_CLASS when light.
        cmd.creation_flags(0x0800_0000 | if light { 0x0000_4000 } else { 0 });
    }
    let mut child = cmd.spawn().map_err(|_| "no7z".to_string())?;
    if let (Some(p), Some(mut input)) = (password, child.stdin.take()) {
        let _ = input.write_all(format!("{p}\n").as_bytes());
        // Closing it: if 7-Zip asks again, it gets nothing and stops.
    }
    let mut err = child.stderr.take();
    let errors = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    if let Some(mut so) = child.stdout.take() {
        let mut buf = [0u8; 512];
        let mut last = 0;
        while let Ok(n) = so.read(&mut buf) {
            if n == 0 {
                break;
            }
            if let Some(p) = percent(&String::from_utf8_lossy(&buf[..n])) {
                if p != last {
                    last = p;
                    put(gids, &format!("run:{p}"));
                }
            }
        }
    }
    let code = child.wait().map(|s| s.code().unwrap_or(2)).unwrap_or(2);
    let errors = errors.join().unwrap_or_default();
    // 0 = fine (7-Zip checks each file's CRC as it goes), 1 = warnings
    // (something couldn't be set up exactly; the rest is out).
    if code <= 1 {
        return Ok(code == 0);
    }
    Err(why(&errors.to_ascii_lowercase(), multi).into())
}

/// The last "NN%" 7-Zip printed in this piece of its output.
fn percent(s: &str) -> Option<u32> {
    let mut found = None;
    for part in s.split(['\u{8}', '\r', '\n']) {
        if let Some(i) = part.find('%') {
            let n: String = part[..i].trim().chars().rev().take_while(char::is_ascii_digit).collect();
            if let Ok(p) = n.chars().rev().collect::<String>().parse::<u32>() {
                found = Some(p.min(100));
            }
        }
    }
    found
}

/// What went wrong, from 7-Zip's error output (`multi`: an archive in parts,
/// where "can't open" means a part is missing).
fn why(e: &str, multi: bool) -> &'static str {
    if e.contains("wrong password") || e.contains("encrypted") || e.contains("break signaled") {
        "password"
    } else if e.contains("missing volume") || e.contains("unexpected end") || e.contains("crc failed") || e.contains("data error") {
        "parts"
    } else if e.contains("not enough space") || e.contains("no space") || e.contains("disk full") {
        "space"
    } else if e.contains("open the file as") {
        if multi { "parts" } else { "notarchive" }
    } else {
        "other"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volumes() {
        assert_eq!(volume("Movie.part1.rar"), Some(("movie.rar".into(), 0, 5)));
        assert_eq!(volume("Movie.part02.rar"), Some(("movie.rar".into(), 1, 5)));
        assert_eq!(volume("Game.rar"), Some(("game.rar".into(), 0, 4)));
        assert_eq!(volume("Game.r00"), Some(("game.rar".into(), 1, 4)));
        assert_eq!(volume("Pack.7z.001"), Some(("pack.7z".into(), 0, 4)));
        assert_eq!(volume("Pack.7z.003"), Some(("pack.7z".into(), 2, 4)));
        assert_eq!(volume("Big.zip"), Some(("big.zip".into(), 0, 3)));
        assert_eq!(volume("Big.z01"), Some(("big.zip".into(), 2, 3)));
        assert_eq!(volume("Song.mp3"), None);
        assert_eq!(volume("data.001"), None);
        assert_eq!(volume("Setup.exe"), None);
        assert_eq!(volume("src-1.2.tar.gz"), Some(("src-1.2.tar.gz".into(), 0, 7)));
        assert_eq!(volume("Data.tgz"), Some(("data.tgz".into(), 0, 4)));
        assert_eq!(volume("log.txt.xz"), Some(("log.txt.xz".into(), 0, 7)));
    }

    #[test]
    fn reasons() {
        assert_eq!(why("error: data error in encrypted file. wrong password? : a.txt", false), "password");
        assert_eq!(why("open error: cannot open the file as [7z] archive", true), "parts");
        assert_eq!(why("open error: cannot open the file as [7z] archive", false), "notarchive");
        assert_eq!(why("errors:
unexpected end of archive", false), "parts");
    }

    #[test]
    fn progress() {
        assert_eq!(percent("  4% 3 - a.txt\u{8}\u{8}\u{8}  12% 9 - b.txt"), Some(12));
        assert_eq!(percent("nothing here"), None);
        assert_eq!(percent("100%"), Some(100));
    }
}
