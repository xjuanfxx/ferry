//! .torrent files: just enough bencode to get the info hash, the name and the
//! trackers, so a torrent can be offered to the debrid services as a magnet
//! (they only take magnets or their own upload) before it goes peer to peer.

/// What Ferry needs from a .torrent file.
pub struct Torrent {
    pub name: String,
    pub magnet: String,
    /// The files inside (path inside the torrent, size), in aria2's order
    /// (its file index is position + 1).
    pub files: Vec<(String, u64)>,
}

/// Files picked before adding a .torrent: (1-based indexes, their file
/// names in lowercase), by the .torrent's path. Used once when it is added.
static PICKED: std::sync::Mutex<Vec<(String, Vec<usize>, Vec<String>)>> = std::sync::Mutex::new(Vec::new());

fn key(path: &std::path::Path) -> String {
    path.to_string_lossy().to_lowercase()
}

pub fn set_selection(path: &std::path::Path, idx: Vec<usize>, names: Vec<String>) {
    if let Ok(mut p) = PICKED.lock() {
        let k = key(path);
        p.retain(|(x, _, _)| *x != k);
        p.push((k, idx, names.into_iter().map(|n| n.to_lowercase()).collect()));
    }
}

/// The picked files for this .torrent, once.
pub fn take_selection(path: &std::path::Path) -> Option<(Vec<usize>, Vec<String>)> {
    let mut p = PICKED.lock().ok()?;
    let k = key(path);
    let i = p.iter().position(|(x, _, _)| *x == k)?;
    let (_, idx, names) = p.remove(i);
    Some((idx, names))
}

/// The files listed in the info dictionary that starts at `is`.
fn files_of(data: &[u8], is: usize, name: &str) -> Vec<(String, u64)> {
    let Some(info) = dict(data, is) else { return vec![] };
    let int_at = |v: usize| -> Option<u64> {
        let end = v + data.get(v..)?.iter().position(|&c| c == b'e')?;
        std::str::from_utf8(data.get(v + 1..end)?).ok()?.parse().ok()
    };
    if let Some(&(_, fv, fe)) = info.iter().find(|(k, _, _)| *k == b"files") {
        let mut out = vec![];
        let mut j = fv + 1;
        while j < fe - 1 {
            let Some(end) = skip(data, j) else { break };
            if let Some(f) = dict(data, j) {
                let len = f.iter().find(|(k, _, _)| *k == b"length").and_then(|&(_, v, _)| int_at(v)).unwrap_or(0);
                let mut parts = vec![];
                if let Some(&(_, pv, pe)) = f.iter().find(|(k, _, _)| *k == b"path") {
                    let mut t = pv + 1;
                    while t < pe - 1 {
                        let Some((s, next)) = bytes(data, t) else { break };
                        parts.push(String::from_utf8_lossy(s).to_string());
                        t = next;
                    }
                }
                out.push((parts.join("\\"), len));
            }
            j = end;
        }
        out
    } else {
        let len = info.iter().find(|(k, _, _)| *k == b"length").and_then(|&(_, v, _)| int_at(v)).unwrap_or(0);
        vec![(name.to_string(), len)]
    }
}

/// Skips one bencoded value starting at `i`; returns the index after it.
fn skip(b: &[u8], i: usize) -> Option<usize> {
    match *b.get(i)? {
        b'i' => Some(i + b[i..].iter().position(|&c| c == b'e')? + 1),
        b'l' | b'd' => {
            let mut j = i + 1;
            while *b.get(j)? != b'e' {
                j = skip(b, j)?;
            }
            Some(j + 1)
        }
        b'0'..=b'9' => {
            let colon = i + b[i..].iter().position(|&c| c == b':')?;
            let len: usize = std::str::from_utf8(&b[i..colon]).ok()?.parse().ok()?;
            let end = colon + 1 + len;
            (end <= b.len()).then_some(end)
        }
        _ => None,
    }
}

/// A byte string at `i`: (contents, index after it).
fn bytes(b: &[u8], i: usize) -> Option<(&[u8], usize)> {
    let colon = i + b.get(i..)?.iter().position(|&c| c == b':')?;
    let len: usize = std::str::from_utf8(&b[i..colon]).ok()?.parse().ok()?;
    let start = colon + 1;
    b.get(start..start + len).map(|s| (s, start + len))
}

/// The (key, value start, value end) entries of the dictionary at `i`.
fn dict(b: &[u8], i: usize) -> Option<Vec<(&[u8], usize, usize)>> {
    if *b.get(i)? != b'd' {
        return None;
    }
    let mut out = vec![];
    let mut j = i + 1;
    while *b.get(j)? != b'e' {
        let (k, v) = bytes(b, j)?;
        let end = skip(b, v)?;
        out.push((k, v, end));
        j = end;
    }
    Some(out)
}

fn enc(s: &str) -> String {
    crate::net::enc(s)
}

pub fn parse(data: &[u8]) -> Option<Torrent> {
    let top = dict(data, 0)?;
    let (_, is, ie) = *top.iter().find(|(k, _, _)| *k == b"info")?;
    let info = &data[is..ie];
    let hash = sha1_hex(info)?;
    let name = dict(data, is)?
        .iter()
        .find(|(k, _, _)| *k == b"name")
        .and_then(|&(_, v, _)| bytes(data, v))
        .map(|(s, _)| String::from_utf8_lossy(s).to_string())
        .unwrap_or_default();
    let mut trackers: Vec<String> = vec![];
    for (k, v, e) in &top {
        if *k == b"announce" {
            if let Some((s, _)) = bytes(data, *v) {
                trackers.push(String::from_utf8_lossy(s).to_string());
            }
        } else if *k == b"announce-list" {
            // list of lists of strings
            let mut j = v + 1;
            while j < *e - 1 {
                let end = skip(data, j)?;
                let mut t = j + 1;
                while t < end - 1 {
                    let (s, next) = bytes(data, t)?;
                    trackers.push(String::from_utf8_lossy(s).to_string());
                    t = next;
                }
                j = end;
            }
        }
    }
    trackers.dedup();
    let mut magnet = format!("magnet:?xt=urn:btih:{hash}");
    if !name.is_empty() {
        magnet.push_str(&format!("&dn={}", enc(&name)));
    }
    for t in trackers.iter().take(20) {
        magnet.push_str(&format!("&tr={}", enc(t)));
    }
    let files = files_of(data, is, &name);
    Some(Torrent { name, magnet, files })
}

#[cfg(windows)]
fn sha1_hex(data: &[u8]) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA1_ALG_HANDLE};
    let mut out = [0u8; 20];
    let st = unsafe { BCryptHash(BCRYPT_SHA1_ALG_HANDLE, std::ptr::null(), 0, data.as_ptr(), data.len() as u32, out.as_mut_ptr(), 20) };
    (st == 0).then(|| out.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(not(windows))]
fn sha1_hex(_: &[u8]) -> Option<String> {
    None
}

/// Is this argument / link a .torrent file on disk?
pub fn is_file(s: &str) -> bool {
    let p = s.strip_prefix("file:///").unwrap_or(s);
    !p.contains("://") && p.to_ascii_lowercase().ends_with(".torrent")
}

/// "file:///C:/x.torrent" or "C:\x.torrent" -> a path.
pub fn path_of(s: &str) -> std::path::PathBuf {
    let p = s.strip_prefix("file:///").map(|p| p.replace("%20", " ")).unwrap_or_else(|| s.to_string());
    std::path::PathBuf::from(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_torrent() {
        // d8:announce9:udp://t/a4:infod6:lengthi5e4:name5:a.txt12:piece lengthi16384e6:pieces0:ee
        let t = b"d8:announce9:udp://t/a4:infod6:lengthi5e4:name5:a.txt12:piece lengthi16384e6:pieces0:ee";
        let r = parse(t).unwrap();
        assert_eq!(r.name, "a.txt");
        // sha1 of the info dictionary
        let info = b"d6:lengthi5e4:name5:a.txt12:piece lengthi16384e6:pieces0:e";
        assert_eq!(r.magnet, format!("magnet:?xt=urn:btih:{}&dn=a.txt&tr=udp%3A%2F%2Ft%2Fa", sha1_hex(info).unwrap()));
        assert_eq!(r.files, vec![("a.txt".to_string(), 5)]);
        let multi = b"d4:infod5:filesld6:lengthi3e4:pathl3:sub5:a.srteed6:lengthi7e4:pathl5:b.mp4eee4:name1:x12:piece lengthi16384e6:pieces0:ee";
        let m = parse(multi).unwrap();
        assert_eq!(m.files, vec![("sub\\a.srt".to_string(), 3), ("b.mp4".to_string(), 7)]);
        assert!(is_file(r"C:\x\My.Torrent"));
        assert!(!is_file("https://x/y.torrent"));
    }
}
