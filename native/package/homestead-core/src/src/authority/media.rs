//! A read-only, owner-mounted USB filesystem is only a carrier for public
//! signed data. A separate owner key signs a fresh, task-bound challenge.
//! Neither code path imports private keys or follows media-selected paths.
use super::covenant::clock_ms;
use crate::{crypto, fail, private, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    os::unix::{fs::MetadataExt, io::AsRawFd},
    path::{Path, PathBuf},
};

pub const MOUNT: &str = "/run/homestead-covenant/media";
pub const MEDIA_PIN: &str = "/etc/homestead/covenant-media.pub";
pub const OWNER_PIN: &str = "/etc/homestead/covenant-owner.pub";
const MEDIA_DOMAIN: &str = "homestead.covenant.media.v1";
const GRANT_DOMAIN: &str = "homestead.covenant.owner.v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub manifest_sha256: String,
    pub minimum_generation: u64,
}
impl Binding {
    pub fn validate(&self) -> Result<()> {
        if !private::digest(&self.manifest_sha256)
            || !(1..=i64::MAX as u64).contains(&self.minimum_generation)
        {
            return fail("invalid_media_policy");
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    domain: String,
    generation: u64,
    identity: String,
}
fn verify_manifest(
    b: &Binding,
    media_key: &[u8],
    owner: &[u8],
    data: &[u8],
    sig: &[u8],
) -> Result<u64> {
    b.validate()?;
    if owner.len() != 32 || media_key == owner {
        return fail("independent_owner_required");
    }
    crypto::verify(media_key, sig, data)?;
    if crypto::hash(data)? != b.manifest_sha256 {
        return fail("media_changed");
    }
    let m: Manifest = serde_json::from_slice(data).map_err(|_| "invalid_manifest")?;
    if m.domain != MEDIA_DOMAIN
        || !private::digest(&m.identity)
        || !(b.minimum_generation..=i64::MAX as u64).contains(&m.generation)
    {
        return fail("invalid_manifest");
    }
    Ok(m.generation)
}

fn pin(path: &str) -> Result<[u8; 32]> {
    private::directory(Path::new("/etc/homestead"), 0, false)?;
    private::limited(private::regular(Path::new(path), 0, false)?, 32)?
        .try_into()
        .map_err(|_| "invalid_device_key".into())
}

fn mount_id(info: &str, device: &str) -> Result<u64> {
    let mut result = None;
    for line in info.lines() {
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        if fields.get(4) != Some(&MOUNT) {
            continue;
        }
        let sep = fields
            .iter()
            .position(|s| *s == "-")
            .ok_or("invalid_mount")?;
        if result.is_some()
            || sep < 6
            || fields.len() != sep + 4
            || fields[2] != device
            || fields[3] != "/"
            || !matches!(fields[sep + 1], "vfat" | "exfat")
            || !["ro", "nosuid", "nodev", "noexec"]
                .iter()
                .all(|s| fields[5].split(',').any(|v| v == *s))
            || !fields[sep + 3].split(',').any(|s| s == "ro")
        {
            return fail("unsafe_media_mount");
        }
        result = Some(fields[0].parse()?);
    }
    result.ok_or_else(|| "media_unmounted".into())
}

fn usb_interface(path: &Path) -> bool {
    let link = |name: &str| {
        fs::read_link(path.join(name))
            .ok()?
            .file_name()?
            .to_str()
            .map(str::to_owned)
    };
    link("subsystem").as_deref() == Some("usb")
        && matches!(link("driver").as_deref(), Some("usb-storage" | "uas"))
        && fs::read_to_string(path.join("bInterfaceClass")).is_ok_and(|v| v.trim() == "08")
}

#[derive(Debug, PartialEq)]
struct Attachment {
    device: u64,
    mount: u64,
    disk: PathBuf,
    sequence: u64,
}
impl Attachment {
    fn inspect() -> Result<Self> {
        let root = Path::new(MOUNT);
        private::directory(root.parent().ok_or("invalid_mount")?, 0, true)?;
        private::directory(root, 0, true)?;
        let dev = fs::metadata(root)?.dev();
        let number = unsafe { format!("{}:{}", libc::major(dev), libc::minor(dev)) };
        let mount = mount_id(&fs::read_to_string("/proc/self/mountinfo")?, &number)?;
        let block = fs::canonicalize(format!("/sys/dev/block/{number}"))?;
        if !block.starts_with("/sys/devices") || !block.ancestors().any(usb_interface) {
            return fail("usb_mass_storage_required");
        }
        let disk = if block.join("partition").is_file() {
            block.parent().ok_or("media_parent")?.to_owned()
        } else {
            block
        };
        let sequence = fs::read_to_string(disk.join("diskseq"))?
            .trim()
            .parse::<u64>()?;
        if sequence == 0 {
            return fail("media_sequence");
        }
        Ok(Self {
            device: dev,
            mount,
            disk,
            sequence,
        })
    }
    fn file(&self, name: &str, limit: u64) -> Result<Vec<u8>> {
        let file = private::regular(&Path::new(MOUNT).join(name), 0, true)?;
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
        let id = info
            .lines()
            .find_map(|s| s.strip_prefix("mnt_id:"))
            .and_then(|s| s.trim().parse::<u64>().ok());
        if id != Some(self.mount) || file.metadata()?.dev() != self.device {
            return fail("media_changed");
        }
        private::limited(file, limit)
    }
    fn verify(&self, b: &Binding, media: &[u8], owner: &[u8]) -> Result<u64> {
        let data = self.file("COVENANT.MAN", 2048)?;
        let signature = self.file("COVENANT.SIG", 64)?;
        let n = verify_manifest(b, media, owner, &data, &signature)?;
        if &Self::inspect()? != self {
            return fail("device_removed");
        }
        Ok(n)
    }
}

#[derive(Serialize)]
struct Request<'a> {
    domain: &'static str,
    nonce: String,
    session: &'a str,
    task_id: &'a str,
    task_sha256: &'a str,
    policy_sha256: &'a str,
    manifest_sha256: &'a str,
    generation: u64,
    owner_sha256: String,
    deadline_ms: u64,
}

pub struct Grant {
    attachment: Attachment,
    _hold: File,
    binding: Binding,
    signer: [u8; 32],
    owner: [u8; 32],
    session: String,
    request: String,
    deadline: u64,
    authorized: bool,
    revoked: bool,
}

impl Grant {
    pub fn begin(
        binding: &Binding,
        id: &str,
        policy: &str,
        task: &str,
        seconds: u32,
    ) -> Result<Self> {
        binding.validate()?;
        if ![id, policy, task].into_iter().all(private::digest) || !(5..=3600).contains(&seconds) {
            return fail("invalid_binding");
        }
        let signer = pin(MEDIA_PIN)?;
        let owner = pin(OWNER_PIN)?;
        let attachment = Attachment::inspect()?;
        let hold = File::open(MOUNT)?;
        let generation = attachment.verify(binding, &signer, &owner)?;
        let deadline = clock_ms()? + seconds as u64 * 1000;
        let session = private::random()?;
        let request = serde_json::to_string(&Request {
            domain: GRANT_DOMAIN,
            nonce: private::random()?,
            session: &session,
            task_id: id,
            task_sha256: task,
            policy_sha256: policy,
            manifest_sha256: &binding.manifest_sha256,
            generation,
            owner_sha256: crypto::hash(&owner)?,
            deadline_ms: deadline,
        })?;
        Ok(Self {
            attachment,
            _hold: hold,
            binding: binding.clone(),
            signer,
            owner,
            session,
            request,
            deadline,
            authorized: false,
            revoked: false,
        })
    }
    pub fn session(&self) -> &str {
        &self.session
    }
    pub fn request(&self) -> &str {
        &self.request
    }
    pub fn verify_owner(request: &str, sig: &[u8]) -> Result<()> {
        crypto::verify(&pin(OWNER_PIN)?, sig, request.as_bytes())
    }
    pub fn authorize(&mut self, sig: &[u8]) -> Result<()> {
        self.check()?;
        if self.authorized {
            return fail("stale_grant");
        }
        crypto::verify(&self.owner, sig, self.request.as_bytes())?;
        self.authorized = true;
        self.prove()
    }
    pub fn check(&mut self) -> Result<()> {
        if self.revoked || clock_ms()? >= self.deadline {
            self.revoked = true;
            return fail("grant_expired");
        }
        self.revoked = true;
        if !Attachment::inspect().is_ok_and(|a| a == self.attachment) {
            return fail("device_removed");
        }
        if pin(MEDIA_PIN).ok() != Some(self.signer) || pin(OWNER_PIN).ok() != Some(self.owner) {
            return fail("trust_changed");
        }
        self.revoked = false;
        Ok(())
    }
    pub fn prove(&mut self) -> Result<()> {
        self.check()?;
        self.revoked = true;
        if !self.authorized {
            return fail("owner_grant_required");
        }
        self.attachment
            .verify(&self.binding, &self.signer, &self.owner)
            .map_err(|_| "device_removed")?;
        self.revoked = false;
        self.check()
    }
}

#[cfg(test)]
#[path = "../simulation.rs"]
mod simulation;
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn two_independent_signers_and_generation_are_mandatory() {
        let signer = simulation::Key::new().unwrap();
        let owner = simulation::Key::new().unwrap();
        let mk = signer.public().unwrap();
        let ok = owner.public().unwrap();
        let data =
            json!({"domain":MEDIA_DOMAIN,"identity":"1".repeat(64),"generation":4}).to_string();
        let mut b = Binding {
            manifest_sha256: crypto::hash(data.as_bytes()).unwrap(),
            minimum_generation: 4,
        };
        let sig = signer.sign(data.as_bytes()).unwrap();
        let verify = |b: &Binding, k: &[u8], owner: &[u8], s: &[u8]| {
            verify_manifest(b, k, owner, data.as_bytes(), s)
        };
        assert_eq!(verify(&b, &mk, &ok, &sig).unwrap(), 4);
        assert!(verify(&b, &mk, &mk, &sig).is_err());
        assert!(verify(&b, &ok, &mk, &sig).is_err());
        assert!(verify(&b, &mk, &ok, &sig[..63]).is_err());
        b.minimum_generation = 5;
        assert!(verify(&b, &mk, &ok, &sig).is_err());
        b.minimum_generation = 4;
        b.manifest_sha256 = "0".repeat(64);
        assert!(verify(&b, &mk, &ok, &sig).is_err());
    }
    #[test]
    fn mount_must_be_read_only_throughout_and_never_a_subtree() {
        let good = format!("61 44 8:1 / {MOUNT} ro,nosuid,nodev,noexec - exfat /dev/sda1 ro,uid=0");
        assert_eq!(mount_id(&good, "8:1").unwrap(), 61);
        for bad in [
            good.replace("ro,uid", "rw,uid"),
            good.replace("ro,nosuid", "rw,nosuid"),
            good.replace("noexec", "exec"),
            good.replace("8:1", "8:2"),
            good.replace(" / ", " /sub "),
            good.replace("exfat", "overlay"),
            format!("{good}\n{good}"),
            "missing".into(),
        ] {
            assert!(mount_id(&bad, "8:1").is_err());
        }
    }
}
