//! Windows' own cryptography: checksums (BCrypt) and secrets (DPAPI).

use crate::checksum::Alg;
use windows_sys::Win32::Security::Cryptography::*;

/// A checksum worked out in pieces.
pub struct Hasher {
    hash: BCRYPT_HASH_HANDLE,
    len: usize,
}

impl Hasher {
    pub fn new(alg: Alg) -> Option<Hasher> {
        let handle = match alg {
            Alg::Md5 => BCRYPT_MD5_ALG_HANDLE,
            Alg::Sha1 => BCRYPT_SHA1_ALG_HANDLE,
            Alg::Sha256 => BCRYPT_SHA256_ALG_HANDLE,
        };
        let mut hash: BCRYPT_HASH_HANDLE = std::ptr::null_mut();
        let st = unsafe { BCryptCreateHash(handle, &mut hash, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) };
        (st == 0).then(|| Hasher { hash, len: alg.len() })
    }

    pub fn update(&mut self, data: &[u8]) -> bool {
        unsafe { BCryptHashData(self.hash, data.as_ptr(), data.len() as u32, 0) == 0 }
    }

    pub fn finish(self) -> Option<Vec<u8>> {
        let mut out = vec![0u8; self.len];
        let st = unsafe { BCryptFinishHash(self.hash, out.as_mut_ptr(), out.len() as u32, 0) };
        (st == 0).then_some(out)
    }
}

impl Drop for Hasher {
    fn drop(&mut self) {
        unsafe { BCryptDestroyHash(self.hash) };
    }
}

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 }
}

unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
    windows_sys::Win32::Foundation::LocalFree(out.pbData as _);
    v
}

/// Encrypts a secret for the current Windows user (DPAPI).
pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = blob(&[]);
    unsafe {
        let ok = CryptProtectData(&blob(data), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out);
        (ok != 0).then(|| take(out))
    }
}

/// The other way round; None if it can't be read (other user or PC).
pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = blob(&[]);
    unsafe {
        let ok = CryptUnprotectData(&blob(data), std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out);
        (ok != 0).then(|| take(out))
    }
}
