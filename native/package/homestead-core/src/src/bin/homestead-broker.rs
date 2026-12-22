//! Owner-only entry point. A task is run by a dedicated broker service.
//! The model has no control socket, grant, approval file or root process.
use homestead_core::resources::{Plan, Render};
use homestead_core::sandbox;
use homestead_core::{
    audit::Journal,
    authority::{self, media, Action, Adapter, Device, Invocation, Mode, Policy, Task, Tool},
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grant_request: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    limits: Option<Plan>,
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
        grant_request: None,
        limits: None,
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
        "queued"
            | "authorizing"
            | "awaiting_grant"
            | "waiting"
            | "thinking"
            | "ready"
            | "executing"
    ) {
        let uncertain = s.status == "executing";
        // No grant or decision survives a broker restart. An in-flight
        // commit may have succeeded and must never be replayed automatically.
        s.status = if uncertain { "review" } else { "interrupted" }.into();
        s.approval = None;
        s.grant_request = None;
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
    previous.grant_request = None;
    previous.limits = None;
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

// The socket proof is retained solely for the isolated, injected QA harness.
// A removable-media task cannot switch transports, even on failure.
enum Proof {
    Active(Device, Vec<u8>),
    Media(Box<media::Grant>),
}
impl Proof {
    fn session(&self) -> &str {
        match self {
            Self::Active(d, _) => d.session(),
            Self::Media(g) => g.session(),
        }
    }
    fn check(&mut self) -> Result<()> {
        match self {
            Self::Active(d, _) => d.check(),
            Self::Media(g) => g.check(),
        }
    }
    fn prove(&mut self, operation: &str) -> Result<()> {
        match self {
            Self::Active(device, key) => {
                if key_bytes().ok().as_ref() != Some(key) {
                    return fail("trust_changed");
                }
                device.prove(operation)
            }
            Self::Media(grant) => grant.prove(),
        }
    }
}

fn grant_path(id: &str) -> Result<PathBuf> {
    if !private::digest(id) {
        return fail("invalid_task");
    }
    let base = Path::new("/run/homestead-covenant");
    private::directory(base, 0, true)?;
    Ok(base.join(format!("approval-{id}")))
}

fn authorize(id: &str) -> Result<Value> {
    let sig = private::stdin(64)?;
    let path = dir(id)?;
    let _guard = private::lock(&path.join("control"))?;
    let s = state(id)?;
    let request = s.grant_request.as_deref().ok_or("stale_grant")?;
    let file = grant_path(id)?;
    if s.status != "awaiting_grant"
        || path.join("cancel").try_exists()?
        || !systemctl("is-active", id)?
        || s.policy != config()?.1
        || file.try_exists()?
        || file.is_symlink()
    {
        return fail("stale_grant");
    }
    media::Grant::verify_owner(request, &sig)?;
    private::atomic(&file, &sig)?;
    Ok(json!({"submitted":true}))
}

fn establish(s: &mut State, policy: &Policy, digest: &str, journal: &mut Journal) -> Result<Proof> {
    if let Some(binding) = &policy.covenant {
        let mut grant = media::Grant::begin(binding, &s.id, &s.policy, digest, policy.ttl_seconds)?;
        let path = dir(&s.id)?;
        let file = grant_path(&s.id)?;
        if file.try_exists()? || file.is_symlink() {
            return fail("stale_grant");
        }
        s.status = "awaiting_grant".into();
        s.grant_request = Some(grant.request().into());
        journal.event("grant_requested", &s.id, grant.request().as_bytes())?;
        save(s)?;
        loop {
            grant.check()?;
            if path.join("cancel").try_exists()? {
                return fail("owner_cancelled");
            }
            if config().map(|p| p.1).ok().as_ref() != Some(&s.policy) {
                return fail("trust_changed");
            }
            if file.try_exists()? {
                let _lock = match private::lock(&path.join("control")) {
                    Err(e) if e.to_string() == "busy" => {
                        thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    other => other?,
                };
                let sig = private::read(&file, 64)?;
                fs::remove_file(&file)?;
                grant.authorize(&sig)?;
                s.grant_request = None;
                s.status = "authorizing".into();
                save(s)?;
                return Ok(Proof::Media(Box::new(grant)));
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
    let cmdline = fs::read_to_string("/proc/cmdline")?;
    if !["homestead.profile=offline-vm", "homestead.test=1"]
        .into_iter()
        .all(|arg| cmdline.split_ascii_whitespace().any(|v| v == arg))
    {
        return fail("media_policy_required");
    }
    let key = key_bytes()?;
    Ok(Proof::Active(
        Device::connect(
            Path::new(PIN),
            Path::new(SOCKET),
            &s.policy,
            digest,
            policy.ttl_seconds,
        )?,
        key,
    ))
}

struct Guard {
    device: Proof,
    dir: PathBuf,
    policy: String,
    render: Option<Render>,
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
        if config().map(|p| p.1).ok().as_ref() != Some(&self.policy) {
            return fail("trust_changed");
        }
        if let Some(render) = &self.render {
            render.check()?;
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
    limits: Option<&Plan>,
    guard: impl FnMut() -> Result<()>,
) -> Result<Value> {
    action.validate()?;
    if !authority::name(project) || action.tool().is_none() {
        return fail("invalid_invocation");
    }
    let rules = content::Rules::load(Path::new(content::POLICY))?;
    let input =
        serde_json::to_vec(&json!({"call":{"project":project,"action":action},"rules":rules}))?;
    let mut service_ns = None;
    let data = if matches!(
        action,
        Action::ForgeDiscover { .. } | Action::ForgeBinomial { .. } | Action::ForgeDot { .. }
    ) {
        // The model's device grant and the workspace worker's filesystem
        // access do not cross into a computation. Respect any tighter budget.
        let mut bound = homestead_core::resources::Limits {
            cpu_percent: 25,
            memory_mib: 128,
            reserve_mib: 512,
            tasks: 8,
            runtime_seconds: 15,
            render: None,
        }
        .plan()?;
        bound.cpu_quota = bound.cpu_quota.min(100);
        if let Some(plan) = limits {
            bound.cpu_quota = bound.cpu_quota.min(plan.cpu_quota);
            bound.memory_mib = bound.memory_mib.min(plan.memory_mib);
            bound.tasks = bound.tasks.min(plan.tasks);
            bound.runtime_seconds = bound.runtime_seconds.min(plan.runtime_seconds);
        }
        let start = Instant::now();
        let reply = sandbox::run_with(task, Role::ForgeTool, input, &bound, guard)?;
        service_ns = Some(start.elapsed().as_nanos() as u64);
        reply
    } else {
        sandbox::run(task, Role::Tool, input, guard)?
    };
    let mut result: Value = serde_json::from_slice(&data)?;
    if !result["ok"].is_boolean() || (result["ok"] == true && !result["data"].is_object()) {
        return fail("invalid_tool_result");
    }
    if let Some(elapsed) = service_ns {
        if result["ok"] == true && !matches!(action, Action::ForgeDiscover { .. }) {
            result["data"]["service_ns"] = json!(elapsed);
        }
    }
    Ok(result)
}

fn control(
    s: &mut State,
    mode: Mode,
    op: &str,
    guard: &mut Guard,
    journal: &mut Journal,
    mut resident: Option<&mut sandbox::Resident>,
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
                if let Some(model) = resident.as_mut() {
                    model.check()?;
                }
                if file.try_exists()? {
                    let approved = private::read(&file, 3)? == b"yes";
                    s.approval = None;
                    if !approved {
                        journal.event("denied", &s.id, op.as_bytes())?;
                        s.status = "denied".into();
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
    let device = establish(s, &policy, &digest, journal)?;
    let plan = policy.resources.plan()?;
    s.limits = Some(plan.clone());
    let mut guard = Guard {
        device,
        dir: dir(&s.id)?,
        policy: hash,
        render: plan.render.clone(),
        last: Instant::now(),
    };
    journal.event(
        "granted",
        &s.id,
        &serde_json::to_vec(&(&s.policy, &digest, guard.device.session(), &plan))?,
    )?;
    let role = match &policy.adapter {
        Adapter::Local { .. } => Role::Local,
        Adapter::Resident { .. } | Adapter::LlamaCpp { .. } => Role::Resident,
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
    let mut worker: Option<sandbox::Resident> = None;
    let run = (|| -> Result<Option<String>> {
        while s.evidence.len() < policy.max_steps as usize {
            let step = s.evidence.len() as u8;
            s.status = "thinking".into();
            save(s)?;
            let context = json!({
                "schema":1,"step":step,"project":s.task.project,"goal":s.task.goal,"tools":tools,
                "previous":s.evidence,"observation":s.observation
            });
            let request = serde_json::to_vec(&match &policy.adapter {
                Adapter::Resident { model, .. } | Adapter::LlamaCpp { model, .. } => {
                    json!({"model":model,"instruction":authority::INSTRUCTION,"context":context})
                }
                _ => json!({"adapter":policy.adapter,"context":context}),
            })?;
            guard.prove(&crypto::hash(&request)?)?;
            let bytes = if role == Role::Resident {
                if worker.is_none() {
                    worker = Some(sandbox::Resident::start(&s.id, &policy.adapter, &plan)?);
                }
                worker
                    .as_mut()
                    .ok_or("worker_start")?
                    .turn(request, || guard.check())?
            } else {
                sandbox::run_with(Some(&s.id), role, request, &plan, || guard.check())?
            };
            let action: Action = serde_json::from_slice(&bytes).map_err(|_| "invalid_action")?;
            let mode = policy.decide(&s.task, step, &action)?;
            let op = action.fingerprint(guard.device.session(), step)?;
            guard.check()?;
            if let Action::Finish { answer } = action {
                guard.prove(&op)?;
                s.answer = Some(answer);
                s.status = "completed".into();
                return Ok(Some(op));
            }
            s.pending = Some(action);
            if !control(s, mode, &op, &mut guard, journal, worker.as_mut())? {
                return Ok(None);
            }
            let action = s.pending.as_ref().ok_or("no_action")?;
            let tool = action.tool().ok_or("not_a_tool")?;
            s.status = "executing".into();
            save(s)?;
            journal.event("intent", &s.id, op.as_bytes())?;
            guard.prove(&op)?;
            let result = run_tool(&s.task.project, action, Some(&s.id), Some(&plan), || {
                guard.check()?;
                if let Some(model) = worker.as_mut() {
                    model.check()?;
                }
                Ok(())
            })?;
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
    })();
    // Never expose a terminal state until its entire worker tree is gone.
    if let Some(model) = worker.as_mut() {
        model.stop()?;
    }
    if let Some(op) = run? {
        guard.check()?;
        journal.event("completed", &s.id, op.as_bytes())?;
    }
    save(s)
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
        s.answer = None;
        if s.status == "waiting" {
            s.pending = None;
        }
        s.status = match reason.as_str() {
            "owner_cancelled" => "cancelled",
            "device_removed"
            | "proof_timeout"
            | "grant_expired"
            | "trust_changed"
            | "invalid_signature"
            | "accelerator_changed" => "revoked",
            _ => "failed",
        }
        .into();
        s.approval = None;
        if s.grant_request.take().is_some() {
            if let Ok(path) = grant_path(id) {
                let _ = fs::remove_file(path);
            }
        }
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
        ["devices"] => Ok(json!({"render":Render::available()})),
        ["limits"] => Ok(serde_json::to_value(config()?.0.resources.plan()?)?),
        ["cancel", id] => cancel(id),
        ["grant", id] => authorize(id),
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
            let result = run_tool(&call.project, &call.action, None, None, || Ok(()))?;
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
