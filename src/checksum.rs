//! Checksums of a downloaded file (row menu → Check checksum), read in
//! pieces so a big file never sits in memory. SHA-256, SHA-1 or MD5: which
//! one follows from the length of the hash the user pastes.
use std::io::Read;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Alg {
    Md5,
    Sha1,
    Sha256,
}

impl Alg {
    /// From a cleaned-up hash: 32 hex digits MD5, 40 SHA-1, 64 SHA-256.
    pub fn from_len(n: usize) -> Option<Alg> {
        match n {
            32 => Some(Alg::Md5),
            40 => Some(Alg::Sha1),
            64 => Some(Alg::Sha256),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Alg::Md5 => "MD5",
            Alg::Sha1 => "SHA-1",
            Alg::Sha256 => "SHA-256",
        }
    }

    /// aria2's name for its --checksum option.
    pub fn aria2(self) -> &'static str {
        match self {
            Alg::Md5 => "md5",
            Alg::Sha1 => "sha-1",
            Alg::Sha256 => "sha-256",
        }
    }

    fn len(self) -> usize {
        match self {
            Alg::Md5 => 16,
            Alg::Sha1 => 20,
            Alg::Sha256 => 32,
        }
    }
}

/// aria2's checksum option for a pasted hash ("sha-256=…"), if it is one.
pub fn aria2_option(pasted: &str) -> Option<String> {
    let h = clean(pasted);
    Alg::from_len(h.len()).map(|a| format!("{}={h}", a.aria2()))
}

/// The file's checksum in lowercase hex. `progress` gets the fraction read
/// (0.0–1.0) now and then; returning false stops early (Err with no text).
#[cfg(windows)]
pub fn hash_file(path: &Path, alg: Alg, mut progress: impl FnMut(f32) -> bool) -> Result<String, String> {
    use windows_sys::Win32::Security::Cryptography::{
        BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData, BCRYPT_HASH_HANDLE, BCRYPT_MD5_ALG_HANDLE,
        BCRYPT_SHA1_ALG_HANDLE, BCRYPT_SHA256_ALG_HANDLE,
    };
    let handle = match alg {
        Alg::Md5 => BCRYPT_MD5_ALG_HANDLE,
        Alg::Sha1 => BCRYPT_SHA1_ALG_HANDLE,
        Alg::Sha256 => BCRYPT_SHA256_ALG_HANDLE,
    };
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let total = f.metadata().map(|m| m.len()).unwrap_or(0).max(1);
    let mut h: BCRYPT_HASH_HANDLE = std::ptr::null_mut();
    if unsafe { BCryptCreateHash(handle, &mut h, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) } != 0 {
        return Err(format!("{} is not available", alg.label()));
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
            return Err(format!("{} failed", alg.label()));
        }
        read += n as u64;
        if tick.elapsed().as_millis() >= 150 {
            tick = std::time::Instant::now();
            if !progress(read as f32 / total as f32) {
                return Err(String::new());
            }
        }
    }
    let mut out = vec![0u8; alg.len()];
    if unsafe { BCryptFinishHash(h, out.as_mut_ptr(), out.len() as u32, 0) } != 0 {
        return Err(format!("{} failed", alg.label()));
    }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(not(windows))]
pub fn hash_file(_: &Path, _: Alg, _: impl FnMut(f32) -> bool) -> Result<String, String> {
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
        let h = hash_file(&p, Alg::Sha256, |_| true).unwrap();
        let m = hash_file(&p, Alg::Md5, |_| true).unwrap();
        let s1 = hash_file(&p, Alg::Sha1, |_| true).unwrap();
        let _ = std::fs::remove_file(&p);
        assert_eq!(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(m, "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(s1, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(aria2_option("MD5: 900150983CD24FB0D6963F7D28E17F72").as_deref(), Some("md5=900150983cd24fb0d6963f7d28e17f72"));
        assert_eq!(aria2_option("abc"), None);
        assert_eq!(clean("SHA256: BA78 16bf"), "ba7816bf");
    }
}
