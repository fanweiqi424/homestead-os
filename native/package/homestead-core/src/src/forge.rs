//! Reviewed native recipes only. An upstream hit never authorizes executable code.
mod discovery;
mod integration;
pub(crate) mod worker;
use crate::{
    auth::Operation,
    catalogue::{Catalogue, Hardware, Manifest, Names, Package, Plan},
    crypto, fail, read_file,
    store::{Active, Selection},
    Context, Result,
};
use homestead_core::{
    authority::{Binomial, Dot, Tool},
    private,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::PathBuf};

// Only compiled-in reviews can select code. Detached metadata is compared
// with one fully expanded recipe, never interpreted as compiler arguments.
const BOOK: &[u8] = include_bytes!("forge/recipe.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    common: serde_json::Map<String, Value>,
    recipes: Vec<serde_json::Map<String, Value>>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum Input {
    Binomial(Binomial),
    Dot(Dot),
}
impl Input {
    fn valid(&self, tool: Tool) -> bool {
        match self {
            Self::Binomial(p) => tool == Tool::ForgeBinomial && p.valid(),
            Self::Dot(p) => tool == Tool::ForgeDot && p.valid(),
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    input: Input,
    expected: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    schema: u8,
    component: String,
    source: String,
    capability: String,
    source_capability: String,
    package: String,
    project: String,
    homepage: String,
    archive: String,
    archive_prefix: String,
    archive_url: String,
    download_url: String,
    archive_bytes: u64,
    archive_sha256: String,
    license: String,
    license_files: Vec<String>,
    members: BTreeMap<String, String>,
    directory: String,
    adapters: BTreeMap<String, String>,
    units: Vec<String>,
    sdk: String,
    sdk_sha256: String,
    flags: Vec<String>,
    binary_sha256: String,
    binary_bytes: u64,
    index_sha256: String,
    tool: Tool,
    cases: Vec<Case>,
    benchmark: usize,
}

fn recipes() -> Result<Vec<Recipe>> {
    let book: Book = serde_json::from_slice(BOOK)?;
    if !(1..=32).contains(&book.recipes.len()) {
        return fail("invalid_recipe");
    }
    let mut components = Names::new();
    let mut packages = Names::new();
    let mut sources = Names::new();
    book.recipes
        .into_iter()
        .map(|mut row| {
            for (name, value) in &book.common {
                if row.insert(name.clone(), value.clone()).is_some() {
                    return fail("recipe_override");
                }
            }
            let pin: Recipe = serde_json::from_value(Value::Object(row))?;
            if !components.insert(pin.component.clone())
                || !packages.insert(pin.package.clone())
                || !sources.insert(pin.source.clone())
            {
                return fail("duplicate_recipe");
            }
            pin.validate()?;
            Ok(pin)
        })
        .collect()
}

fn select<'a>(pins: &'a [Recipe], component: &str) -> Result<&'a Recipe> {
    pins.iter()
        .find(|p| p.component == component)
        .ok_or_else(|| "unreviewed_component".into())
}

impl Recipe {
    fn validate(&self) -> Result<()> {
        use crate::catalogue::{safe_path, split, token};
        split(&self.component)?;
        split(&self.source)?;
        split(&self.sdk)?;
        if self.schema != 1
            || !token(&self.package)
            || !safe_path(&self.directory)
            || !token(&self.capability)
            || !token(&self.source_capability)
            || self.license_files.is_empty()
            || self
                .license_files
                .iter()
                .any(|k| !self.members.contains_key(k))
            || self.members.keys().any(|k| !safe_path(k))
            || self.adapters.is_empty()
            || self.adapters.keys().any(|name| {
                !token(name)
                    || self
                        .members
                        .contains_key(&format!("{}/{name}", self.directory))
            })
            || self.units.is_empty()
            || self.units.iter().any(|u| {
                !token(u)
                    || !u.ends_with(".c")
                    || !(self.adapters.contains_key(u)
                        || self
                            .members
                            .contains_key(&format!("{}/{u}", self.directory)))
            })
            || !(1..=131064).contains(&self.binary_bytes)
            || !(1..=16).contains(&self.cases.len())
            || self.benchmark >= self.cases.len()
            || self.cases.iter().any(|case| !case.input.valid(self.tool))
        {
            return fail("invalid_recipe");
        }
        Ok(())
    }
    fn prefix(&self) -> String {
        format!("share/forge/{}/", self.package)
    }
    fn executable(&self) -> Result<String> {
        Ok(format!(
            "bin/{}",
            crate::catalogue::split(&self.component)?.0
        ))
    }
    fn digest(&self) -> Result<String> {
        // serde_json's sorted object keys match the packager's canonical encoding.
        crypto::hash(&serde_json::to_vec(&serde_json::to_value(self)?)?)
    }
    fn screen(&self, rules: &homestead_core::content::Rules) -> Result<()> {
        let digest = self.digest()?;
        rules.allow_digests(
            [
                self.archive_sha256.as_str(),
                self.binary_sha256.as_str(),
                self.sdk_sha256.as_str(),
                &digest,
            ]
            .into_iter()
            .chain(
                self.members
                    .values()
                    .chain(self.adapters.values())
                    .map(String::as_str),
            ),
        )
    }
    fn verify_binary(&self, binary: &[u8]) -> Result<()> {
        if binary.len() as u64 != self.binary_bytes || crypto::hash(binary)? != self.binary_sha256 {
            return fail("forge_binary_pin");
        }
        Ok(())
    }
    fn approval(&self, ctx: &Context) -> Result<Package> {
        let mut approved = Catalogue::default();
        approved.load(&ctx.base.join("forge"), &ctx.keys)?;
        self.take_approval(&mut approved)
    }
    fn take_approval(&self, approved: &mut Catalogue) -> Result<Package> {
        let p = approved
            .packages
            .remove(&self.component)
            .ok_or("missing_approval")?;
        let m = &p.manifest;
        if !plain(m)
            || m.kind != "tool"
            || m.capabilities != [self.capability.as_str()]
            || m.dependencies != [self.source.as_str()]
            || m.cpu_flags != ["sse2"]
            || m.files.len() != 1
            || m.files[0].path != self.executable()?
            || !m.files[0].executable
            || m.files[0].sha256 != self.binary_sha256
            || m.files[0].size != self.binary_bytes
        {
            return fail("approval_mismatch");
        }
        Ok(p)
    }
    // The detached signature authenticates the manifest. The independent
    // recipe also binds source paths, notices and adapter to this exact job.
    fn check_source(&self, p: &Package, payloads: bool) -> Result<()> {
        let m = &p.manifest;
        if m.id() != self.source
            || !plain(m)
            || m.kind != "library"
            || m.capabilities != [self.source_capability.as_str()]
            || !m.dependencies.is_empty()
            || !m.cpu_flags.is_empty()
            || m.files.len() != self.members.len() + self.adapters.len() + 1
        {
            return fail("source_pin");
        }
        let mut expected = self.members.clone();
        for (name, digest) in &self.adapters {
            expected.insert(format!("{}/{name}", self.directory), digest.clone());
        }
        expected.insert("recipe.json".into(), self.digest()?);
        let prefix = self.prefix();
        for file in &m.files {
            let key = file.path.strip_prefix(&prefix).ok_or("source_pin")?;
            if file.executable
                || !(1..=131072).contains(&file.size)
                || expected.remove(key).as_ref() != Some(&file.sha256)
            {
                return fail("source_pin");
            }
            if payloads {
                let bytes = read_file(&p.source.join("objects").join(&file.sha256), file.size)?;
                if bytes.len() as u64 != file.size || crypto::hash(&bytes)? != file.sha256 {
                    return fail("source_integrity");
                }
            }
        }
        Ok(())
    }
}
fn plain(m: &Manifest) -> bool {
    m.pci_ids.is_empty() && m.kernel.is_none() && m.modules.is_empty() && m.settings.is_empty()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: u8,
    action: RequestAction,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum RequestAction {
    Discover {
        query: String,
    },
    Plan {
        component: String,
    },
    Acquire {
        component: String,
        archive_sha256: String,
        license: String,
    },
    Integrate {
        component: String,
        plan_sha256: String,
        job: String,
        limits: homestead_core::resources::Limits,
    },
    Status {},
    Cancel {
        job: String,
    },
    Rollback {
        generation: String,
    },
}

// Build inputs are a distinct graph. Never install the compiler or change
// the active selection in order to run a build.
struct Resolved {
    cat: Catalogue,
    active: Active,
    selection: Selection,
    runtime: Plan,
    build: Option<Plan>,
    reuse: bool,
}
impl Resolved {
    fn fingerprint(&self, pin: &Recipe) -> Result<String> {
        crypto::hash(&serde_json::to_vec(&(
            "homestead.forge.plan.v1",
            pin.digest()?,
            &self.active.receipt.generation,
            &self.active.receipt.packages,
            &self.cat.package(&pin.source)?.digest,
            &self.cat.package(&pin.component)?.digest,
            &self.runtime,
            &self.build,
        ))?)
    }
    fn report(&self, pin: &Recipe) -> Result<Value> {
        Ok(
            json!({"component":pin.component,"generation":self.active.receipt.generation,
            "plan_sha256":self.fingerprint(pin)?,
            "license":pin.license,"archive_sha256":pin.archive_sha256,
            "binary_sha256":pin.binary_sha256,"source":pin.source,
            "runtime":self.runtime,"build":self.build,"reuse":self.reuse,
            "roots":self.selection.roots,"signed_packages":self.cat.packages.len()}),
        )
    }
}

impl Context {
    fn screen_forge(&self, pin: &Recipe) -> Result<()> {
        use homestead_core::content::{Rules, POLICY};
        let file = self.root.join(POLICY.trim_start_matches('/'));
        // Provisioning creates the policy before activating the first vault.
        // Losing the policy afterwards must never reset the denylist.
        if file.try_exists()?
            || file.is_symlink()
            || file.with_file_name("volume.luks").try_exists()?
        {
            pin.screen(&Rules::load(&file)?)?;
        }
        Ok(())
    }
    fn forge_media(&self) -> Result<PathBuf> {
        let path = self.root.join("run/homestead-sdk");
        if !path.is_dir() || path.canonicalize()? != path {
            return fail("media_required");
        }
        #[cfg(not(feature = "fixture"))]
        {
            let mounts = fs::read_to_string("/proc/self/mountinfo")?;
            let valid = mounts.lines().any(|line| {
                let fields: Vec<_> = line.split_ascii_whitespace().collect();
                fields.get(4) == Some(&"/run/homestead-sdk")
                    && fields.get(5).is_some_and(|options| {
                        ["ro", "nodev", "nosuid", "noexec"]
                            .iter()
                            .all(|v| options.split(',').any(|o| o == *v))
                    })
            });
            if !valid {
                return fail("unsafe_media");
            }
        }
        Ok(path)
    }
    fn resolve_forge(&self, pin: &Recipe, hw: &Hardware) -> Result<Resolved> {
        let mut cat = self.catalogue()?;
        let active = self.current(hw, true)?;
        let approved = pin.approval(self)?;
        pin.check_source(
            cat.packages.get(&pin.source).ok_or("source_required")?,
            true,
        )?;
        let reuse = if let Some(cached) = cat.packages.get(&pin.component) {
            if cached.digest != approved.digest {
                return fail("approval_mismatch");
            }
            true
        } else {
            cat.packages.insert(pin.component.clone(), approved);
            false
        };
        let mut selection = active.receipt.selection.clone();
        selection.roots.insert(pin.component.clone());
        let runtime = cat.resolve(selection.roots.clone(), hw)?;
        selection.check_profile(&runtime, &cat, hw)?;
        // Existing roots, their dependencies and bindings must not drift.
        for (id, digest) in &active.receipt.packages {
            if &cat.package(id)?.digest != digest {
                return fail("manifest_changed");
            }
        }
        let build = if reuse {
            None
        } else {
            if !cat.packages.contains_key(&pin.sdk) {
                let mut sdk = Catalogue::default();
                sdk.load(&self.forge_media()?, &self.keys)?;
                let package = sdk.packages.remove(&pin.sdk).ok_or("missing_compiler")?;
                cat.packages.insert(pin.sdk.clone(), package);
            }
            if cat.package(&pin.sdk)?.digest != pin.sdk_sha256 {
                return fail("compiler_pin");
            }
            Some(cat.resolve(Names::from([pin.sdk.clone(), pin.source.clone()]), hw)?)
        };
        Ok(Resolved {
            cat,
            active,
            selection,
            runtime,
            build,
            reuse,
        })
    }
    fn forge_owner(&self) -> Result<()> {
        crate::auth::mutation(Operation::Components)?;
        if fs::read_to_string(self.root.join("proc/cmdline"))?
            .split_ascii_whitespace()
            .any(|s| s == "homestead.recovery=safe")
        {
            return fail("safe_recovery");
        }
        Ok(())
    }
    pub fn forge(&self, hw: &Hardware) -> Result<Value> {
        let request: Request =
            serde_json::from_slice(&private::stdin(4096)?).map_err(|_| "invalid_forge_request")?;
        if request.schema != 1 {
            return fail("invalid_forge_request");
        }
        let pins = recipes()?;
        match request.action {
            RequestAction::Discover { query } => self.discover(&pins, hw, &query),
            RequestAction::Plan { component } => {
                let pin = select(&pins, &component)?;
                self.resolve_forge(pin, hw)?.report(pin)
            }
            RequestAction::Integrate {
                component,
                plan_sha256,
                job,
                limits,
            } => {
                self.forge_owner()?;
                let pin = select(&pins, &component)?;
                self.integrate(pin, hw, &plan_sha256, job, limits)
            }
            RequestAction::Status {} => {
                self.forge_owner()?;
                self.forge_status()
            }
            RequestAction::Cancel { job } => {
                self.forge_owner()?;
                self.cancel_forge(&job)
            }
            RequestAction::Rollback { generation } => {
                self.forge_owner()?;
                self.undo_forge(&pins, hw, &generation)
            }
            RequestAction::Acquire {
                component,
                archive_sha256,
                license,
            } => {
                self.forge_owner()?;
                let pin = select(&pins, &component)?;
                if archive_sha256 != pin.archive_sha256 || license != pin.license {
                    return fail("approval_mismatch");
                }
                self.screen_forge(pin)?;
                let _lock = self.lock(Operation::Catalogue)?;
                let approved = pin.approval(self)?;
                if !hw.compatible(&approved.manifest) {
                    return fail("incompatible_hardware");
                }
                if let Some(p) = self.catalogue()?.packages.get(&pin.source) {
                    pin.check_source(p, true)?;
                    return Ok(json!({"source":pin.source,"manifest":p.digest,"cached":true}));
                }
                let media = self.forge_media()?.join("forge").join(&pin.package);
                let acquired = self.import_locked(&media, |cat| {
                    if cat.packages.len() != 1 {
                        return fail("source_pin");
                    }
                    pin.check_source(cat.package(&pin.source)?, false)
                })?;
                Ok(json!({"source":pin.source,"acquired":acquired,"cached":false}))
            }
        }
    }
}
