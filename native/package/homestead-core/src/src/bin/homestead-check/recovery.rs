//! Destructive scenarios are restricted to the signed disposable fixture.
use super::{check, core, output, Checks, Result, CURRENT, MANAGER};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::Duration,
};

const UNIT: &str = "homestead-managed@fixture-service.service";
const PREVIOUS: &str = "/var/lib/homestead/previous";

fn pointers() -> Result<(PathBuf, PathBuf)> {
    Ok((
        fs::read_link(CURRENT).map_err(|_| "current")?,
        fs::read_link(PREVIOUS).map_err(|_| "previous")?,
    ))
}
fn pid() -> Result<u32> {
    output(
        "systemctl",
        &["show", UNIT, "--property=MainPID", "--value"],
    )?
    .trim()
    .parse::<u32>()
    .ok()
    .filter(|p| *p > 1)
    .ok_or("service_pid")
}
fn rejected(args: &[&str], code: &str) -> bool {
    Command::new(MANAGER).args(args).output().is_ok_and(|r| {
        !r.status.success()
            && serde_json::from_slice::<Value>(&r.stdout).is_ok_and(|v| v["error"] == code)
    })
}

fn interrupted() -> Result<bool> {
    // Hold the real Type=exec activation in ExecStartPre. No fault injection
    // switch or alternate root exists in the installed manager.
    let dir = Path::new("/run/systemd/system").join(format!("{UNIT}.d"));
    fs::create_dir(&dir).map_err(|_| "test_dropin")?;
    let file = dir.join("delay.conf");
    fs::write(&file, "[Service]\nExecStartPre=/bin/sleep 15\n").map_err(|_| "test_delay")?;
    output("systemctl", &["daemon-reload"])?;
    let before = pointers()?;
    let mut child = Command::new(MANAGER)
        .args(["config", "fixture-service", "mode", "verify"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "test_child")?;
    let mut publishing = false;
    for _ in 0..160 {
        if child.try_wait().map_err(|_| "test_wait")?.is_some() {
            break;
        }
        if pointers()?.0 != before.0
            && output(
                "systemctl",
                &["show", UNIT, "--property=ActiveState", "--value"],
            )?
            .trim()
                == "activating"
        {
            publishing = true;
            break;
        }
        sleep(Duration::from_millis(50));
    }
    let killed = child.kill().is_ok();
    let _ = child.wait();
    fs::remove_file(&file).map_err(|_| "test_dropin")?;
    fs::remove_dir(&dir).map_err(|_| "test_dropin")?;
    output("systemctl", &["daemon-reload"])?;
    if !publishing || !killed || !rejected(&["capabilities"], "activation_pending") {
        return Err("test_interruption");
    }
    core(&["first-boot"])?;
    Ok(pointers()? == before
        && pid().is_ok()
        && core(&["config", "fixture-service"])?["configuration"]["mode"] == "manual"
        && core(&["verify"])?["verified_payloads"] == true
        && !Path::new("/var/lib/homestead/activation.json").exists())
}

pub(super) fn live(checks: &mut Checks, boot: &str) -> Result<()> {
    // Let prior test activations leave systemd's default rate-limit window.
    sleep(Duration::from_secs(11));
    core(&["install", "fixture-service", "fixture-zfail"])?;
    core(&["service", "enable", "fixture-service"])?;
    let before = pointers()?;
    let first = pid()?;
    let failure = rejected(&["service", "enable", "fixture-zfail"], "service_failed");
    let restored = pid()?;
    check(
        checks,
        "core_partial_activation",
        failure
            && first != restored
            && pointers()? == before
            && core(&["service", "status", "fixture-service"])?["running"] == true
            && core(&["service", "status", "fixture-zfail"])?["running"] == false
            && output("systemctl", &["--failed", "--no-legend", "--plain"])?
                .trim()
                .is_empty(),
    )?;
    check(checks, "core_interrupted_activation", interrupted()?)?;

    // The verified boot generation is separate from both damaged QA receipts.
    let last = pid()?;
    for link in [CURRENT, PREVIOUS] {
        let path = Path::new(link);
        if fs::read_link(path)
            .map_err(|_| "test_link")?
            .ends_with(boot)
        {
            return Err("test_boot_guard");
        }
        fs::remove_file(path.join("receipt.json")).map_err(|_| "test_receipt")?;
    }
    core(&["recover", "safe"])?;
    let units = output(
        "systemctl",
        &[
            "--no-legend",
            "--plain",
            "--state=active,activating,reloading,deactivating,failed",
            "list-units",
            "homestead-managed@*.service",
        ],
    )?;
    check(
        checks,
        "core_live_safe",
        units.trim().is_empty()
            && !Path::new(&format!("/proc/{last}")).exists()
            && core(&["verify"])?["plan"]["order"] == serde_json::json!([]),
    )?;
    core(&["recover", boot])?;
    check(
        checks,
        "core_live_restore",
        core(&["verify"])?["receipt"]["generation"] == boot
            && output("systemctl", &["--failed", "--no-legend", "--plain"])?
                .trim()
                .is_empty(),
    )
}
