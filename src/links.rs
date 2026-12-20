//! The links in a text file (New download → Import list…): one per line, or
//! anywhere in the text (a CSV, a JSON, notes, aria2's own input files).

/// Bigger than any list of links: something else was picked.
const MAX: u64 = 8 << 20;

const SCHEMES: [&str; 5] = ["http://", "https://", "ftp://", "sftp://", "magnet:?"];

/// The links in the file, in order and without repeats.
pub fn from_file(path: &std::path::Path) -> Result<Vec<String>, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MAX {
        return Err(crate::tr("That file is too big to be a list of links", "Ese archivo es demasiado grande para ser una lista de enlaces"));
    }
    Ok(find(&decode(&std::fs::read(path).map_err(|e| e.to_string())?)))
}

/// UTF-8, or UTF-16 as Windows' Notepad may save it.
fn decode(b: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>());
    match b {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => String::from_utf8_lossy(b).into_owned(),
    }
}

/// Where the first link of `s` starts.
fn start(s: &str) -> Option<usize> {
    let low = s.to_ascii_lowercase();
    SCHEMES.iter().filter_map(|p| low.find(p)).min()
}

pub fn find(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut seen = std::collections::HashSet::new();
    for line in text.lines() {
        let mut here: Vec<&str> = vec![];
        for mut t in line.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`' | '|')) {
            let Some(i) = start(t) else { continue };
            t = &t[i..];
            // "a,b" in a CSV are two links; a link inside another one's
            // address ("…?url=https://…") stays in it.
            loop {
                let next = t.char_indices().filter(|(_, c)| matches!(c, ',' | ';')).find(|(n, _)| start(&t[n + 1..]) == Some(0)).map(|(n, _)| n);
                let one = next.map_or(t, |n| &t[..n]).trim_end_matches([',', ';', ')', ']', '}', '\\']);
                // Not just the scheme.
                if SCHEMES.iter().all(|p| one.len() > p.len() || !one.eq_ignore_ascii_case(p)) {
                    here.push(one);
                }
                match next {
                    Some(n) => t = &t[n + 1..],
                    None => break,
                }
            }
        }
        // aria2's input files put the mirrors of one file on its line,
        // between tabs: the first is enough.
        let name = |u: &str| u.split(['?', '#']).next().unwrap_or(u).rsplit('/').next().unwrap_or("").to_string();
        if line.contains('\t') && here.len() > 1 && !name(here[0]).is_empty() && here.iter().all(|u| name(u) == name(here[0])) {
            here.truncate(1);
        }
        out.extend(here.into_iter().filter(|u| seen.insert(u.to_string())).map(str::to_string));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_in_a_file() {
        assert_eq!(find("https://a.com/1.zip\r\n\r\n# notes\r\nHTTP://a.com/2.zip\nhttps://a.com/1.zip"), ["https://a.com/1.zip", "HTTP://a.com/2.zip"]);
        assert_eq!(find("name,https://a.com/a,b.zip,12\nx;https://a.com/c;https://a.com/d"), ["https://a.com/a,b.zip,12", "https://a.com/c", "https://a.com/d"]);
        assert_eq!(find(r#"[{"url": "https://a.com/x?u=https://b.com/y"}, "ftp://c.com/z"],"#), ["https://a.com/x?u=https://b.com/y", "ftp://c.com/z"]);
        assert_eq!(find("magnet:?xt=urn:btih:abc&tr=http://t.com/ann&dn=A"), ["magnet:?xt=urn:btih:abc&tr=http://t.com/ann&dn=A"]);
        assert_eq!(find("https://m1.com/f.iso\thttps://m2.com/f.iso\n  out=f.iso\n  dir=C:/x"), ["https://m1.com/f.iso"]);
        assert_eq!(find("https://a.com/1\thttps://a.com/2"), ["https://a.com/1", "https://a.com/2"]);
        assert!(find("nothing here: https:// or a.com").is_empty());
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain("https://a.com/ñ".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(find(&decode(&wide)), ["https://a.com/ñ"]);
        assert_eq!(find(&decode(b"\xef\xbb\xbfhttps://a.com/1")), ["https://a.com/1"]);
    }
}
