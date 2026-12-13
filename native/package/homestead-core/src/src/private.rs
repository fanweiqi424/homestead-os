//! Bounded, link-resistant I/O in trusted directories. No user-selected roots.
use crate::{fail, Result};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::Path,
};

pub fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|v| format!("{v:02x}")).collect())
}

pub fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn limited(input: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return fail("input_limit");
    }
    Ok(bytes)
}

pub fn stdin(limit: u64) -> Result<Vec<u8>> {
    limited(io::stdin().lock(), limit)
}

pub fn directory(dir: &Path, uid: u32, private: bool) -> Result<()> {
    let m = fs::symlink_metadata(dir)?;
    let mask = if private { 0o077 } else { 0o022 };
    if !m.is_dir() || m.uid() != uid || m.mode() & mask != 0 {
        return fail("unsafe_directory");
    }
    Ok(())
}

pub fn mkdir(dir: &Path) -> Result<()> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {
            File::open(dir.parent().ok_or("invalid_path")?)?.sync_all()?;
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    directory(dir, unsafe { libc::geteuid() }, true)
}

pub fn regular(path: &Path, uid: u32, private: bool) -> Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    let mask = if private { 0o077 } else { 0o022 };
    if !m.is_file() || m.uid() != uid || m.nlink() != 1 || m.mode() & mask != 0 {
        return fail("unsafe_file");
    }
    Ok(f)
}

pub fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    limited(regular(path, unsafe { libc::geteuid() }, true)?, limit)
}

pub fn lock(path: &Path) -> Result<File> {
    flock(path, libc::LOCK_EX)
}

pub fn shared(path: &Path) -> Result<File> {
    flock(path, libc::LOCK_SH)
}

fn flock(path: &Path, mode: i32) -> Result<File> {
    let f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
        || m.nlink() != 1
    {
        return fail("unsafe_lock");
    }
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_NB | mode) } != 0 {
        return fail("busy");
    }
    Ok(f)
}

pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or("invalid_path")?;
    let tmp = parent.join(format!(".new-{}", random()?));
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| -> Result<()> {
        out.write_all(bytes)?;
        out.sync_all()?;
        fs::rename(&tmp, path)?;
        File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_files_and_exclusion() {
        let root = std::env::temp_dir().join(random().unwrap());
        mkdir(&root).unwrap();
        let path = root.join("test");
        let guard = lock(&path).unwrap();
        assert!(lock(&path).is_err());
        assert!(shared(&path).is_err());
        drop(guard);
        let readers = [shared(&path).unwrap(), shared(&path).unwrap()];
        assert!(lock(&path).is_err());
        drop(readers);
        atomic(&path, b"ok").unwrap();
        assert_eq!(read(&path, 2).unwrap(), b"ok");
        assert!(read(&path, 1).is_err());
        let link = root.join("other");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read(&link, 2).is_err());
        fs::remove_file(&link).unwrap();
        fs::hard_link(&path, &link).unwrap();
        assert!(read(&path, 2).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
