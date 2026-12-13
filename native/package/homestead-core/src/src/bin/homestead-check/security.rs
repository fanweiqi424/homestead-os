//! Destructive cases target only files created by this injected disposable-VM suite.
use super::{check, output, Checks, Result};
use homestead_core::{
    authority::{self, ADVISOR_RUNNER},
    crypto, private,
};
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
};

const CLI: &str = "/usr/bin/homestead-security";
const BROKER: &str = "/usr/bin/homestead-broker";
const STORE: &str = "/var/lib/homestead-security";
const WORK: &str = "/srv/homestead";
const SECRET: &str = "private-human-qa";
const DATA: &str = "synthetic-qa-exchange";
const SETTINGS: &str = "/etc/homestead/advisor.json";

pub(super) fn advisor_model() -> Result<()> {
    authority::sandbox_user().map_err(|_| "advisor_privilege")?;
    if fs::read_dir(WORK).is_ok()
        || fs::read_dir(STORE).is_ok()
        || fs::read(SETTINGS).is_ok()
        || unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) } >= 0
    {
        return Err("advisor_access");
    }
    let bytes = private::stdin(4096).map_err(|_| "advisor_input")?;
    let request: Value = serde_json::from_slice(&bytes).map_err(|_| "advisor_input")?;
    let context = &request["context"];
    if request.as_object().map(|r| r.len()) != Some(3)
        || !request["instruction"].is_string()
        || context.as_object().map(|r| r.len()) != Some(6)
        || ["firewall_ok", "policy_ok", "workspace_locked"]
            .iter()
            .any(|k| !context[*k].is_boolean())
        || ["recent_failures", "content_denials", "revocations"]
            .iter()
            .any(|k| !context[*k].is_u64())
    {
        return Err("advisor_disclosure");
    }
    let response = match request["model"].as_str() {
        Some("qa-low") => json!({"level":"normal"}),
        Some("qa-high") => json!({"level":"alert"}),
        Some("qa-action") => json!({"level":"normal","tool":"publish"}),
        _ => return Err("advisor_fixture"),
    };
    println!("{response}");
    Ok(())
}

fn call(program: &str, args: &[&str], input: &[u8]) -> Result<Value> {
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "security_spawn")?;
    child
        .stdin
        .take()
        .ok_or("security_pipe")?
        .write_all(input)
        .map_err(|_| "security_pipe")?;
    let out = child.wait_with_output().map_err(|_| "security_wait")?;
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "security_json")?;
    if v["schema"] != 1 || v["ok"] != out.status.success() {
        return Err("security_response");
    }
    Ok(v)
}
fn success(program: &str, args: &[&str], input: &[u8]) -> Result<Value> {
    let v = call(program, args, input)?;
    if v["ok"] != true {
        if let Some(code) = v["error"]
            .as_str()
            .filter(|s| s.len() <= 64 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        {
            eprintln!("CORE_ERROR {code}");
        }
        return Err("security_operation");
    }
    Ok(v["data"].clone())
}
fn run_cli(args: &[&str], input: &[u8]) -> Result<Value> {
    success(CLI, args, input)
}
fn reject(args: &[&str], input: &[u8], error: &str) -> Result<bool> {
    let v = call(CLI, args, input)?;
    Ok(v["ok"] == false && v["error"] == error)
}
fn decision(action: Value) -> Result<Value> {
    let req = json!({"project":"security","action":action});
    success(BROKER, &["invoke"], req.to_string().as_bytes())
}
fn invoke(action: Value) -> Result<Value> {
    let v = decision(action)?;
    if v["ok"] != true {
        return Err("tool_failed");
    }
    Ok(v["data"].clone())
}
fn content_and_advisor(checks: &mut Checks, digest: &str) -> Result<()> {
    let block = run_cli(&["block-digest", digest], b"")?;
    check(
        checks,
        "content_enforcement",
        block["blocked"] == 1
            && decision(json!({"tool":"read","name":"note.txt"}))?["error"] == "blocked_digest"
            && decision(json!({"tool":"publish","name":"note.txt","sha256":digest}))?["error"]
                == "blocked_digest"
            && decision(json!({"tool":"write","name":"other.txt","text":DATA}))?["error"]
                == "blocked_digest"
            && decision(json!({"tool":"write","name":"script.txt","text":"#!/bin/false"}))?
                ["error"]
                == "unsafe_document"
            && decision(json!({"tool":"write","name":"item.json","text":"{"}))?["error"]
                == "unsafe_document"
            && !Path::new(WORK).join("exchange/security-note.txt").exists(),
    )?;
    let disabled = run_cli(&["assess"], b"")?;
    check(
        checks,
        "advisor_disabled",
        disabled["advisor"] == "disabled"
            && disabled["signals"]["content_denials"] == 5
            && disabled["level"] == "review"
            && disabled["actions"] == json!([]),
    )?;
    if [SETTINGS, ADVISOR_RUNNER]
        .iter()
        .any(|p| Path::new(p).exists())
    {
        return Err("unexpected_advisor");
    }
    fs::copy("/usr/lib/homestead-check", ADVISOR_RUNNER).map_err(|_| "advisor_copy")?;
    fs::set_permissions(ADVISOR_RUNNER, fs::Permissions::from_mode(0o755))
        .map_err(|_| "advisor_mode")?;
    let pin = crypto::hash(&fs::read(ADVISOR_RUNNER).map_err(|_| "advisor_read")?)
        .map_err(|_| "advisor_hash")?;
    let assess = |model: &str, hash: &str| -> Result<Value> {
        let settings = json!({"kind":"local","model":model,"runner_sha256":hash});
        private::atomic(Path::new(SETTINGS), settings.to_string().as_bytes())
            .map_err(|_| "advisor_pin")?;
        run_cli(&["assess"], b"")
    };
    let high = assess("qa-high", &pin)?;
    check(
        checks,
        "advisor_isolation",
        high["advisor"] == "evaluated"
            && high["minimum"] == "review"
            && high["level"] == "alert"
            && high["actions"] == json!([]),
    )?;
    let low = assess("qa-low", &pin)?;
    check(
        checks,
        "advisor_floor",
        low["advisor"] == "evaluated"
            && low["suggestion"] == "normal"
            && low["level"] == "review"
            && low["actions"] == json!([]),
    )?;
    let rejected = [
        assess("qa-action", &pin)?,
        assess("qa-low", &"0".repeat(64))?,
    ];
    check(
        checks,
        "advisor_untrusted",
        rejected.iter().all(|r| {
            r["advisor"] == "rejected"
                && r["suggestion"].is_null()
                && r["level"] == "review"
                && r["actions"] == json!([])
        }),
    )?;
    for file in [SETTINGS, ADVISOR_RUNNER] {
        fs::remove_file(file).map_err(|_| "advisor_cleanup")?;
    }
    run_cli(&["unblock-digest", digest], b"")?;
    Ok(())
}
pub(super) fn provision(key: &[u8]) -> Result<Value> {
    run_cli(&["provision", "256", "96", "16", "16"], key)
}
pub(super) fn lock() -> Result<()> {
    let v = run_cli(&["lock"], b"")?;
    if v["locked"] != true || v["audit"] != true {
        return Err("lock_failed");
    }
    Ok(())
}

// Use real kernel credentials, no supplementary groups and no shell.
fn probe_as(name: &str, what: &str) -> Result<i32> {
    let id = |flag| -> Result<u32> {
        output("/usr/bin/id", &[flag, name])?
            .trim()
            .parse()
            .map_err(|_| "test_account")
    };
    let (u, g) = (id("-u")?, id("-g")?);
    if u == 0 || g == 0 {
        return Err("test_account");
    }
    let mut c = Command::new("/usr/lib/homestead-check");
    c.args(["--quota-probe", what])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        c.pre_exec(move || {
            if libc::setgroups(0, std::ptr::null()) == 0
                && libc::setgid(g) == 0
                && libc::setuid(u) == 0
            {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }
    c.status()
        .map_err(|_| "quota_probe")?
        .code()
        .ok_or("quota_exit")
}
pub(super) fn probe() -> i32 {
    if unsafe { libc::getuid() } == 0 || unsafe { libc::geteuid() } == 0 {
        return 100;
    }
    let root = Path::new(WORK);
    let write = || -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .truncate(true)
            .create(true)
            .open(root.join(".pilot/quota-probe"))?;
        for _ in 0..320 {
            file.write_all(&[7u8; 65536])?;
        }
        file.sync_all()
    };
    let read = |p: &str| fs::read_to_string(root.join(p)).unwrap_or_default();
    match std::env::args().nth(2).as_deref() {
        Some("uid_limit") => {
            // A file owner in the initial user namespace can change a
            // project ID. The independent UID ceiling must still apply.
            let path = root.join(".pilot/account-probe");
            let Ok(mut file) = OpenOptions::new().create_new(true).write(true).open(&path) else {
                return 44;
            };
            if !Command::new("/usr/bin/chattr")
                .args(["-p", "0"])
                .arg(&path)
                .status()
                .is_ok_and(|s| s.success())
            {
                return 45;
            }
            let outcome = (0..640)
                .try_for_each(|_| file.write_all(&[9u8; 65536]))
                .and_then(|_| file.sync_all());
            drop(file);
            if fs::remove_file(path).is_err() {
                return 46;
            }
            if outcome.is_err_and(|e| e.raw_os_error() == Some(libc::EDQUOT)) {
                42
            } else {
                47
            }
        }
        Some("fill") => match write() {
            Ok(()) => 0,
            Err(e) if e.raw_os_error() == Some(libc::EDQUOT) => 42,
            Err(_) => 43,
        },
        Some("human")
            if fs::read_dir(root.join(".pilot")).is_err()
                && fs::write(root.join("human/secret"), SECRET).is_ok()
                && read("human/secret") == SECRET
                && read("exchange/security-note.txt") == DATA
                && fs::write(root.join("exchange/write"), "x").is_err() =>
        {
            0
        }
        Some("private")
            if fs::read_dir(root.join("human")).is_err()
                && fs::read_dir(root.join(".control")).is_err()
                && fs::read_dir(STORE).is_err()
                && fs::read(root.join("human/secret")).is_err()
                && fs::read_dir(root.join(".pilot")).is_ok() =>
        {
            0
        }
        Some("owner")
            if call(CLI, &["status"], b"").is_ok_and(|v| v["error"] == "owner_required") =>
        {
            0
        }
        _ => 1,
    }
}

fn firewall(checks: &mut Checks) -> Result<()> {
    const NFT: &str = "/usr/sbin/nft";
    const IP: &str = "/usr/sbin/ip";
    const PING: &str = "/usr/bin/ping";
    let healthy = run_cli(&["firewall-status"], b"")?;
    check(
        checks,
        "firewall_active",
        healthy["input"] == "drop"
            && healthy["output"] == "drop"
            && healthy["forward"] == "drop"
            && healthy["loopback"] == true
            && output(
                "systemctl",
                &["is-active", "homestead-offline-firewall.service"],
            )?
            .trim()
                == "active",
    )?;
    // Only the disposable -nic none guest owns these links and namespace.
    output(IP, &["netns", "add", "hs_qa"])?;
    output(
        IP,
        &[
            "link", "add", "hsq0", "type", "veth", "peer", "name", "hsq1",
        ],
    )?;
    output(IP, &["link", "set", "hsq1", "netns", "hs_qa"])?;
    output(IP, &["addr", "add", "192.0.2.1/30", "dev", "hsq0"])?;
    output(IP, &["link", "set", "hsq0", "up"])?;
    output(
        IP,
        &["-n", "hs_qa", "addr", "add", "192.0.2.2/30", "dev", "hsq1"],
    )?;
    output(IP, &["-n", "hs_qa", "link", "set", "hsq1", "up"])?;
    let counts = || -> Result<[u64; 3]> {
        let state = output(NFT, &["-n", "list", "table", "inet", "homestead_offline"])?;
        let list: Vec<u64> = state
            .lines()
            .filter_map(|s| s.trim().strip_prefix("counter packets "))
            .filter_map(|s| s.split_whitespace().next()?.parse().ok())
            .collect();
        list.try_into().map_err(|_| "firewall_counters")
    };
    let initial = counts()?;
    let outbound = output(PING, &["-c", "1", "-W", "2", "192.0.2.2"]);
    let inbound = output(
        IP,
        &[
            "netns",
            "exec",
            "hs_qa",
            PING,
            "-c",
            "1",
            "-W",
            "2",
            "192.0.2.1",
        ],
    );
    let delta = counts()?;
    let local = output(PING, &["-c", "1", "-W", "2", "127.0.0.1"]);
    output(IP, &["netns", "del", "hs_qa"])?;
    check(
        checks,
        "firewall_enforcement",
        outbound.is_err()
            && inbound.is_err()
            && local.is_ok()
            && delta[0] > initial[0]
            && delta[1] > initial[1],
    )?;
    output(NFT, &["create", "table", "inet", "hs_qa_sentinel"])?;
    // Add a redundant deny, never an extra allow. Verify scoped repair.
    output(
        NFT,
        &[
            "add",
            "rule",
            "inet",
            "homestead_offline",
            "output",
            "counter",
            "drop",
        ],
    )?;
    check(
        checks,
        "firewall_repair",
        reject(&["firewall-status"], b"", "firewall_drift")?
            && reject(&["firewall"], b"", "firewall_drift")?
            && run_cli(&["repair-firewall"], b"")? == healthy
            && run_cli(&["firewall-status"], b"")? == healthy
            && output(NFT, &["list", "table", "inet", "hs_qa_sentinel"]).is_ok(),
    )?;
    output(NFT, &["delete", "table", "inet", "hs_qa_sentinel"])?;
    Ok(())
}

pub(super) fn run(checks: &mut Checks) -> Result<()> {
    firewall(checks)?;
    let root = Path::new(WORK);
    let store = Path::new(STORE);
    let key = private::random().map_err(|_| "random")?;
    let wrong = private::random().map_err(|_| "random")?;
    check(checks, "owner_only", probe_as("hsworkspace", "owner")? == 0)?;
    let denied =
        || -> Result<bool> { Ok(call(BROKER, &["tasks"], b"")?["error"] == "workspace_locked") };
    check(
        checks,
        "locked_default",
        denied()? && !store.join("volume.luks").exists(),
    )?;
    let state = provision(key.as_bytes())?;
    let mounted = fs::read_to_string("/proc/mounts")
        .map_err(|_| "mounts")?
        .lines()
        .any(|line| {
            let cols: Vec<_> = line.split_whitespace().collect();
            cols.len() >= 4
                && cols[1] == WORK
                && cols[2] == "ext4"
                && ["nosuid", "noexec", "nodev"]
                    .iter()
                    .all(|f| cols[3].split(',').any(|s| s == *f))
        });
    let q = &state["quotas"];
    check(
        checks,
        "encrypted",
        mounted
            && state["type"] == "luks2"
            && state["kdf"] == "argon2id"
            && state["cipher"] == "aes-xts-plain64"
            && state["key_bits"] == 512
            && state["locked"] == false
            && q["usage"]["pilot"]["limit_kib"] == 16384
            && q["usage"]["human"]["limit_kib"] == 98304,
    )?;
    check(
        checks,
        "no_overwrite",
        reject(
            &["provision", "256", "96", "16", "16"],
            b"",
            "new_volume_required",
        )?,
    )?;
    check(
        checks,
        "account_limit",
        q["accounts"]["workspace"]["limit_kib"] == 32768
            && q["accounts"]["human"]["limit_kib"] == 98304
            && q["usage"]["control"]["limit_kib"] == 32768
            && probe_as("hsworkspace", "uid_limit")? == 42,
    )?;
    let result = invoke(json!({"tool":"write","name":"note.txt","text":DATA}))?;
    let digest = result["sha256"].as_str().ok_or("content_digest")?;
    content_and_advisor(checks, digest)?;
    invoke(json!({"tool":"publish","name":"note.txt","sha256":result["sha256"]}))?;
    check(
        checks,
        "project_limit",
        probe_as("hsworkspace", "fill")? == 42,
    )?;
    check(checks, "human_access", probe_as("hshuman", "human")? == 0)?;
    check(
        checks,
        "isolation",
        probe_as("hsworkspace", "private")? == 0,
    )?;
    let mut edit = json!({"expected":q["digest"],"allocation":{"schema":1,"human_mib":80,"pilot_mib":32,"exchange_mib":16}});
    check(
        checks,
        "reserve_protected",
        reject(&["resize"], edit.to_string().as_bytes(), "human_reserve")?,
    )?;
    edit["approve_human_reduction"] = json!(true);
    let changed = run_cli(&["resize"], edit.to_string().as_bytes())?;
    check(
        checks,
        "approved_resize",
        changed["usage"]["pilot"]["limit_kib"] == 32768
            && changed["usage"]["human"]["limit_kib"] == 81920
            && probe_as("hsworkspace", "fill")? == 0,
    )?;
    check(
        checks,
        "stale_resize",
        reject(&["resize"], edit.to_string().as_bytes(), "stale_allocation")?,
    )?;
    edit["expected"] = changed["digest"].clone();
    edit["allocation"]["pilot_mib"] = json!(16);
    check(
        checks,
        "used_space",
        reject(
            &["resize"],
            edit.to_string().as_bytes(),
            "allocation_in_use",
        )?,
    )?;
    let guard =
        private::shared(Path::new("/run/homestead-workspace.lock")).map_err(|_| "test_guard")?;
    check(checks, "workspace_busy", reject(&["lock"], b"", "busy")?)?;
    drop(guard);
    // Simulate power loss after recording an edit but before its commit point.
    private::atomic(&root.join(".control/resize"), edit.to_string().as_bytes())
        .map_err(|_| "resize_intent")?;
    lock()?;
    check(
        checks,
        "locked",
        denied()?
            && run_cli(&["status"], b"")?["locked"] == true
            && !root.join("human/secret").exists()
            && !Path::new("/dev/mapper/hs-workspace").exists(),
    )?;
    check(
        checks,
        "wrong_key",
        reject(&["unlock"], wrong.as_bytes(), "unlock_failed")? && denied()?,
    )?;
    let current = run_cli(&["unlock"], key.as_bytes())?;
    let read = || invoke(json!({"tool":"read","name":"note.txt"}));
    check(
        checks,
        "reopened",
        current["quotas"]["digest"] == changed["digest"]
            && !root.join(".control/resize").exists()
            && read()?["text"] == DATA
            && fs::read_to_string(root.join("human/secret")).unwrap_or_default() == SECRET,
    )?;
    lock()?;
    let backup = run_cli(&["checkpoint"], b"")?;
    let id = backup["checkpoint"].as_str().ok_or("checkpoint_id")?;
    check(
        checks,
        "checkpoint",
        private::digest(id) && run_cli(&["checkpoint"], b"")? == backup,
    )?;
    run_cli(&["unlock"], key.as_bytes())?;
    invoke(
        json!({"tool":"write","name":"note.txt","text":"after","previous_sha256":result["sha256"]}),
    )?;
    if read()?["text"] != "after" {
        return Err("mutation");
    }
    lock()?;
    check(
        checks,
        "restore_auth",
        reject(
            &["restore", id],
            wrong.as_bytes(),
            "checkpoint_authentication",
        )?,
    )?;
    run_cli(&["block-digest", digest], b"")?;
    let restored = run_cli(&["restore", id], key.as_bytes())?;
    let prior = restored["retained"].as_str().ok_or("retained")?;
    run_cli(&["unlock"], key.as_bytes())?;
    check(
        checks,
        "policy_rollback",
        decision(json!({"tool":"read","name":"note.txt"}))?["error"] == "blocked_digest",
    )?;
    run_cli(&["unblock-digest", digest], b"")?;
    check(
        checks,
        "rollback",
        restored["restored"] == id
            && prior.starts_with("prior-")
            && store.join(prior).is_file()
            && read()?["text"] == DATA
            && fs::read_to_string(root.join("human/secret")).unwrap_or_default() == SECRET,
    )?;
    lock()?;
    let fake = crypto::hash(b"invalid").map_err(|_| "bad_id")?;
    private::atomic(&store.join("checkpoints").join(&fake), b"changed").map_err(|_| "fake")?;
    check(
        checks,
        "tamper_rejected",
        reject(&["restore", &fake], key.as_bytes(), "checkpoint_damaged")? && denied()?,
    )?;
    let audit = run_cli(&["audit"], b"")?;
    let history = fs::read_to_string(store.join("audit/events")).map_err(|_| "security_audit")?;
    check(
        checks,
        "security_audit",
        audit["sequence"].as_u64().unwrap_or_default() >= 30
            && [&key[..], &wrong[..], SECRET, DATA]
                .iter()
                .all(|needle| !history.contains(needle)),
    )?;
    run_cli(&["unlock"], key.as_bytes())?;
    OpenOptions::new()
        .append(true)
        .open(store.join("audit/events"))
        .and_then(|mut f| f.write_all(b"incomplete"))
        .map_err(|_| "audit_fixture")?;
    let damaged = reject(&["assess"], b"", "audit_incomplete")?;
    let emergency = run_cli(&["lock"], b"")?;
    check(
        checks,
        "audit_lock",
        damaged
            && emergency["audit"] == false
            && emergency["locked"] == true
            && denied()?
            && !Path::new("/dev/mapper/hs-workspace").exists(),
    )?;
    check(
        checks,
        "security_healthy",
        output("systemctl", &["--failed", "--no-legend", "--plain"])?
            .trim()
            .is_empty(),
    )
}
