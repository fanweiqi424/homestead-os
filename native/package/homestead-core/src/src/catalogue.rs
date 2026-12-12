use crate::{crypto, fail, read_file, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub const ABI: &str = "x86_64-linux-gnu";
pub const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
pub const MAX_OBJECT: u64 = 512 * 1024 * 1024;
pub type Names = BTreeSet<String>;
pub type Registry = BTreeMap<String, String>;

pub fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c))
}
pub fn checksum(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
pub fn version(s: &str) -> Result<[u32; 3]> {
    let mut result = [0; 3];
    let mut parts = s.split('.');
    for item in &mut result {
        let p = parts.next().ok_or("invalid_version")?;
        *item = p.parse().map_err(|_| "invalid_version")?;
        if item.to_string() != p {
            return fail("invalid_version");
        }
    }
    if parts.next().is_some() {
        return fail("invalid_version");
    }
    Ok(result)
}
pub fn split(id: &str) -> Result<(&str, &str)> {
    let (name, v) = id.split_once('@').ok_or("exact_version_required")?;
    if !token(name) {
        return fail("invalid_name");
    }
    version(v)?;
    Ok((name, v))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileSpec {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub executable: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub name: String,
    pub version: String,
    pub abi: String,
    pub kind: String,
    pub capabilities: Vec<String>,
    pub dependencies: Vec<String>,
    pub files: Vec<FileSpec>,
    #[serde(default)]
    pub cpu_flags: Vec<String>,
    #[serde(default)]
    pub pci_ids: Vec<String>,
    #[serde(default)]
    pub kernel: Option<String>,
    #[serde(default)]
    pub modules: Vec<String>,
    #[serde(default)]
    pub settings: BTreeMap<String, Vec<String>>,
}
fn unique_valid(v: &[String], check: impl Fn(&str) -> bool) -> bool {
    v.len() <= 256
        && v.iter().collect::<BTreeSet<_>>().len() == v.len()
        && v.iter().all(|s| check(s))
}

pub fn safe_path(path: &str) -> bool {
    path.len() <= 512
        && path.split('/').count() <= 32
        && path.split('/').all(|s| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.len() <= 200
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"+_.-".contains(&c))
        })
}
fn pci_id(s: &str) -> bool {
    s.len() == 9
        && s.as_bytes()[4] == b':'
        && s.bytes()
            .enumerate()
            .all(|(i, c)| i == 4 || (c.is_ascii_hexdigit() && !c.is_ascii_uppercase()))
}
impl Manifest {
    pub fn id(&self) -> String {
        format!("{}@{}", self.name, self.version)
    }
    pub fn validate(&self) -> Result<()> {
        let id = self.id();
        split(&id)?;
        if self.schema != 1
            || self.abi != ABI
            || !matches!(
                self.kind.as_str(),
                "tool"
                    | "library"
                    | "driver"
                    | "firmware"
                    | "toolchain"
                    | "service"
                    | "profile"
                    | "configuration"
            )
            || self.capabilities.is_empty()
            || !unique_valid(&self.capabilities, token)
            || !unique_valid(&self.dependencies, |id| split(id).is_ok())
            || !unique_valid(&self.cpu_flags, |s| {
                !s.is_empty()
                    && s.len() <= 64
                    && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
            || !unique_valid(&self.pci_ids, pci_id)
            || !unique_valid(&self.modules, |s| token(s) && !s.contains('.'))
            || self.settings.len() > 128
            || self.settings.iter().any(|(k, v)| {
                !crate::managed::valid_setting(k)
                    || v.is_empty()
                    || !unique_valid(v, crate::managed::valid_value)
            })
            || (self.kind == "profile"
                && (self.name == "auto"
                    || self.name == "safe"
                    || (self.pci_ids.is_empty() && self.cpu_flags.is_empty())))
            || self
                .kernel
                .as_ref()
                .is_some_and(|k| !safe_path(k) || k.contains('/'))
            || self.files.len() > 65536
        {
            return fail("invalid_manifest");
        }
        if (self.kind == "driver"
            && (self.pci_ids.is_empty() || self.kernel.is_none() || self.modules.is_empty()))
            || (self.kind != "driver" && !self.modules.is_empty())
            || (self.kind == "firmware"
                && (self.pci_ids.is_empty() || self.files.is_empty() || self.kernel.is_none()))
        {
            return fail("invalid_driver_binding");
        }
        let mut paths = Names::new();
        for f in &self.files {
            let (area, rest) = f.path.split_once('/').ok_or("invalid_payload_path")?;
            let allowed = match area {
                "bin" => token(rest) && f.executable,
                "lib" | "share" => true,
                "sdk" => self.kind == "toolchain",
                "etc" => rest.starts_with(&format!("{}/", self.name)) && !f.executable,
                "services" => rest == self.name && self.kind == "service" && f.executable,
                "firmware" => self.kind == "firmware" && !f.executable,
                _ => false,
            };
            if !allowed
                || !safe_path(&f.path)
                || !checksum(&f.sha256)
                || f.size > MAX_OBJECT
                || !paths.insert(f.path.clone())
                || (self.kind == "firmware" && area != "firmware")
            {
                return fail("invalid_payload");
            }
        }
        if self.kind == "service" && !paths.contains(&format!("services/{}", self.name)) {
            return fail("missing_service");
        }
        Ok(())
    }
}

#[derive(Default, Debug)]
pub struct Hardware {
    pub flags: Names,
    pub pci: Names,
    pub kernel: String,
}
impl Hardware {
    pub fn compatible(&self, m: &Manifest) -> bool {
        m.cpu_flags.iter().all(|flag| self.flags.contains(flag))
            && (m.pci_ids.is_empty() || m.pci_ids.iter().any(|id| self.pci.contains(id)))
            && m.kernel.as_ref().is_none_or(|k| k == &self.kernel)
    }
}

#[derive(Debug)]
pub struct Package {
    pub manifest: Manifest,
    pub digest: String,
    pub manifest_len: u64,
    pub source: PathBuf,
}

#[derive(Default)]
pub struct Catalogue {
    pub packages: BTreeMap<String, Package>,
}

#[derive(Debug, Serialize)]
pub struct Plan {
    pub roots: Names,
    pub order: Vec<String>,
    pub capabilities: Registry,
    pub bytes: u64,
}

impl Catalogue {
    pub fn load(&mut self, dir: &Path, keys: &[Vec<u8>]) -> Result<()> {
        let manifests = dir.join("manifests");
        let mut total: u64 = self.packages.values().map(|p| p.manifest_len).sum();
        for entry in fs::read_dir(&manifests)? {
            let file = entry?.path();
            if file.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let id = file
                .file_stem()
                .and_then(|n| n.to_str())
                .ok_or("invalid_id")?;
            split(id)?;
            let raw = read_file(&file, MAX_MANIFEST)?;
            if total + raw.len() as u64 > 64 * 1024 * 1024 && !self.packages.contains_key(id) {
                return fail("catalogue_limit");
            }
            let sig = read_file(&file.with_extension("sig"), 64)?;
            if !keys
                .iter()
                .any(|key| crypto::verify(key, &sig, &raw).is_ok())
            {
                return fail("invalid_signature");
            }
            let manifest: Manifest =
                serde_json::from_slice(&raw).map_err(|_| "invalid_manifest")?;
            manifest.validate()?;
            if manifest.id() != id {
                return fail("identity_mismatch");
            }
            let digest = crypto::hash(&raw)?;
            if let Some(prior) = self.packages.get(id) {
                if prior.digest != digest {
                    return fail("conflicting_manifest");
                }
                continue;
            }
            if self.packages.len() >= 4096 {
                return fail("catalogue_limit");
            }
            total += raw.len() as u64;
            self.packages.insert(
                id.to_owned(),
                Package {
                    manifest,
                    digest,
                    manifest_len: raw.len() as u64,
                    source: dir.to_path_buf(),
                },
            );
        }
        Ok(())
    }

    pub fn package(&self, id: &str) -> Result<&Package> {
        self.packages
            .get(id)
            .ok_or_else(|| "missing_dependency".into())
    }

    pub fn select(&self, spec: &str, hw: &Hardware) -> Result<String> {
        if spec.contains('@') {
            split(spec)?;
            if !hw.compatible(&self.package(spec)?.manifest) {
                return fail("incompatible_hardware");
            }
            return Ok(spec.into());
        }
        if !token(spec) {
            return fail("invalid_name");
        }
        self.packages
            .values()
            .filter(|p| p.manifest.name == spec && hw.compatible(&p.manifest))
            .max_by_key(|p| version(&p.manifest.version).expect("validated version"))
            .map(|p| p.manifest.id())
            .ok_or_else(|| "no_compatible_version".into())
    }
    pub fn resolve(&self, roots: Names, hw: &Hardware) -> Result<Plan> {
        struct Solver<'a> {
            cat: &'a Catalogue,
            hw: &'a Hardware,
            versions: Registry,
            stack: Names,
            paths: Names,
            plan: Plan,
        }
        impl Solver<'_> {
            fn visit(&mut self, id: &str) -> Result<()> {
                if self.stack.contains(id) {
                    return fail("dependency_cycle");
                }
                if self.stack.len() >= 128 {
                    return fail("dependency_depth");
                }
                let m = &self.cat.package(id)?.manifest;
                if !self.hw.compatible(m) {
                    return fail("incompatible_hardware");
                }
                if let Some(prior) = self.versions.get(&m.name) {
                    if prior != id {
                        return fail("version_conflict");
                    }
                    return Ok(());
                }
                self.stack.insert(id.to_owned());
                self.versions.insert(m.name.clone(), id.to_owned());
                let mut deps = m.dependencies.clone();
                deps.sort();
                for dep in deps {
                    self.visit(&dep)?;
                }
                self.stack.remove(id);
                for cap in &m.capabilities {
                    if self
                        .plan
                        .capabilities
                        .insert(cap.clone(), id.to_owned())
                        .is_some()
                    {
                        return fail("capability_conflict");
                    }
                }
                for f in &m.files {
                    if !self.paths.insert(f.path.clone()) {
                        return fail("path_conflict");
                    }
                    self.plan.bytes = self.plan.bytes.checked_add(f.size).ok_or("size_overflow")?;
                }
                self.plan.order.push(id.to_owned());
                Ok(())
            }
        }
        let mut s = Solver {
            cat: self,
            hw,
            versions: Registry::new(),
            stack: Names::new(),
            paths: Names::new(),
            plan: Plan {
                roots: roots.clone(),
                order: Vec::new(),
                capabilities: Registry::new(),
                bytes: 0,
            },
        };
        for id in roots {
            s.visit(&id)?;
        }
        for path in &s.paths {
            for (i, _) in path.match_indices('/') {
                if s.paths.contains(&path[..i]) {
                    return fail("path_conflict");
                }
            }
        }
        Ok(s.plan)
    }
}
