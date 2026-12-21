//! Signed immutable generations. All writers hold an exclusive flock. Atomic
//! replacement of "current" is the single publication point for a component set.
#[path = "activation.rs"]
mod activation;
#[path = "storage.rs"]
mod storage;
use crate::{
    auth::{self, Operation},
    catalogue::{self, Catalogue, FileSpec, Hardware, Names, Plan, Registry, MAX_MANIFEST},
    crypto, fail, open_file, read_file, Context, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions, Permissions},
    io::{Read, Write},
    os::unix::{
        fs::{symlink, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use storage::Use;

#[derive(Clone, Default, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub roots: Names,
    pub profile: String,
    pub enabled: Names,
    pub settings: Registry,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub schema: u32,
    pub generation: String,
    pub previous: Option<String>,
    pub selection: Selection,
    pub packages: Registry,
}

pub struct Active {
    pub receipt: Receipt,
    pub plan: Plan,
    pub catalogue: Catalogue,
}

fn now() -> Result<String> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_nanos()
        .to_string())
}
fn generation(id: &str) -> Result<()> {
    if !(16..=20).contains(&id.len()) || !id.bytes().all(|c| c.is_ascii_digit()) {
        return fail("invalid_generation");
    }
    Ok(())
}

pub fn checked_dir(p: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(p)?;
    if !meta.is_dir() || meta.mode() & 0o022 != 0 {
        return fail("unsafe_directory");
    }
    #[cfg(not(feature = "fixture"))]
    if meta.uid() != 0 {
        return fail("untrusted_owner");
    }
    Ok(())
}

fn ensure_dir(path: &Path) -> Result<()> {
    if !path.try_exists()? {
        fs::create_dir(path)?;
        fs::set_permissions(path, Permissions::from_mode(0o755))?;
        sync_dir(path.parent().ok_or("missing_parent")?)?;
    }
    checked_dir(path)
}

fn sync_dir(path: &Path) -> Result<()> {
    File::open(path)?.sync_all()?;
    Ok(())
}
fn sync_dirs(path: &Path) -> Result<()> {
    for child in fs::read_dir(path)? {
        let child = child?;
        if child.file_type()?.is_dir() {
            sync_dirs(&child.path())?;
        }
    }
    sync_dir(path)
}

pub fn write_new(dest: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(mode)
        .open(dest)?;
    f.write_all(bytes)?;
    f.set_permissions(Permissions::from_mode(mode))?;
    f.sync_all()?;
    Ok(())
}
fn mode(f: &FileSpec) -> u32 {
    if f.executable {
        0o555
    } else {
        0o444
    }
}

fn copy_verified(file: &FileSpec, src: &Path, dest: &Path, permissions: u32) -> Result<()> {
    let input = open_file(src)?;
    if input.metadata()?.len() != file.size {
        return fail("payload_length");
    }
    fs::create_dir_all(dest.parent().ok_or("missing_parent")?)?;
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dest)?;
    let (digest, size) = crypto::hash_copy(input.take(file.size + 1), &mut out)?;
    if size != file.size || digest != file.sha256 {
        return fail("payload_hash");
    }
    out.set_permissions(Permissions::from_mode(permissions))?;
    out.sync_all()?;
    Ok(())
}

pub(crate) struct Stage<'a>(PathBuf, &'a Context);
impl<'a> Stage<'a> {
    fn clear(parent: &Path) -> Result<()> {
        let dir = parent.join(".preparing");
        if dir.try_exists()? {
            checked_dir(&dir)?;
            fs::remove_dir_all(&dir)?;
        }
        Ok(())
    }
    fn start(parent: &Path, ctx: &'a Context) -> Result<Self> {
        let dir = parent.join(".preparing");
        fs::create_dir(&dir)?;
        fs::set_permissions(&dir, Permissions::from_mode(0o700))?;
        fs::create_dir(dir.join("manifests"))?;
        Ok(Self(dir, ctx))
    }
    fn finish(self, dest: &Path) -> Result<()> {
        if dest.try_exists()? {
            return fail("existing_generation");
        }
        fs::set_permissions(&self.0, Permissions::from_mode(0o755))?;
        sync_dir(&self.1.state.join("objects"))?;
        sync_dirs(&self.0)?;
        fs::rename(&self.0, dest)?;
        sync_dir(dest.parent().ok_or("missing_parent")?)
    }
}
impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_ok() {
            let _ = self.1.clean_objects();
        }
    }
}

fn copy_manifest(cat: &Catalogue, id: &str, dest: &Path, keys: &[Vec<u8>]) -> Result<()> {
    let package = cat.package(id)?;
    let src = package.source.join("manifests");
    let bytes = read_file(&src.join(format!("{id}.json")), MAX_MANIFEST)?;
    let sig = read_file(&src.join(format!("{id}.sig")), 64)?;
    if crypto::hash(&bytes)? != package.digest
        || !keys.iter().any(|k| crypto::verify(k, &sig, &bytes).is_ok())
    {
        return fail("manifest_changed");
    }
    write_new(&dest.join(format!("manifests/{id}.json")), &bytes, 0o444)?;
    write_new(&dest.join(format!("manifests/{id}.sig")), &sig, 0o444)
}

fn check_tree(path: &Path, tree: &Path, expected: &mut BTreeMap<String, &FileSpec>) -> Result<()> {
    checked_dir(path)?;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let file = entry.path();
        if entry.file_type()?.is_dir() {
            check_tree(&file, tree, expected)?;
            continue;
        }
        if !entry.file_type()?.is_file() {
            return fail("unexpected_link");
        }
        let key = file.strip_prefix(tree)?.to_str().ok_or("invalid_path")?;
        let spec = expected.remove(key).ok_or("unexpected_file")?;
        let input = open_file(&file)?;
        let metadata = input.metadata()?;
        #[cfg(not(feature = "fixture"))]
        if metadata.uid() != 0 {
            return fail("untrusted_owner");
        }
        if metadata.mode() & 0o7777 != mode(spec) || metadata.len() != spec.size {
            return fail("payload_metadata");
        }
        let (digest, size) = crypto::hash_copy(input.take(spec.size + 1), std::io::sink())?;
        if size != spec.size || digest != spec.sha256 {
            return fail("payload_hash");
        }
    }
    Ok(())
}

impl Context {
    pub fn lock(&self, op: Operation) -> Result<File> {
        self.acquire(op, false)
    }
    pub fn safe_lock(&self) -> Result<File> {
        self.acquire(Operation::Recovery, true)
    }
    fn acquire(&self, op: Operation, safe: bool) -> Result<File> {
        auth::mutation(op)?;
        // /var/lib is provided by the OS. The standalone Linux fixture creates it.
        #[cfg(feature = "fixture")]
        fs::create_dir_all(self.state.parent().unwrap())?;
        ensure_dir(&self.state)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.state.join("store.lock"))?;
        if !lock.metadata()?.is_file()
            || unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0
        {
            return fail("store_busy");
        }
        if safe {
            self.stop_managed()?;
        }
        ensure_dir(&self.state.join("generations"))?;
        self.reconcile(safe)?;
        Ok(lock)
    }
    pub fn audit(&self, event: &str, id: &str, previous: Option<&str>) -> Result<()> {
        let journal = self.state.join("audit.jsonl");
        if let Ok(m) = fs::symlink_metadata(&journal) {
            if !m.is_file() || m.nlink() != 1 {
                return fail("unsafe_audit");
            }
            if m.len() >= storage::AUDIT_LIMIT {
                fs::rename(&journal, self.state.join("audit.jsonl.1"))?;
                sync_dir(&self.state)?;
            }
        }
        let mut f = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(journal)?;
        writeln!(
            f,
            "{}",
            json!({"schema":1,"time_ns":now()?,"event":event,"id":id,"previous":previous,"actor":"local_owner"})
        )?;
        f.sync_all()?;
        Ok(())
    }
    pub fn import(&self, path: &Path) -> Result<Value> {
        let _lock = self.lock(Operation::Catalogue)?;
        self.import_locked(path, |_| Ok(()))
    }
    // A constrained importer can reject the exact authenticated package set
    // before any cache write. The caller holds the same store writer lock.
    pub fn import_locked(
        &self,
        path: &Path,
        check: impl FnOnce(&Catalogue) -> Result<()>,
    ) -> Result<Value> {
        if !path.is_absolute()
            || path.canonicalize()? != path
            || !fs::symlink_metadata(path.join("manifests"))?.is_dir()
        {
            return fail("invalid_source");
        }
        let mut incoming = Catalogue::default();
        incoming.load(path, &self.keys)?;
        if incoming.packages.is_empty() {
            return fail("empty_catalogue");
        }
        check(&incoming)?;
        let active = self.catalogue()?;
        let parent = self.state.join("catalogue");
        ensure_dir(&parent)?;
        Stage::clear(&parent)?;
        let mut ids = Registry::new();
        let mut unique = active.packages.len();
        let mut bytes: u64 = active.packages.values().map(|p| p.manifest_len).sum();
        let mut objects = BTreeMap::new();
        for (id, p) in &incoming.packages {
            if let Some(old) = active.packages.get(id) {
                if p.digest != old.digest {
                    return fail("conflicting_manifest");
                }
            } else {
                unique += 1;
                bytes += p.manifest_len;
            }
            ids.insert(id.clone(), p.digest.clone());
            for f in &p.manifest.files {
                if objects
                    .insert(&f.sha256, f)
                    .is_some_and(|existing| existing.size != f.size)
                {
                    return fail("payload_length");
                }
            }
        }
        if unique > 4096 || bytes > 64 * 1024 * 1024 {
            return fail("catalogue_limit");
        }
        if !objects.is_empty() && !fs::symlink_metadata(path.join("objects"))?.is_dir() {
            return fail("invalid_source");
        }
        let digest = crypto::hash(&serde_json::to_vec(&ids)?)?;
        let dest = parent.join(&digest);
        let response = json!({"catalogue":digest,"packages":ids.len(),"objects":objects.len()});
        if dest.try_exists()? {
            checked_dir(&dest)?;
            checked_dir(&dest.join("objects"))?;
            for (hash, f) in objects {
                storage::verify_blob(&path.join("objects").join(hash), f, None)?;
                storage::verify_blob(&dest.join("objects").join(hash), f, Some(0o444))?;
            }
            return Ok(response);
        }
        if fs::read_dir(&parent)?.count() >= storage::SOURCES {
            return fail("catalogue_limit");
        }
        self.clean_objects()?;
        self.preflight(&incoming, ids.keys(), Use::Cache, 0, false)?;
        let stage = Stage::start(&parent, self)?;
        fs::create_dir(stage.0.join("objects"))?;
        for id in ids.keys() {
            copy_manifest(&incoming, id, &stage.0, &self.keys)?;
        }
        for (hash, f) in objects {
            let rel = Path::new("objects").join(hash);
            storage::materialize(self, Use::Cache, f, &path.join(&rel), &stage.0.join(&rel))?;
        }
        self.interrupt("before-import");
        stage.finish(&dest)?;
        self.audit("import", &digest, None)?;
        Ok(response)
    }
    pub fn pointer(&self, name: &str) -> Result<Option<String>> {
        let target = match fs::read_link(self.state.join(name)) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let id = target
            .to_str()
            .and_then(|s| s.strip_prefix("generations/"))
            .ok_or("invalid_pointer")?;
        generation(id)?;
        Ok(Some(id.to_owned()))
    }

    // A temporary read-only view for a build. No receipt, generation or
    // service changes. Only the controller can reach the staging directory.
    pub fn stage_inputs(
        &self,
        cat: &Catalogue,
        plan: &Plan,
        include: impl Fn(&str) -> bool,
        mut guard: impl FnMut() -> Result<()>,
    ) -> Result<(Stage<'_>, u64)> {
        let parent = self.state.join("forge");
        Stage::clear(&parent)?;
        self.clean_objects()?;
        self.preflight(cat, plan.order.iter(), Use::Tree, 0, false)?;
        let stage = Stage::start(&parent, self)?;
        let tree = stage.0.join("tree");
        fs::create_dir(&tree)?;
        let mut bytes = 0;
        for id in &plan.order {
            let p = cat.package(id)?;
            for f in &p.manifest.files {
                if include(&f.path) {
                    guard()?;
                    storage::materialize(
                        self,
                        Use::Tree,
                        f,
                        &p.source.join("objects").join(&f.sha256),
                        &tree.join(&f.path),
                    )?;
                    bytes += f.size;
                }
            }
        }
        Ok((stage, bytes))
    }

    pub fn cache_result(&self, cat: &Catalogue, id: &str, bytes: &[u8]) -> Result<()> {
        let parent = self.state.join("forge");
        Stage::clear(&parent)?;
        let stage = Stage::start(&parent, self)?;
        let package = cat.package(id)?;
        let [file] = package.manifest.files.as_slice() else {
            return fail("invalid_payload");
        };
        copy_manifest(cat, id, &stage.0, &self.keys)?;
        let objects = stage.0.join("objects");
        fs::create_dir(&objects)?;
        write_new(&objects.join(&file.sha256), bytes, 0o444)?;
        self.import_locked(&stage.0, |incoming| {
            if incoming.packages.len() != 1 || incoming.package(id)?.digest != package.digest {
                return fail("manifest_changed");
            }
            Ok(())
        })?;
        Ok(())
    }
    fn point(&self, name: &str, id: &str) -> Result<()> {
        generation(id)?;
        let pointer = self.state.join(name);
        if pointer.try_exists()? && !pointer.is_symlink() {
            return fail("invalid_pointer");
        }
        let pending = self.state.join(".pending");
        if pending.is_symlink() {
            fs::remove_file(&pending)?;
        }
        symlink(format!("generations/{id}"), &pending)?;
        fs::rename(pending, self.state.join(name))?;
        sync_dir(&self.state)
    }
    pub fn inspect(&self, id: &str, hw: &Hardware, full: bool) -> Result<Active> {
        generation(id)?;
        let folder = self.state.join("generations").join(id);
        checked_dir(&folder)?;
        if folder.join(".candidate").try_exists()? {
            return fail("unconfirmed_generation");
        }
        self.inspect_path(&folder, id, hw, full)
    }
    fn inspect_path(&self, folder: &Path, id: &str, hw: &Hardware, full: bool) -> Result<Active> {
        checked_dir(folder)?;
        checked_dir(&folder.join("manifests"))?;
        let r: Receipt =
            serde_json::from_slice(&read_file(&folder.join("receipt.json"), 4 * 1024 * 1024)?)
                .map_err(|_| "invalid_receipt")?;
        if r.schema != 1 || r.generation != id {
            return fail("invalid_receipt");
        }
        let mut catalogue = Catalogue::default();
        catalogue.load(folder, &self.keys)?;
        let plan = catalogue.resolve(r.selection.roots.clone(), hw)?;
        r.selection.check_profile(&plan, &catalogue, hw)?;
        r.selection.config_files(folder, &plan, &catalogue, false)?;
        if r.packages.len() != plan.order.len() || catalogue.packages.len() != plan.order.len() {
            return fail("unexpected_package");
        }
        let mut expected = BTreeMap::new();
        for name in &plan.order {
            let package = catalogue.package(name)?;
            if r.packages.get(name) != Some(&package.digest) {
                return fail("manifest_changed");
            }
            for f in &package.manifest.files {
                expected.insert(f.path.clone(), f);
            }
        }
        if full {
            let tree = folder.join("tree");
            check_tree(&tree, &tree, &mut expected)?;
            if !expected.is_empty() {
                return fail("missing_payload");
            }
        }
        Ok(Active {
            receipt: r,
            plan,
            catalogue,
        })
    }
    pub fn current(&self, hw: &Hardware, full: bool) -> Result<Active> {
        if self.pending()? {
            return fail("activation_pending");
        }
        let id = self.pointer("current")?.ok_or("not_initialized")?;
        let active = self.inspect(&id, hw, full)?;
        if self.pending()? || self.pointer("current")?.as_deref() != Some(id.as_str()) {
            return fail("activation_pending");
        }
        Ok(active)
    }

    pub fn commit(
        &self,
        selection: Selection,
        cat: &Catalogue,
        hw: &Hardware,
        old: Option<&str>,
        event: &str,
    ) -> Result<Value> {
        let plan = cat.resolve(selection.roots.clone(), hw)?;
        selection.check_profile(&plan, cat, hw)?;
        let id = now()?;
        let parent = self.state.join("generations");
        Stage::clear(&parent)?;
        self.clean_objects()?;
        let mut packages = Registry::new();
        for name in &plan.order {
            packages.insert(name.clone(), cat.package(name)?.digest.clone());
        }
        let receipt = Receipt {
            schema: 1,
            generation: id.clone(),
            previous: old.map(str::to_owned),
            selection,
            packages,
        };
        let encoded = serde_json::to_vec(&receipt)?;
        if encoded.len() > 4 * 1024 * 1024 {
            return fail("receipt_limit");
        }
        self.preflight(
            cat,
            plan.order.iter(),
            Use::Tree,
            encoded.len() as u64,
            event == "recover-safe" && plan.order.is_empty(),
        )?;
        let stage = Stage::start(&parent, self)?;
        receipt.selection.config_files(&stage.0, &plan, cat, true)?;
        let tree = stage.0.join("tree");
        fs::create_dir(&tree)?;
        for name in &plan.order {
            let package = cat.package(name)?;
            copy_manifest(cat, name, &stage.0, &self.keys)?;
            for f in &package.manifest.files {
                storage::materialize(
                    self,
                    Use::Tree,
                    f,
                    &package.source.join("objects").join(&f.sha256),
                    &tree.join(&f.path),
                )?;
            }
        }
        write_new(&stage.0.join("receipt.json"), &encoded, 0o444)?;
        write_new(&stage.0.join(".managed"), id.as_bytes(), 0o444)?;
        write_new(&stage.0.join(".candidate"), id.as_bytes(), 0o444)?;
        let next = self.inspect_path(&stage.0, &id, hw, true)?;
        self.provision(&next, hw, false)?;
        self.interrupt("before-stage");
        stage.finish(&parent.join(&id))?;
        self.interrupt("after-stage");
        if let Err(e) = self.activate(event, &next, old, hw) {
            if !self.pending()? && parent.join(&id).is_dir() {
                self.cleanup_candidate(&id, false)?;
            }
            return Err(e);
        }
        Ok(json!({"generation":id,"previous":old,"plan":plan,"changed":true}))
    }

    pub fn change(&self, action: &str, args: &[String], hw: &Hardware) -> Result<Value> {
        let _lock = self.lock(Operation::Components)?;
        let prior = self.pointer("current")?;
        let cat = self.catalogue()?;
        let active = self.current(hw, true)?;
        let mut selection = active.receipt.selection.clone();
        let mut requested = Names::new();
        for spec in args {
            let name = spec.split('@').next().ok_or("invalid_name")?;
            if !catalogue::token(name) || !requested.insert(name.to_owned()) {
                return fail("invalid_request");
            }
            let existing = selection
                .roots
                .iter()
                .find(|id| id.starts_with(&format!("{name}@")))
                .cloned();
            match action {
                "install" => {
                    let id = cat.select(spec, hw)?;
                    if existing.is_some_and(|prior| prior != id) {
                        return fail("use_update");
                    }
                    selection.roots.insert(id);
                }
                "update" => {
                    let prev = existing.ok_or("not_installed_root")?;
                    let id = cat.select(spec, hw)?;
                    if catalogue::version(catalogue::split(&prev)?.1)?
                        > catalogue::version(catalogue::split(&id)?.1)?
                    {
                        return fail("use_rollback");
                    }
                    selection.roots.remove(&prev);
                    selection.roots.insert(id);
                }
                "remove" => {
                    if spec != name {
                        return fail("remove_by_name");
                    }
                    selection
                        .roots
                        .remove(&existing.ok_or("not_installed_root")?);
                }
                _ => return fail("usage"),
            }
        }
        if action == "remove" {
            let plan = cat.resolve(selection.roots.clone(), hw)?;
            if plan
                .order
                .iter()
                .any(|id| requested.contains(id.split('@').next().unwrap()))
            {
                return fail("still_required");
            }
        }
        if selection == active.receipt.selection {
            return Ok(json!({"changed":false,"generation":prior}));
        }
        self.commit(selection, &cat, hw, prior.as_deref(), action)
    }
    pub fn rollback(&self, hw: &Hardware) -> Result<Value> {
        let _lock = self.lock(Operation::Recovery)?;
        self.rollback_locked(hw)
    }
    pub fn rollback_locked(&self, hw: &Hardware) -> Result<Value> {
        let target = self.pointer("previous")?.ok_or("no_previous_generation")?;
        let next = self.inspect(&target, hw, true)?;
        let prior = self.pointer("current")?;
        self.activate("rollback", &next, prior.as_deref(), hw)?;
        Ok(json!({"generation":target,"previous":prior}))
    }
}

impl Context {
    pub fn history(&self, hw: &Hardware) -> Result<Value> {
        let mut entries = BTreeMap::new();
        for e in fs::read_dir(self.state.join("generations"))? {
            let e = e?;
            let id = e.file_name().to_string_lossy().to_string();
            if generation(&id).is_err() {
                continue;
            }
            let info = match self.inspect(&id, hw, false) {
                Ok(a) => {
                    json!({"metadata_valid":true,"profile":a.receipt.selection.profile,"roots":a.receipt.selection.roots})
                }
                Err(_) => json!({"metadata_valid":false}),
            };
            entries.insert(id, info);
        }
        Ok(
            json!({"current":self.pointer("current")?,"previous":self.pointer("previous")?,"generations":entries,"storage":self.space_report()?}),
        )
    }

    fn rebuild_previous(&self, id: &str, prior: Option<&str>, hw: &Hardware) -> Result<Value> {
        let before = self.inspect(id, hw, false)?;
        let cat = self.catalogue()?;
        self.detach_corrupt(&before, &cat)?;
        self.stop_managed()?;
        let mut report = self.commit(before.receipt.selection, &cat, hw, prior, "recover-copy")?;
        report["recovered"] = json!("verified_cache");
        Ok(report)
    }

    pub fn recover_locked(&self, mode: &str, hw: &Hardware) -> Result<Value> {
        let prior = self.pointer("current").unwrap_or(None);
        if mode == "auto" {
            if let Ok(Some(id)) = self.pointer("previous") {
                if let Ok(a) = self.inspect(&id, hw, true) {
                    if self
                        .activate("recover-auto", &a, prior.as_deref(), hw)
                        .is_ok()
                    {
                        return Ok(json!({"generation":id,"recovered":"previous"}));
                    }
                } else if let Ok(report) = self.rebuild_previous(&id, prior.as_deref(), hw) {
                    return Ok(report);
                }
            }
        } else if mode != "safe" {
            let a = self.inspect(mode, hw, true)?;
            self.activate("recover", &a, prior.as_deref(), hw)?;
            return Ok(json!({"generation":mode,"recovered":"explicit"}));
        }
        self.stop_managed()?;
        if let Some(id) = prior.as_ref().filter(|id| {
            self.inspect(id, hw, true)
                .is_ok_and(|a| a.receipt.selection == Selection::safe())
        }) {
            self.audit("recover-safe", id, None)?;
            return Ok(
                json!({"generation":id,"plan":Catalogue::default().resolve(Names::new(),hw)?,"changed":false}),
            );
        }
        self.commit(
            Selection::safe(),
            &Catalogue::default(),
            hw,
            prior.as_deref(),
            "recover-safe",
        )
    }
}
