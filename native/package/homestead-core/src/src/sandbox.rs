//! The privileged controller sends data, never executable paths or shell
//! fragments from an adapter. Unit lifetime is also bound to the broker.
use crate::{
    authority::{Adapter, BOUND_MODEL, MODEL_STORE},
    fail, private,
    resources::{Limits, Plan},
    Result,
};
use std::{
    fs,
    io::{self, Read, Write},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Local,
    Resident,
    Api { custom_ca: bool },
    Tool,
    Advisor,
    ForgeBuild,
    ForgeTest,
    ForgeTool,
}

fn command(
    unit: &str,
    task: Option<&str>,
    role: Role,
    plan: &Plan,
    model: Option<&str>,
) -> Result<Command> {
    if model.is_some() && role != Role::Resident {
        return fail("invalid_binding");
    }
    if plan.render.is_some() && role != Role::Resident {
        return fail("accelerator_scope");
    }
    let mut cmd = Command::new("/usr/bin/systemd-run");
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args([
            "--quiet",
            "--wait",
            "--collect",
            "--pipe",
            "--service-type=exec",
        ])
        .arg(format!("--unit={unit}"))
        .arg(format!(
            "--setenv=HOMESTEAD_LIMITS={}",
            serde_json::to_string(plan)?
        ));
    let mut property = |value: &str| {
        cmd.arg(format!("--property={value}"));
    };
    for v in [
        "Slice=system.slice",
        "NoNewPrivileges=yes",
        "CapabilityBoundingSet=",
        "RestrictSUIDSGID=yes",
        "PrivateDevices=yes",
        "PrivateTmp=yes",
        "PrivateIPC=yes",
        "ProtectSystem=strict",
        "ProtectHome=yes",
        "ProtectProc=invisible",
        "ProtectControlGroups=yes",
        "ProtectKernelModules=yes",
        "ProtectKernelTunables=yes",
        "ProtectKernelLogs=yes",
        "ProtectClock=yes",
        "ProtectHostname=yes",
        "LockPersonality=yes",
        "RestrictNamespaces=yes",
        "RestrictRealtime=yes",
        "MemoryDenyWriteExecute=yes",
        "SystemCallArchitectures=native",
        "SystemCallFilter=@system-service memfd_create",
        "SystemCallErrorNumber=EPERM",
        "UMask=0077",
        "MemorySwapMax=0",
        "TimeoutStopSec=1",
        "KillMode=control-group",
        "KillSignal=SIGKILL",
        "SendSIGKILL=yes",
        "LimitCORE=0",
        "LimitNOFILE=128",
    ] {
        property(v);
    }
    property(&format!("RuntimeMaxSec={}", plan.runtime_seconds));
    property(&format!("MemoryMax={}M", plan.memory_mib));
    property(&format!("TasksMax={}", plan.tasks));
    property(&format!("CPUQuota={}%", plan.cpu_quota));
    if let Some(render) = &plan.render {
        render.check()?;
        property("DevicePolicy=closed");
        property(&format!("DeviceAllow={} rw", render.path()));
        property(&format!("BindPaths={}", render.path()));
    }
    if let Some(id) = task {
        let parent = format!("homestead-broker@{id}.service");
        property(&format!("BindsTo={parent}"));
        property(&format!("After={parent}"));
    }
    if let Role::Api { custom_ca } = role {
        property("RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6");
        property("LoadCredential=provider:/etc/homestead/provider.token");
        if custom_ca {
            property("LoadCredential=authority:/etc/homestead/provider.crt");
        }
    } else if let Some(pin) = model {
        if !private::digest(pin) {
            return fail("invalid_binding");
        }
        // The server and the adapter share a new loopback-only namespace.
        // No host sockets, model directory access or API credentials.
        property("PrivateNetwork=yes");
        property("RestrictAddressFamilies=AF_INET");
        property(&format!(
            "BindReadOnlyPaths={MODEL_STORE}/{pin}.gguf:{BOUND_MODEL}"
        ));
    } else {
        property("PrivateNetwork=yes");
        property("SystemCallFilter=~@network-io");
    }
    if matches!(role, Role::ForgeBuild | Role::ForgeTest | Role::ForgeTool) {
        if task.is_some() && role != Role::ForgeTool {
            return fail("owner_required");
        }
        property("DynamicUser=yes");
        property("LimitFSIZE=4M");
        property("TemporaryFileSystem=/run:rw,mode=1777,size=16M,nr_inodes=512,nodev,nosuid,exec");
        property("ReadOnlyPaths=-/tmp -/var/tmp -/dev/shm");
        property("InaccessiblePaths=-/mnt -/media -/srv -/var/lib/homestead-security -/var/lib/homestead-models");
        if role != Role::ForgeTool {
            property("InaccessiblePaths=-/etc/homestead -/var/lib/homestead");
        }
        if role == Role::ForgeBuild {
            property("BindReadOnlyPaths=/var/lib/homestead/forge/.preparing/tree:/run/inputs");
        }
        cmd.args([
            "/usr/bin/homestead-core",
            "forge-worker",
            match role {
                Role::ForgeBuild => "build",
                Role::ForgeTest => "test",
                _ => "tool",
            },
        ]);
    } else if role == Role::Tool {
        property("User=hsworkspace");
        property("PrivateUsers=yes");
        property("InaccessiblePaths=-/run/homestead-covenant -/var/lib/homestead-security -/mnt -/media -/srv/homestead/human -/srv/homestead/.control");
        property("ReadWritePaths=/srv/homestead/.pilot /srv/homestead/exchange");
        cmd.arg("/usr/libexec/homestead-tool");
    } else {
        property("DynamicUser=yes");
        property("InaccessiblePaths=-/run/homestead-covenant -/var/lib/homestead-security -/mnt -/media -/srv -/etc/homestead -/var/lib/homestead");
        cmd.arg("/usr/libexec/homestead-pilot");
        if role == Role::Advisor {
            cmd.arg("--assessment");
        }
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Ok(cmd)
}

fn terminate(child: &mut Child, unit: &str) -> Result<()> {
    // The kernel handles concurrent forks. Stop the unit as well in case it
    // was still queued or the cgroup was already removed.
    let group = format!("/sys/fs/cgroup/system.slice/{unit}");
    // First stop the submitting client so it cannot queue a later start.
    // BindsTo remains the independent backstop if this controller dies.
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::write(format!("{group}/cgroup.kill"), b"1");
    let stopped = Command::new("/usr/bin/systemctl")
        .env_clear()
        .args(["stop", unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !stopped.success() {
        let state = Command::new("/usr/bin/systemctl")
            .env_clear()
            .args(["show", unit, "--property=ActiveState", "--value"])
            .output()?;
        if !matches!(&state.stdout[..], b"inactive\n" | b"failed\n") {
            return fail("worker_cleanup");
        }
    }
    for _ in 0..50 {
        match fs::read_to_string(format!("{group}/cgroup.events")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Ok(text) if text.lines().any(|line| line == "populated 0") => return Ok(()),
            _ => thread::sleep(Duration::from_millis(20)),
        }
    }
    fail("worker_cleanup")
}

pub fn run(
    task: Option<&str>,
    role: Role,
    input: Vec<u8>,
    guard: impl FnMut() -> Result<()>,
) -> Result<Vec<u8>> {
    let mut limits = Limits::default();
    if role == Role::Tool {
        limits.memory_mib = 128;
    }
    run_with(task, role, input, &limits.plan()?, guard)
}

// Pipe EOF can precede systemd-run exit. Wake on exit without relaxing the
// 20 ms revocation interval or waiting indefinitely on a closed pipe.
fn wait_for_exit(child: &Child) {
    // SAFETY: the unreaped child still owns this PID. A successful pidfd_open
    // returns a new descriptor which is closed exactly once by OwnedFd.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) };
    if raw < 0 {
        thread::sleep(Duration::from_millis(20));
        return;
    }
    let handle = unsafe { OwnedFd::from_raw_fd(raw as i32) };
    let mut event = libc::pollfd {
        fd: handle.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one initialized descriptor for the lifetime of this call.
    unsafe { libc::poll(&mut event, 1, 20) };
}

pub fn run_with(
    task: Option<&str>,
    role: Role,
    input: Vec<u8>,
    plan: &Plan,
    mut guard: impl FnMut() -> Result<()>,
) -> Result<Vec<u8>> {
    if input.len() > 262144
        || role == Role::Resident
        || task.is_some_and(|id| !private::digest(id))
        || (role == Role::Advisor && (task.is_some() || input.len() > 4096))
    {
        return fail("request_limit");
    }
    let unit = format!(
        "hs-{}-{}.service",
        match role {
            Role::Tool => "tool",
            Role::Advisor => "advisor",
            Role::ForgeBuild | Role::ForgeTest | Role::ForgeTool => "forge",
            _ => "model",
        },
        &private::random()?[..24]
    );
    let mut cmd = command(&unit, task, role, plan, None)?;
    guard()?;
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().ok_or("worker_pipe")?;
    let output = child.stdout.take().ok_or("worker_pipe")?;
    // Drain both pipes independently so a stalled or verbose model can never
    // prevent the broker from noticing revocation.
    let (tx, rx) = mpsc::channel();
    let sender = thread::spawn(move || stdin.write_all(&input).is_ok());
    let reader = thread::spawn(move || {
        let _ = tx.send(private::limited(output, 131072).ok());
    });
    let start = Instant::now();
    let mut response = None;
    let result = (|| -> Result<()> {
        loop {
            guard()?;
            if start.elapsed() > Duration::from_secs(u64::from(plan.runtime_seconds) + 5) {
                return fail("worker_timeout");
            }
            if response.is_none() {
                match rx.recv_timeout(Duration::from_millis(20)) {
                    Ok(Some(value)) => response = Some(value),
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                    _ => return fail("worker_output"),
                }
            } else {
                wait_for_exit(&child);
            }
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return fail(match status.code() {
                        Some(203) => "worker_exec",
                        Some(217) => "worker_user",
                        Some(226) => "worker_namespace",
                        Some(228) => "worker_seccomp",
                        Some(243) => "worker_credential",
                        Some(71) => "worker_limits",
                        Some(72) => "worker_identity",
                        Some(73) => "worker_accelerator",
                        Some(81) => "forge_isolation",
                        Some(82) => "forge_compile",
                        Some(83) => "forge_binary_pin",
                        Some(84) => "forge_execution",
                        Some(85) => "forge_scratch",
                        _ => "worker_failed",
                    });
                }
                break;
            }
        }
        guard()
    })();
    if let Err(e) = result {
        terminate(&mut child, &unit)?;
        return Err(e);
    }
    if sender.join().ok() != Some(true) || reader.join().is_err() {
        return fail("worker_io");
    }
    response
        .or_else(|| rx.try_recv().ok().flatten())
        .ok_or_else(|| "worker_output".into())
}

// One request at a time. Both directions are nonblocking so that a stopped
// reader or an unbounded writer cannot postpone revocation.
pub struct Resident {
    unit: String,
    child: Option<Child>,
    started: Instant,
    timeout: Duration,
}
fn nonblocking(pipe: &impl AsRawFd) -> Result<()> {
    let fd = pipe.as_raw_fd();
    let old = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if old < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, old | libc::O_NONBLOCK) } < 0 {
        return fail("worker_pipe");
    }
    Ok(())
}
impl Resident {
    pub fn start(id: &str, adapter: &Adapter, plan: &Plan) -> Result<Self> {
        adapter.validate()?;
        if !private::digest(id) {
            return fail("invalid_binding");
        }
        let unit = format!("hs-model-{}.service", &private::random()?[..24]);
        let mut cmd = match adapter {
            Adapter::Resident { runner_sha256, .. } => {
                let mut cmd = command(&unit, Some(id), Role::Resident, plan, None)?;
                cmd.args(["--resident", runner_sha256]);
                cmd
            }
            Adapter::LlamaCpp {
                model,
                runner_sha256,
                model_sha256,
                gpu_layers,
            } => {
                if (*gpu_layers > 0) != plan.render.is_some() {
                    return fail("accelerator_scope");
                }
                let store = Path::new(MODEL_STORE);
                private::directory(store, 0, true)?;
                private::regular(&store.join(format!("{model_sha256}.gguf")), 0, false)?;
                let mut cmd = command(&unit, Some(id), Role::Resident, plan, Some(model_sha256))?;
                cmd.args([
                    "--llama",
                    model,
                    runner_sha256,
                    model_sha256,
                    &gpu_layers.to_string(),
                ]);
                cmd
            }
            _ => return fail("invalid_binding"),
        };
        let child = cmd.spawn()?;
        let mut worker = Self {
            unit,
            child: Some(child),
            started: Instant::now(),
            timeout: Duration::from_secs(plan.runtime_seconds as u64),
        };
        let child = worker.child.as_mut().ok_or("worker_pipe")?;
        nonblocking(child.stdin.as_ref().ok_or("worker_pipe")?)?;
        nonblocking(child.stdout.as_ref().ok_or("worker_pipe")?)?;
        Ok(worker)
    }
    pub fn check(&mut self) -> Result<()> {
        if self.started.elapsed() >= self.timeout {
            return fail("worker_timeout");
        }
        let child = self.child.as_mut().ok_or("worker_stopped")?;
        if let Some(status) = child.try_wait()? {
            return fail(match status.code() {
                Some(226) => "worker_namespace",
                Some(219) => "worker_cgroup",
                Some(228) => "worker_seccomp",
                Some(71) => "worker_limits",
                Some(72) => "worker_identity",
                Some(73) => "worker_accelerator",
                Some(74) => "engine_start",
                Some(75) => "engine_response",
                Some(76) => "engine_network",
                Some(77) => "engine_accelerator",
                _ => "worker_stopped",
            });
        }
        Ok(())
    }
    pub fn turn(
        &mut self,
        mut input: Vec<u8>,
        mut guard: impl FnMut() -> Result<()>,
    ) -> Result<Vec<u8>> {
        if input.is_empty() || input.len() > 262144 || input.contains(&b'\n') {
            return fail("request_limit");
        }
        input.push(b'\n');
        let mut sent = 0;
        let mut response = vec![];
        loop {
            guard()?;
            self.check()?;
            let child = self.child.as_mut().ok_or("worker_pipe")?;
            let mut chunk = [0; 8192];
            match child.stdout.as_mut().ok_or("worker_pipe")?.read(&mut chunk) {
                Ok(0) => {
                    // The transient service may close its stdout before
                    // systemd-run reaps it and returns a structured status.
                    for _ in 0..25 {
                        guard()?;
                        self.check()?;
                        thread::sleep(Duration::from_millis(20));
                    }
                    return fail("worker_eof");
                }
                Ok(n) => {
                    if sent != input.len() || response.len() + n > 131072 {
                        return fail("worker_frame");
                    }
                    response.extend_from_slice(&chunk[..n]);
                    if let Some(last) = response.iter().position(|&v| v == b'\n') {
                        if last == 0 || last + 1 != response.len() {
                            return fail("worker_frame");
                        }
                        response.pop();
                        guard()?;
                        return Ok(response);
                    }
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(_) => return fail("worker_output"),
            }
            if sent < input.len() {
                match child
                    .stdin
                    .as_mut()
                    .ok_or("worker_pipe")?
                    .write(&input[sent..])
                {
                    Ok(0) => return fail("worker_io"),
                    Ok(n) => {
                        sent += n;
                        continue;
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                    Err(_) => return fail("worker_io"),
                }
            }
            thread::sleep(Duration::from_millis(15));
        }
    }
    pub fn stop(&mut self) -> Result<()> {
        if let Some(mut child) = self.child.take() {
            terminate(&mut child, &self.unit)?;
        }
        Ok(())
    }
}
impl Drop for Resident {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forge_builds_have_no_task_or_workspace_grant() {
        let plan = Plan {
            cpu_quota: 100,
            memory_mib: 256,
            tasks: 16,
            runtime_seconds: 60,
            render: None,
        };
        for role in [Role::ForgeBuild, Role::ForgeTest, Role::ForgeTool] {
            let cmd = command("test.service", None, role, &plan, None).unwrap();
            let args: Vec<_> = cmd.get_args().map(|v| v.to_str().unwrap()).collect();
            for required in [
                "DynamicUser=yes",
                "PrivateNetwork=yes",
                "SystemCallFilter=~@network-io",
                "LimitFSIZE=4M",
                "MemoryMax=256M",
                "CPUQuota=100%",
                "TasksMax=16",
                "MemorySwapMax=0",
                "KillMode=control-group",
                "RuntimeMaxSec=60",
                "NoNewPrivileges=yes",
            ] {
                assert!(args.contains(&format!("--property={required}").as_str()));
            }
            assert!(!args
                .iter()
                .any(|a| a.contains("ReadWritePaths=") || a.contains("LoadCredential=")));
            assert_eq!(
                args.iter().any(|a| a.contains("BindReadOnlyPaths=")),
                role == Role::ForgeBuild
            );
            assert_eq!(
                command("test.service", Some(&"a".repeat(64)), role, &plan, None).is_ok(),
                role == Role::ForgeTool
            );
        }
    }
    #[test]
    fn isolation_is_not_selected_by_a_model() {
        for role in [
            Role::Tool,
            Role::Local,
            Role::Resident,
            Role::Advisor,
            Role::Api { custom_ca: false },
            Role::Api { custom_ca: true },
        ] {
            let plan = Plan {
                cpu_quota: 75,
                memory_mib: 192,
                tasks: 12,
                runtime_seconds: 45,
                render: None,
            };
            let cmd = command("test.service", Some(&"1".repeat(64)), role, &plan, None).unwrap();
            let args: Vec<_> = cmd
                .get_args()
                .map(|v| v.to_string_lossy().into_owned())
                .collect();
            let prop = |v: &str| args.contains(&format!("--property={v}"));
            let binding = command(
                "test.service",
                Some(&"1".repeat(64)),
                role,
                &plan,
                Some(&"2".repeat(64)),
            );
            if role == Role::Resident {
                let server = binding.unwrap();
                let props = |s: &str| server.get_args().any(|a| a.to_str() == Some(s));
                assert!(props("--property=PrivateNetwork=yes"));
                assert!(props("--property=RestrictAddressFamilies=AF_INET"));
                assert!(!props(
                    "--property=LoadCredential=provider:/etc/homestead/provider.token"
                ));
                assert!(props(&format!(
                    "--property=BindReadOnlyPaths={MODEL_STORE}/{}.gguf:{BOUND_MODEL}",
                    "2".repeat(64)
                )));
            } else {
                assert!(binding.is_err());
            }
            for required in [
                "NoNewPrivileges=yes",
                "CapabilityBoundingSet=",
                "KillMode=control-group",
                "ProtectSystem=strict",
                "TasksMax=12",
                "MemoryMax=192M",
                "MemorySwapMax=0",
                "CPUQuota=75%",
                "RuntimeMaxSec=45",
                "PrivateDevices=yes",
            ] {
                assert!(prop(required));
            }
            assert_eq!(
                !matches!(role, Role::Api { .. }),
                prop("PrivateNetwork=yes")
            );
            assert_eq!(
                matches!(role, Role::Api { .. }),
                prop("LoadCredential=provider:/etc/homestead/provider.token")
            );
            assert_eq!(
                matches!(role, Role::Api { custom_ca: true }),
                prop("LoadCredential=authority:/etc/homestead/provider.crt")
            );
            assert_eq!(role != Role::Tool, prop("DynamicUser=yes"));
            assert_eq!(role == Role::Tool, prop("User=hsworkspace"));
            assert_eq!(role == Role::Tool, prop("PrivateUsers=yes"));
            assert_eq!(
                role == Role::Advisor,
                args.iter().any(|s| s == "--assessment")
            );
        }
    }
}
