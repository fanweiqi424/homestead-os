//! Cross-built offline VM acceptance binary. Never installed in the shipping root.
#[path = "homestead-check/forge.rs"]
mod forge;
#[path = "homestead-check/pilot.rs"]
mod pilot;
#[path = "homestead-check/recovery.rs"]
mod recovery;
#[path = "homestead-check/security.rs"]
mod security;
#[path = "../simulation.rs"]
mod simulation;
#[path = "homestead-check/smoke.rs"]
mod smoke;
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
        imported["packages"] == 5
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
    recovery::live(checks, boot)
}

fn main() {
    if env::args().next().as_deref() == Some(homestead_core::authority::LLAMA_SERVER) {
        if pilot::llama::server().is_err() {
            process::exit(1);
        }
        return;
    }
    if env::args().next().as_deref() == Some(homestead_core::authority::RESIDENT_RUNNER) {
        if pilot::resident::runner().is_err() {
            process::exit(1);
        }
        return;
    }
    if env::args().next().as_deref() == Some(homestead_core::authority::ADVISOR_RUNNER) {
        if security::advisor_model().is_err() {
            process::exit(1);
        }
        return;
    }
    if env::args().next().as_deref() == Some("/usr/libexec/homestead-local") {
        if pilot::model().is_err() {
            process::exit(1);
        }
        return;
    }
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
    let cmdline = fs::read_to_string("/proc/cmdline").unwrap_or_default();
    if let Some(suite @ ("pilot" | "security" | "forge")) = cmdline
        .split_whitespace()
        .find_map(|s| s.strip_prefix("homestead.suite="))
    {
        if !cmdline
            .split_whitespace()
            .any(|s| s == "homestead.profile=offline-vm")
        {
            process::exit(2);
        }
        if env::args().nth(1).as_deref() == Some("--quota-probe") {
            process::exit(security::probe());
        }
        let mut checks = Checks::new();
        let mut measurements = None;
        let result = match suite {
            "pilot" => pilot::run(&mut checks),
            "forge" => forge::run(&mut checks).map(|data| measurements = Some(data)),
            _ => security::run(&mut checks),
        };
        println!(
            "HOMESTEAD_QA {}",
            json!({"suite":suite,"checks":checks,"passed":result.is_ok(),"error":result.err(),"measurements":measurements})
        );
        let _ = Command::new("systemctl").arg("poweroff").status();
        return;
    }
    if let Some(phase) = cmdline
        .split_whitespace()
        .find_map(|s| s.strip_prefix("homestead.cycle="))
    {
        let result = if cmdline
            .split_whitespace()
            .any(|s| s == "homestead.profile=offline-vm")
        {
            cycle(phase)
        } else {
            Err("offline_required")
        };
        let encrypted = cmdline
            .split_whitespace()
            .any(|s| s == "homestead.encrypted-cycle=1");
        let result = result.and_then(|_| {
            if encrypted {
                security::cycle(phase).map(Some)
            } else {
                Ok(None)
            }
        });
        let mut report = json!({"phase":phase,"passed":result.is_ok(),"error":result.err()});
        if let Ok(Some(state)) = result {
            report["workspace"] = json!(state);
        }
        println!("HOMESTEAD_CYCLE {report}");
        let _ = Command::new("systemctl").arg("poweroff").status();
        return;
    }
    if env::args().nth(1).as_deref() == Some("--compile") {
        if let Err(e) = build_in_guest() {
            println!("{e}");
            process::exit(1);
        }
        println!("rebuilt");
        return;
    }
    let mut checks = Checks::new();
    let with_sdk = fs::read_to_string("/proc/cmdline")
        .unwrap_or_default()
        .split_whitespace()
        .any(|s| s == "homestead.sdk=1");
    let minimal = env::args().nth(1).as_deref() == Some("--core");
    let error = (if minimal {
        smoke::run(&mut checks, &cmdline)
    } else {
        Ok(())
    })
    .and_then(|_| integration(&mut checks))
    .and_then(|_| if with_sdk { sdk(&mut checks) } else { Ok(()) })
    .and_then(|_| {
        if minimal {
            smoke::healthy(&mut checks)
        } else {
            Ok(())
        }
    })
    .err();
    if minimal {
        println!(
            "HOMESTEAD_SMOKE {}",
            json!({"schema_version":1,"checks":checks,
            "passed":error.is_none(),"core_error":error})
        );
        let _ = Command::new("systemctl").arg("poweroff").status();
        return;
    }
    let report = json!({"checks":checks,"error":error,"passed":error.is_none()});
    println!("{report}");
    if error.is_some() {
        process::exit(1);
    }
}

fn build_in_guest() -> Result<()> {
    if unsafe { libc::geteuid() } == 0 {
        return Err("sdk_privileges");
    }
    let work = std::env::temp_dir().join(format!("build-{}", process::id()));
    fs::create_dir(&work).map_err(|_| "sdk_workdir")?;
    env::set_current_dir(&work).map_err(|_| "sdk_workdir")?;
    env::set_var(
        "PATH",
        "/var/lib/homestead/current/tree/sdk/bin:/usr/bin:/bin",
    );
    env::set_var("HOME", &work);
    env::set_var("CARGO_HOME", work.join("cargo"));
    env::set_var("CARGO_TARGET_DIR", work.join("target"));
    env::set_var("CARGO_NET_OFFLINE", "true");
    let run = |label: &'static str, cmd: &str, args: &[&str]| -> Result<String> {
        let child = Command::new(cmd).args(args).output().map_err(|_| label)?;
        if !child.status.success() {
            // Only fixed categories leave this disposable, offline compiler run.
            let err = String::from_utf8_lossy(&child.stderr);
            for (text, reason) in [
                ("error while loading shared libraries", "sdk_library"),
                ("No space left", "sdk_space"),
                ("Permission denied", "sdk_access"),
                ("cannot find -l", "sdk_linker_library"),
                ("linking with", "sdk_link"),
                ("not found", "sdk_not_found"),
                ("No such file", "sdk_file"),
                ("failed to load source", "sdk_vendor"),
            ] {
                if err.contains(text) {
                    return Err(reason);
                }
            }
            return Err(label);
        }
        String::from_utf8(child.stdout).map_err(|_| label)
    };
    fs::write(
        "main.c",
        b"#include <stdio.h>\nint main(void){puts(\"42\");}\n",
    )
    .map_err(|_| "sdk_workdir")?;
    fs::write(
        "Makefile",
        b"sample: main.c\n\tgcc -Wall -Werror main.c -o sample\n",
    )
    .map_err(|_| "sdk_workdir")?;
    run("sdk_make", "make", &["sample"])?;
    if run("sdk_c", "./sample", &[])?.trim() != "42" {
        return Err("sdk_c_result");
    }
    fs::write(
        "main.cc",
        b"#include <vector>\nint main(){return std::vector<int>{42}[0]!=42;}\n",
    )
    .map_err(|_| "sdk_workdir")?;
    fs::write("CMakeLists.txt",b"cmake_minimum_required(VERSION 3.20)\nproject(guest CXX)\nenable_testing()\nadd_executable(sample main.cc)\nadd_test(NAME check COMMAND sample)\n")
        .map_err(|_|"sdk_workdir")?;
    run(
        "sdk_cmake",
        "cmake",
        &["-S", ".", "-B", "build", "-G", "Ninja"],
    )?;
    run("sdk_cmake_build", "cmake", &["--build", "build"])?;
    run(
        "sdk_ctest",
        "ctest",
        &["--test-dir", "build", "--no-tests=error"],
    )?;
    fs::write("build.ninja",b"rule cxx\n  command = g++ -std=c++17 -O2 -fno-exceptions -fno-rtti -c $in -o $out\nbuild smbios.o: cxx /run/homestead-sdk/sources/hardware/smbios.cpp\n").map_err(|_|"sdk_workdir")?;
    run("sdk_ninja", "ninja", &["-j2"])?;
    run("sdk_archive", "ar", &["rcs", "libhs_smbios.a", "smbios.o"])?;
    run(
        "sdk_rustc",
        "rustc",
        &[
            "--edition=2021",
            "-L",
            "native=.",
            "-l",
            "static=hs_smbios",
            "/run/homestead-sdk/sources/hardware/main.rs",
            "-o",
            "hardware",
        ],
    )?;
    let collection = run("sdk_hardware", "./hardware", &["--no-tools", "--compact"])?;
    let inventory: Value = serde_json::from_str(&collection).map_err(|_| "sdk_inventory")?;
    if inventory["cpu"]["data"]["logical_cpus"] != 4 {
        return Err("sdk_inventory");
    }
    env::set_current_dir("/run/homestead-sdk/sources/core").map_err(|_| "sdk_sources")?;
    run(
        "sdk_cargo",
        "cargo",
        &[
            "build",
            "--offline",
            "--locked",
            "--bin",
            "homestead-core",
            "-j2",
            "-q",
        ],
    )?;
    let manager = work.join("target/debug/homestead-core");
    let caps = run(
        "sdk_rebuilt_core",
        manager.to_str().ok_or("sdk_workdir")?,
        &["capabilities"],
    )?;
    let caps: Value = serde_json::from_str(&caps).map_err(|_| "sdk_registry")?;
    if caps["data"]["capabilities"]["build.rustc"] != "native-development@1.0.0" {
        return Err("sdk_registry");
    }
    fs::remove_dir_all(work).map_err(|_| "sdk_cleanup")?;
    Ok(())
}

fn mount_sdk() -> Result<()> {
    let media = "/run/homestead-sdk";
    fs::create_dir(media).map_err(|_| "sdk_mountpoint")?;
    output(
        "mount",
        &[
            "-t",
            "ext4",
            "-o",
            "ro,nodev,nosuid,noexec,noload",
            "/dev/vdb",
            media,
        ],
    )
    .map_err(|_| "sdk_mount")?;
    Ok(())
}
fn sdk(checks: &mut Checks) -> Result<()> {
    mount_sdk()?;
    let media = "/run/homestead-sdk";
    let imported = core(&["import", media])?;
    check(checks, "sdk_import", imported["packages"] == 2)?;
    let baseline = core(&["verify"])?["receipt"]["generation"]
        .as_str()
        .ok_or("sdk_generation")?
        .to_owned();
    let installed = core(&["install", "native-cmake", "fixture-service"])?;
    check(
        checks,
        "sdk_install",
        installed["plan"]["capabilities"]["build.gcc"] == "native-development@1.0.0"
            && installed["plan"]["capabilities"]["build.cmake"] == "native-cmake@3.28.3001",
    )?;
    let result = Command::new("su")
        .args([
            "-s",
            "/bin/sh",
            "nobody",
            "-c",
            "/usr/lib/homestead-check --compile",
        ])
        .output()
        .map_err(|_| "sdk_su")?;
    if !result.status.success() {
        let message = String::from_utf8_lossy(&result.stdout);
        if message.trim().starts_with("sdk_")
            && message
                .trim()
                .bytes()
                .all(|b| b == b'_' || b.is_ascii_lowercase())
        {
            eprintln!("CORE_ERROR {}", message.trim());
        }
        return Err("sdk_compile");
    }
    check(checks, "sdk_rebuild", result.stdout == b"rebuilt\n")?;
    output("umount", &[media])?;
    core(&["rollback"])?;
    check(
        checks,
        "sdk_detached",
        !Path::new(CURRENT).join("tree/sdk").exists(),
    )?;
    // Exercise a real, large SDK generation after detaching its original media.
    use std::os::unix::fs::MetadataExt;
    core(&[
        "recover",
        installed["generation"].as_str().ok_or("sdk_generation")?,
    ])?;
    let storage = || {
        core(&["history"])?["storage"]["bytes"]
            .as_u64()
            .ok_or("sdk_storage")
    };
    let compiler = Path::new(CURRENT).join("tree/sdk/bin/cargo");
    let before = fs::metadata(&compiler).map_err(|_| "sdk_metadata")?;
    let size = storage()?;
    core(&["config", "fixture-service", "mode", "verify"])?;
    let after = fs::metadata(&compiler).map_err(|_| "sdk_metadata")?;
    let growth = storage()?.saturating_sub(size);
    check(
        checks,
        "sdk_shared_payload",
        before.ino() == after.ino()
            && before.dev() == after.dev()
            && after.nlink() >= 3
            && growth < 16 * 1024 * 1024
            && core(&["verify"])?["verified_payloads"] == true,
    )?;
    core(&["recover", &baseline])?;
    check(
        checks,
        "sdk_restored",
        !Path::new(CURRENT).join("tree/sdk").exists()
            && core(&["verify"])?["receipt"]["generation"] == baseline,
    )
}

// Three separate boots share one disposable qcow2 overlay. Never run this
// outside a directly booted, network-isolated QA guest.
fn cycle(phase: &str) -> Result<()> {
    let dir = Path::new("/var/lib/homestead");
    let mark = dir.join("test-generation");
    let file = dir.join("current/tree/share/version");
    let assert_eq = |test: bool| if test { Ok(()) } else { Err("cycle_state") };
    let unit = output("systemctl", &["is-active", "homestead-core.service"])?;
    assert_eq(unit.trim() == "active")?;
    match phase {
        "1" => {
            core(&["import", QA])?;
            core(&["install", "fixture-data@1.0.0", "fixture-service"])?;
            core(&["config", "fixture-service", "mode", "verify"])?;
            core(&["service", "enable", "fixture-service"])?;
            let previous = core(&["verify"])?;
            fs::write(
                mark,
                previous["receipt"]["generation"]
                    .as_str()
                    .ok_or("generation")?,
            )
            .map_err(|_| "cycle_marker")?;
            core(&["update", "fixture-data"])?;
            assert_eq(fs::read_to_string(&file).unwrap_or_default() == "2.0.0")?;
            // Corrupt only the synthetic payload. Its prior generation has a separate inode.
            fs::write(file, b"test!").map_err(|_| "cycle_fixture")?;
        }
        "2" | "3" => {
            let wanted = fs::read_to_string(&mark).map_err(|_| "cycle_marker")?;
            let initial = core(&["verify"])?;
            if phase == "3" {
                assert_eq(
                    initial["plan"]["order"] == json!([])
                        && initial["receipt"]["selection"]["profile"] == "safe",
                )?;
                core(&["recover", &wanted])?;
            } else {
                assert_eq(initial["receipt"]["generation"] == wanted)?;
            }
            sleep(Duration::from_millis(300));
            assert_eq(core(&["service", "status", "fixture-service"])?["running"] == true)?;
            assert_eq(core(&["config", "fixture-service"])?["configuration"]["mode"] == "verify")?;
            assert_eq(fs::read_to_string(file).unwrap_or_default() == "1.0.0")?;
        }
        _ => return Err("cycle_phase"),
    }
    assert_eq(
        output("systemctl", &["--failed", "--no-legend", "--plain"])?
            .trim()
            .is_empty(),
    )
}
