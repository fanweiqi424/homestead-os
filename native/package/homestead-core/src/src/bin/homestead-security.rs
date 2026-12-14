//! Owner-only security operations. Provisioning is intentionally confined to
//! private regular image files in the offline validation VM.
#[path = "homestead-security/assessment.rs"]
mod assessment;
#[path = "homestead-security/firewall.rs"]
mod firewall;
#[path = "homestead-security/quota.rs"]
mod quota;
#[path = "homestead-security/vault.rs"]
mod vault;

use homestead_core::{audit::Journal, code, content, fail, owner, private, Result};
use serde_json::{json, Value};
use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const ROOT: &str = "/var/lib/homestead-security";
const WORK: &str = "/srv/homestead";

fn command(program: &str, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        .env("LC_ALL", "C")
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(data) = input {
        if child.stdin.take().ok_or("pipe")?.write_all(data).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return fail("input_failed");
        }
    }
    let output = child.wait_with_output()?;
    if !output.status.success() || output.stdout.len() > 1024 * 1024 {
        return fail("command_failed");
    }
    Ok(output.stdout)
}
fn offline() -> Result<()> {
    let boot = fs::read_to_string("/proc/cmdline")?;
    if !boot
        .split_whitespace()
        .any(|s| s == "homestead.profile=offline-vm")
        || !matches!(
            std::str::from_utf8(&command("/usr/bin/systemd-detect-virt", &["--vm"], None)?)?.trim(),
            "qemu" | "kvm"
        )
    {
        return fail("offline_vm_required");
    }
    Ok(())
}

fn operate(args: &[&str]) -> Result<Value> {
    if matches!(
        args.first(),
        Some(
            &("provision"
                | "unlock"
                | "resize"
                | "checkpoint"
                | "repair-checkpoint"
                | "restore"
                | "restore-retained"
                | "retire-checkpoint"
                | "retire-retained"
                | "collect-checkpoints")
        )
    ) && vault::pending()?
    {
        return fail("restore_pending");
    }
    match args {
        ["firewall-status"] => firewall::status(),
        ["repair-firewall"] => firewall::install(true),
        [operation @ ("block-digest" | "unblock-digest"), digest] => {
            let path = Path::new(content::POLICY);
            let mut rules = content::Rules::load(path)?;
            let count = rules.change(digest, *operation == "block-digest")?;
            rules.save(path)?;
            Ok(json!({"blocked":count}))
        }
        ["provision", size, human, pilot, exchange] => {
            let allocation = quota::Allocation {
                schema: 1,
                human_mib: human.parse()?,
                pilot_mib: pilot.parse()?,
                exchange_mib: exchange.parse()?,
            };
            vault::provision(size.parse()?, &allocation)
        }
        ["unlock"] => vault::unlock(),
        ["status"] => vault::status(),
        ["resize"] => {
            vault::active()?;
            quota::resize(
                Path::new(WORK),
                &serde_json::from_slice(&private::stdin(4096)?)?,
            )
        }
        ["checkpoint"] => vault::checkpoint(),
        ["repair-checkpoint", id] => vault::repair(id, None),
        ["repair-checkpoint", id, name] => vault::repair(id, Some(name)),
        ["checkpoints"] => vault::history(),
        ["recover-restore"] => vault::recover(),
        ["retire-checkpoint", id, keep] => vault::retire(id, None, keep),
        ["retire-retained", name, id, keep] => vault::retire(id, Some(name), keep),
        ["collect-checkpoints"] => vault::collect(),
        ["restore", id] => vault::restore(id, None),
        ["restore-retained", name, digest] => vault::restore(digest, Some(name)),
        _ => fail("usage"),
    }
}
fn run() -> Result<Value> {
    owner()?;
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return fail("dump_protection");
    }
    offline()?;
    let args: Vec<_> = env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    if args.as_slice() == ["firewall"] {
        // Deny external traffic even when persistent audit is unavailable.
        let mut installed = firewall::install(false)?;
        installed["audit"] = json!(private::mkdir(Path::new(ROOT))
            .and_then(|_| Journal::open(&Path::new(ROOT).join("audit")))
            .and_then(|mut j| j.event("firewall", "offline", b"loopback_only"))
            .is_ok());
        return Ok(installed);
    }
    let _lock = private::lock(Path::new("/run/homestead-workspace.lock"))?;
    private::mkdir(Path::new(ROOT))?;
    let mut journal = Journal::open(&Path::new(ROOT).join("audit"));
    if args.as_slice() == ["lock"] {
        // A damaged or full journal must never hold a workspace open.
        let recorded = journal
            .as_mut()
            .is_ok_and(|j| j.event("lock_intent", "lock", b"").is_ok());
        let mut value = vault::close()?;
        value["audit"] = json!(
            recorded
                && journal
                    .as_mut()
                    .is_ok_and(|j| j.event("locked", "lock", b"").is_ok())
        );
        return Ok(value);
    }
    let mut journal = journal?;
    if args.as_slice() == ["audit"] {
        return Ok(serde_json::to_value(journal.head)?);
    }
    let operation = args.first().ok_or("usage")?;
    journal.event("security_intent", operation, &serde_json::to_vec(&args)?)?;
    let result = if args.as_slice() == ["rotate-audit"] {
        journal.rotate().map(|_| json!({"sealed":journal.head}))
    } else if args.as_slice() == ["assess"] {
        assessment::run(&journal)
    } else {
        operate(&args)
    };
    match &result {
        Ok(value) => journal.event("security_result", operation, &serde_json::to_vec(value)?)?,
        Err(e) => journal.event("security_failed", operation, code(e.as_ref()).as_bytes())?,
    }
    result
}
fn main() {
    unsafe {
        libc::umask(0o077);
    }
    let (response, status) = match run() {
        Ok(data) => (json!({"schema":1,"ok":true,"data":data}), 0),
        Err(e) => (json!({"schema":1,"ok":false,"error":code(e.as_ref())}), 1),
    };
    println!("{response}");
    std::process::exit(status);
}
