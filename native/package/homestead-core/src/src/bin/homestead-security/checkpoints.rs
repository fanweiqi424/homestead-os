//! Content-addressed LUKS ciphertext. No decrypted files, keys or project
//! names leave the mapper. Only a complete, verified manifest is published.
use super::{ensure_space, home, metadata, new_file, unmounted, Settings, MIB, ROOT};
use homestead_core::{crypto, fail, private, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
};

const MAX_MANIFEST: u64 = 5 * MIB;
const MAX_BLOCKS: u64 = 65536;
fn snapshots() -> PathBuf {
    Path::new(ROOT).join("checkpoints")
}
fn objects() -> PathBuf {
    Path::new(ROOT).join("ciphertext")
}
fn filename(id: &str) -> Result<PathBuf> {
    if !private::digest(id) {
        return fail("invalid_checkpoint");
    }
    Ok(snapshots().join(id))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u8,
    image: String,
    blocks: Vec<Option<String>>,
}
impl Manifest {
    fn validate(&self, id: &str) -> Result<()> {
        if self.schema != 1
            || self.image != id
            || !private::digest(id)
            || !(160..=MAX_BLOCKS).contains(&(self.blocks.len() as u64))
            || self.blocks.iter().flatten().any(|s| !private::digest(s))
        {
            return fail("checkpoint_damaged");
        }
        Ok(())
    }
    fn load(id: &str) -> Result<Option<Self>> {
        private::directory(&snapshots(), 0, true)?;
        let path = filename(id)?;
        let file = private::regular(&path, 0, true)?;
        let n = file.metadata()?.len();
        if (160 * MIB..=MAX_BLOCKS * MIB).contains(&n) && n % MIB == 0 {
            // Backward compatibility with earlier full-image checkpoints.
            return Ok(None);
        }
        let value: Self = serde_json::from_slice(&private::limited(file, MAX_MANIFEST)?)
            .map_err(|_| "checkpoint_damaged")?;
        value.validate(id)?;
        Ok(Some(value))
    }
    fn size(&self) -> u64 {
        self.blocks.len() as u64 * MIB
    }
    fn write(&self, out: impl Write) -> Result<()> {
        private::directory(&objects(), 0, true)?;
        let reader = Blocks {
            entries: self.blocks.iter(),
            data: io::Cursor::new(Vec::new()),
        };
        let (digest, len) = crypto::hash_copy(reader, out).map_err(|e| {
            if e.to_string() == "checkpoint_damaged" {
                "checkpoint_damaged"
            } else {
                "checkpoint_io"
            }
        })?;
        if digest != self.image || len != self.size() {
            return fail("checkpoint_damaged");
        }
        Ok(())
    }
}
struct Blocks<'a> {
    entries: std::slice::Iter<'a, Option<String>>,
    data: io::Cursor<Vec<u8>>,
}
fn block(id: &str) -> Result<Vec<u8>> {
    if !private::digest(id) {
        return fail("invalid_block");
    }
    let bytes = private::read(&objects().join(id), MIB)?;
    if bytes.len() != MIB as usize || crypto::hash(&bytes)? != id {
        return fail("checkpoint_damaged");
    }
    Ok(bytes)
}
impl Read for Blocks<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.data.position() == self.data.get_ref().len() as u64 {
            let Some(chunk) = self.entries.next() else {
                return Ok(0);
            };
            let bytes = match chunk {
                None => vec![0; MIB as usize],
                Some(id) => block(id).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "checkpoint_damaged")
                })?,
            };
            self.data = io::Cursor::new(bytes);
        }
        self.data.read(buf)
    }
}

fn names(path: &Path, max: usize) -> Result<Vec<String>> {
    let mut names = vec![];
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "checkpoint_name")?;
        if name.strip_prefix(".new-").is_some_and(private::digest) {
            // Only an incomplete atomic publication in a private store.
            // It is not a snapshot and must never be restored as one.
            continue;
        }
        if !private::digest(&name) || names.len() >= max {
            return fail("checkpoint_store");
        }
        private::regular(&entry.path(), 0, true)?;
        names.push(name);
    }
    Ok(names)
}

struct Inventory {
    references: BTreeMap<String, BTreeSet<String>>,
    legacy: u64,
    objects: BTreeSet<String>,
}
impl Inventory {
    fn read() -> Result<Self> {
        Self::excluding(None)
    }
    // A repair may replace only the selected small manifest. Never
    // overwrite a legacy raw image or trust a damaged block list.
    fn excluding(repair: Option<&str>) -> Result<Self> {
        private::mkdir(&snapshots())?;
        private::mkdir(&objects())?;
        if let Some(id) = repair {
            if private::regular(&filename(id)?, 0, true)?.metadata()?.len() > MAX_MANIFEST {
                return fail("repair_manifest");
            }
        }
        let mut references = BTreeMap::new();
        let mut legacy = 0;
        for id in names(&snapshots(), 32)? {
            if repair == Some(&id) {
                continue;
            }
            let chunks = if let Some(record) = Manifest::load(&id)? {
                record.blocks.into_iter().flatten().collect()
            } else {
                legacy += fs::metadata(filename(&id)?)?.len();
                BTreeSet::new()
            };
            references.insert(id, chunks);
        }
        let objects = names(&objects(), MAX_BLOCKS as usize)?
            .into_iter()
            .collect::<BTreeSet<_>>();
        if repair.is_none() && references.values().any(|set| !set.is_subset(&objects)) {
            return fail("checkpoint_damaged");
        }
        Ok(Self {
            references,
            legacy,
            objects,
        })
    }
    fn bytes(&self) -> u64 {
        self.legacy + self.objects.len() as u64 * MIB
    }
    fn collect(self, discard: Option<&str>) -> Result<u64> {
        // Authenticate every generation before *any* deletion, including
        // retirement. A zero-garbage scan must also report damaged data.
        let mut legacy_bytes = 0;
        let mut unused = self.objects;
        for (id, chunks) in &self.references {
            if let Some(value) = Manifest::load(id)? {
                value.write(io::sink())?;
            } else {
                let n = verify_raw(&filename(id)?, id)?;
                if Some(id.as_str()) == discard {
                    legacy_bytes = n;
                }
            }
            if Some(id.as_str()) == discard {
                continue;
            }
            for digest in chunks {
                unused.remove(digest);
            }
        }
        for id in &unused {
            block(id)?;
        }
        if let Some(id) = discard {
            if !self.references.contains_key(id) {
                return fail("checkpoint_missing");
            }
            fs::remove_file(filename(id)?)?;
            File::open(snapshots())?.sync_all()?;
        }
        // On interruption after manifest retirement, only unreferenced
        // objects can remain. A later collection safely rechecks them.
        if !unused.is_empty() {
            for id in &unused {
                fs::remove_file(objects().join(id))?;
            }
            File::open(objects())?.sync_all()?;
        }
        Ok(legacy_bytes + unused.len() as u64 * MIB)
    }
}

pub(super) fn inspect() -> Result<Value> {
    private::mkdir(&snapshots())?;
    private::mkdir(&objects())?;
    let mut bytes = names(&objects(), MAX_BLOCKS as usize)?.len() as u64 * MIB;
    let mut ids = names(&snapshots(), 32)?;
    ids.sort();
    let (mut verified, mut damaged) = (vec![], vec![]);
    for id in ids {
        let result = match Manifest::load(&id) {
            Ok(Some(m)) => m.write(io::sink()),
            Ok(None) => {
                bytes += fs::metadata(filename(&id)?)?.len();
                verify_raw(&filename(&id)?, &id).map(|_| ())
            }
            Err(e) => Err(e),
        };
        if result.is_ok() {
            verified.push(id);
        } else {
            damaged.push(id);
        }
    }
    let mut retained = vec![];
    for item in fs::read_dir(ROOT)? {
        let e = item?;
        let name = e.file_name();
        let Some(s) = name.to_str().filter(|s| s.starts_with("prior-")) else {
            continue;
        };
        let path = super::retained_path(s)?;
        let f = private::regular(&path, 0, true)?;
        retained.push(json!({"name":s,"bytes":f.metadata()?.len()}));
    }
    Ok(
        json!({"storage":Settings::load()?,"checkpoints":verified,"damaged":damaged,
              "ciphertext_bytes":bytes,"retained":retained,"restore_pending":super::pending()?}),
    )
}

pub(super) fn create(repair: Option<(&str, Option<&str>)>) -> Result<Value> {
    unmounted()?;
    let source = if let Some((_, Some(name))) = repair {
        super::retained_path(name)?
    } else {
        home()
    };
    metadata(&source)?;
    let policy = Settings::load()?;
    let mut file = private::regular(&source, 0, true)?;
    let (id, n) = crypto::hash_copy(&mut file, io::sink())?;
    if repair.is_some_and(|(expected, _)| expected != id) {
        return fail("repair_source_mismatch");
    }
    let inventory = Inventory::excluding(repair.map(|(expected, _)| expected))?;
    let output = if repair.is_some() {
        json!({"repaired":id})
    } else {
        json!({"checkpoint":id})
    };
    if inventory.references.contains_key(&id) {
        if let Some(m) = Manifest::load(&id)? {
            m.write(io::sink())?;
        } else {
            verify_raw(&filename(&id)?, &id)?;
        }
        return Ok(output);
    }
    if inventory.references.len() >= policy.checkpoints {
        return fail("checkpoint_capacity");
    }
    file.rewind()?;
    let mut data = vec![0; MIB as usize];
    let mut blocks = Vec::new();
    let mut missing = BTreeMap::new();
    for index in 0..n / MIB {
        file.read_exact(&mut data)?;
        if data.iter().all(|&b| b == 0) {
            blocks.push(None);
            continue;
        }
        let digest = crypto::hash(&data)?;
        if !inventory.objects.contains(&digest) || (repair.is_some() && block(&digest).is_err()) {
            missing.insert(digest.clone(), index);
        }
        blocks.push(Some(digest));
    }
    let manifest = Manifest {
        schema: 1,
        image: id.clone(),
        blocks,
    };
    manifest.validate(&id)?;
    // Rewriting a bad block requires one temporary object, but it does
    // not permanently consume another block of checkpoint budget.
    let additional = missing
        .keys()
        .filter(|id| !inventory.objects.contains(*id))
        .count() as u64
        * MIB;
    if inventory.bytes() + additional > policy.checkpoint_mib * MIB {
        return fail("checkpoint_budget");
    }
    ensure_space(additional, policy.reserve_mib)?;
    for (digest, index) in missing {
        if inventory.objects.contains(&digest)
            && private::regular(&objects().join(&digest), 0, true)?
                .metadata()?
                .len()
                > MIB
        {
            return fail("repair_block");
        }
        file.seek(io::SeekFrom::Start(index * MIB))?;
        file.read_exact(&mut data)?;
        if crypto::hash(&data)? != digest {
            return fail("checkpoint_changed");
        }
        ensure_space(MIB, policy.reserve_mib)?;
        private::atomic(&objects().join(digest), &data)?;
    }
    manifest.write(io::sink())?;
    let bytes = serde_json::to_vec(&manifest)?;
    ensure_space(bytes.len() as u64, policy.reserve_mib)?;
    private::atomic(&filename(&id)?, &bytes)?;
    if private::read(&filename(&id)?, MAX_MANIFEST)? != bytes {
        return fail("checkpoint_damaged");
    }
    Ok(output)
}

fn verify_raw(src: &Path, id: &str) -> Result<u64> {
    let f = private::regular(src, 0, true)?;
    let n = f.metadata()?.len();
    if !(160 * MIB..=MAX_BLOCKS * MIB).contains(&n)
        || n % MIB != 0
        || crypto::hash_copy(f, io::sink())?.0 != id
    {
        return fail("checkpoint_damaged");
    }
    metadata(src)?;
    Ok(n)
}

pub(super) fn materialize(id: &str, retained: Option<&str>, dest: &Path) -> Result<()> {
    let manifest = if retained.is_none() {
        Manifest::load(id)?
    } else {
        None
    };
    let n = if let Some(record) = manifest {
        let mut out = new_file(dest, record.size())?;
        record.write(&mut out)?;
        out.sync_all()?;
        record.size()
    } else {
        let source = if let Some(name) = retained {
            super::retained_path(name)?
        } else {
            filename(id)?
        };
        let n = verify_raw(&source, id)?;
        if super::copy_image(&source, dest)? != id {
            return fail("checkpoint_damaged");
        }
        n
    };
    if crypto::hash_copy(private::regular(dest, 0, true)?, io::sink())? != (id.to_owned(), n) {
        return fail("copy_verification");
    }
    metadata(dest)
}

// Called only after an independent checkpoint was decrypted and mounted
// privately, with quotas, ownership, and journals verified on the copy.
pub(super) fn prune(discard: &str, retained: Option<&str>, keep: &str) -> Result<Value> {
    if discard == keep || !private::digest(discard) {
        return fail("retain_distinct_checkpoint");
    }
    if let Some(name) = retained {
        let file = super::retained_path(name)?;
        let bytes = verify_raw(&file, discard)?;
        fs::remove_file(file)?;
        File::open(ROOT)?.sync_all()?;
        return Ok(json!({"retired":discard,"kept":keep,"released_bytes":bytes}));
    }
    let index = Inventory::read()?;
    if !index.references.contains_key(keep) || !index.references.contains_key(discard) {
        return fail("checkpoint_missing");
    }
    let bytes = index.collect(Some(discard))?;
    Ok(json!({"retired":discard,"kept":keep,"released_bytes":bytes}))
}

pub(super) fn garbage_collect() -> Result<Value> {
    unmounted()?;
    let count = Inventory::read()?.collect(None)?;
    Ok(json!({"released_bytes":count}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_bounded_manifests_with_exact_digest_and_block_names() {
        let digest = "a".repeat(64);
        let mut m = Manifest {
            schema: 1,
            image: digest.clone(),
            blocks: vec![None; 160],
        };
        assert!(m.validate(&digest).is_ok());
        assert!(m.validate(&"b".repeat(64)).is_err());
        m.blocks[0] = Some("../volume.luks".into());
        assert!(m.validate(&digest).is_err());
        m.blocks.pop();
        m.blocks[0] = None;
        assert!(m.validate(&digest).is_err());
        assert!(filename("../").is_err());
    }
    #[test]
    fn storage_policy_has_nonzero_caps_and_a_real_emergency_reserve() {
        let valid = Settings {
            schema: 1,
            reserve_mib: 512,
            max_volume_mib: 2048,
            checkpoint_mib: 256,
            checkpoints: 3,
            retained: 2,
        };
        assert!(valid.validate().is_ok());
        for i in [
            Settings {
                reserve_mib: 511,
                ..valid
            },
            Settings {
                checkpoints: 33,
                ..valid
            },
            Settings {
                retained: 0,
                ..valid
            },
            Settings {
                max_volume_mib: u64::MAX,
                ..valid
            },
        ] {
            assert!(i.validate().is_err());
        }
    }
}
