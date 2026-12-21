//! Project a protected policy onto actual Linux limits. No paths, syscalls,
//! unit properties or driver parameters come from model output.
use crate::{crypto, fail, private, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const MIB: u64 = 1 << 20;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Render {
    pub minor: u16,
    pub fingerprint: String,
}
impl Render {
    pub fn path(&self) -> String {
        format!("/dev/dri/renderD{}", self.minor)
    }
    fn valid(&self) -> bool {
        (128..=191).contains(&self.minor) && private::digest(&self.fingerprint)
    }
    fn inspect(minor: u16) -> Result<Self> {
        if !(128..=191).contains(&minor) {
            return fail("render_minor");
        }
        let sys = fs::canonicalize(format!("/sys/class/drm/renderD{minor}"))?;
        if !sys.starts_with("/sys/devices")
            || fs::read_to_string(sys.join("dev"))?.trim() != format!("226:{minor}")
        {
            return fail("render_identity");
        }
        let driver = fs::canonicalize(sys.join("device/driver"))?;
        let modalias = private::limited(fs::File::open(sys.join("device/modalias"))?, 4096)?;
        // The owner pins this local kernel path, bound driver and device
        // description, rather than granting every node at a reused minor.
        let fingerprint = crypto::hash(&serde_json::to_vec(&(
            "homestead.drm.v1",
            sys,
            driver,
            modalias,
        ))?)?;
        Ok(Self { minor, fingerprint })
    }
    pub fn available() -> Vec<Self> {
        (128..=191)
            .filter_map(|minor| Self::inspect(minor).ok())
            .collect()
    }
    pub fn check(&self) -> Result<()> {
        if !self.valid() || !Self::inspect(self.minor).is_ok_and(|v| v == *self) {
            return fail("accelerator_changed");
        }
        Ok(())
    }
    fn verify_access(&self) -> Result<()> {
        self.check()?;
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.path())?;
        let m = f.metadata()?;
        if !m.file_type().is_char_device()
            || unsafe { libc::major(m.rdev()) != 226 || libc::minor(m.rdev()) != self.minor as u32 }
        {
            return fail("accelerator_scope");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub cpu_percent: u16,
    pub memory_mib: u64,
    pub reserve_mib: u64,
    pub tasks: u16,
    pub runtime_seconds: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<Render>,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            cpu_percent: 50,
            memory_mib: 1024,
            reserve_mib: 512,
            tasks: 32,
            runtime_seconds: 90,
            render: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub cpu_quota: u32,
    pub memory_mib: u64,
    pub tasks: u16,
    pub runtime_seconds: u32,
    pub render: Option<Render>,
}
fn current_cgroup() -> Result<PathBuf> {
    let membership = fs::read_to_string("/proc/self/cgroup")?;
    let rel = membership
        .lines()
        .find_map(|s| s.strip_prefix("0::/"))
        .ok_or("cgroup_required")?;
    if rel.split('/').any(|c| matches!(c, ".." | ".")) {
        return fail("cgroup_path");
    }
    Ok(Path::new("/sys/fs/cgroup").join(rel))
}
fn max_at(group: &Path, name: &str) -> Result<Option<u64>> {
    let raw = fs::read_to_string(group.join(name))?;
    if raw.trim() == "max" {
        return Ok(None);
    }
    Ok(Some(raw.trim().parse()?))
}
fn cpu_at(group: &Path) -> Result<Option<u64>> {
    let data = fs::read_to_string(group.join("cpu.max"))?;
    let mut p = data.split_ascii_whitespace();
    let quota = p.next().ok_or("cpu_budget")?;
    if quota == "max" {
        return Ok(None);
    }
    let period = p.next().ok_or("cpu_budget")?.parse::<u64>()?;
    if period == 0 {
        return fail("cpu_budget");
    }
    Ok(Some(
        quota.parse::<u64>()?.saturating_mul(100).div_ceil(period),
    ))
}

impl Limits {
    pub fn validate(&self) -> Result<()> {
        if !(1..=95).contains(&self.cpu_percent)
            || !(64..=1_048_576).contains(&self.memory_mib)
            || !(128..=1_048_576).contains(&self.reserve_mib)
            || !(4..=512).contains(&self.tasks)
            || !(5..=3600).contains(&self.runtime_seconds)
            || self.render.as_ref().is_some_and(|r| !r.valid())
        {
            return fail("resource_policy");
        }
        Ok(())
    }
    fn resolve(&self, cpu: u64, available: u64) -> Result<Plan> {
        self.validate()?;
        let memory_mib = self
            .memory_mib
            .min(available.saturating_sub(self.reserve_mib));
        let cpu_quota = cpu.min(25600) * u64::from(self.cpu_percent) / 100;
        if memory_mib < 64 || cpu_quota < 1 {
            return fail("insufficient_resources");
        }
        Ok(Plan {
            cpu_quota: cpu_quota as u32,
            memory_mib,
            tasks: self.tasks,
            runtime_seconds: self.runtime_seconds,
            render: self.render.clone(),
        })
    }
    pub fn plan(&self) -> Result<Plan> {
        let mut cpu = std::thread::available_parallelism()?.get() as u64 * 100;
        let mut available = fs::read_to_string("/proc/meminfo")?
            .lines()
            .find_map(|line| {
                line.strip_prefix("MemAvailable:")?
                    .split_ascii_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .ok_or("memory_budget")?
            / 1024;
        for dir in current_cgroup()?
            .ancestors()
            .take_while(|d| *d != Path::new("/sys/fs/cgroup"))
        {
            if dir.join("cpu.max").try_exists()? {
                if let Some(n) = cpu_at(dir)? {
                    cpu = cpu.min(n);
                }
            }
            if dir.join("memory.max").try_exists()? {
                if let Some(maximum) = max_at(dir, "memory.max")? {
                    let used = fs::read_to_string(dir.join("memory.current"))?
                        .trim()
                        .parse::<u64>()?;
                    available = available.min(maximum.saturating_sub(used) / MIB);
                }
            }
        }
        if let Some(device) = &self.render {
            device.check()?;
        }
        self.resolve(cpu, available)
    }
}
impl Plan {
    pub fn peak_bytes() -> Result<u64> {
        let value = fs::read_to_string(current_cgroup()?.join("memory.peak"))?;
        Ok(value.trim().parse()?)
    }
    pub fn enforced() -> Result<Self> {
        let data = std::env::var("HOMESTEAD_LIMITS").map_err(|_| "limits_missing")?;
        let plan: Self = serde_json::from_str(&data).map_err(|_| "limits_missing")?;
        plan.verify_worker()?;
        Ok(plan)
    }
    pub fn verify_worker(&self) -> Result<()> {
        let dir = current_cgroup()?;
        if !cpu_at(&dir)?.is_some_and(|v| v > 0 && v <= u64::from(self.cpu_quota))
            || !max_at(&dir, "memory.max")?
                .is_some_and(|v| v > 0 && v <= self.memory_mib.saturating_mul(MIB))
            || !max_at(&dir, "pids.max")?.is_some_and(|v| v > 0 && v <= u64::from(self.tasks))
            || max_at(&dir, "memory.swap.max")? != Some(0)
        {
            return fail("limits_unenforced");
        }
        let dri = Path::new("/dev/dri");
        if dri.try_exists()? {
            for entry in fs::read_dir(dri)? {
                let path = entry?.path();
                if !self
                    .render
                    .as_ref()
                    .is_some_and(|r| path == Path::new(&r.path()))
                {
                    return fail("accelerator_scope");
                }
            }
        }
        if let Some(render) = &self.render {
            render.verify_access()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policies_clamp_both_limits_and_refuse_to_consume_the_reserve() {
        let l = Limits::default();
        let plan = l.resolve(400, 900).unwrap();
        assert_eq!((plan.cpu_quota, plan.memory_mib), (200, 388));
        let plan = l.resolve(50, 9000).unwrap();
        assert_eq!((plan.cpu_quota, plan.memory_mib), (25, 1024));
        assert!(l.resolve(400, 575).is_err());
        assert!(l.resolve(1, 8000).is_err());
        let invalid = Limits {
            render: Some(Render {
                minor: 0,
                fingerprint: "1".repeat(64),
            }),
            ..l.clone()
        };
        assert!(invalid.validate().is_err());
        assert!(Limits {
            cpu_percent: 100,
            ..l
        }
        .validate()
        .is_err());
    }
}
