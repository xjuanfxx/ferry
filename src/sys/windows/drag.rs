//! Dragging files out of Ferry with Explorer's own data object (see drag.rs).

use std::ffi::c_void;
use std::path::PathBuf;

/// Starts dragging `paths`. Returns when the drag ends.
pub fn drag_files(paths: &[PathBuf]) {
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

/// Explorer's own data object for `paths` (they may be in different folders).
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

    /// The paths another program gets when they're dropped on it (CF_HDROP).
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

    #[test]
    fn others_get_every_path() {
        let dir = std::env::temp_dir().join(format!("ferry-drag-drop-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Show")).unwrap();
        for f in ["a.zip", "Show\\e2.mkv"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        // The temp folder may come as a short (8.3) path: compare the tails.
        let tail = |v: Vec<PathBuf>| v.iter().map(|p| p.to_string_lossy().rsplit_once("ferry-drag-").unwrap().1.split_once('\\').unwrap().1.to_string()).collect::<Vec<_>>();
        assert_eq!(tail(dropped(&[dir.join("a.zip")])), ["a.zip"]);
        assert_eq!(tail(dropped(&[dir.join("a.zip"), dir.join("Show")])), ["Show", "a.zip"]);
        assert_eq!(tail(dropped(&[dir.join("a.zip"), dir.join("Show\\e2.mkv")])), ["Show\\e2.mkv", "a.zip"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
