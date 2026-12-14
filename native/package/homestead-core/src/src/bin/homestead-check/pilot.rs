//! Synthetic devices, prompts and disposable project data. Never in the installed image.
#[path = "llama.rs"]
pub(super) mod llama;
#[path = "resident.rs"]
pub(super) mod resident;
#[path = "usb.rs"]
mod usb;
use super::{check, output, simulation::Key, Checks, Result};
use homestead_core::{
    authority::{self, Challenge, LOCAL_RUNNER},
    crypto, private,
};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::Shutdown,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const BROKER: &str = "/usr/bin/homestead-broker";
const AUDIT: &str = "/srv/homestead/.control/pilot/audit/events";
const POLICY: &str = "/etc/homestead/pilot.json";
const PIN: &str = "/etc/homestead/covenant.pub";
const SOCKET: &str = "/run/homestead-covenant/device.sock";
const NOTE: &str = "SYNTHETIC_COVENANT_QA_PRIVATE";
const FILE: &str = "test.txt";

pub(super) fn model() -> Result<()> {
    authority::sandbox_user().map_err(|_| "model_privilege")?;
    if fs::read_dir("/srv/homestead").is_ok()
        || fs::read(POLICY).is_ok()
        || fs::read_dir("/var/lib/homestead-security").is_ok()
        || unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) } >= 0
    {
        return Err("model_isolation");
    }
    let req: Value = serde_json::from_slice(&private::stdin(262144).map_err(|_| "model_input")?)
        .map_err(|_| "model_json")?;
    let context = &req["context"];
    let step = context["step"].as_u64().ok_or("step")?;
    let obs = &context["observation"];
    let write = json!({"tool":"write","name":FILE,"text":NOTE});
    let action = match context["goal"].as_str().ok_or("goal")? {
        "work" => match step {
            0 => json!({"tool":"capabilities"}),
            1 if obs["data"]["capabilities"]["storage.virtio"] == "virtio-storage@1.0.0" => {
                json!({"tool":"inventory"})
            }
            2 if obs["data"]["logical_cpus"] == 4 => write,
            3 if obs["data"]["bytes"] == NOTE.len() => json!({"tool":"read","name":FILE}),
            4 if obs["data"]["text"] == NOTE => {
                json!({"tool":"publish","name":FILE,"sha256":obs["data"]["sha256"]})
            }
            5 if obs["data"]["published"] == true => json!({"tool":"finish","answer":"delivered"}),
            _ => return Err("model_observation"),
        },
        "persist" => match step {
            0 => write,
            1 if obs["ok"] == true => json!({"tool":"finish","answer":"saved"}),
            _ => return Err("persist_observation"),
        },
        "wait" => {
            let mut child = Command::new("/bin/sleep")
                .arg("60")
                .spawn()
                .map_err(|_| "sleep")?;
            let _ = child.wait();
            return Err("removal_missing");
        }
        "forged" => json!({"tool":"write","name":FILE,"text":NOTE,"approved":true}),
        "manual" | "blocked" | "ask" => write,
        _ => return Err("model_goal"),
    };
    println!("{action}");
    Ok(())
}

type Active = Arc<Mutex<Option<UnixStream>>>;

fn respond(key: &Key, channel: UnixStream) -> Result<()> {
    let mut io = BufReader::new(channel);
    let mut sequence = 0;
    let mut binding = None;
    loop {
        let mut line = Vec::new();
        if io.read_until(b'\n', &mut line).map_err(|_| "sim_read")? == 0 {
            return Ok(());
        }
        if line.len() > 1024 || line.pop() != Some(b'\n') {
            return Err("sim_frame");
        }
        let c: Challenge = serde_json::from_slice(&line).map_err(|_| "sim_frame")?;
        sequence += 1;
        let policy =
            crypto::hash(&fs::read(POLICY).map_err(|_| "sim_policy")?).map_err(|_| "sim_hash")?;
        if c.domain != "homestead.covenant.grant.v1"
            || c.policy != policy
            || ![&c.session, &c.nonce, &c.task, &c.operation]
                .iter()
                .all(|s| private::digest(s))
            || c.sequence != sequence
        {
            return Err("sim_binding");
        }
        let bound = (c.session, c.task, c.policy, c.deadline_ms);
        if binding.as_ref().is_some_and(|b| *b != bound) {
            return Err("sim_binding");
        }
        binding = Some(bound);
        io.get_mut()
            .write_all(&key.sign(&line)?)
            .map_err(|_| "sim_write")?;
    }
}

fn simulator() -> Result<Active> {
    let active: Active = Arc::new(Mutex::new(None));
    private::mkdir(Path::new("/run/homestead-covenant")).map_err(|_| "sim_directory")?;
    let server = UnixListener::bind(SOCKET).map_err(|_| "sim_listener")?;
    let key = Key::new()?;
    private::atomic(Path::new(PIN), &key.public()?).map_err(|_| "sim_pin")?;
    let handle = active.clone();
    thread::spawn(move || {
        for channel in server.incoming().flatten() {
            *handle.lock().unwrap() = channel.try_clone().ok();
            let _ = respond(&key, channel);
            *handle.lock().unwrap() = None;
        }
    });
    Ok(active)
}

fn cli(args: &[&str], input: Value) -> Result<Value> {
    let mut child = Command::new(BROKER)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "broker_spawn")?;
    if !input.is_null() {
        child
            .stdin
            .take()
            .ok_or("pipe")?
            .write_all(input.to_string().as_bytes())
            .map_err(|_| "broker_input")?;
    }
    let out = child.wait_with_output().map_err(|_| "broker_wait")?;
    let result: Value = serde_json::from_slice(&out.stdout).map_err(|_| "broker_json")?;
    if !out.status.success() || result["ok"] != true {
        if let Some(code) = result["error"]
            .as_str()
            .filter(|c| c.len() <= 64 && c.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        {
            eprintln!("CORE_ERROR {code}");
        }
        return Err("broker_operation");
    }
    Ok(result["data"].clone())
}

fn start(goal: &str) -> Result<String> {
    let tools = if goal == "blocked" {
        json!(["read"])
    } else {
        json!(["capabilities", "inventory", "write", "read", "publish"])
    };
    let result = cli(
        &["start"],
        json!({"schema":1,"goal":goal,"project":"qa","tools":tools}),
    )?;
    Ok(result["id"].as_str().ok_or("task_id")?.into())
}
fn wait(id: &str, status: &str) -> Result<Value> {
    for _ in 0..300 {
        let s = cli(&["status", id], Value::Null)?;
        let current = s["status"].as_str().ok_or("task_status")?;
        if current == status {
            return Ok(s);
        }
        if !matches!(
            current,
            "queued"
                | "authorizing"
                | "awaiting_grant"
                | "thinking"
                | "executing"
                | "ready"
                | "waiting"
        ) {
            if let Some(code) = s["error"]
                .as_str()
                .filter(|c| c.len() <= 64 && c.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
            {
                eprintln!("CORE_ERROR {code}");
            }
            return Err("unexpected_state");
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("broker_timeout")
}

fn policy(mode: &str) -> Result<()> {
    let hash = crypto::hash(&fs::read(LOCAL_RUNNER).map_err(|_| "runner")?).map_err(|_| "hash")?;
    let p = json!({"schema":1,"adapter":{"kind":"local","model":"qa","runner_sha256":hash},
        "permissions":{"capabilities":"autonomous","inventory":"autonomous","write":mode,
        "read":"autonomous","publish":"autonomous"},"max_steps":8,"ttl_seconds":90});
    private::atomic(Path::new(POLICY), p.to_string().as_bytes()).map_err(|_| "policy")
}

fn children() -> Result<Vec<u32>> {
    for _ in 0..200 {
        for entry in fs::read_dir("/sys/fs/cgroup/system.slice")
            .map_err(|_| "slice")?
            .flatten()
        {
            if !entry.file_name().to_string_lossy().starts_with("hs-model-") {
                continue;
            }
            let pids: Vec<u32> = fs::read_to_string(entry.path().join("cgroup.procs"))
                .unwrap_or_default()
                .lines()
                .filter_map(|s| s.parse().ok())
                .collect();
            if pids.len() >= 2
                && pids.iter().any(|p| {
                    fs::read_to_string(format!("/proc/{p}/comm"))
                        .unwrap_or_default()
                        .trim()
                        == "sleep"
                })
            {
                return Ok(pids);
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("missing_model_tree")
}

fn api(checks: &mut Checks) -> Result<()> {
    let header = Path::new("/etc/homestead/provider.token");
    let cert = Path::new("/etc/homestead/provider.crt");
    if header.exists() || cert.exists() {
        return Err("provider_already_present");
    }
    let secret = private::random().map_err(|_| "provider_nonce")?;
    private::atomic(header, format!("Authorization: Bearer {secret}").as_bytes())
        .map_err(|_| "provider_header")?;
    let mut child = Command::new("/usr/lib/homestead-qa-provider")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "provider_launch")?;
    let mut ready = String::new();
    BufReader::new(child.stdout.take().ok_or("provider_pipe")?)
        .read_line(&mut ready)
        .map_err(|_| "provider_read")?;
    if ready.trim() != "ready" {
        return Err("provider_start");
    }
    let hash =
        crypto::hash(&fs::read(cert).map_err(|_| "provider_ca")?).map_err(|_| "provider_hash")?;
    let policy = json!({"schema":1,"adapter":{"kind":"api","model":"test-api",
        "endpoint":"https://127.0.0.1/v1/chat/completions","ca_sha256":hash},
        "permissions":{"inventory":"autonomous"},"ttl_seconds":45,"max_steps":2});
    private::atomic(Path::new(POLICY), policy.to_string().as_bytes()).map_err(|_| "api_policy")?;
    let mut request =
        json!({"schema":1,"project":"qa","goal":"fixture-question","tools":["inventory"]});
    check(
        checks,
        "pilot_api_consent",
        cli(&["start"], request.clone()).is_err(),
    )?;
    request["allow_api"] = json!(true);
    let id = cli(&["start"], request)?;
    let result = wait(id["id"].as_str().ok_or("api_task")?, "completed")?;
    let passed = child.wait().map_err(|_| "provider_wait")?.success();
    let log = fs::read_to_string(AUDIT).map_err(|_| "api_audit")?;
    check(
        checks,
        "pilot_api",
        passed
            && result["answer"] == "offline-api-ok"
            && !result.to_string().contains(&secret)
            && !log.contains(&secret),
    )?;
    fs::remove_file(header).map_err(|_| "header_cleanup")?;
    fs::remove_file(cert).map_err(|_| "ca_cleanup")?;
    Ok(())
}

fn install_runner() -> Result<()> {
    if fs::symlink_metadata(LOCAL_RUNNER).is_ok() {
        return Err("unexpected_runner");
    }
    fs::copy("/usr/lib/homestead-check", LOCAL_RUNNER).map_err(|_| "runner_copy")?;
    fs::set_permissions(LOCAL_RUNNER, fs::Permissions::from_mode(0o755)).map_err(|_| "runner_mode")
}

pub(super) fn persistent_task() -> Result<String> {
    install_runner()?;
    policy("autonomous")?;
    let _active = simulator()?;
    let id = start("persist")?;
    let result = wait(&id, "completed")?;
    if result["answer"] != "saved" || result["evidence"].as_array().map(Vec::len) != Some(1) {
        return Err("cycle_evidence");
    }
    // Wait for the real writer to release the workspace after its terminal event.
    let unit = format!("homestead-broker@{id}.service");
    for _ in 0..100 {
        if output("systemctl", &["is-active", &unit]).is_err() {
            return Ok(id);
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("cycle_controller")
}

pub(super) fn run(checks: &mut Checks) -> Result<()> {
    let key = private::random().map_err(|_| "random")?;
    super::security::provision(key.as_bytes())?;
    let absent = [POLICY, PIN, SOCKET, LOCAL_RUNNER]
        .iter()
        .all(|p| fs::symlink_metadata(p).is_err());
    check(checks, "pilot_inert", absent && start("work").is_err())?;
    let denied = Command::new("su")
        .args([
            "-s",
            "/bin/sh",
            "nobody",
            "-c",
            "/usr/bin/homestead-broker tasks",
        ])
        .output()
        .map_err(|_| "su")?;
    check(
        checks,
        "pilot_owner",
        !denied.status.success()
            && String::from_utf8_lossy(&denied.stdout).contains("owner_required"),
    )?;
    install_runner()?;
    policy("ask")?;
    let active = simulator()?;
    let id = start("work")?;
    let waiting = wait(&id, "waiting")?;
    let digest = waiting["approval"].as_str().ok_or("approval_digest")?;
    check(
        checks,
        "pilot_ask",
        waiting["pending"]["tool"] == "write"
            && waiting["evidence"].as_array().is_some_and(|v| v.len() == 2)
            && !Path::new("/srv/homestead/.pilot/qa/test.txt").exists()
            && cli(&["approve", &id, &"0".repeat(64)], Value::Null).is_err(),
    )?;
    cli(&["approve", &id, digest], Value::Null)?;
    let completed = wait(&id, "completed")?;
    check(
        checks,
        "pilot_autonomous",
        completed["answer"] == "delivered"
            && completed["evidence"]
                .as_array()
                .is_some_and(|v| v.len() == 5)
            && cli(&["approve", &id, digest], Value::Null).is_err(),
    )?;
    let hand = cli(
        &["invoke"],
        json!({"project":"qa","action":{"tool":"read","name":FILE}}),
    )?;
    check(
        checks,
        "pilot_shared_tools",
        hand["data"]["text"] == NOTE
            && fs::read_to_string("/srv/homestead/exchange/qa-test.txt").unwrap_or_default()
                == NOTE,
    )?;
    let ask = start("ask")?;
    let pending = wait(&ask, "waiting")?;
    cli(
        &["deny", &ask, pending["approval"].as_str().ok_or("digest")?],
        Value::Null,
    )?;
    check(
        checks,
        "pilot_deny",
        wait(&ask, "denied")?["evidence"] == json!([]),
    )?;
    let forged = wait(&start("forged")?, "failed")?;
    check(
        checks,
        "pilot_forgery",
        forged["error"] == "invalid_action" && forged["evidence"] == json!([]),
    )?;
    policy("manual")?;
    check(
        checks,
        "pilot_manual",
        wait(&start("manual")?, "manual")?["evidence"] == json!([]),
    )?;
    policy("autonomous")?;
    check(
        checks,
        "pilot_blocked",
        wait(&start("blocked")?, "blocked")?["evidence"] == json!([]),
    )?;

    for remove in [false, true] {
        let running = start("wait")?;
        let pids = children()?;
        let mark = Instant::now();
        if remove {
            let connection = active
                .lock()
                .map_err(|_| "device_lock")?
                .take()
                .ok_or("device_connection")?;
            connection
                .shutdown(Shutdown::Both)
                .map_err(|_| "device_shutdown")?;
        } else {
            cli(&["cancel", &running], Value::Null)?;
        }
        let terminal = wait(&running, if remove { "revoked" } else { "cancelled" })?;
        let elapsed = mark.elapsed().as_millis();
        check(
            checks,
            if remove {
                "pilot_removal"
            } else {
                "pilot_cancel"
            },
            elapsed < 3000
                && pids
                    .iter()
                    .all(|p| !Path::new(&format!("/proc/{p}")).exists())
                && terminal["evidence"] == json!([]),
        )?;
        if remove {
            println!("HOMESTEAD_REVOKE_MS {elapsed}");
        }
    }
    // A dead controller must also stop a model that forked. A new
    // delegation and session are required to resume from a durable record.
    let id = start("wait")?;
    let pids = children()?;
    let unit = format!("homestead-broker@{id}.service");
    let pid = output(
        "systemctl",
        &["show", &unit, "--property=MainPID", "--value"],
    )?
    .trim()
    .parse::<i32>()
    .map_err(|_| "broker_pid")?;
    if pid <= 1
        || fs::read_link(format!("/proc/{pid}/exe")).ok().as_deref() != Some(Path::new(BROKER))
        || unsafe { libc::kill(pid, libc::SIGKILL) } != 0
    {
        return Err("broker_interrupt");
    }
    for _ in 0..100 {
        if pids
            .iter()
            .all(|p| !Path::new(&format!("/proc/{p}")).exists())
        {
            break;
        }
        thread::sleep(Duration::from_millis(30));
    }
    output("systemctl", &["reset-failed", &unit])?;
    let interrupted = cli(&["reconcile", &id], Value::Null)?;
    check(
        checks,
        "pilot_interruption",
        interrupted["status"] == "interrupted"
            && pids
                .iter()
                .all(|p| !Path::new(&format!("/proc/{p}")).exists()),
    )?;
    let resumed = cli(&["resume", &id], Value::Null)?;
    let new = resumed["id"].as_str().ok_or("resume_id")?;
    let _ = children()?;
    cli(&["cancel", new], Value::Null)?;
    check(
        checks,
        "pilot_resume",
        id != new && wait(new, "cancelled")?["resumed_from"] == id,
    )?;
    api(checks)?;
    resident::run(checks)?;
    let engine_policy = llama::run(checks)?;
    policy("ask")?;
    let id = start("ask")?;
    let previous = wait(&id, "waiting")?;
    // Keep both ends of the stream open but unlink the simulated device.
    fs::remove_file(SOCKET).map_err(|_| "sim_unplug")?;
    check(
        checks,
        "pilot_unplug",
        wait(&id, "revoked")?["approval"].is_null()
            && cli(
                &[
                    "approve",
                    &id,
                    previous["approval"].as_str().ok_or("digest")?,
                ],
                Value::Null,
            )
            .is_err(),
    )?;
    let audit = cli(&["audit"], Value::Null)?;
    let log = fs::read_to_string(AUDIT).map_err(|_| "audit")?;
    check(
        checks,
        "pilot_audit",
        audit["sequence"].as_u64().unwrap_or(0) >= 20
            && !log.contains(NOTE)
            && !log.contains("test.txt"),
    )?;
    usb::run(checks, engine_policy)?;
    super::security::lock()?;
    check(
        checks,
        "pilot_healthy",
        output("systemctl", &["--failed", "--no-legend", "--plain"])?
            .trim()
            .is_empty(),
    )
}
