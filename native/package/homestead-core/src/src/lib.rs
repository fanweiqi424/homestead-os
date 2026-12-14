//! Shared Linux primitives. Only the owner-facing broker dispatches Pilot operations.
pub mod audit;
pub mod authority;
pub mod content;
pub mod crypto;
pub mod private;
pub mod resources;
pub mod sandbox;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub fn fail<T>(code: &'static str) -> Result<T> {
    Err(code.into())
}

pub fn owner() -> Result<()> {
    if unsafe { libc::getuid() == 0 && libc::geteuid() == 0 } {
        Ok(())
    } else {
        fail("owner_required")
    }
}

pub fn code(error: &dyn std::error::Error) -> String {
    let text = error.to_string();
    if !text.is_empty()
        && text.len() <= 64
        && text.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
    {
        text
    } else {
        "invalid_or_unavailable".to_string()
    }
}
