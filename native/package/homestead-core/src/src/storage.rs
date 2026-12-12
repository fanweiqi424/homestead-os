//! Local space accounting and verified, read-only payload reuse. The import
//! cache and installed generation pool deliberately use independent inodes.
use super::{checked_dir, copy_verified, ensure_dir, generation, mode, sync_dir, Receipt};
use crate::{
    catalogue::{self, Catalogue, FileSpec, Names},
    crypto, fail, open_file, read_file, Context, Result,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Read,
    os::unix::{fs::MetadataExt, io::AsRawFd},
    path::{Path, PathBuf},
};

const MIB: u64 = 1 << 20;
const STORE_LIMIT: u64 = 2560 * MIB;
const RESERVE: u64 = 64 * MIB;
const MAX_INODES: u64 = 131072;
const SPARE_INODES: u64 = 1024;
const HISTORY: usize = 8;
pub const SOURCES: usize = 64;
pub const AUDIT_LIMIT: u64 = MIB;

#[derive(Clone, Copy, PartialEq)]
pub enum Use {
    Cache,
    Tree,
}
impl Use {
    fn path(self, ctx: &Context, spec: &FileSpec) -> PathBuf {
        let kind = match self {
            Self::Cache => "cache",
            Self::Tree if spec.executable => "exec",
            Self::Tree => "data",
        };
        ctx.state
            .join("objects")
            .join(format!("{}.{}", spec.sha256, kind))
    }
    fn permissions(self, spec: &FileSpec) -> u32 {
        if self == Self::Cache {
            0o444
        } else {
            mode(spec)
        }
    }
}

#[derive(Default)]
struct Size {
    bytes: u64,
    inodes: u64,
}
impl Size {
    fn add(&mut self, bytes: u64, block: u64) {
        self.bytes = self
            .bytes
            .saturating_add(bytes.div_ceil(block).saturating_mul(block));
        self.inodes = self.inodes.saturating_add(1);
    }
}
fn measure(
    path: &Path,
    device: u64,
    depth: u32,
    seen: &mut BTreeSet<u64>,
    used: &mut Size,
) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    if m.dev() != device || depth > 40 {
        return fail("unsupported_store_layout");
    }
    if !seen.insert(m.ino()) {
        return Ok(());
    }
    if seen.len() > MAX_INODES as usize {
        return fail("store_limit");
    }
    used.add((m.blocks() * 512).max(m.len()), 512);
    if m.is_dir() {
        for item in fs::read_dir(path)? {
            measure(&item?.path(), device, depth + 1, seen, used)?;
        }
    }
    Ok(())
}

struct Capacity {
    available: Size,
    block: u64,
}
impl Capacity {
    fn read(ctx: &Context) -> Result<Self> {
        let folder = File::open(&ctx.state)?;
        let mut buf = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: fstatvfs fills the struct on success. The open directory
        // lives until the call returns. Use unprivileged free space even as root.
        if unsafe { libc::fstatvfs(folder.as_raw_fd(), buf.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let fs = unsafe { buf.assume_init() };
        let block = fs.f_frsize.max(1);
        let available = Size {
            bytes: fs.f_bavail.saturating_mul(block),
            inodes: fs.f_favail,
        };
        #[cfg(feature = "fixture")]
        let available = {
            let mut a = available;
            for (name, value) in [
                ("available-bytes", &mut a.bytes),
                ("available-inodes", &mut a.inodes),
            ] {
                let path = ctx.root.join(name);
                if path.try_exists()? {
                    *value = (*value).min(std::fs::read_to_string(path)?.trim().parse()?);
                }
            }
            a
        };
        Ok(Self {
            available,
            block: block.max(4096),
        })
    }
    fn check(&self, need: &Size, used: &Size, emergency: bool) -> Result<()> {
        let (spare, free_nodes) = if emergency {
            (0, 0)
        } else {
            (RESERVE, SPARE_INODES)
        };
        if self.available.bytes < need.bytes.saturating_add(spare) {
            return fail("insufficient_space");
        }
        if self.available.inodes < need.inodes.saturating_add(free_nodes) {
            return fail("insufficient_inodes");
        }
        if !emergency
            && (need.bytes.saturating_add(used.bytes) > STORE_LIMIT
                || need.inodes.saturating_add(used.inodes) > MAX_INODES)
        {
            return fail("store_limit");
        }
        Ok(())
    }
}

pub(super) fn verify_blob(path: &Path, f: &FileSpec, permissions: Option<u32>) -> Result<()> {
    let file = open_file(path)?;
    let m = file.metadata()?;
    if m.len() != f.size {
        return fail("payload_length");
    }
    if let Some(mode) = permissions {
        if m.mode() & 0o7777 != mode || m.uid() != unsafe { libc::geteuid() } {
            return fail("payload_metadata");
        }
    }
    let (digest, size) = crypto::hash_copy(file.take(f.size + 1), std::io::sink())?;
    if digest != f.sha256 || size != f.size {
        return fail("payload_hash");
    }
    Ok(())
}

// Never hard-link untrusted media. A new anchor is linked only after
// hashing, setting the final mode and syncing a private file on this device.
pub fn materialize(
    ctx: &Context,
    usage: Use,
    spec: &FileSpec,
    src: &Path,
    dest: &Path,
) -> Result<()> {
    let object = usage.path(ctx, spec);
    let perms = usage.permissions(spec);
    fs::create_dir_all(dest.parent().ok_or("missing_parent")?)?;
    if object.try_exists()? || object.is_symlink() {
        verify_blob(&object, spec, Some(perms))?;
        if usage == Use::Cache {
            verify_blob(src, spec, None)?;
        }
        fs::hard_link(&object, dest)?;
    } else {
        copy_verified(spec, src, dest, perms)?;
        fs::hard_link(dest, object)?;
    }
    Ok(())
}

impl Context {
    // A damaged immutable inode can affect several generations. Only a
    // matching, independently verified cache can replace it. Never edit
    // a retained tree in place or silently pick a newer manifest.
    pub(super) fn detach_corrupt(&self, active: &super::Active, cat: &Catalogue) -> Result<()> {
        let pool = self.state.join("objects");
        checked_dir(&pool)?;
        let tree = self
            .state
            .join("generations")
            .join(&active.receipt.generation)
            .join("tree");
        checked_dir(&tree)?;
        let mut invalid = BTreeSet::new();
        for (id, digest) in &active.receipt.packages {
            let package = cat.package(id)?;
            if &package.digest != digest {
                return fail("manifest_changed");
            }
            for spec in &package.manifest.files {
                let object = Use::Tree.path(self, spec);
                if invalid.contains(&object) {
                    continue;
                }
                let m = fs::symlink_metadata(&object)?;
                if !m.is_file() || m.nlink() < 2 {
                    return fail("untrusted_object");
                }
                if verify_blob(&object, spec, Some(mode(spec))).is_err() {
                    let file = tree.join(&spec.path);
                    for parent in file.ancestors().skip(1).take_while(|p| *p != tree) {
                        checked_dir(parent)?;
                    }
                    let linked = fs::symlink_metadata(file)?;
                    if !linked.is_file() || linked.dev() != m.dev() || linked.ino() != m.ino() {
                        return fail("untrusted_object");
                    }
                    let source = package.source.join("objects");
                    checked_dir(&source)?;
                    verify_blob(&source.join(&spec.sha256), spec, None)?;
                    invalid.insert(object);
                }
            }
        }
        if invalid.is_empty() {
            return fail("no_corrupt_object");
        }
        for object in invalid {
            fs::remove_file(object)?;
        }
        sync_dir(&pool)
    }

    fn used(&self) -> Result<Size> {
        let mut used = Size::default();
        measure(
            &self.state,
            fs::symlink_metadata(&self.state)?.dev(),
            0,
            &mut BTreeSet::new(),
            &mut used,
        )?;
        Ok(used)
    }
    pub(super) fn space_report(&self) -> Result<Value> {
        let used = self.used()?;
        let space = Capacity::read(self)?;
        Ok(
            json!({"bytes":used.bytes,"byte_limit":STORE_LIMIT,"inodes":used.inodes,
          "inode_limit":MAX_INODES,"available_bytes":space.available.bytes,
          "available_inodes":space.available.inodes,"reserve_bytes":RESERVE,
          "reserve_inodes":SPARE_INODES,"generation_limit":HISTORY,"catalogue_limit":SOURCES}),
        )
    }
    pub(super) fn preflight<'a>(
        &self,
        cat: &Catalogue,
        ids: impl Iterator<Item = &'a String>,
        kind: Use,
        receipt_bytes: u64,
        emergency: bool,
    ) -> Result<()> {
        let space = Capacity::read(self)?;
        let block = space.block;
        let mut need = Size {
            bytes: block * 32,
            inodes: 32,
        }; // receipt, journal, pointers and top-level directories
        need.add(receipt_bytes, block);
        let mut seen = BTreeSet::new();
        let mut dirs = BTreeSet::new();
        for id in ids {
            let p = cat.package(id)?;
            need.add(p.manifest_len, block);
            need.add(64, block);
            // Bound projected settings with the maximum signed value length.
            if kind == Use::Tree && !p.manifest.settings.is_empty() {
                need.add(p.manifest.settings.len() as u64 * 210, block);
            }
            for f in &p.manifest.files {
                let object = kind.path(self, f);
                if seen.insert(object.clone()) && !object.try_exists()? {
                    need.add(f.size, block);
                }
                // Count link entries even though they do not allocate new inodes.
                need.bytes = need.bytes.saturating_add(512);
                if kind == Use::Tree {
                    for path in Path::new(&f.path).ancestors().skip(1) {
                        if !dirs.insert(path) {
                            break;
                        }
                        need.add(block, block);
                        if need.inodes > MAX_INODES {
                            return fail("store_limit");
                        }
                    }
                }
            }
        }
        let used = if emergency {
            Size::default()
        } else {
            self.used()?
        };
        space.check(&need, &used, emergency)
    }
    pub(super) fn clean_objects(&self) -> Result<()> {
        let pool = self.state.join("objects");
        ensure_dir(&pool)?;
        for entry in fs::read_dir(&pool)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some((digest, kind)) = name.to_str().and_then(|s| s.split_once('.')) else {
                continue;
            };
            if !catalogue::checksum(digest) || !matches!(kind, "data" | "exec" | "cache") {
                continue;
            }
            let m = fs::symlink_metadata(entry.path())?;
            if m.is_file() && m.nlink() == 1 {
                fs::remove_file(entry.path())?;
            }
        }
        sync_dir(&pool)
    }

    // Published pointers are pinned regardless of generation age or metadata
    // health. Ignore unrecognized directories and never follow a link in GC.
    pub(super) fn retain(&self) -> Result<()> {
        let parent = self.state.join("generations");
        checked_dir(&parent)?;
        let mut keep = Names::new();
        for name in ["current", "previous"] {
            if let Some(id) = self.pointer(name)? {
                keep.insert(id);
            }
        }
        let mut records = vec![];
        for item in fs::read_dir(&parent)? {
            let entry = item?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if generation(&name).is_err() || !entry.file_type()?.is_dir() {
                continue;
            }
            checked_dir(&entry.path())?;
            let data = read_file(&entry.path().join("receipt.json"), 4 * MIB)
                .ok()
                .and_then(|b| serde_json::from_slice::<Receipt>(&b).ok())
                .filter(|r| r.schema == 1 && r.generation == name);
            let owned =
                read_file(&entry.path().join(".managed"), 20).is_ok_and(|b| b == name.as_bytes());
            if data.is_some() || owned {
                records.push((name, data));
            }
        }
        records.sort_by_key(|(id, _)| id.parse::<u128>().unwrap_or_default());
        if let Some((first, _)) = records
            .iter()
            .find(|(_, r)| r.as_ref().is_some_and(|r| r.previous.is_none()))
        {
            keep.insert(first.clone());
        }
        // Prefer a restorable selection for each hardware profile, then
        // fill the remaining slots with recent configuration changes.
        let mut profiles = Names::new();
        for (id, receipt) in records.iter().rev() {
            if keep.len() >= HISTORY {
                break;
            }
            if let Some(r) = receipt {
                if profiles.insert(r.selection.profile.clone()) {
                    keep.insert(id.clone());
                }
            }
        }
        for (id, _) in records.iter().rev() {
            if keep.len() >= HISTORY {
                break;
            }
            keep.insert(id.clone());
        }
        for (id, _) in records {
            if !keep.contains(&id) {
                let dir = parent.join(&id);
                checked_dir(&dir)?;
                fs::remove_dir_all(dir)?;
            }
        }
        sync_dir(&parent)?;
        self.clean_objects()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserves_apply_to_unique_allocations_and_inodes() {
        let mut cap = Capacity {
            block: 4096,
            available: Size {
                bytes: RESERVE + 4096,
                inodes: SPARE_INODES + 1,
            },
        };
        let mut need = Size::default();
        need.add(4095, cap.block);
        assert!(cap.check(&need, &Size::default(), false).is_ok());
        cap.available.inodes -= 1;
        assert!(cap.check(&need, &Size::default(), false).is_err());
        cap.available.inodes += 1;
        cap.available.bytes -= 1;
        assert!(cap.check(&need, &Size::default(), false).is_err());
        assert!(cap.check(&need, &Size::default(), true).is_ok());
        cap.available.bytes = u64::MAX;
        assert!(cap
            .check(
                &need,
                &Size {
                    bytes: STORE_LIMIT,
                    inodes: 0
                },
                false
            )
            .is_err());
    }
}
