//! Signed immutable generations. All writers hold an exclusive flock. Atomic
//! replacement of "current" is the single publication point for a component set.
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

struct Stage(PathBuf);
impl Stage {
    fn start(parent: &Path) -> Result<Self> {
        let dir = parent.join(".preparing");
        if dir.try_exists()? {
            checked_dir(&dir)?;
            fs::remove_dir_all(&dir)?;
        }
        fs::create_dir(&dir)?;
        fs::set_permissions(&dir, Permissions::from_mode(0o700))?;
        fs::create_dir(dir.join("manifests"))?;
        Ok(Self(dir))
    }
    fn finish(self, dest: &Path) -> Result<()> {
        if dest.try_exists()? {
            return fail("existing_generation");
        }
        fs::set_permissions(&self.0, Permissions::from_mode(0o755))?;
        sync_dirs(&self.0)?;
        fs::rename(&self.0, dest)?;
        sync_dir(dest.parent().ok_or("missing_parent")?)
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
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
        ensure_dir(&self.state.join("generations"))?;
        Ok(lock)
    }
    pub fn audit(&self, event: &str, id: &str, previous: Option<&str>) -> Result<()> {
        let mut f = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.state.join("audit.jsonl"))?;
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
        let active = self.catalogue()?;
        let mut objects = Names::new();
        let parent = self.state.join("catalogue");
        ensure_dir(&parent)?;
        let stage = Stage::start(&parent)?;
        fs::create_dir(stage.0.join("objects"))?;
        let mut ids = Registry::new();
        for (id, p) in &incoming.packages {
            if let Some(old) = active.packages.get(id) {
                if p.digest != old.digest {
                    return fail("conflicting_manifest");
                }
            }
            copy_manifest(&incoming, id, &stage.0, &self.keys)?;
            ids.insert(id.clone(), p.digest.clone());
            for f in &p.manifest.files {
                if objects.insert(f.sha256.clone()) {
                    let rel = format!("objects/{}", f.sha256);
                    if !fs::symlink_metadata(path.join("objects"))?.is_dir() {
                        return fail("invalid_source");
                    }
                    copy_verified(f, &path.join(&rel), &stage.0.join(&rel), 0o444)?;
                }
            }
        }
        let digest = crypto::hash(&serde_json::to_vec(&ids)?)?;
        let dest = parent.join(&digest);
        if !dest.try_exists()? {
            stage.finish(&dest)?;
            self.audit("import", &digest, None)?;
        }
        Ok(json!({"catalogue":digest,"packages":ids.len(),"objects":objects.len()}))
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
    fn point(&self, name: &str, id: &str) -> Result<()> {
        generation(id)?;
        let pending = self.state.join(".pending");
        if pending.is_symlink() {
            fs::remove_file(&pending)?;
        }
        symlink(format!("generations/{id}"), &pending)?;
        fs::rename(pending, self.state.join(name))?;
        sync_dir(&self.state)
    }
    fn activate(&self, event: &str, new: &Active, old: Option<&str>, hw: &Hardware) -> Result<()> {
        let id = &new.receipt.generation;
        let former = old.and_then(|prior| self.inspect(prior, hw, true).ok());
        self.provision(new, hw, false)?;
        self.audit("prepared", id, old)?;
        if let Some(prior) = old {
            self.point("previous", prior)?;
        }
        self.point("current", id)?;
        let result = self
            .provision(new, hw, true)
            .and_then(|_| self.transition_services(former.as_ref(), new));
        if let Err(e) = result {
            if let Some(prior) = old {
                self.point("current", prior)?;
                if let Some(before) = former.as_ref() {
                    if self.transition_services(Some(new), before).is_err() {
                        self.audit("service_recovery_required", prior, Some(id))?;
                        return fail("service_recovery_required");
                    }
                }
            } else {
                fs::remove_file(self.state.join("current"))?;
                sync_dir(&self.state)?;
            }
            self.audit("activation_reverted", id, old)?;
            return Err(e);
        }
        self.audit(event, id, old)
    }
    pub fn inspect(&self, id: &str, hw: &Hardware, full: bool) -> Result<Active> {
        generation(id)?;
        let folder = self.state.join("generations").join(id);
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
        self.inspect(
            &self.pointer("current")?.ok_or("not_initialized")?,
            hw,
            full,
        )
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
        let stage = Stage::start(&parent)?;
        selection.config_files(&stage.0, &plan, cat, true)?;
        let mut packages = Registry::new();
        let tree = stage.0.join("tree");
        fs::create_dir(&tree)?;
        for name in &plan.order {
            let package = cat.package(name)?;
            copy_manifest(cat, name, &stage.0, &self.keys)?;
            packages.insert(name.clone(), package.digest.clone());
            for f in &package.manifest.files {
                copy_verified(
                    f,
                    &package.source.join("objects").join(&f.sha256),
                    &tree.join(&f.path),
                    mode(f),
                )?;
            }
        }
        let receipt = Receipt {
            schema: 1,
            generation: id.clone(),
            previous: old.map(str::to_owned),
            selection,
            packages,
        };
        write_new(
            &stage.0.join("receipt.json"),
            &serde_json::to_vec(&receipt)?,
            0o444,
        )?;
        let next = self.inspect_path(&stage.0, &id, hw, true)?;
        self.provision(&next, hw, false)?;
        stage.finish(&parent.join(&id))?;
        self.activate(event, &next, old, hw)?;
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
            json!({"current":self.pointer("current")?,"previous":self.pointer("previous")?,"generations":entries}),
        )
    }

    pub fn recover_locked(&self, mode: &str, hw: &Hardware) -> Result<Value> {
        let prior = self.pointer("current").unwrap_or(None);
        if mode == "auto" {
            if let Ok(Some(id)) = self.pointer("previous") {
                if let Ok(a) = self.inspect(&id, hw, true) {
                    if self.activate("recover", &a, prior.as_deref(), hw).is_ok() {
                        return Ok(json!({"generation":id,"recovered":"previous"}));
                    }
                }
            }
        } else if mode != "safe" {
            let a = self.inspect(mode, hw, true)?;
            self.activate("recover", &a, prior.as_deref(), hw)?;
            return Ok(json!({"generation":mode,"recovered":"explicit"}));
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
