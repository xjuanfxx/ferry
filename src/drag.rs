//! Dragging files out of Ferry, as if from Explorer: onto a folder, the
//! desktop or another program. Always a copy: the download stays in its place.

use std::path::PathBuf;

use crate::aria2::Item;

/// Finished, and its archive not extracted (nor being extracted now).
pub fn allowed(i: &Item) -> bool {
    i.status == "complete" && !i.extract.starts_with("ok:") && !i.extract.starts_with("run:")
}

/// What to drag for a download: its file, or a torrent's own folder.
/// `members` are the files behind a grouped torrent row. Never the folder
/// downloads are saved in, only what belongs to this one.
pub fn paths(i: &Item, members: &[Item]) -> Vec<PathBuf> {
    if !allowed(i) {
        return vec![];
    }
    let native = |p: &str| PathBuf::from(crate::sys::native(p));
    if i.files.1 > 0 {
        let dir = native(&i.dir);
        let own = dir.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&i.name));
        if own && dir.is_dir() {
            return vec![dir];
        }
        return members.iter().filter(|m| allowed(m)).map(|m| native(&m.path)).filter(|p| p.is_file()).collect();
    }
    let path = native(&i.path);
    if i.torrent {
        // aria2 gives a torrent's first file: the first part under the
        // download folder is the torrent's folder (or its only file).
        let dir = native(&i.dir);
        if let Some(top) = path.strip_prefix(&dir).ok().and_then(|r| r.components().next()) {
            let top = dir.join(top);
            if top.exists() {
                return vec![top];
            }
        }
    }
    Some(path).filter(|p| p.is_file()).into_iter().collect()
}

pub use crate::sys::drag_files as start;

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(name: &str) -> Tmp {
            let d = std::env::temp_dir().join(format!("ferry-drag-{name}-{}", std::process::id()));
            for f in ["a.zip", "Show/s1/e1.mkv", "Show/e2.mkv"] {
                let p = d.join(crate::sys::native(f));
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, b"x").unwrap();
            }
            Tmp(d)
        }
        fn item(&self, name: &str, path: &str) -> Item {
            Item {
                name: name.into(),
                status: "complete".into(),
                path: self.0.join(path).to_string_lossy().replace('\\', "/"),
                dir: self.0.to_string_lossy().to_string(),
                ..Default::default()
            }
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_a_download_drags() {
        let t = Tmp::new("paths");
        let mut a = t.item("a.zip", "a.zip");
        assert_eq!(paths(&a, &[]), [t.0.join("a.zip")]);
        for (extract, n) in [("ok:C:\\x", 0), ("run:wait", 0), ("run:45", 0), ("err:password", 1)] {
            a.extract = extract.into();
            assert_eq!(paths(&a, &[]).len(), n, "{extract}");
        }
        a.extract.clear();
        a.status = "active".into();
        assert!(paths(&a, &[]).is_empty());
        assert!(paths(&t.item("gone.zip", "gone.zip"), &[]).is_empty());

        // A torrent: its folder, or its only file.
        let mut s = t.item("Show", "Show/s1/e1.mkv");
        s.torrent = true;
        assert_eq!(paths(&s, &[]), [t.0.join("Show")]);
        let mut one = t.item("a.zip", "a.zip");
        one.torrent = true;
        assert_eq!(paths(&one, &[]), [t.0.join("a.zip")]);

        // Grouped files: the folder only when it's the torrent's own.
        let members = [t.item("e1.mkv", "Show/s1/e1.mkv"), t.item("e2.mkv", "Show/e2.mkv")];
        let mut g = t.item("Show", "");
        g.files = (2, 2);
        assert_eq!(paths(&g, &members), [t.0.join(crate::sys::native("Show/s1/e1.mkv")), t.0.join(crate::sys::native("Show/e2.mkv"))]);
        g.dir = t.0.join("Show").to_string_lossy().to_string();
        assert_eq!(paths(&g, &members), [t.0.join("Show")]);
    }
}
