//! Owner-only entry point. A task is run by a dedicated broker service.
//! The model has no control socket, grant, approval file or root process.
use homestead_core::sandbox;
use homestead_core::{
    audit::Journal,
    authority::{self, Action, Adapter, Device, Invocation, Mode, Policy, Task, Tool},
    code, content, crypto, fail, owner, private, Result,
};
use sandbox::Role;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    env, fs,
    io::Write,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const ROOT: &str = "/srv/homestead/.control/pilot";
const POLICY: &str = "/etc/homestead/pilot.json";
const PIN: &str = "/etc/homestead/covenant.pub";
const SOCKET: &str = "/run/homestead-covenant/device.sock";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    operation: String,
    tool: Tool,
    result: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    schema: u8,
    id: String,
    #[serde(default)]
    resumed_from: Option<String>,
    task: Task,
    policy: String,
    status: String,
    evidence: Vec<Evidence>,
    observation: Option<Value>,
    pending: Option<Action>,
    approval: Option<String>,
    answer: Option<String>,
    error: Option<String>,
}

fn workspace() -> Result<fs::File> {
    let guard = private::shared(Path::new("/run/homestead-workspace.lock"))?;
    let mount = Path::new("/srv/homestead");
    private::directory(mount, 0, false)?;
    // The broker's private /dev cannot be used to test a host mapping.
    // Identify the filesystem through the kernel device number instead.
    let dev = fs::metadata(mount)?.dev();
    let id = unsafe { format!("{}:{}", libc::major(dev), libc::minor(dev)) };
    if fs::read_to_string(format!("/sys/dev/block/{id}/dm/name"))
        .unwrap_or_default()
        .trim()
        != "hs-workspace"
    {
        return fail("workspace_locked");
    }
    private::directory(&mount.join(".control"), 0, true)?;
    if mount.join(".control/resize").try_exists()? {
        return fail("quota_recovery");
    }
    private::regular(&mount.join(".control/limits"), 0, true)?;
    Ok(guard)
}

fn root() -> Result<PathBuf> {
    let dir = PathBuf::from(ROOT);
    private::mkdir(&dir)?;
    Ok(dir)
}
fn dir(id: &str) -> Result<PathBuf> {
    if !private::digest(id) {
        return fail("invalid_task");
    }
    let path = root()?.join(id);
    private::directory(&path, 0, true)?;
    Ok(path)
}
fn config() -> Result<(Policy, String)> {
    private::directory(Path::new("/etc/homestead"), 0, false)?;
    let bytes = private::read(Path::new(POLICY), 8192)?;
    Ok((serde_json::from_slice(&bytes)?, crypto::hash(&bytes)?))
}
fn state(id: &str) -> Result<State> {
    let bytes = private::read(&dir(id)?.join("state"), 524288)?;
    let s: State = serde_json::from_slice(&bytes)?;
    if s.schema != 1 || s.id != id || s.evidence.len() > 32 {
        return fail("invalid_state");
    }
    Ok(s)
}
fn save(s: &State) -> Result<()> {
    let bytes = serde_json::to_vec(s)?;
    if bytes.len() > 524288 {
        return fail("task_limit");
    }
    private::atomic(&dir(&s.id)?.join("state"), &bytes)
}
fn unit(id: &str) -> String {
    format!("homestead-broker@{id}.service")
}
fn systemctl(action: &str, id: &str) -> Result<bool> {
    Ok(Command::new("/usr/bin/systemctl")
        .env_clear()
        .args([action, &unit(id)])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?
        .success())
}

fn create(s: &State) -> Result<Value> {
    if fs::read_to_string("/proc/cmdline")?
        .split_whitespace()
        .any(|s| s == "homestead.recovery=safe")
    {
        return fail("safe_recovery");
    }
    let _creation = private::lock(&root()?.join("create.lock"))?;
    let dir = root()?.join(&s.id);
    if fs::read_dir(root()?)?
        .filter_map(|d| d.ok())
        .filter(|d| d.file_name().to_str().is_some_and(private::digest))
        .take(256)
        .count()
        >= 256
    {
        return fail("task_capacity");
    }
    fs::create_dir(&dir)?;
    save(s)?;
    fs::File::open(root()?)?.sync_all()?;
    if !systemctl("start", &s.id)? {
        return fail("broker_start");
    }
    Ok(json!({"id":s.id}))
}

fn start(task: Task) -> Result<Value> {
    let (policy, hash) = config()?;
    policy.validate(&task)?;
    create(&State {
        schema: 1,
        id: private::random()?,
        resumed_from: None,
        task,
        policy: hash,
        status: "queued".into(),
        evidence: vec![],
        observation: None,
        pending: None,
        approval: None,
        answer: None,
        error: None,
    })
}

fn reconcile(id: &str) -> Result<Value> {
    let _lock = private::lock(&dir(id)?.join("session"))?;
    let mut s = state(id)?;
    if systemctl("is-active", id)? {
        return fail("busy");
    }
    if matches!(
        s.status.as_str(),
        "queued" | "authorizing" | "waiting" | "thinking" | "ready" | "executing"
    ) {
        let uncertain = s.status == "executing";
        // No grant or decision survives a broker restart. An in-flight
        // commit may have succeeded and must never be replayed automatically.
        s.status = if uncertain { "review" } else { "interrupted" }.into();
        s.approval = None;
        if !uncertain {
            s.pending = None;
        }
        let mut journal = Journal::open(&root()?.join("audit"))?;
        journal.event("interrupted", id, s.status.as_bytes())?;
        save(&s)?;
    }
    Ok(json!({"status":s.status}))
}

fn resume(id: &str) -> Result<Value> {
    let _lock = private::lock(&dir(id)?.join("session"))?;
    let mut previous = state(id)?;
    if systemctl("is-active", id)?
        || !matches!(
            previous.status.as_str(),
            "revoked" | "cancelled" | "failed" | "interrupted"
        )
        || previous.pending.is_some()
    {
        return fail("review_required");
    }
    let (policy, hash) = config()?;
    policy.validate(&previous.task)?;
    if previous.policy != hash {
        return fail("policy_changed");
    }
    previous.status = "queued".into();
    previous.error = None;
    previous.approval = None;
    previous.resumed_from = Some(id.to_owned());
    previous.id = private::random()?;
    create(&previous)
}

fn decision(id: &str, expected: &str, approve: bool) -> Result<Value> {
    let path = dir(id)?;
    let _guard = private::lock(&path.join("control"))?;
    let s = state(id)?;
    if !private::digest(expected)
        || s.status != "waiting"
        || s.approval.as_deref() != Some(expected)
        || path.join("cancel").try_exists()?
    {
        return fail("stale_approval");
    }
    let file = path.join(expected);
    if file.try_exists()? {
        return fail("decision_recorded");
    }
    private::atomic(&file, if approve { b"yes" } else { b"no" })?;
    Ok(json!({"recorded":true}))
}

fn cancel(id: &str) -> Result<Value> {
    let path = dir(id)?;
    if private::atomic(&path.join("cancel"), b"stop").is_err() {
        // Loss of write capacity must not prevent cancellation. BindsTo
        // tears down the process tree. Reconcile before another attempt.
        if !systemctl("stop", id)? {
            return fail("stop_failed");
        }
        return Ok(json!({"cancel_requested":true,"reconcile_required":true}));
    }
    Ok(json!({"cancel_requested":true}))
}

struct Guard {
    device: Device,
    dir: PathBuf,
    policy: String,
    key: Vec<u8>,
    last: Instant,
}

impl Guard {
    fn check(&mut self) -> Result<()> {
        self.device.check()?;
        if self.dir.join("cancel").try_exists()? {
            return fail("owner_cancelled");
        }
        if self.last.elapsed() >= Duration::from_millis(500) {
            self.prove(&crypto::hash(b"heartbeat")?)?;
        }
        Ok(())
    }
    fn prove(&mut self, operation: &str) -> Result<()> {
        if self.dir.join("cancel").try_exists()? {
            return fail("owner_cancelled");
        }
        if config()?.1 != self.policy || key_bytes()? != self.key {
            return fail("trust_changed");
        }
        self.device.prove(operation)?;
        self.last = Instant::now();
        Ok(())
    }
}
fn key_bytes() -> Result<Vec<u8>> {
    private::limited(private::regular(Path::new(PIN), 0, false)?, 32)
}

fn run_tool(
    project: &str,
    action: &Action,
    task: Option<&str>,
    guard: impl FnMut() -> Result<()>,
) -> Result<Value> {
    action.validate()?;
    if !authority::name(project) || action.tool().is_none() {
        return fail("invalid_invocation");
    }
    let rules = content::Rules::load(Path::new(content::POLICY))?;
    let input =
        serde_json::to_vec(&json!({"call":{"project":project,"action":action},"rules":rules}))?;
    let data = sandbox::run(task, Role::Tool, input, guard)?;
    let result: Value = serde_json::from_slice(&data)?;
    if !result["ok"].is_boolean() || (result["ok"] == true && !result["data"].is_object()) {
        return fail("invalid_tool_result");
    }
    Ok(result)
}

fn control(
    s: &mut State,
    mode: Mode,
    op: &str,
    guard: &mut Guard,
    journal: &mut Journal,
) -> Result<bool> {
    match mode {
        Mode::Blocked | Mode::Manual => {
            s.status = if mode == Mode::Blocked {
                "blocked"
            } else {
                "manual"
            }
            .into();
            journal.event(
                if mode == Mode::Blocked {
                    "blocked"
                } else {
                    "manual"
                },
                &s.id,
                op.as_bytes(),
            )?;
            save(s)?;
            return Ok(false);
        }
        Mode::Ask => {
            s.approval = Some(op.into());
            s.status = "waiting".into();
            journal.event("waiting", &s.id, op.as_bytes())?;
            save(s)?;
            let file = guard.dir.join(op);
            loop {
                guard.check()?;
                if file.try_exists()? {
                    let approved = private::read(&file, 3)? == b"yes";
                    s.approval = None;
                    if !approved {
                        journal.event("denied", &s.id, op.as_bytes())?;
                        s.status = "denied".into();
                        save(s)?;
                        return Ok(false);
                    }
                    journal.event("approved", &s.id, op.as_bytes())?;
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
        }
        Mode::Autonomous => (),
    }
    Ok(true)
}

fn drive(s: &mut State, journal: &mut Journal) -> Result<()> {
    let (policy, hash) = config()?;
    policy.validate(&s.task)?;
    if hash != s.policy {
        return fail("policy_changed");
    }
    let digest = crypto::hash(&serde_json::to_vec(&(
        &s.id,
        &s.task,
        &s.evidence,
        &s.observation,
    ))?)?;
    let key = key_bytes()?;
    let device = Device::connect(
        Path::new(PIN),
        Path::new(SOCKET),
        &hash,
        &digest,
        policy.ttl_seconds,
    )?;
    let mut guard = Guard {
        device,
        dir: dir(&s.id)?,
        policy: hash,
        key,
        last: Instant::now(),
    };
    journal.event(
        "granted",
        &s.id,
        &serde_json::to_vec(&(&s.policy, &digest, guard.device.session()))?,
    )?;
    let role = match &policy.adapter {
        Adapter::Local { .. } => Role::Local,
        Adapter::Api { ca_sha256, .. } => {
            private::regular(Path::new("/etc/homestead/provider.token"), 0, true)?;
            if ca_sha256.is_some() {
                private::regular(Path::new("/etc/homestead/provider.crt"), 0, false)?;
            }
            Role::Api {
                custom_ca: ca_sha256.is_some(),
            }
        }
    };
    let tools: Vec<_> = s
        .task
        .tools
        .iter()
        .copied()
        .filter(|t| matches!(policy.mode(&s.task, *t), Mode::Autonomous | Mode::Ask))
        .collect();
    while s.evidence.len() < policy.max_steps as usize {
        let step = s.evidence.len() as u8;
        s.status = "thinking".into();
        save(s)?;
        let request = serde_json::to_vec(&json!({"adapter":policy.adapter,"context":{
            "schema":1,"step":step,"project":s.task.project,"goal":s.task.goal,"tools":tools,
            "previous":s.evidence,"observation":s.observation
        }}))?;
        guard.prove(&crypto::hash(&request)?)?;
        let bytes = sandbox::run(Some(&s.id), role, request, || guard.check())?;
        let action: Action = serde_json::from_slice(&bytes).map_err(|_| "invalid_action")?;
        let mode = policy.decide(&s.task, step, &action)?;
        let op = action.fingerprint(guard.device.session(), step)?;
        guard.check()?;
        if let Action::Finish { answer } = action {
            guard.prove(&op)?;
            s.answer = Some(answer);
            s.status = "completed".into();
            journal.event("completed", &s.id, op.as_bytes())?;
            save(s)?;
            return Ok(());
        }
        s.pending = Some(action);
        if !control(s, mode, &op, &mut guard, journal)? {
            return Ok(());
        }
        let action = s.pending.as_ref().ok_or("no_action")?;
        let tool = action.tool().ok_or("not_a_tool")?;
        s.status = "executing".into();
        save(s)?;
        journal.event("intent", &s.id, op.as_bytes())?;
        guard.prove(&op)?;
        let result = run_tool(&s.task.project, action, Some(&s.id), || guard.check())?;
        let evidence = Evidence {
            operation: op,
            tool,
            result: crypto::hash(&serde_json::to_vec(&result)?)?,
        };
        journal.event(
            outcome(&result, "result"),
            &s.id,
            &serde_json::to_vec(&evidence)?,
        )?;
        s.evidence.push(evidence);
        s.observation = Some(result);
        s.pending = None;
        s.status = "ready".into();
        save(s)?;
    }
    fail("step_limit")
}

fn outcome(data: &Value, ordinary: &'static str) -> &'static str {
    if matches!(
        data["error"].as_str(),
        Some("unsafe_document" | "blocked_digest")
    ) {
        "content_denied"
    } else {
        ordinary
    }
}

fn execute(id: &str) -> Result<Value> {
    let path = dir(id)?;
    let _session = private::lock(&path.join("session"))?;
    let mut s = state(id)?;
    if s.status != "queued" {
        return fail("not_queued");
    }
    s.status = "authorizing".into();
    save(&s)?;
    let mut journal = match Journal::open(&root()?.join("audit")) {
        Ok(j) => j,
        Err(_) => {
            s.status = "failed".into();
            s.error = Some("audit_unavailable".into());
            save(&s)?;
            return Ok(json!({"status":s.status}));
        }
    };
    if let Err(e) = drive(&mut s, &mut journal) {
        let reason = code(e.as_ref());
        if s.status == "waiting" {
            s.pending = None;
        }
        s.status = match reason.as_str() {
            "owner_cancelled" => "cancelled",
            "device_removed" | "proof_timeout" | "grant_expired" | "trust_changed"
            | "invalid_signature" => "revoked",
            _ => "failed",
        }
        .into();
        s.approval = None;
        s.error = Some(reason.clone());
        save(&s)?;
        journal.event(
            if s.status == "revoked" {
                "revoked"
            } else {
                "stopped"
            },
            id,
            reason.as_bytes(),
        )?;
    }
    Ok(json!({"status":s.status}))
}

fn run() -> Result<Value> {
    owner()?;
    // The direct owner CLI also writes task records. Drop all capability
    // sets before opening them, including the quota override. Linux v3
    // capset uses two u32 words per set (effective/permitted/inheritable).
    let header = [0x20080522u32, 0];
    let none = [0u32; 6];
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0
        || unsafe { libc::syscall(libc::SYS_capset, header.as_ptr(), none.as_ptr()) } != 0
    {
        return fail("broker_capabilities");
    }
    let _workspace = workspace()?;
    let args: Vec<_> = env::args().skip(1).collect();
    let a: Vec<_> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["start"] => start(serde_json::from_slice(&private::stdin(32768)?)?),
        ["execute", id] => execute(id),
        ["resume", id] => resume(id),
        ["reconcile", id] => reconcile(id),
        ["status", id] => Ok(serde_json::to_value(state(id)?)?),
        ["cancel", id] => cancel(id),
        [cmd @ ("approve" | "deny"), id, digest] => decision(id, digest, *cmd == "approve"),
        ["audit"] => Ok(serde_json::to_value(
            &Journal::open(&root()?.join("audit"))?.head,
        )?),
        ["tasks"] => {
            let mut entries = vec![];
            for d in fs::read_dir(root()?)? {
                let name = d?.file_name();
                if let Some(id) = name.to_str().filter(|id| private::digest(id)) {
                    let status = state(id)
                        .map(|s| s.status)
                        .unwrap_or_else(|_| "unreadable".into());
                    entries.push(json!({"id":id,"status":status}));
                }
            }
            Ok(json!({"tasks":entries}))
        }
        ["invoke"] => {
            let data = private::stdin(131072)?;
            let call: Invocation = serde_json::from_slice(&data)?;
            let mut journal = Journal::open(&root()?.join("owner-audit"))?;
            journal.event("owner_intent", &call.project, &data)?;
            let result = run_tool(&call.project, &call.action, None, || Ok(()))?;
            journal.event(
                outcome(&result, "owner_result"),
                &call.project,
                &serde_json::to_vec(&result)?,
            )?;
            Ok(result)
        }
        _ => fail("usage"),
    }
}
fn main() {
    unsafe {
        libc::umask(0o077);
    }
    let (value, rc) = match run() {
        Ok(data) => (json!({"schema":1,"ok":true,"data":data}), 0),
        Err(e) => (json!({"schema":1,"ok":false,"error":code(e.as_ref())}), 1),
    };
    let _ = writeln!(std::io::stdout(), "{}", value);
    std::process::exit(rc);
}
