// Injected into a disposable offline guest. The numerical code runs only
// inside a separate, resource-limited, unprivileged transient unit.
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::PermissionsExt,
    process::Command,
};

const PROBE: &[u8] = &[/*probe*/];
const PATH: &str = "/run/homestead-dot-compare";

fn measure() -> std::io::Result<()> {
    let cmdline = fs::read_to_string("/proc/cmdline")?;
    if !["homestead.test=1", "homestead.profile=offline-vm"]
        .iter()
        .all(|flag| cmdline.split_ascii_whitespace().any(|s| s == *flag))
    {
        return Ok(());
    }
    let mut file = OpenOptions::new().create_new(true).write(true).open(PATH)?;
    file.write_all(PROBE)?;
    file.set_permissions(fs::Permissions::from_mode(0o555))?;
    drop(file);
    let run = Command::new("systemd-run")
        .args(["--wait", "--quiet", "--pipe", "--collect"])
        .args([
            "DynamicUser=yes",
            "NoNewPrivileges=yes",
            "PrivateNetwork=yes",
            "PrivateDevices=yes",
            "PrivateTmp=yes",
            "ProtectSystem=strict",
            "ProtectHome=yes",
            "CapabilityBoundingSet=",
            "InaccessiblePaths=-/srv -/var/lib/homestead -/var/lib/homestead-security -/etc/homestead",
            "SystemCallFilter=@system-service",
            "SystemCallFilter=~@network-io",
            "SystemCallErrorNumber=EPERM",
            "MemoryMax=64M",
            "TasksMax=4",
            "RuntimeMaxSec=30",
        ].map(|p| format!("--property={p}")))
        .arg(PATH)
        .status()?;
    if run.success() {
        println!("DOT_OK");
    } else {
        println!("DOT_FAILED {}", run.code().unwrap_or(-1));
    }
    Ok(())
}

fn main() {
    if measure().is_err() {
        println!("DOT_FAILED -1");
    }
    let _ = Command::new("systemctl").arg("poweroff").status();
}
