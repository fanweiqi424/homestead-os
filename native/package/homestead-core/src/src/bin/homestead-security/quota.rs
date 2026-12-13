//! Kernel-enforced project and UID quotas on an isolated ext4 workspace. Quota changes
//! always shrink first. A durable intent lets unlock reconcile an interrupted edit.
use homestead_core::{crypto, fail, private, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    os::unix::io::AsRawFd,
    path::Path,
};

const MIB: u64 = 1024 * 1024;
const PRJQUOTA: i32 = 2; // linux/quota.h
const USRQUOTA: i32 = 0;
const INODES_PER_MIB: u64 = 32;
const CONTROL_RESERVE: u64 = 48 * MIB;
const PROJECTS: [(&str, u32); 4] = [
    ("human", 2101),
    (".pilot", 2102),
    ("exchange", 2103),
    (".control", 2104),
];
type Target = (i32, u32);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Allocation {
    pub schema: u8,
    pub human_mib: u64,
    pub pilot_mib: u64,
    pub exchange_mib: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Resize {
    pub expected: String,
    pub allocation: Allocation,
    #[serde(default)]
    pub approve_human_reduction: bool,
}

#[derive(Default, Debug, Clone, Copy, Serialize)]
struct Usage {
    limit_kib: u64,
    inode_limit: u64,
    bytes: u64,
    inodes: u64,
}

struct Budget {
    bytes: u64,
    inodes: u64,
    used: [Usage; 6],
}

impl Allocation {
    fn sizes(&self) -> [u64; 3] {
        [self.human_mib, self.pilot_mib, self.exchange_mib]
    }
    fn enforced(&self) -> [u64; 6] {
        // UID and project limits cover the same files. Only the first three
        // plus the fixed control reserve consume distinct capacity.
        [
            self.human_mib,
            self.pilot_mib,
            self.exchange_mib,
            32,
            self.human_mib,
            self.pilot_mib.saturating_add(self.exchange_mib),
        ]
    }
    fn digest(&self) -> Result<String> {
        crypto::hash(&serde_json::to_vec(self)?)
    }

    fn validate(&self, b: &Budget) -> Result<()> {
        let sizes = self.sizes();
        // A zero in Q_SETQUOTA disables enforcement. Never translate zero to a hard limit.
        if self.schema != 1 || sizes.iter().any(|s| !(1..=1_048_576).contains(s)) {
            return fail("invalid_allocation");
        }
        let sum = sizes.iter().sum::<u64>();
        if sum * MIB + CONTROL_RESERVE > b.bytes || sum * INODES_PER_MIB + 1536 > b.inodes {
            return fail("over_capacity");
        }
        for (size, used) in self.enforced().iter().zip(&b.used) {
            if size * MIB < used.bytes || size * INODES_PER_MIB < used.inodes {
                return fail("allocation_in_use");
            }
        }
        Ok(())
    }
}

impl Resize {
    fn authorize(&self, old: &Allocation, b: &Budget) -> Result<()> {
        if self.expected != old.digest()? {
            return fail("stale_allocation");
        }
        if self.allocation.human_mib < old.human_mib && !self.approve_human_reduction {
            return fail("human_reserve");
        }
        self.allocation.validate(b)
    }
}

fn targets() -> Result<[Target; 6]> {
    let human = super::vault::id("-u", "hshuman")?;
    let pilot = super::vault::id("-u", "hsworkspace")?;
    if human == pilot {
        return fail("workspace_identity");
    }
    Ok([
        (PRJQUOTA, PROJECTS[0].1),
        (PRJQUOTA, PROJECTS[1].1),
        (PRJQUOTA, PROJECTS[2].1),
        (PRJQUOTA, PROJECTS[3].1),
        (USRQUOTA, human),
        (USRQUOTA, pilot),
    ])
}

fn request(mount: &File, (kind, id): Target, cmd: i32, q: &mut libc::dqblk) -> Result<()> {
    // Linux quotactl_fd accepts a descriptor on this mount. No path or
    // caller-specified block device can be substituted after validation.
    if unsafe {
        libc::syscall(
            libc::SYS_quotactl_fd,
            mount.as_raw_fd(),
            libc::QCMD(cmd, kind),
            id,
            q as *mut libc::dqblk,
        )
    } != 0
    {
        return fail(if cmd == libc::Q_SETQUOTA {
            "quota_set"
        } else {
            "quota_get"
        });
    }
    Ok(())
}

fn usage(file: &File, project: Target) -> Result<Usage> {
    let mut q: libc::dqblk = unsafe { std::mem::zeroed() };
    request(file, project, libc::Q_GETQUOTA, &mut q)?;
    Ok(Usage {
        limit_kib: q.dqb_bhardlimit,
        inode_limit: q.dqb_ihardlimit,
        bytes: q.dqb_curspace,
        inodes: q.dqb_curinodes,
    })
}

fn budget(file: &File) -> Result<Budget> {
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatvfs(file.as_raw_fd(), &mut stat) } != 0 {
        return fail("workspace_capacity");
    }
    let mut used = [Usage::default(); 6];
    for (i, target) in targets()?.into_iter().enumerate() {
        used[i] = usage(file, target)?;
    }
    Ok(Budget {
        bytes: stat.f_blocks.saturating_mul(stat.f_frsize),
        inodes: stat.f_files,
        used,
    })
}

fn project_dirs(root: &Path, init: bool) -> Result<()> {
    for (name, project) in PROJECTS {
        let path = root.join(name);
        if !fs::symlink_metadata(&path)?.is_dir() {
            return fail("workspace_directory");
        }
        if init {
            super::command(
                "/usr/bin/chattr",
                &[
                    "-p",
                    &project.to_string(),
                    "+P",
                    path.to_str().ok_or("directory")?,
                ],
                None,
            )
            .map_err(|_| "project_initialize")?;
        }
        let data = super::command(
            "/usr/bin/lsattr",
            &["-p", "-d", path.to_str().ok_or("directory")?],
            None,
        )
        .map_err(|_| "project_query")?;
        let mut fields = std::str::from_utf8(&data)?.split_whitespace();
        if fields.next().and_then(|v| v.parse::<u32>().ok()) != Some(project)
            || !fields.next().is_some_and(|v| v.contains('P'))
        {
            return fail("project_inheritance");
        }
    }
    Ok(())
}

fn verify(file: &File, allocation: &Allocation) -> Result<Budget> {
    let b = budget(file)?;
    allocation.validate(&b)?;
    for (size, used) in allocation.enforced().iter().zip(&b.used) {
        if used.limit_kib != size * 1024 || used.inode_limit != size * INODES_PER_MIB {
            return fail("quota_mismatch");
        }
    }
    Ok(b)
}

fn apply(file: &File, allocation: &Allocation) -> Result<()> {
    let b = budget(file)?;
    allocation.validate(&b)?;
    let quotas = targets()?;
    for shrink in [true, false] {
        for (i, size) in allocation.enforced().into_iter().enumerate() {
            let old = b.used[i].limit_kib;
            if shrink != (old == 0 || size * 1024 < old) {
                continue;
            }
            let mut q: libc::dqblk = unsafe { std::mem::zeroed() };
            q.dqb_bhardlimit = size * 1024;
            q.dqb_ihardlimit = size * INODES_PER_MIB;
            q.dqb_valid = libc::QIF_LIMITS;
            request(file, quotas[i], libc::Q_SETQUOTA, &mut q)?;
        }
    }
    if unsafe { libc::syncfs(file.as_raw_fd()) } != 0 {
        return fail("quota_sync");
    }
    verify(file, allocation)?;
    Ok(())
}

fn limits(root: &Path) -> Result<Allocation> {
    Ok(serde_json::from_slice(&private::read(
        &root.join(".control/limits"),
        1024,
    )?)?)
}
fn clear_intent(root: &Path) -> Result<()> {
    fs::remove_file(root.join(".control/resize"))?;
    File::open(root.join(".control"))?.sync_all()?;
    Ok(())
}

pub(super) fn initialize(root: &Path, allocation: &Allocation) -> Result<()> {
    project_dirs(root, true)?;
    apply(&File::open(root)?, allocation)?;
    private::atomic(
        &root.join(".control/limits"),
        &serde_json::to_vec(allocation)?,
    )
}

pub(super) fn reconcile(root: &Path) -> Result<()> {
    let active = limits(root)?;
    let file = File::open(root)?;
    project_dirs(root, false)?;
    if root.join(".control/resize").try_exists()? {
        // The atomic limits record is the commit point. Reapply only
        // that record, never the uncommitted proposal.
        apply(&file, &active)?;
        clear_intent(root)?;
    }
    verify(&file, &active)?;
    Ok(())
}

pub(super) fn status(root: &Path) -> Result<Value> {
    let current = limits(root)?;
    let b = verify(&File::open(root)?, &current)?;
    Ok(
        json!({"allocation":current,"digest":current.digest()?,"capacity_bytes":b.bytes,
        "usage":{"human":b.used[0],"pilot":b.used[1],"exchange":b.used[2],"control":b.used[3]},
        "accounts":{"human":b.used[4],"workspace":b.used[5]}}),
    )
}

pub(super) fn resize(root: &Path, edit: &Resize) -> Result<Value> {
    reconcile(root)?;
    let file = File::open(root)?;
    let old = limits(root)?;
    edit.authorize(&old, &budget(&file)?)?;
    let data = serde_json::to_vec(&edit.allocation)?;
    private::atomic(&root.join(".control/resize"), &data)?;
    let operation = apply(&file, &edit.allocation)
        .and_then(|_| private::atomic(&root.join(".control/limits"), &data));
    if let Err(e) = operation {
        reconcile(root)?;
        return Err(e);
    }
    clear_intent(root)?;
    status(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uid_backstops_and_control_budget_are_independent_of_project_ids() {
        let allocation = Allocation {
            schema: 1,
            human_mib: 96,
            pilot_mib: 16,
            exchange_mib: 16,
        };
        assert_eq!(allocation.enforced(), [96, 16, 16, 32, 96, 32]);
        let mut b = Budget {
            bytes: 176 * MIB,
            inodes: 6400,
            used: Default::default(),
        };
        allocation.validate(&b).unwrap();
        for i in [3, 4, 5] {
            b.used[i].bytes = allocation.enforced()[i] * MIB + 1;
            assert_eq!(
                allocation.validate(&b).unwrap_err().to_string(),
                "allocation_in_use"
            );
            b.used[i] = Usage::default();
        }
    }
    #[test]
    fn reserve_requires_fresh_explicit_owner_release_and_real_capacity() {
        let old = Allocation {
            schema: 1,
            human_mib: 96,
            pilot_mib: 16,
            exchange_mib: 16,
        };
        let mut b = Budget {
            bytes: 176 * MIB,
            inodes: 6400,
            used: [Usage::default(); 6],
        };
        old.validate(&b).unwrap();
        let mut edit = Resize {
            expected: old.digest().unwrap(),
            allocation: Allocation {
                human_mib: 80,
                pilot_mib: 32,
                ..old
            },
            approve_human_reduction: false,
        };
        assert_eq!(
            edit.authorize(&old, &b).unwrap_err().to_string(),
            "human_reserve"
        );
        edit.approve_human_reduction = true;
        edit.authorize(&old, &b).unwrap();
        assert!(edit.authorize(&edit.allocation, &b).is_err());
        b.used[0].bytes = 80 * MIB + 1;
        assert!(edit.authorize(&old, &b).is_err());
        b.used[0].bytes = 0;
        b.used[0].inodes = 80 * INODES_PER_MIB + 1;
        assert!(edit.authorize(&old, &b).is_err());
        b.used[0] = Usage::default();
        for invalid in [0, u64::MAX, 33] {
            edit.allocation.pilot_mib = invalid;
            assert!(edit.authorize(&old, &b).is_err());
        }
        b.inodes = 1024;
        assert!(old.validate(&b).is_err());
    }
}
