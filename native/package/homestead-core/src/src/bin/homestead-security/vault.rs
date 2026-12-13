//! Only newly created regular files under the private store are formatted.
//! No CLI accepts a physical device, mount target or mapper pathname.
use super::{command, quota, ROOT, WORK};
use homestead_core::{crypto, fail, private, Result};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::{chown, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const CRYPT: &str = "/usr/sbin/cryptsetup";
const DEVICE: &str = "/dev/mapper/hs-workspace";
const NAME: &str = "hs-workspace";
const MIB: u64 = 1024 * 1024;

struct Secret {
    bytes: Box<[u8; 1025]>,
    len: usize,
}

impl Secret {
    fn receive() -> Result<Self> {
        let mut key = Self {
            bytes: Box::new([0; 1025]),
            len: 0,
        };
        if unsafe { libc::isatty(0) } != 0
            || unsafe { libc::mlock(key.bytes.as_ptr().cast(), key.bytes.len()) } != 0
        {
            return fail("protected_input_required");
        }
        while key.len < key.bytes.len() {
            let n = unsafe {
                libc::read(
                    0,
                    key.bytes[key.len..].as_mut_ptr().cast(),
                    key.bytes.len() - key.len,
                )
            };
            if n < 0 {
                return fail("protected_input");
            }
            if n == 0 {
                break;
            }
            key.len += n as usize;
        }
        if !(16..=1024).contains(&key.len) {
            return fail("key_length");
        }
        Ok(key)
    }
    fn data(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        for b in self.bytes.iter_mut() {
            unsafe { std::ptr::write_volatile(b, 0) }
        }
        unsafe {
            libc::munlock(self.bytes.as_ptr().cast(), self.bytes.len());
        }
    }
}

fn home() -> PathBuf {
    Path::new(ROOT).join("volume.luks")
}
fn path(p: &Path) -> Result<&str> {
    p.to_str().ok_or_else(|| "invalid_path".into())
}

fn new_file(p: &Path, size: u64) -> Result<File> {
    use std::os::fd::AsRawFd;
    let parent = File::open(ROOT)?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if size > 2048 * MIB
        || unsafe { libc::fstatvfs(parent.as_raw_fd(), &mut st) } != 0
        || st.f_bavail.saturating_mul(st.f_frsize) < size + 512 * MIB
    {
        return fail("workspace_space");
    }
    let f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p)?;
    if unsafe { libc::posix_fallocate(f.as_raw_fd(), 0, size as i64) } != 0 {
        fs::remove_file(p)?;
        return fail("workspace_allocate");
    }
    Ok(f)
}

fn metadata(p: &Path) -> Result<()> {
    let m = private::regular(p, 0, true)?.metadata()?;
    if !(160 * MIB..=2048 * MIB).contains(&m.len()) {
        return fail("volume_size");
    }
    let data = command(CRYPT, &["luksDump", "--dump-json-metadata", path(p)?], None)
        .map_err(|_| "luks_metadata")?;
    let v: Value = serde_json::from_slice(&data)?;
    let slots = v["keyslots"].as_object().ok_or("luks_slots")?;
    if slots.is_empty()
        || slots
            .values()
            .any(|s| s["type"] != "luks2" || s["kdf"]["type"] != "argon2id" || s["key_size"] != 64)
        || v["segments"].as_object().map(|v| v.len()) != Some(1)
        || v["segments"]["0"]["encryption"] != "aes-xts-plain64"
        || v["segments"]["0"]["type"] != "crypt"
    {
        return fail("luks_policy");
    }
    Ok(())
}

fn unmounted() -> Result<()> {
    let base = Path::new(WORK);
    private::directory(base, 0, false)?;
    if fs::symlink_metadata(DEVICE).is_ok()
        || fs::metadata(base)?.dev() != fs::metadata("/srv")?.dev()
    {
        return fail("workspace_busy");
    }
    for item in fs::read_dir(base)? {
        let item = item?;
        if !["human", ".pilot", "exchange", ".control"]
            .contains(&item.file_name().to_str().unwrap_or_default())
            || !item.file_type()?.is_dir()
            || fs::read_dir(item.path())?.next().is_some()
        {
            return fail("existing_workspace");
        }
    }
    Ok(())
}

pub(super) fn id(flag: &str, who: &str) -> Result<u32> {
    let raw = command("/usr/bin/id", &[flag, who], None)?;
    let n = std::str::from_utf8(&raw)?.trim().parse::<u32>()?;
    if n == 0 {
        return fail("invalid_account");
    }
    Ok(n)
}

fn mount(p: &Path, key: &Secret, init: Option<&quota::Allocation>) -> Result<()> {
    unmounted()?;
    metadata(p)?;
    command(
        CRYPT,
        &["open", "--type", "luks2", "--key-file", "-", path(p)?, NAME],
        Some(key.data()),
    )
    .map_err(|_| "unlock_failed")?;
    let mut attached = false;
    let result = (|| -> Result<()> {
        if !fs::metadata(DEVICE)?.file_type().is_block_device() {
            return fail("mapper_missing");
        }
        if init.is_some() {
            // Only reached immediately after formatting a new exclusive file
            // and successfully creating a mapping that did not previously exist.
            command(
                "/usr/sbin/mke2fs",
                &[
                    "-q",
                    "-t",
                    "ext4",
                    "-O",
                    "project,quota",
                    "-E",
                    "quotatype=usrquota:prjquota",
                    "-m",
                    "0",
                    DEVICE,
                ],
                None,
            )
            .map_err(|_| "workspace_filesystem")?;
        }
        command(
            "/usr/bin/mount",
            &[
                "-t",
                "ext4",
                "-o",
                "nosuid,nodev,noexec,usrquota,prjquota",
                DEVICE,
                WORK,
            ],
            None,
        )
        .map_err(|_| "workspace_mount")?;
        attached = true;
        let root = Path::new(WORK);
        if let Some(allocation) = init {
            private::mkdir(&root.join(".control"))?;
            for (name, user, group, mode) in [
                ("human", "hshuman", "hshuman", 0o700),
                (".pilot", "hsworkspace", "hsworkspace", 0o700),
                ("exchange", "hsworkspace", "hshuman", 0o2750),
            ] {
                let folder = root.join(name);
                fs::create_dir(&folder)?;
                chown(&folder, Some(id("-u", user)?), Some(id("-g", group)?))?;
                fs::set_permissions(&folder, fs::Permissions::from_mode(mode))?;
            }
            quota::initialize(root, allocation)?;
        }
        private::directory(&root.join(".control"), 0, true)?;
        quota::reconcile(root)?;
        File::open(root)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        if attached {
            command("/usr/bin/umount", &[WORK], None).map_err(|_| "cleanup_mount")?;
        }
        command(CRYPT, &["close", NAME], None).map_err(|_| "cleanup_mapper")?;
    }
    result
}

pub(super) fn provision(size: u64, limits: &quota::Allocation) -> Result<Value> {
    if !(160..=2048).contains(&size) || home().try_exists()? || home().is_symlink() {
        return fail("new_volume_required");
    }
    unmounted()?;
    let secret = Secret::receive()?;
    // Keep revocations outside the encrypted rollback domain. Policy
    // initialization is only allowed for the first, exclusive provision.
    let policy = Path::new(homestead_core::content::POLICY);
    if !policy.try_exists()? && !policy.is_symlink() {
        homestead_core::content::Rules::default().save(policy)?;
    }
    homestead_core::content::Rules::load(policy)?;
    let pending = Path::new(ROOT).join("provisioning.luks");
    let file = new_file(&pending, size * MIB)?;
    file.sync_all()?;
    drop(file);
    let result = (|| -> Result<()> {
        command(
            CRYPT,
            &[
                "luksFormat",
                "--type",
                "luks2",
                "--cipher",
                "aes-xts-plain64",
                "--key-size",
                "512",
                "--pbkdf",
                "argon2id",
                "--pbkdf-memory",
                "262144",
                "--pbkdf-parallel",
                "2",
                "--iter-time",
                "1500",
                "--batch-mode",
                "--key-file",
                "-",
                path(&pending)?,
            ],
            Some(secret.data()),
        )
        .map_err(|_| "luks_format")?;
        mount(&pending, &secret, Some(limits))?;
        fs::rename(&pending, home())?;
        File::open(ROOT)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() && unmounted().is_ok() && pending.exists() {
        fs::remove_file(&pending)?;
    }
    result?;
    status()
}

pub(super) fn unlock() -> Result<Value> {
    mount(&home(), &Secret::receive()?, None)?;
    status()
}

pub(super) fn close() -> Result<Value> {
    active()?;
    command("/usr/bin/umount", &[WORK], None).map_err(|_| "workspace_in_use")?;
    command(CRYPT, &["close", NAME], None).map_err(|_| "workspace_close")?;
    unmounted()?;
    Ok(json!({"locked":true}))
}

pub(super) fn active() -> Result<()> {
    let mapping = fs::metadata(DEVICE).map_err(|_| "workspace_locked")?;
    if !mapping.file_type().is_block_device() || mapping.rdev() != fs::metadata(WORK)?.dev() {
        return fail("workspace_locked");
    }
    Ok(())
}

pub(super) fn status() -> Result<Value> {
    metadata(&home())?;
    let mut report = json!({"type":"luks2","cipher":"aes-xts-plain64","key_bits":512,"kdf":"argon2id","locked":true});
    if Path::new(DEVICE).try_exists()? {
        active()?;
        report["locked"] = json!(false);
        report["quotas"] = quota::status(Path::new(WORK))?;
    }
    Ok(report)
}

fn copy_image(source: &Path, dest: &Path) -> Result<String> {
    let f = private::regular(source, 0, true)?;
    let size = f.metadata()?.len();
    let mut out = new_file(dest, size)?;
    let result = (|| -> Result<String> {
        let (sum, bytes) = crypto::hash_copy(f, &mut out)?;
        out.sync_all()?;
        if bytes != size
            || crypto::hash_copy(private::regular(dest, 0, true)?, io::sink())?
                != (sum.clone(), size)
        {
            return fail("copy_verification");
        }
        Ok(sum)
    })();
    if result.is_err() {
        let _ = fs::remove_file(dest);
    }
    result
}

pub(super) fn checkpoint() -> Result<Value> {
    unmounted()?;
    metadata(&home())?;
    let dir = Path::new(ROOT).join("checkpoints");
    private::mkdir(&dir)?;
    if fs::read_dir(&dir)?.take(4).count() >= 4 {
        return fail("checkpoint_capacity");
    }
    let stage = dir.join(format!(".new-{}", private::random()?));
    let id = copy_image(&home(), &stage)?;
    let dst = dir.join(&id);
    if dst.try_exists()? {
        fs::remove_file(stage)?;
        if crypto::hash_copy(private::regular(&dst, 0, true)?, io::sink())?.0 != id {
            return fail("checkpoint_damaged");
        }
    } else {
        fs::rename(stage, dst)?;
    }
    File::open(dir)?.sync_all()?;
    Ok(json!({"checkpoint":id}))
}

pub(super) fn restore(id: &str) -> Result<Value> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    unmounted()?;
    if !private::digest(id) {
        return fail("invalid_checkpoint");
    }
    let dir = Path::new(ROOT).join("checkpoints");
    private::directory(&dir, 0, true)?;
    let src = dir.join(id);
    let key = Secret::receive()?;
    if crypto::hash_copy(private::regular(&src, 0, true)?, io::sink())?.0 != id {
        return fail("checkpoint_damaged");
    }
    metadata(&src)?;
    command(
        CRYPT,
        &[
            "open",
            "--type",
            "luks2",
            "--test-passphrase",
            "--key-file",
            "-",
            path(&src)?,
        ],
        Some(key.data()),
    )
    .map_err(|_| "checkpoint_authentication")?;
    let previous = Path::new(ROOT).join(format!("prior-{}.luks", private::random()?));
    if copy_image(&src, &previous)? != id {
        return fail("checkpoint_damaged");
    }
    let retained = if home().try_exists()? {
        private::regular(&home(), 0, true)?;
        let a = CString::new(previous.as_os_str().as_bytes())?;
        let b = CString::new(home().as_os_str().as_bytes())?;
        if unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        } != 0
        {
            return fail("checkpoint_exchange");
        }
        Some(
            previous
                .file_name()
                .ok_or("previous")?
                .to_string_lossy()
                .into_owned(),
        )
    } else {
        fs::rename(&previous, home())?;
        None
    };
    File::open(ROOT)?.sync_all()?;
    Ok(json!({"restored":id,"retained":retained,"locked":true}))
}
