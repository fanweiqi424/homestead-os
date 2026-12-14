//! Framed deterministic protocol probe. Measures enforcement and lifetime,
//! never model quality or accelerator throughput.
use super::{
    authority, check, children, cli, crypto, private, wait, Checks, Result, FILE, NOTE, POLICY,
};
use homestead_core::authority::RESIDENT_RUNNER;
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, Read, Write},
    os::unix::{fs::PermissionsExt, io::AsRawFd},
    path::Path,
    process::Command,
    time::Instant,
};

fn cgroup() -> Result<()> {
    let group = fs::read_to_string("/proc/self/cgroup").map_err(|_| "model_cgroup")?;
    let name = group.trim().strip_prefix("0::/").ok_or("model_group")?;
    let path = Path::new("/sys/fs/cgroup").join(name);
    let value = |s: &str| {
        fs::read_to_string(path.join(s))
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    if value("memory.max") != "268435456"
        || value("memory.swap.max") != "0"
        || value("pids.max") != "12"
        || value("cpu.max") != "100000 100000"
    {
        return Err("model_limits");
    }
    Ok(())
}

fn render(allowed: bool) -> Result<()> {
    let dir = Path::new("/dev/dri");
    if !allowed {
        if dir.try_exists().unwrap_or(true)
            && fs::read_dir(dir)
                .map_err(|_| "render_dir")?
                .next()
                .is_some()
        {
            return Err("unscoped_render");
        }
        return Ok(());
    }
    let nodes: Vec<_> = fs::read_dir(dir)
        .map_err(|_| "no_dri")?
        .flatten()
        .map(|e| e.file_name())
        .collect();
    if nodes.len() != 1
        || nodes[0] != "renderD128"
        || fs::File::open(dir.join("renderD129")).is_ok()
    {
        return Err("render_scope");
    }
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join("renderD128"))
        .map_err(|_| "render_access")?;
    // Linux 6.12.27 include/uapi/drm/drm.h, DRM_IOCTL_GET_CAP,
    // _IOWR('d', 0x0c, struct drm_get_cap) on the x86_64 target.
    let mut fields = [1u64, 0u64]; // DRM_CAP_DUMB_BUFFER
    if unsafe { libc::ioctl(f.as_raw_fd(), 0xc010640c, fields.as_mut_ptr()) } != 0 || fields[1] != 1
    {
        return Err("render_capability");
    }
    Ok(())
}

pub(crate) fn runner() -> Result<()> {
    authority::sandbox_user().map_err(|_| "resident_user")?;
    if fs::read_dir("/srv/homestead").is_ok()
        || fs::read(POLICY).is_ok()
        || fs::read_dir("/run/homestead-covenant").is_ok()
        || unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) } >= 0
    {
        return Err("resident_access");
    }
    let mut input = std::io::stdin().lock();
    let mut goal = None;
    for turn in 0..32 {
        let mut data = Vec::new();
        if input
            .by_ref()
            .take(262146)
            .read_until(b'\n', &mut data)
            .map_err(|_| "resident_read")?
            == 0
        {
            return Ok(());
        }
        if data.len() > 262145 || data.pop() != Some(b'\n') {
            return Err("resident_frame");
        }
        let message: Value = serde_json::from_slice(&data).map_err(|_| "resident_json")?;
        let context = &message["context"];
        let action = match context["goal"].as_str().ok_or("resident_goal")? {
            "wait" => {
                let _ = Command::new("/bin/sleep").arg("60").status();
                return Err("resident_revocation");
            }
            "ask" => json!({"tool":"write","name":FILE,"text":NOTE}),
            "multiple" => {
                println!("{{\"tool\":\"inventory\"}}\n{{\"tool\":\"inventory\"}}");
                let _ = std::io::stdout().flush();
                continue;
            }
            name @ ("resident-cpu" | "resident-drm") => {
                if context["step"] != turn
                    || message["model"] != "qa"
                    || goal.as_deref().is_some_and(|g| g != name)
                {
                    return Err("resident_restart");
                }
                goal = Some(name.to_owned());
                cgroup()?;
                render(name == "resident-drm")?;
                match turn {
                    0 => json!({"tool":"inventory"}),
                    1 if context["observation"]["data"]["logical_cpus"] == 4 => {
                        json!({"tool":"capabilities"})
                    }
                    2 if context["observation"]["data"]["capabilities"]["storage.virtio"]
                        == "virtio-storage@1.0.0" =>
                    {
                        json!({"tool":"finish","answer":format!("three-{}",std::process::id())})
                    }
                    _ => return Err("resident_observation"),
                }
            }
            _ => return Err("resident_goal"),
        };
        println!("{action}");
        std::io::stdout().flush().map_err(|_| "resident_output")?;
    }
    Ok(())
}

pub(super) fn run(checks: &mut Checks) -> Result<()> {
    if fs::symlink_metadata(RESIDENT_RUNNER).is_ok() {
        return Err("existing_resident");
    }
    fs::copy("/usr/lib/homestead-check", RESIDENT_RUNNER).map_err(|_| "resident_install")?;
    fs::set_permissions(RESIDENT_RUNNER, fs::Permissions::from_mode(0o755))
        .map_err(|_| "resident_permissions")?;
    let digest = crypto::hash(&fs::read(RESIDENT_RUNNER).map_err(|_| "resident_binary")?)
        .map_err(|_| "resident_hash")?;
    let mut p = json!({"schema":1,"adapter":{"kind":"resident","model":"qa","runner_sha256":digest},
        "permissions":{"capabilities":"autonomous","inventory":"autonomous"},"max_steps":5,"ttl_seconds":90,
        "resources":{"cpu_percent":25,"memory_mib":256,"reserve_mib":384,"tasks":12,"runtime_seconds":60}});
    let publish = |v: &Value| {
        private::atomic(Path::new(POLICY), v.to_string().as_bytes()).map_err(|_| "resident_policy")
    };
    let start = |goal: &str, allow: bool| -> Result<String> {
        let reply = cli(
            &["start"],
            json!({"schema":1,"goal":goal,"project":"qa","allow_accelerator":allow,
            "tools":["inventory","capabilities"]}),
        )?;
        Ok(reply["id"].as_str().ok_or("resident_id")?.into())
    };
    let completed = |name: &str, gpu: bool| -> Result<bool> {
        let result = wait(&start(name, gpu)?, "completed")?;
        let pid = result["answer"]
            .as_str()
            .and_then(|s| s.strip_prefix("three-"))
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or("resident_pid")?;
        Ok(pid > 1
            && !Path::new(&format!("/proc/{pid}")).exists()
            && result["evidence"].as_array().map(Vec::len) == Some(2)
            && result["limits"]["render"].is_object() == gpu)
    };
    publish(&p)?;
    let plan = cli(&["limits"], Value::Null)?;
    check(
        checks,
        "resident_limits",
        plan["cpu_quota"] == 100
            && plan["memory_mib"] == 256
            && plan["tasks"] == 12
            && plan["runtime_seconds"] == 60,
    )?;
    check(checks, "resident_reuse", completed("resident-cpu", false)?)?;
    let malformed = wait(&start("multiple", false)?, "failed")?;
    check(
        checks,
        "resident_framing",
        malformed["error"] == "worker_frame" && malformed["evidence"] == json!([]),
    )?;
    let id = start("wait", false)?;
    let pids = children()?;
    let mark = Instant::now();
    cli(&["cancel", &id], Value::Null)?;
    check(
        checks,
        "resident_cancel",
        wait(&id, "cancelled")?["error"] == "owner_cancelled"
            && mark.elapsed().as_millis() < 3000
            && pids
                .iter()
                .all(|p| !Path::new(&format!("/proc/{p}")).exists()),
    )?;
    let nodes = cli(&["devices"], Value::Null)?;
    if nodes["render"][0]["minor"] != 128 || nodes["render"][1]["minor"] != 129 {
        return Err("virtual_drm_pair");
    }
    p["resources"]["render"] = nodes["render"][0].clone();
    p["resources"]["render"]["fingerprint"] = json!("0".repeat(64));
    publish(&p)?;
    let denied = start("resident-drm", false).is_err();
    let stale = wait(&start("resident-drm", true)?, "revoked")?;
    check(
        checks,
        "accelerator_denial",
        denied && stale["error"] == "accelerator_changed" && stale["evidence"] == json!([]),
    )?;
    p["resources"]["render"] = nodes["render"][0].clone();
    publish(&p)?;
    check(
        checks,
        "virtual_drm_scope",
        completed("resident-drm", true)?,
    )?;
    Ok(())
}
