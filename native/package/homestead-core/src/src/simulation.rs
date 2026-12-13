//! Included only by tests and the disposable acceptance binary. The random
//! Ed25519 key lives in an OpenSSL allocation for the lifetime of the emulator.
use libc::{c_int, c_void};
use std::ptr;
#[link(name = "crypto")]
extern "C" {
    fn EVP_PKEY_Q_keygen(
        ctx: *mut c_void,
        props: *const libc::c_char,
        kind: *const libc::c_char,
        ...
    ) -> *mut c_void;
    fn EVP_PKEY_get_raw_public_key(pkey: *mut c_void, pk: *mut u8, len: *mut usize) -> c_int;
    fn EVP_PKEY_free(pkey: *mut c_void);
    fn EVP_MD_CTX_new() -> *mut c_void;
    fn EVP_MD_CTX_free(ctx: *mut c_void);
    fn EVP_DigestSignInit(
        ctx: *mut c_void,
        pctx: *mut *mut c_void,
        md: *const c_void,
        engine: *mut c_void,
        key: *mut c_void,
    ) -> c_int;
    fn EVP_DigestSign(
        ctx: *mut c_void,
        sig: *mut u8,
        len: *mut usize,
        data: *const u8,
        size: usize,
    ) -> c_int;
}
pub struct Key(*mut c_void);
// The only owner moves between threads. It is never shared or exposed.
unsafe impl Send for Key {}
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { EVP_PKEY_free(self.0) }
    }
}
impl Key {
    pub fn new() -> Result<Self, &'static str> {
        let raw = unsafe { EVP_PKEY_Q_keygen(ptr::null_mut(), ptr::null(), c"ED25519".as_ptr()) };
        if raw.is_null() {
            return Err("sim_key");
        }
        Ok(Self(raw))
    }
    pub fn public(&self) -> Result<[u8; 32], &'static str> {
        let mut pk = [0u8; 32];
        let mut len = pk.len();
        if unsafe { EVP_PKEY_get_raw_public_key(self.0, pk.as_mut_ptr(), &mut len) } != 1
            || len != pk.len()
        {
            return Err("sim_public");
        }
        Ok(pk)
    }
    pub fn sign(&self, data: &[u8]) -> Result<[u8; 64], &'static str> {
        let mut sig = [0u8; 64];
        let mut len = sig.len();
        let ok = unsafe {
            let ctx = EVP_MD_CTX_new();
            if ctx.is_null() {
                return Err("sim_context");
            }
            let ok = EVP_DigestSignInit(ctx, ptr::null_mut(), ptr::null(), ptr::null_mut(), self.0)
                == 1
                && EVP_DigestSign(ctx, sig.as_mut_ptr(), &mut len, data.as_ptr(), data.len()) == 1;
            EVP_MD_CTX_free(ctx);
            ok
        };
        if !ok || len != sig.len() {
            return Err("sim_sign");
        }
        Ok(sig)
    }
}
