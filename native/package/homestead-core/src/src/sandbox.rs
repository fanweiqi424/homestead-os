//! The privileged controller sends data, never executable paths or shell
//! fragments from an adapter. Unit lifetime is also bound to the broker.
use crate::{fail, private, Result};
use std::{
    fs,
    io::Write,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Local,
    Api { custom_ca: bool },
    Tool,
    Advisor,
}

fn command(unit: &str, task: Option<&str>, role: Role) -> Command {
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
        .arg(format!("--unit={unit}"));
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
        "RuntimeMaxSec=90",
        "TimeoutStopSec=1",
        "KillMode=control-group",
        "KillSignal=SIGKILL",
        "SendSIGKILL=yes",
        "LimitCORE=0",
        "LimitNOFILE=128",
        "TasksMax=32",
        "CPUQuota=200%",
    ] {
        property(v);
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
    } else {
        property("PrivateNetwork=yes");
        property("SystemCallFilter=~@network-io");
    }
    if role == Role::Tool {
        property("User=hsworkspace");
        property("PrivateUsers=yes");
        property("InaccessiblePaths=-/run/homestead-covenant -/var/lib/homestead-security -/mnt -/media -/srv/homestead/human -/srv/homestead/.control");
        property("ReadWritePaths=/srv/homestead/.pilot /srv/homestead/exchange");
        property("MemoryMax=128M");
        cmd.arg("/usr/libexec/homestead-tool");
    } else {
        property("MemoryMax=1G");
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
    cmd
}

fn terminate(child: &mut Child, unit: &str) -> Result<()> {
    // The kernel handles concurrent forks. Stop the unit as well in case it
    // was still queued or the cgroup was already removed.
    let group = format!("/sys/fs/cgroup/system.slice/{unit}");
    let _ = fs::write(format!("{group}/cgroup.kill"), b"1");
    let _ = Command::new("/usr/bin/systemctl")
        .env_clear()
        .args(["stop", unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
    match fs::read_to_string(format!("{group}/cgroup.events")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(text) if text.lines().any(|line| line == "populated 0") => Ok(()),
        _ => fail("worker_cleanup"),
    }
}

pub fn run(
    task: Option<&str>,
    role: Role,
    input: Vec<u8>,
    mut guard: impl FnMut() -> Result<()>,
) -> Result<Vec<u8>> {
    if input.len() > 262144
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
            _ => "model",
        },
        &private::random()?[..24]
    );
    let mut cmd = command(&unit, task, role);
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
            if start.elapsed() > Duration::from_secs(95) {
                return fail("worker_timeout");
            }
            if response.is_none() {
                match rx.recv_timeout(Duration::from_millis(20)) {
                    Ok(Some(value)) => response = Some(value),
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                    _ => return fail("worker_output"),
                }
            } else {
                thread::sleep(Duration::from_millis(20));
            }
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return fail(match status.code() {
                        Some(203) => "worker_exec",
                        Some(217) => "worker_user",
                        Some(226) => "worker_namespace",
                        Some(228) => "worker_seccomp",
                        Some(243) => "worker_credential",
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolation_is_not_selected_by_a_model() {
        for role in [
            Role::Tool,
            Role::Local,
            Role::Advisor,
            Role::Api { custom_ca: false },
            Role::Api { custom_ca: true },
        ] {
            let cmd = command("test.service", Some(&"1".repeat(64)), role);
            let args: Vec<_> = cmd
                .get_args()
                .map(|v| v.to_string_lossy().into_owned())
                .collect();
            let prop = |v: &str| args.contains(&format!("--property={v}"));
            for required in [
                "NoNewPrivileges=yes",
                "CapabilityBoundingSet=",
                "KillMode=control-group",
                "ProtectSystem=strict",
                "TasksMax=32",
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
