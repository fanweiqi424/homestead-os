//! Installed only in a disposable image. The host independently checks all three
//! redacted inventories against the same schema as the engineering test suite.
use super::{check, output, Checks, Result};
use serde_json::Value;
use std::{fs, io::Read, path::Path};

fn shape(v: &Value) -> bool {
    match v {
        Value::Object(m) => {
            if let Some(s) = m.get("status") {
                if !matches!(
                    s.as_str(),
                    Some(
                        "ok" | "absent" | "unsupported" | "permission_denied" | "unknown" | "error"
                    )
                ) || !m.contains_key("data")
                    || !m.contains_key("source")
                    || (s == "ok" && m["data"].is_null())
                {
                    return false;
                }
            }
            m.iter().all(|(k, child)| {
                !matches!(
                    k.to_ascii_lowercase().as_str(),
                    "serial" | "serial number" | "uuid" | "wwn" | "mac" | "hostname" | "mountpoint"
                ) && shape(child)
            })
        }
        Value::Array(a) => a.iter().all(shape),
        _ => true,
    }
}

fn inventory(program: &str, args: &[&str]) -> Result<Value> {
    let text = output(program, args)?;
    let value: Value = serde_json::from_str(&text).map_err(|_| "inventory_json")?;
    if !shape(&value) || value["schema_version"] != "1.1" {
        return Err("inventory_shape");
    }
    println!("HOMESTEAD_INVENTORY {}", text.trim());
    Ok(value)
}

fn tools(inventory: &Value, kind: &str) -> bool {
    [
        "lscpu",
        "lsblk",
        "findmnt",
        "lspci",
        "numactl",
        "lstopo-no-graphics",
        "ip",
    ]
    .iter()
    .all(|&tool| {
        let entry = &inventory["tools"][tool];
        entry["status"] == "ok" && entry["data"]["probe"] == kind
    })
}

pub(super) fn run(checks: &mut Checks, cmdline: &str) -> Result<()> {
    let flag = |s| cmdline.split_whitespace().any(|x| x == s);
    check(checks, "test_profile", flag("homestead.test=1"))?;
    check(
        checks,
        "offline_profile",
        flag("homestead.profile=offline-vm"),
    )?;
    check(
        checks,
        "multi_user",
        output("systemctl", &["is-active", "multi-user.target"])?.trim() == "active",
    )?;
    check(
        checks,
        "cgroup_v2",
        Path::new("/sys/fs/cgroup/cgroup.controllers").is_file(),
    )?;
    let bpf = fs::read_to_string("/proc/sys/kernel/unprivileged_bpf_disabled")
        .map_err(|_| "bpf_policy")?;
    check(
        checks,
        "unprivileged_bpf_disabled",
        matches!(bpf.trim(), "1" | "2"),
    )?;
    let absent = |names: &[&str]| {
        names.iter().all(|p| {
            fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        })
    };
    check(
        checks,
        "core_no_python",
        absent(&[
            "/usr/bin/python",
            "/usr/bin/python3",
            "/usr/bin/pip",
            "/usr/bin/pip3",
        ]) && ["/usr/bin", "/usr/lib"].iter().all(|dir| {
            fs::read_dir(dir).is_ok_and(|mut entries| {
                entries.all(|e| {
                    e.is_ok_and(|e| {
                        let name = e.file_name();
                        let s = name.to_string_lossy();
                        !s.starts_with("python") && !s.starts_with("libpython")
                    })
                })
            })
        }),
    )?;
    check(
        checks,
        "core_no_engineering",
        absent(&[
            "/usr/bin/postgres",
            "/usr/bin/psql",
            "/usr/lib/systemd/system/postgresql.service",
            "/usr/bin/make",
            "/usr/bin/gcc",
            "/usr/bin/cmake",
            "/usr/bin/rustc",
            "/usr/bin/cargo",
            "/usr/bin/ninja",
        ]),
    )?;
    let binary = "/usr/bin/homestead-hardware";
    let mut elf = [0; 4];
    check(
        checks,
        "hardware_native_elf",
        fs::File::open(binary)
            .and_then(|mut f| f.read_exact(&mut elf))
            .is_ok()
            && &elf == b"\x7fELF",
    )?;
    check(
        checks,
        "hardware_no_legacy_python",
        absent(&[
            "/usr/lib/homestead/hardware.py",
            "/usr/lib/homestead/__pycache__",
        ]),
    )?;
    let root = inventory(binary, &["--compact"]).map_err(|_| "hardware_root_exit")?;
    check(checks, "hardware_root_exit", true)?;
    check(
        checks,
        "hardware_schema",
        shape(&root) && root["schema_version"] == "1.1",
    )?;
    check(
        checks,
        "hardware_cpu_count",
        root["cpu"]["data"]["logical_cpus"] == 4,
    )?;
    let memory = root["memory"]["data"]["usable_bytes"]
        .as_u64()
        .ok_or("memory")?;
    check(
        checks,
        "hardware_memory_capacity",
        (3 * (1u64 << 30) + 1..=4 * (1u64 << 30)).contains(&memory),
    )?;
    let pci = root["pci"]["data"].as_array().ok_or("pci")?;
    check(
        checks,
        "hardware_pci",
        root["pci"]["status"] == "ok" && !pci.is_empty(),
    )?;
    let disk = 4u64 << 30;
    check(
        checks,
        "hardware_storage",
        root["storage"]["data"].as_array().is_some_and(|rows| {
            rows.iter().any(|row| {
                row["name"] == "vda"
                    && row["size_bytes"]["status"] == "ok"
                    && row["size_bytes"]["data"] == disk
            })
        }),
    )?;
    check(
        checks,
        "hardware_offline_network",
        !pci.iter().any(|row| {
            row["class"]["data"]
                .as_str()
                .is_some_and(|s| s.starts_with("0x02"))
        }) && root["network"]["data"]
            .as_array()
            .is_some_and(|rows| rows.iter().all(|row| row["driver"]["status"] == "absent")),
    )?;
    check(
        checks,
        "hardware_virtual_machine",
        root["virtualization"]["status"] == "ok",
    )?;
    check(
        checks,
        "hardware_tool_availability",
        tools(&root, "availability_only"),
    )?;
    let detail = inventory(binary, &["--compact", "--diagnostics"])?;
    check(
        checks,
        "hardware_diagnostics",
        tools(&detail, "read_only_query"),
    )?;
    check(
        checks,
        "hardware_storage_metadata",
        detail["storage"]["data"].as_array().is_some_and(|rows| {
            rows.iter().any(|row| {
                row["name"] == "vda"
                    && row["type"] == "disk"
                    && row["fstype"] == "ext4"
                    && row["size"] == disk
                    && row["ro"] == false
            })
        }),
    )?;
    check(
        checks,
        "hardware_vm_diagnostic",
        detail["virtualization"]["source"] == "systemd-detect-virt --vm"
            && matches!(
                detail["virtualization"]["data"].as_str(),
                Some("qemu" | "kvm")
            ),
    )?;
    let user = inventory(
        "su",
        &[
            "-s",
            "/bin/sh",
            "nobody",
            "-c",
            "/usr/bin/homestead-hardware --compact",
        ],
    )
    .map_err(|_| "hardware_unprivileged_exit")?;
    check(checks, "hardware_unprivileged_exit", true)?;
    check(
        checks,
        "hardware_unprivileged_shape",
        shape(&user) && user["schema_version"] == "1.1",
    )?;
    check(
        checks,
        "hardware_unprivileged_cpu",
        user["cpu"]["data"]["logical_cpus"] == 4,
    )?;
    check(
        checks,
        "hardware_unprivileged_memory",
        user["memory"]["data"]["usable_bytes"] == memory,
    )?;
    healthy(checks)
}

pub(super) fn healthy(checks: &mut Checks) -> Result<()> {
    check(
        checks,
        "zero_failed_services",
        output("systemctl", &["--failed", "--no-legend", "--plain"])?
            .trim()
            .is_empty(),
    )
}
