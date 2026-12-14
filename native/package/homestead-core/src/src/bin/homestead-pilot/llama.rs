//! Optional llama-server adapter. There is no configurable URL, shell,
//! credential, remote fallback, or model-supplied argument.
use super::{api_content, runner_command, verified};
use homestead_core::{
    authority::{Adapter, BOUND_MODEL, INSTRUCTION, LLAMA_SERVER},
    fail, private,
    resources::Plan,
    Result,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, BufRead, Read, Write},
    net::UdpSocket,
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, MetadataExt},
    },
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    model: String,
    instruction: String,
    context: Value,
}

fn isolated(devices: &str, flags: impl Fn(&str) -> Option<i32>) -> bool {
    let mut loopback = false;
    for line in devices.lines().skip(2) {
        let Some((name, _)) = line.split_once(':') else {
            return false;
        };
        let name = name.trim();
        let Some(bits) = flags(name) else {
            return false;
        };
        match name {
            "lo" if !loopback && bits & libc::IFF_LOOPBACK != 0 && bits & libc::IFF_UP != 0 => {
                loopback = true;
            }
            // Linux creates this fallback tunnel even in PrivateNetwork.
            // It must be down. The worker cannot bring it up (no NET_ADMIN).
            "sit0" if bits & (libc::IFF_UP | libc::IFF_RUNNING) == 0 => (),
            _ => return false,
        }
    }
    loopback
}

fn check_network() -> Result<()> {
    let socket = UdpSocket::bind("127.0.0.1:0")?;
    let flags = |name: &str| {
        if !matches!(name, "lo" | "sit0") {
            return None;
        }
        // Query the actual worker namespace with AF_INET. No netlink
        // exception or access to the host's interface namespace is needed.
        let mut req: libc::ifreq = unsafe { std::mem::zeroed() };
        for (dest, byte) in req.ifr_name.iter_mut().zip(name.bytes()) {
            *dest = byte as libc::c_char;
        }
        unsafe {
            if libc::ioctl(socket.as_raw_fd(), libc::SIOCGIFFLAGS, &mut req) == 0 {
                Some(i32::from(req.ifr_ifru.ifru_flags))
            } else {
                None
            }
        }
    };
    if !isolated(&fs::read_to_string("/proc/net/dev")?, flags) {
        return fail("engine_network");
    }
    Ok(())
}

// Only two operations on a fixed, task-private loopback. curl inherits no
// proxy settings, config file, bearer token or provider environment.
fn request(body: Option<&[u8]>, timeout: u32) -> Result<Vec<u8>> {
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.env_clear()
        .args([
            "-q",
            "--ipv4",
            "--noproxy",
            "*",
            "--silent",
            "--fail",
            "--proto",
            "=http",
            "--connect-timeout",
            "1",
            "--max-redirs",
            "0",
            "--max-filesize",
            "65536",
            "--max-time",
            &timeout.to_string(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if body.is_some() {
        cmd.args([
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
            "--url",
            "http://127.0.0.1:8080/v1/chat/completions",
        ])
        .stdin(Stdio::piped());
    } else {
        cmd.args(["--url", "http://127.0.0.1:8080/health"])
            .stdin(Stdio::null());
    }
    let mut child = cmd.spawn()?;
    let result = (|| -> Result<Vec<u8>> {
        if let Some(bytes) = body {
            child.stdin.take().ok_or("engine_input")?.write_all(bytes)?;
        }
        private::limited(child.stdout.take().ok_or("engine_output")?, 65536)
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    if !child.wait()?.success() {
        return fail("engine_response");
    }
    result
}

fn alive(server: &mut Child) -> Result<()> {
    if server.try_wait()?.is_some() {
        return fail("engine_stopped");
    }
    Ok(())
}

// --n-gpu-layers alone is advisory in b10702, including on CPU-only
// builds. Require a single Vulkan backend inside the private device view.
fn single_vulkan(list: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(list) else {
        return false;
    };
    let mut lines = text.lines();
    lines.next() == Some("Available devices:")
        && lines.next().is_some_and(|s| s.starts_with("  Vulkan0: "))
        && lines.next().is_none()
}

fn device(engine: &fs::File, plan: &Plan) -> Result<&'static str> {
    if plan.render.is_none() {
        return Ok("none");
    }
    let mut child = runner_command(LLAMA_SERVER, engine, Stdio::null(), plan)
        .arg("--list-devices")
        .stdout(Stdio::piped())
        .spawn()?;
    let output = private::limited(child.stdout.take().ok_or("engine_output")?, 8192);
    if output.is_err() {
        let _ = child.kill();
    }
    if !child.wait()?.success() || !single_vulkan(&output?) {
        return fail("engine_accelerator");
    }
    Ok("Vulkan0")
}

fn check_device(server: &Child, plan: &Plan) -> Result<()> {
    if let Some(render) = &plan.render {
        render.check()?;
        // A software Vulkan implementation alone is insufficient. Confirm
        // the server actually holds the one permitted DRM character device.
        let found = fs::read_dir(format!("/proc/{}/fd", server.id()))?
            .flatten()
            .filter_map(|entry| fs::metadata(entry.path()).ok())
            .any(|m| {
                m.file_type().is_char_device()
                    && unsafe {
                        libc::major(m.rdev()) == 226
                            && libc::minor(m.rdev()) == u32::from(render.minor)
                    }
            });
        if !found {
            return fail("engine_accelerator");
        }
    }
    Ok(())
}

fn serve(server: &mut Child, model: &str, plan: &Plan) -> Result<()> {
    let seconds = plan.runtime_seconds;
    let begin = Instant::now();
    loop {
        alive(server)?;
        if let Ok(bytes) = request(None, 1) {
            let status: Value = serde_json::from_slice(&bytes)?;
            if status["status"] == "ok" {
                break;
            }
        }
        if begin.elapsed() >= Duration::from_secs(seconds.into()) {
            return fail("engine_start");
        }
        thread::sleep(Duration::from_millis(100));
    }
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        let mut data = Vec::new();
        let n = input.by_ref().take(262146).read_until(b'\n', &mut data)?;
        if n == 0 {
            return Ok(());
        }
        if n > 262145 || data.pop() != Some(b'\n') {
            return fail("engine_input");
        }
        let turn: Turn = serde_json::from_slice(&data)?;
        if turn.model != model || turn.instruction != INSTRUCTION || !turn.context.is_object() {
            return fail("engine_input");
        }
        let body = serde_json::to_vec(&json!({"model":model,"stream":false,
            "messages":[{"role":"system","content":INSTRUCTION},
                        {"role":"user","content":serde_json::to_string(&turn.context)?}],
            "response_format":{"type":"json_object"},"temperature":0,"max_tokens":1024}))?;
        alive(server)?;
        check_device(server, plan)?;
        let reply = request(Some(&body), seconds)?;
        let action = api_content(&reply, model).map_err(|_| "engine_response")?;
        alive(server)?;
        check_device(server, plan)?;
        serde_json::to_writer(&mut output, &action)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

pub(super) fn run(
    plan: &Plan,
    model: &str,
    runner_pin: &str,
    model_pin: &str,
    layers: u16,
) -> Result<()> {
    Adapter::LlamaCpp {
        model: model.into(),
        runner_sha256: runner_pin.into(),
        model_sha256: model_pin.into(),
        gpu_layers: layers,
    }
    .validate()?;
    if (layers > 0) != plan.render.is_some() {
        return fail("accelerator_scope");
    }
    check_network().map_err(|_| "engine_network")?;
    let engine = verified(LLAMA_SERVER, runner_pin, b"\x7fELF")?;
    // systemd bound this one regular file read-only inside PrivateTmp. A
    // rename of the owner's source path cannot replace the mounted inode.
    let _model = verified(BOUND_MODEL, model_pin, b"GGUF")?;
    let selected = device(&engine, plan)?;
    let threads = plan
        .cpu_quota
        .div_ceil(100)
        .min(u32::from(plan.tasks).saturating_sub(4).max(1))
        .to_string();
    let mut server = runner_command(LLAMA_SERVER, &engine, Stdio::null(), plan)
        .stdout(Stdio::null())
        .args([
            "--model",
            BOUND_MODEL,
            "--alias",
            model,
            "--host",
            "127.0.0.1",
            "--port",
            "8080",
            "--offline",
            "--no-ui",
            "--threads-http",
            "1",
            "--cache-ram",
            "0",
            "--no-context-shift",
            "--device",
            selected,
            "--split-mode",
            "none",
            "--fit",
            "off",
            "--threads",
            &threads,
            "--threads-batch",
            &threads,
            "--parallel",
            "1",
            "--ctx-size",
            "4096",
            "--n-gpu-layers",
            &layers.to_string(),
        ])
        .spawn()
        .map_err(|_| "engine_start")?;
    let result = serve(&mut server, model, plan);
    let _ = server.kill();
    let _ = server.wait();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offload_requires_one_identified_backend() {
        let one = "Available devices:\n  Vulkan0: fixture (100 MiB, 50 MiB free)\n";
        assert!(single_vulkan(one.as_bytes()));
        for bad in [
            one.replace("Vulkan0", "CPU"),
            one.replace("Vulkan0", "RPC0"),
            format!("{one}  Vulkan1: second\n"),
            "Available devices:\n  (none)\n".to_string(),
        ] {
            assert!(!single_vulkan(bad.as_bytes()));
        }
    }

    #[test]
    fn namespace_requires_loopback_and_only_an_inert_fallback_tunnel() {
        let sample = "header\nheader\n lo: 0\n sit0: 0\n";
        let flags = |name: &str| {
            Some(if name == "lo" {
                libc::IFF_LOOPBACK | libc::IFF_UP
            } else {
                0
            })
        };
        assert!(isolated(sample, flags));
        assert!(isolated("h\nh\n lo: 0", flags));
        assert!(!isolated(&format!("{sample}eth0: 0"), flags));
        assert!(!isolated(sample, |_| None));
        assert!(!isolated(sample, |_| Some(0)));
        assert!(!isolated("h\nh\n sit0: 0", flags));
        for active in [libc::IFF_UP, libc::IFF_RUNNING] {
            assert!(!isolated(sample, |name| if name == "sit0" {
                Some(active)
            } else {
                flags(name)
            }));
        }
    }
}
