use crate::{
    catalogue::{Hardware, Names},
    fail, Result,
};
use serde_json::Value;
use std::{fs, path::Path, process::Command};

impl Hardware {
    pub fn detect(root: &Path) -> Result<Self> {
        #[cfg(feature = "fixture")]
        if root != Path::new("/") {
            let fixture = fs::read(root.join("hardware.json"))?;
            return Self::parse(&fixture, "6.12.27-homestead".into());
        }
        let output = Command::new(root.join("usr/bin/homestead-hardware"))
            .args(["--compact", "--no-tools"])
            .env_clear()
            .output()?;
        if !output.status.success() {
            return fail("hardware_unavailable");
        }
        let kernel = fs::read_to_string(root.join("proc/sys/kernel/osrelease"))?;
        Self::parse(&output.stdout, kernel.trim().into())
    }
    fn parse(bytes: &[u8], kernel: String) -> Result<Self> {
        let inv: Value = serde_json::from_slice(bytes).map_err(|_| "bad_inventory")?;
        if inv["schema_version"] != "1.1" || inv["collector"] != "homestead-hardware" {
            return fail("bad_inventory");
        }
        let mut hw = Hardware {
            kernel,
            ..Hardware::default()
        };
        let cpu = &inv["cpu"];
        if cpu["status"] == "ok" && cpu["data"]["flags_status"] == "ok" {
            let flags = cpu["data"]["flags_common"].as_array().ok_or("bad_flags")?;
            hw.flags = flags
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect::<Names>();
        }
        if inv["pci"]["status"] == "ok" {
            for device in inv["pci"]["data"].as_array().ok_or("bad_pci")? {
                let id = |key: &str| -> Option<String> {
                    let rec = &device[key];
                    if rec["status"] != "ok" {
                        return None;
                    }
                    let v = rec["data"].as_str()?.strip_prefix("0x")?;
                    (v.len() == 4 && v.bytes().all(|c| c.is_ascii_hexdigit()))
                        .then(|| v.to_ascii_lowercase())
                };
                if let (Some(v), Some(d)) = (id("vendor"), id("device")) {
                    hw.pci.insert(format!("{v}:{d}"));
                }
            }
        }
        Ok(hw)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_inventory_cannot_grant_a_capability() {
        let raw=br#"{"schema_version":"1.1","collector":"homestead-hardware","cpu":{"status":"ok","data":{"flags_status":"unknown","flags_common":["avx"]}},"pci":{"status":"ok","data":[{"vendor":{"status":"unknown","data":"0x8086"},"device":{"status":"ok","data":"0x1234"}}]}}"#;
        let hw = Hardware::parse(raw, "kernel".into()).unwrap();
        assert!(hw.flags.is_empty() && hw.pci.is_empty());
    }
}
