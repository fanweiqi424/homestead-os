// Injected in disposable images only. Run on an otherwise idle offline guest.
use std::{
    fs,
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};

fn read(path: &str) -> String {
    fs::read_to_string(path).unwrap()
}

fn num(v: &str) -> u64 {
    v.trim().parse().unwrap()
}

fn cpu() -> (u64, u64) {
    let stat = read("/proc/stat");
    let v: Vec<_> = stat
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(num)
        .collect();
    (v.iter().sum(), v[3] + v[4])
}

fn query(cmd: &str, args: &[&str]) -> String {
    let result = Command::new(cmd).args(args).output().unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout).unwrap()
}

fn measure() {
    assert!(read("/proc/cmdline")
        .split_whitespace()
        .any(|a| a == "homestead.test=1"));
    let boot = num(&query(
        "systemctl",
        &[
            "show",
            "multi-user.target",
            "-p",
            "ActiveEnterTimestampMonotonic",
            "--value",
        ],
    ));
    assert!(boot > 0);
    assert!(query("systemctl", &["--failed", "--no-legend", "--plain"])
        .trim()
        .is_empty());
    let (total, idle) = cpu();
    sleep(Duration::from_secs(5));
    let (t2, i2) = cpu();
    let total_ticks = t2 - total;
    let busy_ticks = total_ticks - (i2 - idle);
    let busy = 100. * busy_ticks as f64 / total_ticks as f64;
    let memory = read("/proc/meminfo");
    let kb = |key| {
        num(memory
            .lines()
            .find(|l| l.starts_with(key))
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap())
    };
    let used = kb("MemTotal:") - kb("MemAvailable:");
    let disk = query("df", &["-kP", "/"]);
    let disk_kib = num(disk
        .lines()
        .nth(1)
        .unwrap()
        .split_whitespace()
        .nth(2)
        .unwrap());
    let bin = "/usr/bin/homestead-hardware";
    let python = "/usr/lib/homestead/hardware.py";
    let is_native = fs::read(bin).unwrap().starts_with(b"\x7fELF");
    let bytes = fs::metadata(bin).unwrap().len()
        + if is_native {
            0
        } else {
            fs::metadata(python).unwrap().len()
        };
    let mut samples = vec![];
    let mut modes = vec![vec!["--compact"], vec!["--compact", "--no-tools"]];
    if is_native {
        modes.push(vec!["--compact", "--diagnostics"]);
    }
    for mode in modes {
        let mut us = vec![];
        for i in 0..12 {
            let start = Instant::now();
            let output = query(bin, &mode);
            let elapsed = start.elapsed().as_micros();
            assert!(output.contains("\"logical_cpus\"") && output.contains("\"vda\""));
            if i > 0 {
                us.push(elapsed);
            }
        }
        samples.push(us);
    }
    let mut extra = format!(",\"sample_ticks\":{total_ticks},\"busy_ticks\":{busy_ticks}");
    if let Ok(core) = fs::metadata("/usr/bin/homestead-core") {
        let pid = query(
            "systemctl",
            &["show", "homestead-core.service", "-p", "MainPID", "--value"],
        );
        assert_eq!(pid.trim(), "0");
        let units = query(
            "systemctl",
            &[
                "--no-legend",
                "--plain",
                "--type=service",
                "--state=running",
                "list-units",
            ],
        );
        let names: Vec<_> = units
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .collect();
        assert!(!names.iter().any(|s| s.starts_with("homestead-managed@")));
        // Measure the same six installed commands and verified read on both
        // sides of Phase 5. Exclude every injected QA executable.
        let homestead_bytes: u64 = [
            "bin/homestead-core",
            "bin/homestead-hardware",
            "bin/homestead-broker",
            "bin/homestead-security",
            "libexec/homestead-tool",
            "libexec/homestead-pilot",
        ]
        .iter()
        .map(|name| fs::metadata(format!("/usr/{name}")).unwrap().len())
        .sum();
        let mut reads = Vec::new();
        for i in 0..12 {
            let start = Instant::now();
            let output = query("/usr/bin/homestead-core", &["capabilities"]);
            let elapsed = start.elapsed().as_micros();
            assert!(output.contains("\"ok\":true") && output.contains("\"storage.virtio\""));
            if i != 0 {
                reads.push(elapsed);
            }
        }
        extra.push_str(&format!(
            ",\"capabilities_us\":{reads:?},\"homestead_bytes\":{homestead_bytes}"
        ));
        extra.push_str(&format!(
            ",\"manager_bytes\":{},\"core_main_pid\":0,\"running_services\":{}",
            core.len(),
            names.len()
        ));
        for (property, key) in [
            ("CPUUsageNSec", "first_boot_cpu_ns"),
            ("MemoryPeak", "first_boot_peak_bytes"),
        ] {
            let field = query(
                "systemctl",
                &["show", "homestead-core.service", "-p", property, "--value"],
            );
            if let Ok(value) = field.trim().parse::<u64>() {
                if value > 0 && value != u64::MAX {
                    extra.push_str(&format!(",\"{key}\":{value}"));
                }
            }
        }
    }
    println!("HOMESTEAD_BENCH {{\"native\":{},\"collector_bytes\":{},\"multi_user_us\":{},\"idle_used_kib\":{},\"idle_busy_pct\":{:.4},\"root_used_kib\":{},\"default_us\":{:?},\"no_tools_us\":{:?},\"diagnostics_us\":{:?}{}}}",
             is_native, bytes, boot, used, busy, disk_kib, samples[0], samples[1], samples.last().filter(|_| is_native).unwrap_or(&samples[0]), extra);
}

fn main() {
    let result = std::panic::catch_unwind(measure);
    if result.is_err() {
        println!("HOMESTEAD_BENCH failed");
    }
    let _ = Command::new("systemctl").arg("poweroff").status();
}
