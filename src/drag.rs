//! Dragging files out of Ferry, as if from Explorer: onto a folder, the
//! desktop or another program. Always a copy: the download stays in its place.

#[cfg(windows)]
use std::ffi::c_void;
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
    let win = |p: &str| PathBuf::from(p.replace('/', "\\"));
    if i.files.1 > 0 {
        let dir = win(&i.dir);
        let own = dir.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&i.name));
        if own && dir.is_dir() {
            return vec![dir];
        }
        return members.iter().filter(|m| allowed(m)).map(|m| win(&m.path)).filter(|p| p.is_file()).collect();
    }
    let path = win(&i.path);
    if i.torrent {
        // aria2 gives a torrent's first file: the first part under the
        // download folder is the torrent's folder (or its only file).
        let dir = win(&i.dir);
        if let Some(top) = path.strip_prefix(&dir).ok().and_then(|r| r.components().next()) {
            let top = dir.join(top);
            if top.exists() {
                return vec![top];
            }
        }
    }
    Some(path).filter(|p| p.is_file()).into_iter().collect()
}

/// Starts dragging `paths`. Returns when the drag ends.
#[cfg(windows)]
pub fn start(paths: &[PathBuf]) {
    use windows_sys::Win32::System::Ole::{OleInitialize, DROPEFFECT_COPY};
    use windows_sys::Win32::UI::Shell::SHDoDragDrop;
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
    }
    unsafe {
        // Let go already (a very quick flick): Windows would drop the files
        // right away on whatever is under the mouse. (1, 2: either button,
        // they may be swapped.)
        if GetAsyncKeyState(1) >= 0 && GetAsyncKeyState(2) >= 0 {
            eprintln!("drag: the button is up already: {paths:?}");
            return;
        }
        OleInitialize(std::ptr::null());
        with_data(paths, |obj| {
            let mut effect = 0;
            SHDoDragDrop(std::ptr::null_mut(), obj, std::ptr::null_mut(), DROPEFFECT_COPY, &mut effect);
        });
    }
}

#[cfg(not(windows))]
pub fn start(_: &[PathBuf]) {}

/// Explorer's own data object for `paths` (they may be in different folders).
#[cfg(windows)]
unsafe fn with_data(paths: &[PathBuf], f: impl FnOnce(*mut c_void)) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::core::GUID;
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists};
    const IID_IDATAOBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);
    const BHID_DATAOBJECT: GUID = GUID::from_u128(0xb8c0bd9f_ed24_455c_83e6_d5390c4fe8c4);
    /// Entry `n` of a COM object's vtable.
    unsafe fn method(obj: *mut c_void, n: usize) -> usize {
        *(*(obj as *const *const usize)).add(n)
    }
    unsafe fn release(obj: *mut c_void) {
        let f: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(method(obj, 2));
        f(obj);
    }
    let ids: Vec<_> = paths
        .iter()
        .map(|p| {
            let wide: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            ILCreateFromPathW(wide.as_ptr())
        })
        .filter(|p| !p.is_null())
        .collect();
    let list: Vec<*const _> = ids.iter().map(|p| *p as *const _).collect();
    let mut array = std::ptr::null_mut();
    if !list.is_empty() && SHCreateShellItemArrayFromIDLists(list.len() as u32, list.as_ptr(), &mut array) >= 0 && !array.is_null() {
        let array = array as *mut c_void;
        // IShellItemArray::BindToHandler.
        let bind: extern "system" fn(*mut c_void, *mut c_void, *const GUID, *const GUID, *mut *mut c_void) -> i32 = std::mem::transmute(method(array, 3));
        let mut obj: *mut c_void = std::ptr::null_mut();
        if bind(array, std::ptr::null_mut(), &BHID_DATAOBJECT, &IID_IDATAOBJECT, &mut obj) >= 0 && !obj.is_null() {
            f(obj);
            release(obj);
        }
        release(array);
    }
    ids.into_iter().for_each(|p| ILFree(p));
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(name: &str) -> Tmp {
            let d = std::env::temp_dir().join(format!("ferry-drag-{name}-{}", std::process::id()));
            for f in ["a.zip", "Show\\s1\\e1.mkv", "Show\\e2.mkv"] {
                let p = d.join(f);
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
        let mut s = t.item("Show", "Show\\s1\\e1.mkv");
        s.torrent = true;
        assert_eq!(paths(&s, &[]), [t.0.join("Show")]);
        let mut one = t.item("a.zip", "a.zip");
        one.torrent = true;
        assert_eq!(paths(&one, &[]), [t.0.join("a.zip")]);

        // Grouped files: the folder only when it's the torrent's own.
        let members = [t.item("e1.mkv", "Show\\s1\\e1.mkv"), t.item("e2.mkv", "Show\\e2.mkv")];
        let mut g = t.item("Show", "");
        g.files = (2, 2);
        assert_eq!(paths(&g, &members), [t.0.join("Show\\s1\\e1.mkv"), t.0.join("Show\\e2.mkv")]);
        g.dir = t.0.join("Show").to_string_lossy().to_string();
        assert_eq!(paths(&g, &members), [t.0.join("Show")]);
    }

    /// The paths another program gets when they're dropped on it (CF_HDROP).
    #[cfg(windows)]
    fn dropped(paths: &[PathBuf]) -> Vec<PathBuf> {
        use windows_sys::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL};
        use windows_sys::Win32::System::Ole::{OleInitialize, ReleaseStgMedium};
        use windows_sys::Win32::UI::Shell::DragQueryFileW;
        let mut out = vec![];
        unsafe {
            OleInitialize(std::ptr::null());
            with_data(paths, |obj| {
                let fmt = FORMATETC { cfFormat: 15, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT, lindex: -1, tymed: TYMED_HGLOBAL as u32 };
                let mut med: STGMEDIUM = std::mem::zeroed();
                let vtbl = *(obj as *const *const usize);
                let get: extern "system" fn(*mut std::ffi::c_void, *const FORMATETC, *mut STGMEDIUM) -> i32 = std::mem::transmute(*vtbl.add(3));
                assert!(get(obj, &fmt, &mut med) >= 0);
                let h = med.u.hGlobal;
                for n in 0..DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0) {
                    let mut buf = [0u16; 1024];
                    let len = DragQueryFileW(h, n, buf.as_mut_ptr(), 1024) as usize;
                    out.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
                }
                ReleaseStgMedium(&mut med);
            });
        }
        out.sort();
        out
    }

    #[cfg(windows)]
    #[test]
    fn others_get_every_path() {
        let t = Tmp::new("drop");
        // The temp folder may come as a short (8.3) path: compare the tails.
        let tail = |v: Vec<PathBuf>| v.iter().map(|p| p.to_string_lossy().rsplit_once("ferry-drag-").unwrap().1.split_once('\\').unwrap().1.to_string()).collect::<Vec<_>>();
        assert_eq!(tail(dropped(&[t.0.join("a.zip")])), ["a.zip"]);
        assert_eq!(tail(dropped(&[t.0.join("a.zip"), t.0.join("Show")])), ["Show", "a.zip"]);
        assert_eq!(tail(dropped(&[t.0.join("a.zip"), t.0.join("Show\\e2.mkv")])), ["Show\\e2.mkv", "a.zip"]);
    }
}
