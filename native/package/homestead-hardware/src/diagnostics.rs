//! Explicit read-only command probes. No PATH lookup, shell or raw output in JSON.
use super::*;
use std::{
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn run(path: &str, args: &[&str]) -> io::Result<(bool, String)> {
    let (mut reader, writer) = UnixStream::pair()?;
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut child = Command::new(path)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(OwnedFd::from(writer))
        .stderr(Stdio::null())
        .spawn()?;
    let result = (|| {
        let mut buf = [0; 8192];
        let mut out = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            reader.set_read_timeout(Some(remaining))?;
            let len = reader.read(&mut buf)?;
            if len == 0 {
                break;
            }
            if out.len() + len > LIMIT {
                return Err(io::ErrorKind::InvalidData.into());
            }
            out.extend_from_slice(&buf[..len]);
        }
        loop {
            if let Some(exit) = child.try_wait()? {
                return Ok((exit.success(), String::from_utf8_lossy(&out).into_owned()));
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn project_storage(storage: &mut J, output: &str) -> bool {
    let mut links = BTreeMap::<String, BTreeSet<String>>::new();
    let mut fields = BTreeMap::new();
    for line in output.lines() {
        let mut pairs = line.split_ascii_whitespace();
        let mut values = Vec::new();
        for key in ["KNAME", "PKNAME", "TYPE", "TRAN", "FSTYPE", "ROTA", "RO"] {
            let Some(value) = pairs
                .next()
                .and_then(|pair| pair.strip_prefix(key))
                .and_then(|p| p.strip_prefix("=\""))
                .and_then(|p| p.strip_suffix('"'))
            else {
                return false;
            };
            if !value.is_empty() && !safe_name(value) {
                return false;
            }
            values.push(value);
        }
        if pairs.next().is_some() || values[0].is_empty() {
            return false;
        }
        if !values[1].is_empty() {
            links
                .entry(values[1].into())
                .or_default()
                .insert(values[0].into());
        }
        fields.insert(values[0], values);
    }
    if fields.is_empty() {
        return false;
    }
    let J::Obj(section) = storage else {
        return false;
    };
    let Some(J::Arr(rows)) = section.get_mut("data") else {
        return false;
    };
    for row in rows.iter_mut() {
        let Some(values) = row.get("name").text().and_then(|name| fields.get(name)) else {
            continue;
        };
        if let J::Obj(m) = row {
            for (key, value) in ["type", "tran", "fstype"].iter().zip(&values[2..5]) {
                m.insert(
                    (*key).into(),
                    if value.is_empty() { J::Null } else { s(*value) },
                );
            }
            for (key, value) in ["rota", "ro"].iter().zip(&values[5..]) {
                m.insert(
                    (*key).into(),
                    match *value {
                        "1" => J::Bool(true),
                        "0" => J::Bool(false),
                        _ => J::Null,
                    },
                );
            }
        }
    }
    // The flat sysfs view is complete even for multi-parent devices. Include
    // direct child records for consumers that previously walked lsblk trees.
    let by_name: BTreeMap<_, _> = rows
        .iter()
        .filter_map(|r| Some((r.get("name").text()?.to_string(), r.clone())))
        .collect();
    for row in rows.iter_mut() {
        let Some(names) = row.get("name").text().and_then(|name| links.get(name)) else {
            continue;
        };
        if let J::Obj(m) = row {
            m.insert(
                "children".into(),
                arr(names
                    .iter()
                    .filter_map(|name| by_name.get(name).cloned())
                    .collect()),
            );
        }
    }
    section.insert("source".into(), s("/sys/class/block; lsblk"));
    true
}

pub(super) fn probe(tools: &mut J, storage: &mut J, virt: &mut J) {
    let J::Obj(tools) = tools else { return };
    for (name, record) in tools {
        let Some(path) = data(record).get("path").text() else {
            continue;
        };
        let args: &[&str] = match name.as_str() {
            "lscpu" => &["--json"],
            "lsblk" => &[
                "--pairs",
                "--bytes",
                "--output",
                "KNAME,PKNAME,TYPE,TRAN,FSTYPE,ROTA,RO",
            ],
            "findmnt" => &["--json", "--output", "FSTYPE"],
            "lspci" => &["-n"],
            "lsusb" => &[],
            "dmidecode" => &["--type", "16,17"],
            "numactl" => &["--hardware"],
            "lstopo-no-graphics" => &["--of", "console"],
            "sensors" => &["-j"],
            "ip" => &["-j", "link", "show"],
            "systemd-detect-virt" => &["--vm"],
            "smartctl" | "udevadm" => &["--version"],
            "nvme" => &["version"],
            "lshw" => &["-version"],
            _ => continue,
        };
        let kind = if matches!(name.as_str(), "smartctl" | "udevadm" | "nvme" | "lshw") {
            "version"
        } else {
            "read_only_query"
        };
        let meta = obj([("path", s(path)), ("probe", s(kind))]);
        let (state, reason) = match run(path, args) {
            Ok((true, out)) => match name.as_str() {
                "lsblk" if !project_storage(storage, &out) => ("unknown", Some("malformed_output")),
                "systemd-detect-virt" if safe_name(out.trim()) && out.trim() != "none" => {
                    *virt = ok(s(out.trim()), "systemd-detect-virt --vm");
                    ("ok", None)
                }
                "systemd-detect-virt" => ("unknown", Some("unrecognized")),
                _ => ("ok", None),
            },
            Ok((false, _))
                if name == "dmidecode"
                    && fs::File::open("/sys/firmware/dmi/tables/DMI")
                        .is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied) =>
            {
                ("permission_denied", None)
            }
            Ok((false, _)) => ("unknown", Some("nonzero_exit")),
            Err(e) => (
                io_state(&e),
                Some(match e.kind() {
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => "timeout",
                    io::ErrorKind::InvalidData => "output_limit",
                    _ => "probe_failed",
                }),
            ),
        };
        *record = obs(state, meta, "executable", reason);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_storage_projection() {
        let mut storage = ok(
            arr(vec![obj([("name", s("vda"))]), obj([("name", s("vda1"))])]),
            "sysfs",
        );
        let pairs="KNAME=\"vda\" PKNAME=\"\" TYPE=\"disk\" TRAN=\"virtio\" FSTYPE=\"\" ROTA=\"0\" RO=\"0\"\nKNAME=\"vda1\" PKNAME=\"vda\" TYPE=\"part\" TRAN=\"\" FSTYPE=\"ext4\" ROTA=\"0\" RO=\"0\"";
        assert!(project_storage(&mut storage, pairs));
        let disk = &data(&storage).list()[0];
        assert_eq!(disk.get("tran").text(), Some("virtio"));
        assert_eq!(
            disk.get("children").list()[0].get("fstype").text(),
            Some("ext4")
        );
        assert!(!project_storage(
            &mut storage,
            &format!("{pairs} SERIAL=\"forbidden\"")
        ));
        assert!(!project_storage(
            &mut storage,
            &pairs.replace("ext4", "../../bad")
        ));
    }
}
