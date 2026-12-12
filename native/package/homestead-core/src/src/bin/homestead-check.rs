//! Cross-built offline VM acceptance binary. Never installed in the shipping root.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    env, fs,
    path::Path,
    process::{self, Command},
    thread::sleep,
    time::Duration,
};

type Checks = BTreeMap<&'static str, bool>;
type Result<T> = std::result::Result<T, &'static str>;
const MANAGER: &str = "/usr/bin/homestead-core";
const QA: &str = "/usr/lib/homestead-fixture";
const CURRENT: &str = "/var/lib/homestead/current";

fn output(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|_| "exec")?;
    if !out.status.success() {
        return Err("command");
    }
    String::from_utf8(out.stdout).map_err(|_| "utf8")
}
fn core(args: &[&str]) -> Result<Value> {
    let out = Command::new(MANAGER)
        .args(args)
        .output()
        .map_err(|_| "core_exec")?;
    let value: Value = serde_json::from_slice(&out.stdout).map_err(|_| "core_json")?;
    if !out.status.success() || value["ok"] != true {
        // Preserve only the manager's structured error code, never raw output.
        let code = value["error"].as_str().unwrap_or("unknown");
        if code.len() <= 64 && code.bytes().all(|c| c == b'_' || c.is_ascii_lowercase()) {
            eprintln!("CORE_ERROR {code}");
        }
        return Err("core_operation");
    }
    Ok(value["data"].clone())
}

fn check(checks: &mut Checks, key: &'static str, passed: bool) -> Result<()> {
    checks.insert(key, passed);
    if passed {
        Ok(())
    } else {
        Err(key)
    }
}

fn service_fixture() {
    // A real dynamically allocated user must see only the declared environment.
    let mode = env::var("HOMESTEAD_MODE").unwrap_or_default();
    let proc = fs::read_to_string("/proc/self/status").unwrap_or_default();
    if unsafe { libc::geteuid() } == 0
        || !matches!(mode.as_str(), "manual" | "verify")
        || !proc
            .lines()
            .any(|l| l.starts_with("NoNewPrivs:") && l.ends_with('1'))
    {
        process::exit(1);
    }
    sleep(Duration::from_secs(90));
}

fn integration(checks: &mut Checks) -> Result<()> {
    let unit = output("systemctl", &["is-active", "homestead-core.service"])?;
    let initial = core(&["verify"])?;
    let boot = initial["receipt"]["generation"]
        .as_str()
        .ok_or("generation")?;
    check(
        checks,
        "core_first_boot",
        unit.trim() == "active" && core(&["first-boot"])?["changed"] == false,
    )?;
    let profile = core(&["profile"])?;
    check(
        checks,
        "core_driver",
        profile["profile"] == "virtio-guest@1.0.0"
            && profile["built_in"] == json!(["virtio_blk", "virtio_pci"])
            && core(&["capabilities"])?["capabilities"]["storage.virtio"] == "virtio-storage@1.0.0",
    )?;
    let denied = Command::new("su")
        .args([
            "-s",
            "/bin/sh",
            "nobody",
            "-c",
            "/usr/bin/homestead-core profile safe",
        ])
        .output()
        .map_err(|_| "su")?;
    let denial: Value = serde_json::from_slice(&denied.stdout).map_err(|_| "denial_json")?;
    let read = output(
        "su",
        &[
            "-s",
            "/bin/sh",
            "nobody",
            "-c",
            "/usr/bin/homestead-core capabilities",
        ],
    )?;
    let user: Value = serde_json::from_str(&read).map_err(|_| "read_json")?;
    check(
        checks,
        "core_unprivileged",
        !denied.status.success()
            && denial["error"] == "owner_required"
            && user["data"]["generation"] == boot,
    )?;
    let imported = core(&["import", QA])?;
    let install = core(&["install", "fixture-data@1.0.0", "fixture-service"])?;
    let file = Path::new(CURRENT).join("tree/share/version");
    let version = || fs::read_to_string(&file).unwrap_or_default();
    check(
        checks,
        "core_install",
        imported["packages"] == 4
            && version() == "1.0.0"
            && install["plan"]["order"].as_array().is_some_and(|p| {
                p.iter()
                    .filter(|id| **id == "fixture-library@1.0.0")
                    .count()
                    == 1
            }),
    )?;
    core(&["service", "enable", "fixture-service"])?;
    sleep(Duration::from_millis(300));
    let running = || core(&["service", "status", "fixture-service"]);
    let status = running()?;
    check(
        checks,
        "core_service",
        status["enabled"] == true && status["running"] == true,
    )?;
    core(&["config", "fixture-service", "mode", "verify"])?;
    sleep(Duration::from_millis(300));
    check(
        checks,
        "core_config",
        core(&["config", "fixture-service"])?["configuration"]["mode"] == "verify"
            && running()?["running"] == true,
    )?;
    core(&["service", "disable", "fixture-service"])?;
    core(&["update", "fixture-data"])?;
    check(
        checks,
        "core_update",
        running()?["running"] == false && version() == "2.0.0",
    )?;
    core(&["rollback"])?;
    check(
        checks,
        "core_rollback",
        version() == "1.0.0" && core(&["verify"])?["verified_payloads"] == true,
    )?;
    core(&["config", "fixture-service", "mode", "--reset"])?;
    core(&["remove", "fixture-data", "fixture-service"])?;
    check(
        checks,
        "core_remove",
        !file.exists()
            && core(&["capabilities"])?["capabilities"]
                .get("test.library")
                .is_none(),
    )?;
    core(&["profile", "safe"])?;
    let safe = core(&["profile"])?["profile"] == "safe";
    core(&["recover", boot])?;
    check(
        checks,
        "core_recovery",
        safe && core(&["verify"])?["receipt"]["generation"] == boot,
    )?;
    Ok(())
}

fn main() {
    if env::args()
        .next()
        .as_deref()
        .and_then(|p| Path::new(p).file_name())
        .is_some_and(|p| p == "fixture-service")
    {
        service_fixture();
        return;
    }
    if !fs::read_to_string("/proc/cmdline")
        .unwrap_or_default()
        .split_whitespace()
        .any(|s| s == "homestead.test=1")
    {
        process::exit(2);
    }
    let mut checks = Checks::new();
    let error = integration(&mut checks).err();
    let report = json!({"checks":checks,"error":error,"passed":error.is_none()});
    println!("{report}");
    if error.is_some() {
        process::exit(1);
    }
}
