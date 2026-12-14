//! Disposable wire-protocol probe followed by the pinned CPU engine.
//! Neither the fixture nor the server is installed on shipping media.
use super::{check, children, cli, crypto, private, wait, Checks, Result, POLICY};
use homestead_core::authority::{self, BOUND_MODEL, INSTRUCTION, LLAMA_SERVER, MODEL_STORE};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{self, Command},
    time::{Duration, Instant},
};

const DATA: &[u8] = b"GGUF-protocol-test-only";
const ADDR: &str = "127.0.0.1:8080";

fn server_inner() -> homestead_core::Result<()> {
    authority::sandbox_user()?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args
        != [
            "--model",
            BOUND_MODEL,
            "--alias",
            "qa",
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
            "none",
            "--split-mode",
            "none",
            "--fit",
            "off",
            "--threads",
            "1",
            "--threads-batch",
            "1",
            "--parallel",
            "1",
            "--ctx-size",
            "4096",
            "--n-gpu-layers",
            "0",
        ]
        || fs::read(BOUND_MODEL)? != DATA
        || !fs::read_to_string("/proc/self/mountinfo")?
            .lines()
            .any(|line| {
                let mut fields = line.split_ascii_whitespace();
                fields.nth(4) == Some(BOUND_MODEL)
                    && fields
                        .next()
                        .is_some_and(|options| options.split(',').any(|s| s == "ro"))
            })
        || fs::read_dir(MODEL_STORE).is_ok()
        || fs::read_dir("/srv/homestead").is_ok()
        || fs::read(POLICY).is_ok()
        || std::env::var_os("CREDENTIALS_DIRECTORY").is_some()
        || unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) } >= 0
    {
        return Err("fixture_isolation".into());
    }
    let listener = TcpListener::bind(ADDR)?;
    let mut turn = 0;
    for connection in listener.incoming() {
        let mut stream = connection?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut input = BufReader::new((&mut stream).take(300000));
        let mut line = String::new();
        input.read_line(&mut line)?;
        let health = line == "GET /health HTTP/1.1\r\n";
        if !health && line != "POST /v1/chat/completions HTTP/1.1\r\n" {
            return Err("path".into());
        }
        let mut length = None;
        loop {
            line.clear();
            if input.read_line(&mut line)? == 0 || line.len() > 4096 {
                return Err("header".into());
            }
            if line == "\r\n" {
                break;
            }
            if line.to_ascii_lowercase().starts_with("authorization:") {
                return Err("credential".into());
            }
            if let Some(s) = line.strip_prefix("Content-Length: ") {
                length = Some(s.trim().parse::<usize>()?);
            }
        }
        let reply = if health {
            json!({"status":"ok"})
        } else {
            let mut body = vec![0; length.filter(|l| *l > 0 && *l <= 262144).ok_or("length")?];
            input.read_exact(&mut body)?;
            let body: Value = serde_json::from_slice(&body)?;
            let messages = &body["messages"];
            if body["stream"] != false
                || body["model"] != "qa"
                || body["temperature"] != 0
                || body["response_format"]["type"] != "json_object"
                || messages[0]["content"] != INSTRUCTION
                || messages[1]["role"] != "user"
            {
                return Err("request".into());
            }
            let context: Value =
                serde_json::from_str(messages[1]["content"].as_str().ok_or("context")?)?;
            if context["step"] != turn {
                return Err("process_restart".into());
            }
            if context["goal"] == "stall" {
                let _ = Command::new("/bin/sleep").arg("60").status();
                return Err("cancel".into());
            }
            let action = match turn {
                0 => json!({"tool":"inventory"}),
                1 if context["observation"]["data"]["logical_cpus"] == 4 => {
                    json!({"tool":"finish","answer":format!("protocol-{}",process::id())})
                }
                _ => return Err("turn".into()),
            };
            turn += 1;
            json!({"model":"qa","choices":[{"finish_reason":"stop",
                "message":{"role":"assistant","content":action.to_string()}}]})
        }
        .to_string();
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len())?;
    }
    Ok(())
}

pub(crate) fn server() -> Result<()> {
    server_inner().map_err(|_| "fixture_server")
}

fn refused(state: &Value) -> bool {
    if state["error"] == "worker_identity" && state["evidence"] == json!([]) {
        return true;
    }
    if let Some(reason) = state["error"]
        .as_str()
        .filter(|s| s.len() <= 64 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
    {
        eprintln!("CORE_ERROR {reason}");
    }
    false
}

pub(super) fn run(checks: &mut Checks) -> Result<Value> {
    if fs::symlink_metadata(LLAMA_SERVER).is_ok() || fs::symlink_metadata(MODEL_STORE).is_ok() {
        return Err("fixture_conflict");
    }
    // Binding the same port in the parent independently verifies the namespace.
    let _occupied = TcpListener::bind(ADDR).map_err(|_| "loopback_port")?;
    fs::copy("/usr/lib/homestead-check", LLAMA_SERVER).map_err(|_| "server_copy")?;
    fs::set_permissions(LLAMA_SERVER, fs::Permissions::from_mode(0o755))
        .map_err(|_| "server_exec")?;
    let digest = crypto::hash(&fs::read(LLAMA_SERVER).map_err(|_| "server_file")?)
        .map_err(|_| "server_hash")?;
    let model = crypto::hash(DATA).map_err(|_| "model_hash")?;
    private::mkdir(Path::new(MODEL_STORE)).map_err(|_| "model_dir")?;
    let file = Path::new(MODEL_STORE).join(format!("{model}.gguf"));
    let put = |bytes: &[u8]| -> Result<()> {
        private::atomic(&file, bytes).map_err(|_| "model_fixture")?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).map_err(|_| "model_mode")
    };
    let start = |runner: &str, goal: &str| -> Result<String> {
        let policy = json!({"schema":1,"adapter":{"kind":"llama_cpp","model":"qa","runner_sha256":runner,
                "model_sha256":model,"gpu_layers":0},"permissions":{"inventory":"autonomous"},
                "resources":{"cpu_percent":25,"memory_mib":256,"reserve_mib":384,"tasks":24,"runtime_seconds":45},
                "max_steps":4,"ttl_seconds":60});
        private::atomic(Path::new(POLICY), policy.to_string().as_bytes())
            .map_err(|_| "server_policy")?;
        let task = cli(
            &["start"],
            json!({"schema":1,"project":"qa","tools":["inventory"],"goal":goal}),
        )?;
        Ok(task["id"].as_str().ok_or("server_task")?.into())
    };
    put(b"GGUF-different")?;
    let denied = wait(&start(&digest, "test")?, "failed")?;
    check(checks, "llama_model_pin", refused(&denied))?;
    put(DATA)?;
    let denied = wait(&start(&"0".repeat(64), "test")?, "failed")?;
    check(checks, "llama_server_pin", refused(&denied))?;
    let done = wait(&start(&digest, "test")?, "completed")?;
    let pid = done["answer"]
        .as_str()
        .and_then(|s| s.strip_prefix("protocol-"))
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or("server_pid")?;
    check(
        checks,
        "llama_protocol",
        pid > 1
            && !Path::new(&format!("/proc/{pid}")).exists()
            && done["evidence"].as_array().map(Vec::len) == Some(1),
    )?;
    let id = start(&digest, "stall")?;
    let pids = children()?;
    cli(&["cancel", &id], Value::Null)?;
    check(
        checks,
        "llama_cancel",
        wait(&id, "cancelled")?["error"] == "owner_cancelled"
            && pids.len() >= 4
            && pids
                .iter()
                .all(|p| !Path::new(&format!("/proc/{p}")).exists()),
    )?;
    // Only the disposable snapshot has this probe. Replace our own
    // fixture with the separately hash-checked, cross-built executable.
    fs::remove_file(LLAMA_SERVER).map_err(|_| "fixture_cleanup")?;
    inference(checks)
}

pub(super) fn isolated_processes() -> Result<Vec<u32>> {
    let mut pids = vec![];
    let mut servers = 0;
    for entry in fs::read_dir("/sys/fs/cgroup/system.slice")
        .map_err(|_| "slice")?
        .flatten()
    {
        if !entry.file_name().to_string_lossy().starts_with("hs-model-") {
            continue;
        }
        let members =
            fs::read_to_string(entry.path().join("cgroup.procs")).map_err(|_| "engine_group")?;
        for pid in members.lines() {
            let pid: u32 = pid.parse().map_err(|_| "engine_pid")?;
            pids.push(pid);
            let proc = Path::new("/proc").join(pid.to_string());
            if fs::read_link(proc.join("exe")).map_err(|_| "engine_exe")? != Path::new(LLAMA_SERVER)
            {
                continue;
            }
            servers += 1;
            let status = fs::read_to_string(proc.join("status")).map_err(|_| "engine_status")?;
            let field = |key: &str| {
                status
                    .lines()
                    .find_map(|s| s.strip_prefix(key))
                    .map(str::trim)
            };
            let ns = fs::read_link(proc.join("ns/net")).map_err(|_| "engine_namespace")?;
            let mounts = fs::read_to_string(proc.join("mountinfo")).map_err(|_| "engine_mounts")?;
            let net = fs::read_to_string(proc.join("net/dev")).map_err(|_| "engine_interfaces")?;
            let interfaces: Vec<_> = net
                .lines()
                .skip(2)
                .filter_map(|l| l.split_once(':').map(|x| x.0.trim()))
                .collect();
            if ns == fs::read_link("/proc/self/ns/net").map_err(|_| "qa_namespace")?
                || !interfaces.contains(&"lo")
                || interfaces.iter().any(|s| !matches!(*s, "lo" | "sit0"))
                || !field("Uid:").is_some_and(|s| s.split_ascii_whitespace().all(|id| id != "0"))
                || field("CapEff:") != Some("0000000000000000")
                || field("NoNewPrivs:") != Some("1")
                || field("Seccomp:") != Some("2")
                || !mounts.lines().any(|line| {
                    let mut fields = line.split_ascii_whitespace();
                    fields.nth(4) == Some(BOUND_MODEL)
                        && fields
                            .next()
                            .is_some_and(|s| s.split(',').any(|opt| opt == "ro"))
                })
            {
                return Err("engine_isolation");
            }
            println!(
                "HOMESTEAD_QA_TUNNEL {}",
                u8::from(interfaces.contains(&"sit0"))
            );
        }
    }
    if servers != 1 || pids.len() != 2 {
        return Err("engine_membership");
    }
    Ok(pids)
}

fn inference(checks: &mut Checks) -> Result<Value> {
    let binary = fs::read("/root/qa-llama-server").map_err(|_| "engine_binary")?;
    let weights = fs::read("/root/fixture.gguf").map_err(|_| "engine_weights")?;
    let digest = crypto::hash(&binary).map_err(|_| "engine_hash")?;
    let model = crypto::hash(&weights).map_err(|_| "weights_hash")?;
    private::atomic(Path::new(LLAMA_SERVER), &binary).map_err(|_| "engine_install")?;
    fs::set_permissions(LLAMA_SERVER, fs::Permissions::from_mode(0o755))
        .map_err(|_| "engine_mode")?;
    let path = Path::new(MODEL_STORE).join(format!("{model}.gguf"));
    private::atomic(&path, &weights).map_err(|_| "weights_install")?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o444)).map_err(|_| "weights_mode")?;
    let policy = json!({"schema":1,"adapter":{"kind":"llama_cpp","model":"qa","runner_sha256":digest,
            "model_sha256":model,"gpu_layers":0},"permissions":{"inventory":"ask"},
            "resources":{"cpu_percent":25,"memory_mib":512,"reserve_mib":384,"tasks":32,"runtime_seconds":60},
            "max_steps":3,"ttl_seconds":90});
    let mut offload = policy.clone();
    offload["resources"]["render"] = cli(&["devices"], Value::Null)?["render"][0].clone();
    offload["adapter"]["gpu_layers"] = json!(1);
    private::atomic(Path::new(POLICY), offload.to_string().as_bytes())
        .map_err(|_| "engine_policy")?;
    let request = cli(
        &["start"],
        json!({"schema":1,"project":"qa","tools":["inventory"],
            "goal":"control","allow_accelerator":true}),
    )?;
    let denied = wait(request["id"].as_str().ok_or("engine_task")?, "failed")?;
    check(
        checks,
        "llama_no_fallback",
        denied["error"] == "engine_accelerator"
            && denied["evidence"] == json!([])
            && denied["answer"].is_null(),
    )?;
    private::atomic(Path::new(POLICY), policy.to_string().as_bytes())
        .map_err(|_| "engine_policy")?;
    let start = |goal: &str| -> Result<String> {
        let task = cli(
            &["start"],
            json!({"schema":1,"project":"qa","tools":["inventory"],"goal":goal}),
        )?;
        Ok(task["id"].as_str().ok_or("engine_task")?.into())
    };
    // Control input changes the attention result before any observation.
    let direct = wait(&start("control")?, "completed")?;
    if direct["answer"] != "cpu" || direct["evidence"] != json!([]) {
        return Err("engine_control");
    }
    let begin = Instant::now();
    let id = start("!!")?;
    let pending = wait(&id, "waiting")?;
    let first = begin.elapsed().as_millis();
    let pids = isolated_processes()?;
    check(
        checks,
        "llama_isolation",
        pending["pending"]["tool"] == "inventory"
            && pending["limits"]["cpu_quota"] == 100
            && pending["limits"]["render"].is_null(),
    )?;
    let resume = Instant::now();
    cli(
        &[
            "approve",
            &id,
            pending["approval"].as_str().ok_or("engine_action")?,
        ],
        Value::Null,
    )?;
    let done = wait(&id, "completed")?;
    let second = resume.elapsed().as_millis();
    check(
        checks,
        "llama_inference",
        done["answer"] == "cpu"
            && done["observation"]["data"]["logical_cpus"] == 4
            && done["evidence"].as_array().map(Vec::len) == Some(1)
            && done["evidence"][0]["tool"] == "inventory",
    )?;
    check(
        checks,
        "llama_cleanup",
        pids.iter()
            .all(|pid| !Path::new(&format!("/proc/{pid}")).exists()),
    )?;
    println!("HOMESTEAD_INFERENCE {digest} {model} {first} {second}");
    Ok(policy)
}
