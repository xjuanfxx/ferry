//! SHA-256 of a downloaded file, read in pieces so a big file never sits in
//! memory (row menu → Check SHA-256).
use std::io::Read;
use std::path::Path;

/// The file's SHA-256 in lowercase hex. `progress` gets the fraction read
/// (0.0–1.0) now and then; returning false stops early (None).
#[cfg(windows)]
pub fn sha256_file(path: &Path, mut progress: impl FnMut(f32) -> bool) -> Result<String, String> {
    use windows_sys::Win32::Security::Cryptography::{
        BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData, BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE,
    };
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let total = f.metadata().map(|m| m.len()).unwrap_or(0).max(1);
    let mut h: BCRYPT_HASH_HANDLE = std::ptr::null_mut();
    if unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) } != 0 {
        return Err("SHA-256 is not available".into());
    }
    struct Guard(BCRYPT_HASH_HANDLE);
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe { BCryptDestroyHash(self.0) };
        }
    }
    let _g = Guard(h);
    let mut buf = vec![0u8; 1 << 20];
    let mut read: u64 = 0;
    let mut tick = std::time::Instant::now();
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if unsafe { BCryptHashData(h, buf.as_ptr(), n as u32, 0) } != 0 {
            return Err("SHA-256 failed".into());
        }
        read += n as u64;
        if tick.elapsed().as_millis() >= 150 {
            tick = std::time::Instant::now();
            if !progress(read as f32 / total as f32) {
                return Err(String::new());
            }
        }
    }
    let mut out = [0u8; 32];
    if unsafe { BCryptFinishHash(h, out.as_mut_ptr(), 32, 0) } != 0 {
        return Err("SHA-256 failed".into());
    }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(not(windows))]
pub fn sha256_file(_: &Path, _: impl FnMut(f32) -> bool) -> Result<String, String> {
    Err("not supported".into())
}

/// A pasted hash, cleaned up: hex digits only, lowercase ("SHA256: AB CD…" works).
pub fn clean(s: &str) -> String {
    let s = s.trim();
    let s = s.rsplit(':').next().unwrap_or(s);
    s.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_hash() {
        let p = std::env::temp_dir().join("ferry-sha-test.txt");
        std::fs::write(&p, b"abc").unwrap();
        let h = sha256_file(&p, |_| true).unwrap();
        let _ = std::fs::remove_file(&p);
        assert_eq!(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(clean("SHA256: BA78 16bf"), "ba7816bf");
    }
}
