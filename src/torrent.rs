//! .torrent files: just enough bencode to get the info hash, the name and the
//! trackers, so a torrent can be offered to the debrid services as a magnet
//! (they only take magnets or their own upload) before it goes peer to peer.

/// What Ferry needs from a .torrent file.
pub struct Torrent {
    pub name: String,
    pub magnet: String,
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
    Some(Torrent { name, magnet })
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
        assert!(is_file(r"C:\x\My.Torrent"));
        assert!(!is_file("https://x/y.torrent"));
    }
}
