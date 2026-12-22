//! Real offline acquisition, GCC build, upstream computations and Core rollback.
//! No fixture payload, model, grant simulator or network transport is used.
use super::{check, core, mount_sdk, output, security, Checks, Result, CURRENT, MANAGER};
use homestead_core::{audit::Journal, crypto, private};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const COMPONENT: &str = "gmp-binomial@6.3.0";
const SOURCE: &str = "mini-gmp-source@6.3.0";
const SDK: &str = "native-development@1.0.0";
const MEDIA: &str = "/run/homestead-sdk";
const STATE: &str = "/var/lib/homestead";
const GROUPS: &str = "/sys/fs/cgroup/system.slice";
const TOOLS: &str = "/usr/bin/homestead-broker";

fn request(action: &Value) -> Vec<u8> {
    json!({"schema":1,"action":action}).to_string().into_bytes()
}
fn forge(action: Value) -> Result<Value> {
    security::success(MANAGER, &["forge"], &request(&action))
}
fn denied(action: &Value, code: &str) -> Result<bool> {
    let value = security::call(MANAGER, &["forge"], &request(action))?;
    Ok(value["ok"] == false && value["error"] == code)
}
fn plan(component: &str) -> Result<Value> {
    forge(json!({"op":"plan","component":component}))
}
fn job(plan: &Value, percent: u16) -> Result<Value> {
    Ok(json!({"op":"integrate","component":plan["component"],
        "job":private::random().map_err(|_|"job")?,"plan_sha256":plan["plan_sha256"],
        "limits":{"cpu_percent":percent,"memory_mib":256,"reserve_mib":512,"tasks":16,"runtime_seconds":90}}))
}
fn used() -> Result<u64> {
    core(&["history"])?["storage"]["bytes"]
        .as_u64()
        .ok_or("usage")
}
fn groups() -> Result<Vec<PathBuf>> {
    Ok(fs::read_dir(GROUPS)
        .map_err(|_| "cgroups")?
        .flatten()
        .filter(|d| d.file_name().to_string_lossy().starts_with("hs-forge-"))
        .map(|d| d.path())
        .collect())
}
fn compiler() -> Result<Option<(String, PathBuf)>> {
    for group in groups()? {
        let processes = fs::read_to_string(group.join("cgroup.procs")).unwrap_or_default();
        for pid in processes.lines() {
            let proc = PathBuf::from(format!("/proc/{pid}"));
            if fs::read_to_string(proc.join("comm"))
                .unwrap_or_default()
                .trim()
                == "cc1"
            {
                return Ok(Some((pid.to_string(), group)));
            }
        }
    }
    Ok(None)
}
fn cancellation(checks: &mut Checks, plan: &Value) -> Result<u64> {
    let action = job(plan, 5)?;
    let mut child = Command::new(MANAGER)
        .arg("forge")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "spawn_build")?;
    child
        .stdin
        .take()
        .ok_or("build_pipe")?
        .write_all(&request(&action))
        .map_err(|_| "build_input")?;
    let start = Instant::now();
    let (pid, group) = loop {
        if let Some(pair) = compiler()? {
            break pair;
        }
        if child.try_wait().map_err(|_| "build_wait")?.is_some() {
            let result = child.wait_with_output().map_err(|_| "early_exit")?;
            if let Ok(v) = serde_json::from_slice::<Value>(&result.stdout) {
                if let Some(e) = v["error"].as_str().filter(|s| {
                    s.len() < 64 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                }) {
                    eprintln!("CORE_ERROR {e}");
                }
            }
            return Err("compiler_not_observed");
        }
        if start.elapsed() > Duration::from_secs(70) {
            let _ = forge(json!({"op":"cancel","job":action["job"]}));
            let _ = child.wait();
            return Err("compiler_timeout");
        }
        thread::sleep(Duration::from_millis(25));
    };
    let status =
        fs::read_to_string(format!("/proc/{pid}/status")).map_err(|_| "compiler_status")?;
    let mounts =
        fs::read_to_string(format!("/proc/{pid}/mountinfo")).map_err(|_| "compiler_mounts")?;
    let prop = |file: &str| {
        fs::read_to_string(group.join(file))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let isolated = status
        .lines()
        .any(|l| l.starts_with("Uid:") && l.split_whitespace().skip(1).all(|x| x != "0"))
        && status.contains("NoNewPrivs:\t1")
        && status.contains("Seccomp:\t2")
        && status.contains("CapEff:\t0000000000000000")
        && mounts.lines().any(|line| line.contains(" /run/inputs ro,"))
        && prop("memory.max") == "268435456"
        && prop("memory.swap.max") == "0"
        && prop("pids.max") == "16"
        && prop("cpu.max") == "20000 100000";
    let running = forge(json!({"op":"status"}))?;
    let start = Instant::now();
    let accepted = forge(json!({"op":"cancel","job":action["job"]}))?;
    let out = child.wait_with_output().map_err(|_| "build_wait")?;
    let elapsed = start.elapsed().as_micros() as u64;
    let response: Value = serde_json::from_slice(&out.stdout).map_err(|_| "cancel_output")?;
    check(
        checks,
        "compiler_isolated",
        isolated && running["phase"] == "compiling" && running["job"] == action["job"],
    )?;
    check(
        checks,
        "cancelled",
        accepted["cancel_requested"] == true
            && !out.status.success()
            && response["error"] == "owner_cancelled"
            && elapsed < 5_000_000
            && forge(json!({"op":"status"}))?["phase"] == "cancelled",
    )?;
    check(
        checks,
        "cancel_cleanup",
        !Path::new(&format!("/proc/{pid}")).exists()
            && groups()?.is_empty()
            && !Path::new(STATE).join("forge/.preparing").exists()
            && core(&["capabilities"])?["generation"] == plan["generation"]
            && core(&["providers"])?["providers"]["math.binomial"].is_null(),
    )?;
    Ok(elapsed)
}
fn tamper_source(license: &str) -> Result<bool> {
    // Only a private copy of the actual signed source bundle is changed.
    let dir = "/run/forge-damaged";
    output("cp", &["-a", "/run/homestead-sdk/forge/gmp", dir])?;
    let file = Path::new(dir).join("objects").join(license);
    let mut bytes = fs::read(&file).map_err(|_| "license_read")?;
    bytes[0] ^= 1;
    fs::write(file, bytes).map_err(|_| "license_write")?;
    let response = security::call(MANAGER, &["import", dir], b"")?;
    fs::remove_dir_all(dir).map_err(|_| "license_cleanup")?;
    Ok(response["error"] == "payload_hash"
        && core(&["providers"])?["providers"]["source.mini-gmp"].is_null())
}
fn block(digest: &str, value: bool) -> Result<()> {
    security::run_cli(
        &[
            if value {
                "block-digest"
            } else {
                "unblock-digest"
            },
            digest,
        ],
        b"",
    )?;
    Ok(())
}

fn acquire_request(pin: &Value) -> Value {
    json!({"op":"acquire","component":pin["component"],
        "archive_sha256":pin["archive_sha256"],"license":pin["license"]})
}

fn group_metrics(result: &Value, elapsed: u64, count: usize) -> Value {
    json!({"count":count,"total_ns":elapsed,"direct_ns":result["elapsed_ns"],
           "worker_ns":result["worker_ns"],"service_ns":result["service_ns"],
           "peak_bytes":result["peak_bytes"]})
}

fn qualification(built: &Value) -> Value {
    json!({"build":built["build"],"benchmark":built["benchmark"],
        "binary_bytes":built["binary_bytes"],"binary_sha256":built["binary_sha256"],
        "archive_sha256":built["archive_sha256"],"added_bytes":built["added_bytes"]})
}

// Exercise the same owner actions, detached SDK, broker and recovery paths
// with a second numerical contract. Integer arithmetic provides an independent
// oracle for the double-precision x86-64 kernel.
fn dot(checks: &mut Checks, initial: &Value, pin: &Value, gmp: &Value) -> Result<Value> {
    let id = pin["component"].as_str().ok_or("dot_pin")?;
    let tree = Path::new(CURRENT).join("tree");
    let found = forge(json!({"op":"discover","query":"math.dot"}))?;
    let mut wrong = acquire_request(gmp);
    wrong["component"] = json!(id);
    check(
        checks,
        "recipe_binding",
        found["candidates"][0]["id"] == id
            && found["candidates"][0]["status"] == "source_required"
            && denied(&wrong, "approval_mismatch")?,
    )?;
    fs::remove_dir(MEDIA).map_err(|_| "sdk_mountpoint")?;
    mount_sdk()?;
    let acquire = acquire_request(pin);
    let header = pin["adapters"]["common.h"].as_str().ok_or("dot_header")?;
    block(header, true)?;
    check(checks, "adapter_block", denied(&acquire, "blocked_digest")?)?;
    block(header, false)?;
    let added = forge(acquire.clone())?;
    let p = plan(id)?;
    let order = p["build"]["order"].as_array().ok_or("dot_graph")?;
    check(
        checks,
        "dot_acquisition",
        added["acquired"]["packages"] == 1
            && added["acquired"]["objects"] == 5
            && forge(acquire)?["cached"] == true
            && core(&["capabilities"])? == *initial
            && order.len() == 2
            && order.contains(&pin["source"])
            && order.contains(&json!(SDK))
            && p["runtime"]["capabilities"]["build.gcc"].is_null()
            && p["runtime"]["capabilities"]["math.dot"] == id,
    )?;
    let mut mixed = job(&p, 25)?;
    mixed["component"] = json!(COMPONENT);
    check(checks, "cross_recipe_plan", denied(&mixed, "stale_plan")?)?;
    let built = forge(job(&p, 25)?)?;
    let generation = &built["generation"];
    output("umount", &[MEDIA])?;
    let elf = fs::read(tree.join("bin/openblas-dot")).map_err(|_| "dot_binary")?;
    check(
        checks,
        "dot_activation",
        built["evidence_saved"] == true
            && built["reused"] == false
            && built["binary_sha256"] == pin["binary_sha256"]
            && built["benchmark"]["errors"] == 0
            && built["binary_sha256"] == crypto::hash(&elf).map_err(|_| "hash")?
            && core(&["verify"])?["verified_payloads"] == true
            && tree.join("share/forge/openblas/LICENSE").is_file()
            && !tree.join("sdk").exists()
            && !tree.join("bin/gmp-binomial").exists(),
    )?;
    let mut inputs = Vec::new();
    let mut expected = Vec::new();
    for case in pin["cases"].as_array().ok_or("dot_cases")? {
        let input = &case["input"];
        let x = input["x"].as_array().ok_or("dot_input")?;
        let y = input["y"].as_array().ok_or("dot_input")?;
        let mut sum = 0i64;
        for (a, b) in x.iter().zip(y) {
            sum += a.as_i64().ok_or("dot_input")? * b.as_i64().ok_or("dot_input")?;
        }
        inputs.push(input);
        expected.push(json!({"length":x.len(),"decimal":sum.to_string()}));
    }
    let action = json!({"tool":"forge_dot","generation":generation,"inputs":inputs});
    let mut invalid = action.clone();
    invalid["inputs"] = json!([{"x":[1,2],"y":[1]}]);
    let bad = json!({"project":"engineering","action":invalid});
    check(
        checks,
        "dot_length_guard",
        security::call(TOOLS, &["invoke"], bad.to_string().as_bytes())?["error"]
            == "invalid_action",
    )?;
    let warm = security::invoke(action.clone())?;
    let start = Instant::now();
    let result = security::invoke(action.clone())?;
    let elapsed = start.elapsed().as_nanos() as u64;
    check(
        checks,
        "integer_oracle",
        result["generation"] == *generation
            && result["component"] == id
            && result["results"] == json!(expected)
            && warm["results"] == result["results"],
    )?;
    let mut boundary = action.clone();
    boundary["inputs"] = json!([{"x":vec![i16::MIN;256],"y":vec![i16::MIN;256]}]);
    check(
        checks,
        "dot_boundary",
        security::invoke(boundary)?["results"] == json!([{"length":256,"decimal":"274877906944"}]),
    )?;
    forge(json!({"op":"rollback","generation":generation}))?;
    check(
        checks,
        "dot_rollback",
        core(&["capabilities"])? == *initial
            && !tree.join("bin/openblas-dot").exists()
            && security::decision(action.clone())?["error"] == "stale_generation",
    )?;

    // No SDK is mounted. Requalify both from cache and undo only the last root.
    let first = forge(job(&plan(COMPONENT)?, 25)?)?;
    let prior = core(&["capabilities"])?;
    let both = forge(job(&plan(id)?, 25)?)?;
    let caps = core(&["capabilities"])?;
    let mut retry = action;
    retry["generation"] = both["generation"].clone();
    check(
        checks,
        "coexisting_providers",
        first["reused"] == true
            && both["reused"] == true
            && both["build"].is_null()
            && caps["capabilities"]["math.binomial"] == COMPONENT
            && caps["capabilities"]["math.dot"] == id
            && security::invoke(retry)?["results"] == result["results"],
    )?;
    forge(json!({"op":"rollback","generation":both["generation"]}))?;
    check(
        checks,
        "scoped_rollback",
        core(&["capabilities"])? == prior
            && tree.join("bin/gmp-binomial").is_file()
            && !tree.join("bin/openblas-dot").exists(),
    )?;
    core(&["remove", "gmp-binomial"])?;
    check(
        checks,
        "restored_selection",
        core(&["capabilities"])?["capabilities"] == initial["capabilities"],
    )?;
    let mut report = qualification(&built);
    report["results"] = result["results"].clone();
    report["grouped"] = group_metrics(&result, elapsed, expected.len());
    Ok(report)
}

pub(super) fn run(checks: &mut Checks) -> Result<Value> {
    let book: Value =
        serde_json::from_slice(include_bytes!("../../forge/recipe.json")).map_err(|_| "pin")?;
    let pins = book["recipes"].as_array().ok_or("pin")?;
    let pin = pins
        .iter()
        .find(|p| p["component"] == COMPONENT)
        .ok_or("pin")?;
    let second = pins
        .iter()
        .find(|p| p["tool"] == "forge_dot")
        .ok_or("dot_pin")?;
    let digest = pin["binary_sha256"].as_str().ok_or("pin")?;
    let initial = core(&["capabilities"])?;
    let baseline = used()?;
    check(
        checks,
        "offline_core",
        initial["capabilities"]["storage.virtio"] == "virtio-storage@1.0.0"
            && initial["capabilities"]["math.binomial"].is_null()
            && initial["capabilities"]["math.dot"].is_null()
            && !Path::new("/usr/bin/gcc").exists()
            && !Path::new(CURRENT).join("tree/sdk").exists()
            && !Path::new("/usr/lib/homestead-fixture").exists(),
    )?;
    let search = forge(json!({"op":"discover","query":"binomial"}))?;
    let candidate = &search["candidates"][0];
    check(
        checks,
        "catalogue_ranking",
        candidate["id"] == COMPONENT
            && candidate["status"] == "source_required"
            && candidate["provenance"]["archive_sha256"] == pin["archive_sha256"]
            && forge(json!({"op":"discover","query":"FFT"}))?["candidates"][0]["status"]
                == "review_required",
    )?;
    let acquire = acquire_request(pin);
    let mut unpriv = Command::new(MANAGER)
        .arg("forge")
        .gid(65534)
        .uid(65534)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "owner_probe")?;
    unpriv
        .stdin
        .take()
        .ok_or("owner_pipe")?
        .write_all(&request(&acquire))
        .map_err(|_| "owner_write")?;
    let out = unpriv.wait_with_output().map_err(|_| "owner_wait")?;
    check(
        checks,
        "owner_required",
        !out.status.success() && String::from_utf8_lossy(&out.stdout).contains("owner_required"),
    )?;
    let discovery = json!({"tool":"forge_discover","query":"math.binomial"});
    let invocation = json!({"project":"engineering","action":discovery});
    check(
        checks,
        "locked_broker",
        security::call(TOOLS, &["invoke"], invocation.to_string().as_bytes())?["error"]
            == "workspace_locked",
    )?;
    let secret = private::random().map_err(|_| "secret")?;
    security::provision(secret.as_bytes())?;
    mount_sdk()?;
    let mut wrong = acquire.clone();
    wrong["license"] = json!("changed");
    check(checks, "license_pin", denied(&wrong, "approval_mismatch")?)?;
    wrong = acquire.clone();
    wrong["archive_sha256"] = json!("0".repeat(64));
    check(
        checks,
        "provenance_pin",
        denied(&wrong, "approval_mismatch")?
            && denied(
                &json!({"op":"plan","component":"firmware@1.0.0"}),
                "unreviewed_component",
            )?,
    )?;
    check(
        checks,
        "source_integrity",
        tamper_source(pin["members"]["COPYINGv2"].as_str().ok_or("pin")?)?,
    )?;
    block(digest, true)?;
    check(
        checks,
        "blocked_source",
        denied(&acquire, "blocked_digest")?,
    )?;
    block(digest, false)?;
    let added = forge(acquire.clone())?;
    check(
        checks,
        "signed_acquisition",
        added["acquired"]["packages"] == 1
            && added["acquired"]["objects"] == 8
            && forge(acquire)?["cached"] == true
            && core(&["capabilities"])? == initial,
    )?;
    let after_source = used()?;
    let p = plan(COMPONENT)?;
    check(
        checks,
        "compiler_graph",
        p["build"]["order"] == json!([SOURCE, SDK])
            && p["runtime"]["capabilities"]["math.binomial"] == COMPONENT
            && p["runtime"]["capabilities"]["build.gcc"].is_null()
            && !p["reuse"].as_bool().unwrap_or(true),
    )?;
    let mut stale = job(&p, 25)?;
    stale["plan_sha256"] = json!("0".repeat(64));
    check(checks, "stale_plan", denied(&stale, "stale_plan")?)?;
    check(
        checks,
        "limit_refusal",
        denied(&job(&p, 55)?, "forge_limits")?,
    )?;
    let cancel_us = cancellation(checks, &p)?;
    let built = forge(job(&p, 25)?)?;
    let generation = &built["generation"];
    check(
        checks,
        "measured_build",
        built["reused"] == false
            && built["evidence_saved"] == true
            && built["binary_sha256"] == digest
            && built["benchmark"]["cases"] == 6
            && built["benchmark"]["errors"] == 0
            && built["build"]["peak_bytes"].as_u64().is_some_and(|v| v > 0),
    )?;
    let caps = core(&["capabilities"])?;
    let tree = Path::new(CURRENT).join("tree");
    let executable = fs::read(tree.join("bin/gmp-binomial")).map_err(|_| "installed_elf")?;
    check(
        checks,
        "signed_activation",
        caps["generation"] == *generation
            && caps["capabilities"]["math.binomial"] == COMPONENT
            && crypto::hash(&executable).map_err(|_| "hash")? == digest
            && executable.starts_with(b"\x7fELF")
            && core(&["verify"])?["verified_payloads"] == true
            && tree.join("share/forge/gmp/COPYING.LESSERv3").is_file()
            && built["previous"] == initial["generation"],
    )?;
    let after_install = used()?;
    output("umount", &[MEDIA])?;
    check(
        checks,
        "sdk_detached",
        !tree.join("sdk").exists()
            && !Path::new(MEDIA).join("objects").exists()
            && !Path::new(STATE).join("forge/.preparing").exists(),
    )?;
    let found = security::invoke(discovery)?;
    check(
        checks,
        "broker_discovery",
        found["generation"] == *generation
            && found["candidates"][0]["id"] == COMPONENT
            && found["candidates"][0]["status"] == "active",
    )?;
    let pair = json!({"n":512,"k":256});
    let compute = json!({"tool":"forge_binomial","generation":generation,"inputs":[pair]});
    let mut old = compute.clone();
    old["generation"] = initial["generation"].clone();
    check(
        checks,
        "generation_binding",
        security::decision(old.clone())?["error"] == "stale_generation",
    )?;
    let mut total_ns = Vec::new();
    let mut direct_ns = Vec::new();
    let mut peaks = Vec::new();
    let mut service_ns = Vec::new();
    let mut worker_ns = Vec::new();
    let mut reference = String::new();
    for i in 0..12 {
        let start = Instant::now();
        let result = security::invoke(compute.clone())?;
        let elapsed = start.elapsed().as_nanos() as u64;
        let value = result["results"][0]["decimal"]
            .as_str()
            .ok_or("missing_result")?;
        if result["results"].as_array().map(Vec::len) != Some(1) {
            return Err("result_count");
        }
        if i == 0 {
            reference = value.into();
            continue;
        }
        if value != reference || result["generation"] != *generation {
            return Err("different_result");
        }
        total_ns.push(elapsed);
        direct_ns.push(result["elapsed_ns"].as_u64().ok_or("runtime")?);
        service_ns.push(result["service_ns"].as_u64().ok_or("service_time")?);
        worker_ns.push(result["worker_ns"].as_u64().ok_or("worker_time")?);
        peaks.push(result["peak_bytes"].as_u64().ok_or("runtime_memory")?);
    }
    check(
        checks,
        "exact_arithmetic",
        reference.len() == 153 && total_ns.len() == 11,
    )?;
    let mut grouped = compute.clone();
    grouped["inputs"] = json!([{"n":0,"k":0},{"n":100,"k":50},{"n":4096,"k":4096}]);
    check(
        checks,
        "ordered_results",
        security::invoke(grouped.clone())?["results"]
            == json!([{"n":0,"k":0,"decimal":"1"},{"n":100,"k":50,"decimal":"100891344545564193334812497256"},
              {"n":4096,"k":4096,"decimal":"1"}]),
    )?;
    grouped["inputs"] = json!(vec![json!({"n":4096,"k":2048}); 16]);
    let large = security::invoke(grouped.clone())?;
    let large = large["results"].as_array().ok_or("large_batch")?;
    check(
        checks,
        "full_batch",
        large.len() == 16
            && large.iter().all(|item| {
                item["n"] == 4096
                    && item["k"] == 2048
                    && item["decimal"].as_str().is_some_and(|v| {
                        crypto::hash(v.as_bytes()).ok().as_deref()
                            == Some(
                                "6bba936f90de0c816fb566f06a039d1d0a075d0aec26637dfde8dcfc6d7e8a89",
                            )
                    })
            }),
    )?;
    grouped["inputs"] = json!(vec![pair.clone(); 17]);
    let bad = json!({"project":"engineering","action":grouped});
    check(
        checks,
        "batch_limit",
        security::call(TOOLS, &["invoke"], bad.to_string().as_bytes())?["error"]
            == "invalid_action",
    )?;
    // Exactly eleven upstream executions for both measurements. Warm each
    // request shape once. The worker performs no memoization or deduplication.
    grouped["inputs"] = json!(vec![pair; 11]);
    let expected = json!(vec![json!({"n":512,"k":256,"decimal":reference}); 11]);
    if security::invoke(grouped.clone())?["results"] != expected {
        return Err("group_warmup");
    }
    let start = Instant::now();
    let result = security::invoke(grouped)?;
    let group_ns = start.elapsed().as_nanos() as u64;
    check(
        checks,
        "equal_work",
        result["results"] == expected && result["generation"] == *generation,
    )?;
    let grouped = group_metrics(&result, group_ns, 11);
    block(digest, true)?;
    check(
        checks,
        "blocked_provider",
        security::decision(compute.clone())?["error"] == "blocked_digest",
    )?;
    block(digest, false)?;
    check(
        checks,
        "stale_rollback",
        denied(
            &json!({"op":"rollback","generation":initial["generation"]}),
            "stale_generation",
        )?,
    )?;
    forge(json!({"op":"rollback","generation":generation}))?;
    check(
        checks,
        "rollback",
        core(&["capabilities"])? == initial
            && !tree.join("bin/gmp-binomial").exists()
            && security::decision(old)?["error"] == "provider_inactive",
    )?;
    let cached = plan(COMPONENT)?;
    let reused = forge(job(&cached, 25)?)?;
    check(
        checks,
        "artifact_reuse",
        cached["build"].is_null()
            && cached["reuse"] == true
            && reused["reused"] == true
            && reused["build"].is_null()
            && reused["benchmark"]["errors"] == 0
            && core(&["capabilities"])?["capabilities"]["math.binomial"] == COMPONENT,
    )?;
    forge(json!({"op":"rollback","generation":reused["generation"]}))?;
    let blob = Path::new(STATE)
        .join("objects")
        .join(format!("{digest}.cache"));
    let mut damaged = executable.clone();
    damaged[0] ^= 1;
    fs::write(&blob, damaged).map_err(|_| "tamper_cache")?;
    let refused = denied(&job(&cached, 25)?, "forge_binary_pin")?;
    fs::write(&blob, executable).map_err(|_| "restore_cache")?;
    check(
        checks,
        "damaged_artifact",
        refused && core(&["capabilities"])? == initial,
    )?;
    let second = dot(checks, &initial, second, pin)?;
    let journal =
        Journal::open(&Path::new(STATE).join("forge/audit")).map_err(|_| "forge_journal")?;
    check(
        checks,
        "journal",
        journal
            .recent("forge_commit")
            .map_err(|_| "commit_journal")?
            == 5
            && journal.recent("forge_abort").map_err(|_| "abort_journal")? == 2,
    )?;
    security::run_cli(&["lock"], b"")?;
    check(
        checks,
        "healthy",
        groups()?.is_empty()
            && output("systemctl", &["--failed", "--no-legend", "--plain"])?
                .trim()
                .is_empty(),
    )?;
    let mut report = qualification(&built);
    report["store_bytes"] = json!([baseline, after_source, after_install]);
    report["cancel_us"] = json!(cancel_us);
    report["result"] = json!(reference);
    report["total_ns"] = json!(total_ns);
    report["direct_ns"] = json!(direct_ns);
    report["worker_ns"] = json!(worker_ns);
    report["service_ns"] = json!(service_ns);
    report["peaks"] = json!(peaks);
    report["grouped"] = grouped;
    report["dot"] = second;
    Ok(report)
}
