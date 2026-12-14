//! Only newly created regular files under the private store are formatted.
//! No CLI accepts a physical device, mount target or mapper pathname.
use super::{command, quota, ROOT, WORK};
use homestead_core::{crypto, fail, private, Result};
use serde::{Deserialize, Serialize};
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

#[path = "checkpoints.rs"]
mod checkpoints;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    schema: u8,
    reserve_mib: u64,
    max_volume_mib: u64,
    checkpoint_mib: u64,
    checkpoints: usize,
    retained: usize,
}
impl Settings {
    fn load() -> Result<Self> {
        let path = Path::new("/etc/homestead/storage.json");
        private::directory(path.parent().ok_or("policy_path")?, 0, false)?;
        if !path.try_exists()? && !path.is_symlink() {
            return Ok(Self {
                schema: 1,
                reserve_mib: 512,
                max_volume_mib: 2048,
                checkpoint_mib: 1024,
                checkpoints: 4,
                retained: 2,
            });
        }
        let policy: Self = serde_json::from_slice(&private::read(path, 4096)?)?;
        policy.validate()?;
        Ok(policy)
    }
    fn validate(&self) -> Result<()> {
        if self.schema != 1
            || !(512..=1_048_576).contains(&self.reserve_mib)
            || !(160..=65536).contains(&self.max_volume_mib)
            || !(16..=65536).contains(&self.checkpoint_mib)
            || !(1..=32).contains(&self.checkpoints)
            || !(1..=8).contains(&self.retained)
        {
            return fail("storage_policy");
        }
        Ok(())
    }
}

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

fn ensure_space(size: u64, reserve: u64) -> Result<()> {
    use std::os::fd::AsRawFd;
    let parent = File::open(ROOT)?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if size > 65536 * MIB
        || unsafe { libc::fstatvfs(parent.as_raw_fd(), &mut st) } != 0
        || st.f_bavail.saturating_mul(st.f_frsize) < size + reserve * MIB
        || st.f_favail < 128
    {
        return fail("workspace_space");
    }
    Ok(())
}

fn new_file(p: &Path, size: u64) -> Result<File> {
    use std::os::fd::AsRawFd;
    ensure_space(size, Settings::load()?.reserve_mib)?;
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
    if !(160 * MIB..=65536 * MIB).contains(&m.len()) || m.len() % MIB != 0 {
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

fn mount(p: &Path, key: &Secret, init: Option<&quota::Allocation>, root: &Path) -> Result<()> {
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
                path(root)?,
            ],
            None,
        )
        .map_err(|_| "workspace_mount")?;
        attached = true;
        let layout = [
            ("human", "hshuman", "hshuman", 0o700),
            (".pilot", "hsworkspace", "hsworkspace", 0o700),
            ("exchange", "hsworkspace", "hshuman", 0o2750),
        ];
        if let Some(allocation) = init {
            private::mkdir(&root.join(".control"))?;
            for (name, user, group, mode) in layout {
                let folder = root.join(name);
                fs::create_dir(&folder)?;
                chown(&folder, Some(id("-u", user)?), Some(id("-g", group)?))?;
                fs::set_permissions(&folder, fs::Permissions::from_mode(mode))?;
            }
            quota::initialize(root, allocation)?;
        }
        private::directory(&root.join(".control"), 0, true)?;
        for (name, user, group, mode) in layout {
            let m = fs::symlink_metadata(root.join(name))?;
            if !m.is_dir()
                || m.uid() != id("-u", user)?
                || m.gid() != id("-g", group)?
                || m.mode() & 0o7777 != mode
            {
                return fail("workspace_permissions");
            }
        }
        quota::reconcile(root)?;
        File::open(root)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        if attached {
            command("/usr/bin/umount", &[path(root)?], None).map_err(|_| "cleanup_mount")?;
        }
        command(CRYPT, &["close", NAME], None).map_err(|_| "cleanup_mapper")?;
    }
    result
}

pub(super) fn provision(size: u64, limits: &quota::Allocation) -> Result<Value> {
    if !(160..=Settings::load()?.max_volume_mib).contains(&size)
        || home().try_exists()?
        || home().is_symlink()
    {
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
        mount(&pending, &secret, Some(limits), Path::new(WORK))?;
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
    mount(&home(), &Secret::receive()?, None, Path::new(WORK))?;
    status()
}

pub(super) fn close() -> Result<Value> {
    detach(Path::new(WORK))?;
    Ok(json!({"locked":true}))
}

fn detach(root: &Path) -> Result<()> {
    active_at(root)?;
    command("/usr/bin/umount", &[path(root)?], None).map_err(|_| "workspace_in_use")?;
    command(CRYPT, &["close", NAME], None).map_err(|_| "workspace_close")?;
    unmounted()
}

pub(super) fn active() -> Result<()> {
    active_at(Path::new(WORK))
}

fn active_at(root: &Path) -> Result<()> {
    let mapping = fs::metadata(DEVICE).map_err(|_| "workspace_locked")?;
    if !mapping.file_type().is_block_device() || mapping.rdev() != fs::metadata(root)?.dev() {
        return fail("workspace_locked");
    }
    Ok(())
}

pub(super) fn status() -> Result<Value> {
    metadata(&home())?;
    let mut report = json!({"type":"luks2","cipher":"aes-xts-plain64","key_bits":512,"kdf":"argon2id","locked":true});
    report["storage"] = serde_json::to_value(Settings::load()?)?;
    report["restore_pending"] = json!(pending()?);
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
    checkpoints::create(None)
}
pub(super) fn repair(id: &str, retained: Option<&str>) -> Result<Value> {
    if !private::digest(id) {
        return fail("invalid_checkpoint");
    }
    checkpoints::create(Some((id, retained)))
}
pub(super) fn history() -> Result<Value> {
    checkpoints::inspect()
}
pub(super) fn collect() -> Result<Value> {
    checkpoints::garbage_collect()
}

fn retained_path(name: &str) -> Result<PathBuf> {
    if !name
        .strip_prefix("prior-")
        .and_then(|s| s.strip_suffix(".luks"))
        .is_some_and(private::digest)
    {
        return fail("invalid_retained");
    }
    Ok(Path::new(ROOT).join(name))
}

fn check_journals(base: &Path) -> Result<()> {
    if !base.try_exists()? && !base.is_symlink() {
        return Ok(());
    }
    private::directory(base, 0, true)?;
    for name in ["audit", "owner-audit"] {
        let dir = base.join(name);
        if dir.try_exists()? || dir.is_symlink() {
            private::directory(&dir, 0, true)?;
            private::regular(&dir.join("head"), 0, true)?;
            homestead_core::audit::Journal::open(&dir)?;
        }
    }
    Ok(())
}

// Only mount the verified copy. Neither the checkpoint nor the owner's
// current workspace is modified while testing the candidate filesystem.
fn preflight(candidate: &Path, key: &Secret) -> Result<()> {
    let dir = Path::new(ROOT).join(format!(".trial-{}", private::random()?));
    fs::create_dir(&dir)?;
    let result = match mount(candidate, key, None, &dir) {
        Ok(()) => {
            let verified = check_journals(&dir.join(".control/pilot"));
            detach(&dir)?;
            verified.map_err(|_| "checkpoint_preflight".into())
        }
        Err(e) if e.to_string() == "unlock_failed" => fail("checkpoint_authentication"),
        Err(e) if matches!(e.to_string().as_str(), "cleanup_mapper" | "cleanup_mount") => Err(e),
        Err(_) => fail("checkpoint_preflight"),
    };
    if unmounted().is_ok() {
        fs::remove_dir(&dir)?;
    }
    result
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Restore {
    schema: u8,
    name: String,
    checkpoint: String,
    before: Option<String>,
    ready: Option<String>,
}
fn intent() -> PathBuf {
    Path::new(ROOT).join("restore.json")
}
fn trial_image() -> PathBuf {
    Path::new(ROOT).join(".restore.luks")
}
fn active_digest() -> Result<Option<String>> {
    if !home().try_exists()? && !home().is_symlink() {
        return Ok(None);
    }
    Ok(Some(
        crypto::hash_copy(private::regular(&home(), 0, true)?, io::sink())?.0,
    ))
}
pub(super) fn pending() -> Result<bool> {
    Ok(intent().try_exists()? || intent().is_symlink())
}
fn finish() -> Result<()> {
    fs::remove_file(intent())?;
    File::open(ROOT)?.sync_all()?;
    Ok(())
}
impl Restore {
    fn save(&self) -> Result<()> {
        private::atomic(&intent(), &serde_json::to_vec(self)?)
    }
    fn report(&self) -> Value {
        json!({"restored":self.checkpoint,"retained":self.before.as_ref().map(|_| &self.name),
            "retained_sha256":self.before,"locked":true})
    }
    fn stage(id: &str, source: Option<&str>, key: &Secret) -> Result<Self> {
        unmounted()?;
        if pending()? {
            return fail("restore_pending");
        }
        if !private::digest(id) {
            return fail("invalid_checkpoint");
        }
        if let Some(name) = source {
            retained_path(name)?;
        }
        let mut tx = Self {
            schema: 1,
            name: format!("prior-{}.luks", private::random()?),
            checkpoint: id.to_owned(),
            before: active_digest()?,
            ready: None,
        };
        let previous = trial_image();
        for p in [&previous, &retained_path(&tx.name)?] {
            if p.try_exists()? || p.is_symlink() {
                return fail("restore_collision");
            }
        }
        tx.save()?;
        let trial = (|| -> Result<()> {
            checkpoints::materialize(id, source, &previous)?;
            preflight(&previous, key)?;
            unmounted()?;
            // Mounting the disposable copy changes ext4 metadata. Bind the
            // exchange to its post-check digest, not the archived source.
            let f = private::regular(&previous, 0, true)?;
            f.sync_all()?;
            tx.ready = Some(crypto::hash_copy(f, io::sink())?.0);
            tx.save()
        })();
        if let Err(e) = trial {
            if unmounted().is_ok() {
                tx.abort()?;
            }
            return Err(e);
        }
        Ok(tx)
    }
    fn abort(&self) -> Result<()> {
        let staged = trial_image();
        if staged.try_exists()? || staged.is_symlink() {
            private::regular(&staged, 0, true)?;
            fs::remove_file(staged)?;
            File::open(ROOT)?.sync_all()?;
        }
        finish()
    }
}

// The only commit point is a single filesystem rename. Never resume an
// uncommitted restore automatically or make a new grant on recovery.
pub(super) fn recover() -> Result<Value> {
    unmounted()?;
    if !pending()? {
        return Ok(json!({"recovery":"idle","locked":true}));
    }
    let tx: Restore = serde_json::from_slice(&private::read(&intent(), 2048)?)?;
    let retained = retained_path(&tx.name)?;
    let staged = trial_image();
    if tx.schema != 1
        || !private::digest(&tx.checkpoint)
        || [&tx.before, &tx.ready]
            .into_iter()
            .flatten()
            .any(|s| !private::digest(s))
    {
        return fail("restore_record");
    }
    let current = active_digest()?;
    if tx.ready.is_some() && current == tx.ready {
        if let Some(old) = &tx.before {
            let exists = retained.try_exists()? || retained.is_symlink();
            if exists && (staged.try_exists()? || staged.is_symlink()) {
                return fail("restore_ambiguous");
            }
            let source = if exists { &retained } else { &staged };
            if crypto::hash_copy(private::regular(source, 0, true)?, io::sink())?.0 != *old {
                return fail("restore_ambiguous");
            }
            if !exists {
                fs::rename(&staged, &retained)?;
                File::open(ROOT)?.sync_all()?;
            }
        } else if staged.try_exists()? || staged.is_symlink() {
            return fail("restore_ambiguous");
        }
        let mut report = tx.report();
        report["recovery"] = json!("committed");
        finish()?;
        return Ok(report);
    }
    if current != tx.before {
        return fail("restore_ambiguous");
    }
    if let Some(expected) = &tx.ready {
        if staged.try_exists()?
            && crypto::hash_copy(private::regular(&staged, 0, true)?, io::sink())?.0 != *expected
        {
            return fail("restore_ambiguous");
        }
    }
    tx.abort()?;
    Ok(json!({"recovery":"cancelled","locked":true}))
}

pub(super) fn restore(id: &str, retained_source: Option<&str>) -> Result<Value> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let tx = Restore::stage(id, retained_source, &Secret::receive()?)?;
    let previous = trial_image();
    if tx.before.is_some() {
        let count = fs::read_dir(ROOT)?.try_fold(0_usize, |n, item| -> Result<usize> {
            let entry = item?;
            let file = entry.file_name();
            if let Some(name) = file.to_str().filter(|v| v.starts_with("prior-")) {
                retained_path(name)?;
                Ok(n + 1)
            } else {
                Ok(n)
            }
        })?;
        if count >= Settings::load()?.retained {
            tx.abort()?;
            return fail("retained_capacity");
        }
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
        File::open(ROOT)?.sync_all()?;
        fs::rename(&previous, retained_path(&tx.name)?)?;
    } else {
        if home().try_exists()? || home().is_symlink() {
            return fail("restore_ambiguous");
        }
        fs::rename(&previous, home())?;
    }
    File::open(ROOT)?.sync_all()?;
    finish()?;
    Ok(tx.report())
}

pub(super) fn retire(id: &str, retained: Option<&str>, keep: &str) -> Result<Value> {
    if id == keep || !private::digest(id) {
        return fail("retain_distinct_checkpoint");
    }
    if let Some(name) = retained {
        retained_path(name)?;
    }
    let tx = Restore::stage(keep, None, &Secret::receive()?)?;
    tx.abort()?;
    checkpoints::prune(id, retained, keep)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retained_sources_have_exclusive_store_names() {
        let token = "a".repeat(64);
        let name = format!("prior-{token}.luks");
        assert_eq!(retained_path(&name).unwrap(), Path::new(ROOT).join(&name));
        for other in [
            "volume.luks",
            "/dev/vda",
            "../prior-1.luks",
            "prior-.luks",
            &token,
            &format!("../{name}"),
            &format!("prior-{}.luks", token.to_uppercase()),
            &format!("{name}/x"),
        ] {
            assert!(retained_path(other).is_err());
        }
    }
}
