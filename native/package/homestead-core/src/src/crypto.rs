//! Thin OpenSSL 3 EVP bindings. Verify exact manifest bytes before parsing.
//! Signing is never performed by the installed runtime.
use crate::{fail, Result};
use libc::{c_int, c_uint, c_void};
use std::{
    io::{Read, Write},
    ptr,
};

#[link(name = "crypto")]
extern "C" {
    fn EVP_MD_CTX_new() -> *mut c_void;
    fn EVP_MD_CTX_free(ctx: *mut c_void);
    fn EVP_sha256() -> *const c_void;
    fn EVP_DigestInit_ex(ctx: *mut c_void, md: *const c_void, engine: *mut c_void) -> c_int;
    fn EVP_DigestUpdate(ctx: *mut c_void, data: *const c_void, n: usize) -> c_int;
    fn EVP_DigestFinal_ex(ctx: *mut c_void, out: *mut u8, n: *mut c_uint) -> c_int;
    fn EVP_PKEY_new_raw_public_key_ex(
        ctx: *mut c_void,
        kind: *const libc::c_char,
        props: *const libc::c_char,
        bytes: *const u8,
        len: usize,
    ) -> *mut c_void;
    fn EVP_PKEY_free(key: *mut c_void);
    fn EVP_DigestVerifyInit(
        ctx: *mut c_void,
        pctx: *mut *mut c_void,
        md: *const c_void,
        engine: *mut c_void,
        key: *mut c_void,
    ) -> c_int;
    fn EVP_DigestVerify(
        ctx: *mut c_void,
        sig: *const u8,
        sig_len: usize,
        msg: *const u8,
        len: usize,
    ) -> c_int;
}

struct Digest(*mut c_void);
impl Digest {
    fn new() -> Result<Self> {
        let ctx = unsafe { EVP_MD_CTX_new() };
        if ctx.is_null() {
            return fail("digest_init");
        }
        Ok(Self(ctx))
    }
}
impl Drop for Digest {
    fn drop(&mut self) {
        unsafe { EVP_MD_CTX_free(self.0) }
    }
}

pub fn verify(key: &[u8], signature: &[u8], data: &[u8]) -> Result<()> {
    if key.len() != 32 || signature.len() != 64 {
        return fail("invalid_signature");
    }
    let ctx = Digest::new()?;
    // SAFETY: EVP copies the 32-byte key. The context and slices remain alive
    // until the one-shot call completes, and both opaque allocations are freed.
    unsafe {
        let pkey = EVP_PKEY_new_raw_public_key_ex(
            ptr::null_mut(),
            c"ED25519".as_ptr(),
            ptr::null(),
            key.as_ptr(),
            key.len(),
        );
        if pkey.is_null() {
            return fail("invalid_public_key");
        }
        let ok = EVP_DigestVerifyInit(ctx.0, ptr::null_mut(), ptr::null(), ptr::null_mut(), pkey)
            == 1
            && EVP_DigestVerify(
                ctx.0,
                signature.as_ptr(),
                signature.len(),
                data.as_ptr(),
                data.len(),
            ) == 1;
        EVP_PKEY_free(pkey);
        if !ok {
            return fail("invalid_signature");
        }
    }
    Ok(())
}

pub fn hash_copy(mut input: impl Read, mut output: impl Write) -> Result<(String, u64)> {
    let ctx = Digest::new()?;
    let mut digest = [0u8; 32];
    let mut len = 0;
    let mut total = 0u64;
    let mut buf = vec![0; 128 * 1024];
    // EVP_sha256 produces exactly 32 bytes. Each read supplies a live slice.
    unsafe {
        if EVP_DigestInit_ex(ctx.0, EVP_sha256(), ptr::null_mut()) != 1 {
            return fail("hash_init");
        }
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if EVP_DigestUpdate(ctx.0, buf.as_ptr().cast(), n) != 1 {
                return fail("hash_update");
            }
            output.write_all(&buf[..n])?;
            total += n as u64;
        }
        if EVP_DigestFinal_ex(ctx.0, digest.as_mut_ptr(), &mut len) != 1 || len != 32 {
            return fail("hash_final");
        }
    }
    Ok((digest.iter().map(|v| format!("{v:02x}")).collect(), total))
}

pub fn hash(data: &[u8]) -> Result<String> {
    Ok(hash_copy(data, std::io::sink())?.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            hash(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
    #[test]
    fn invalid_signatures() {
        assert!(verify(&[0; 32], &[0; 64], b"").is_err());
        assert!(verify(&[0; 31], &[0; 64], b"signature").is_err());
    }
}
