//! Native, read-only hardware collector. No crates beyond std.
mod diagnostics;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process,
};
const LIMIT: usize = 1024 * 1024;
#[derive(Clone, Debug)]
enum J {
    Null,
    Bool(bool),
    Num(i64),
    Str(String),
    Arr(Vec<J>),
    Obj(BTreeMap<String, J>),
}
fn s(v: impl Into<String>) -> J {
    J::Str(v.into())
}
fn n(v: i64) -> J {
    J::Num(v)
}
fn arr(v: Vec<J>) -> J {
    J::Arr(v)
}
fn obj<const N: usize>(v: [(&str, J); N]) -> J {
    J::Obj(v.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
fn strings(v: impl IntoIterator<Item = String>) -> J {
    arr(v.into_iter().map(s).collect())
}
impl J {
    fn get(&self, k: &str) -> &J {
        match self {
            J::Obj(m) => m.get(k).unwrap_or(&J::Null),
            _ => &J::Null,
        }
    }
    fn text(&self) -> Option<&str> {
        if let J::Str(v) = self {
            Some(v)
        } else {
            None
        }
    }
    fn int(&self) -> Option<i64> {
        if let J::Num(v) = self {
            Some(*v)
        } else {
            None
        }
    }
    fn list(&self) -> &[J] {
        if let J::Arr(v) = self {
            v
        } else {
            &[]
        }
    }
    fn json(&self, out: &mut String, pretty: bool, depth: usize) {
        use std::fmt::Write;
        fn quote(out: &mut String, v: &str) {
            use std::fmt::Write;
            out.push('"');
            for c in v.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c < ' ' => {
                        let _ = write!(out, "\\u{:04x}", c as u32);
                    }
                    c => out.push(c),
                }
            }
            out.push('"');
        }
        fn indent(out: &mut String, pretty: bool, depth: usize) {
            if pretty {
                out.push('\n');
                for _ in 0..depth {
                    out.push_str("  ");
                }
            }
        }
        match self {
            J::Null => out.push_str("null"),
            J::Bool(v) => out.push_str(if *v { "true" } else { "false" }),
            J::Num(v) => {
                let _ = write!(out, "{}", v);
            }
            J::Str(v) => quote(out, v),
            J::Arr(v) => {
                out.push('[');
                for (i, x) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(',')
                    }
                    indent(out, pretty, depth + 1);
                    x.json(out, pretty, depth + 1)
                }
                if !v.is_empty() {
                    indent(out, pretty, depth)
                }
                out.push(']')
            }
            J::Obj(v) => {
                out.push('{');
                for (i, (k, x)) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(',')
                    }
                    indent(out, pretty, depth + 1);
                    quote(out, k);
                    out.push(':');
                    if pretty {
                        out.push(' ')
                    }
                    x.json(out, pretty, depth + 1)
                }
                if !v.is_empty() {
                    indent(out, pretty, depth)
                }
                out.push('}')
            }
        }
    }
}
fn obs(status: &str, data: J, source: &str, reason: Option<&str>) -> J {
    let mut v = BTreeMap::from([
        ("status".into(), s(status)),
        ("data".into(), data),
        ("source".into(), s(source)),
    ]);
    if let Some(r) = reason {
        v.insert("reason".into(), s(r));
    }
    J::Obj(v)
}
fn ok(data: J, src: &str) -> J {
    obs("ok", data, src, None)
}
fn unknown(src: &str, reason: &str) -> J {
    obs("unknown", J::Null, src, Some(reason))
}
fn status(j: &J) -> &str {
    j.get("status").text().unwrap_or("unknown")
}
fn data(j: &J) -> &J {
    j.get("data")
}
fn io_state(e: &io::Error) -> &'static str {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "permission_denied",
        io::ErrorKind::NotFound => "absent",
        io::ErrorKind::Unsupported => "unsupported",
        _ => match e.raw_os_error() {
            Some(19) => "absent",
            Some(38) | Some(95) => "unsupported",
            _ => "error",
        },
    }
}
fn digits(v: &str) -> bool {
    !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit())
}
fn prefnum(v: &str, p: &str) -> bool {
    v.strip_prefix(p).map(digits).unwrap_or(false)
}
fn safe_name(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 255
        && v.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-+".contains(&c))
        && v != "."
        && v != ".."
}
fn mem_bytes(v: &str) -> Option<i64> {
    for line in v.lines() {
        if let Some((_, tail)) = line.split_once("MemTotal:") {
            let mut w = tail.split_whitespace();
            let k = w.next()?.parse::<i64>().ok()?;
            if k >= 0 && w.next() == Some("kB") {
                return k.checked_mul(1024);
            }
        }
    }
    None
}
#[repr(C)]
#[derive(Copy, Clone)]
struct Dimm {
    size_mib: u32,
    kind: u32,
    speed: u32,
    configured_speed: u32,
    total_width: u32,
    data_width: u32,
}
extern "C" {
    fn hs_smbios(
        buf: *const u8,
        len: usize,
        out: *mut Dimm,
        cap: usize,
        count: *mut usize,
        ecc_mask: *mut u32,
    ) -> i32;
}
fn dimm_type(t: u32) -> &'static str {
    match t {
        0x12 => "DDR",
        0x13 => "DDR2",
        0x18 => "DDR3",
        0x1a => "DDR4",
        0x1b => "LPDDR",
        0x1c => "LPDDR2",
        0x1d => "LPDDR3",
        0x1e => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        0x24 => "HBM3",
        _ => "Unknown",
    }
}
fn unit(v: u32, u: &str) -> J {
    if v == u32::MAX {
        s("Unknown")
    } else {
        s(format!("{} {}", v, u))
    }
}
struct Inventory {
    root: PathBuf,
    tools: bool,
    diagnostics: bool,
}
impl Inventory {
    fn path(&self, p: &str) -> PathBuf {
        self.root.join(p.trim_start_matches('/'))
    }
    fn checked(&self, p: &str) -> io::Result<PathBuf> {
        let path = self.path(p);
        if self.root != Path::new("/") {
            let actual = path.canonicalize()?;
            if !actual.starts_with(&self.root) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "outside fixture",
                ));
            }
            return Ok(actual);
        }
        Ok(path)
    }
    fn bytes(&self, p: &str) -> Result<Vec<u8>, J> {
        let res = (|| -> io::Result<Vec<u8>> {
            let path = self.checked(p)?;
            let meta = fs::metadata(&path)?;
            if !meta.is_file() {
                return Err(io::Error::new(io::ErrorKind::Unsupported, "not regular"));
            }
            let mut v = Vec::new();
            fs::File::open(path)?
                .take((LIMIT + 1) as u64)
                .read_to_end(&mut v)?;
            Ok(v)
        })();
        match res {
            Ok(v) if v.len() <= LIMIT => Ok(v),
            Ok(_) => Err(obs("error", J::Null, p, Some("output_limit"))),
            Err(e) => Err(obs(io_state(&e), J::Null, p, None)),
        }
    }
    fn read(&self, p: &str) -> J {
        match self.bytes(p) {
            Ok(v) => match String::from_utf8(v) {
                Ok(v) => ok(s(v.trim()), p),
                Err(_) => unknown(p, "malformed"),
            },
            Err(e) => e,
        }
    }
    fn number(&self, p: &str) -> J {
        let r = self.read(p);
        if status(&r) != "ok" {
            return r;
        }
        match data(&r).text().and_then(|v| v.parse::<i64>().ok()) {
            Some(v) => ok(n(v), p),
            None => unknown(p, "malformed"),
        }
    }
    fn entries(&self, p: &str, filter: impl Fn(&str) -> bool) -> J {
        let res = (|| -> io::Result<BTreeSet<String>> {
            let mut set = BTreeSet::new();
            for x in fs::read_dir(self.checked(p)?)? {
                let x = x?;
                if let Some(v) = x.file_name().to_str() {
                    if safe_name(v) && filter(v) {
                        set.insert(v.to_owned());
                        if set.len() > 65536 {
                            return Err(io::Error::new(io::ErrorKind::InvalidData, "entry limit"));
                        }
                    }
                }
            }
            Ok(set)
        })();
        match res {
            Ok(v) => obs(
                if v.is_empty() { "absent" } else { "ok" },
                strings(v),
                p,
                None,
            ),
            Err(e) => obs(io_state(&e), J::Null, p, None),
        }
    }
    fn link(&self, p: &str) -> J {
        let path = self.path(p);
        if self.root != Path::new("/") {
            if let Some(parent) = path.parent() {
                match parent.canonicalize() {
                    Ok(x) if x.starts_with(&self.root) => {}
                    Ok(_) => return obs("permission_denied", J::Null, p, Some("outside_fixture")),
                    Err(e) => return obs(io_state(&e), J::Null, p, None),
                }
            }
        }
        match fs::read_link(path) {
            Ok(v) => match v
                .file_name()
                .and_then(|x| x.to_str())
                .filter(|x| safe_name(x))
            {
                Some(v) => ok(s(v), p),
                None => unknown(p, "malformed"),
            },
            Err(e) => obs(io_state(&e), J::Null, p, None),
        }
    }
    fn cpu(&self) -> J {
        let src = "/proc/cpuinfo";
        let raw = self.read(src);
        if status(&raw) != "ok" {
            return raw;
        }
        let mut cpus = Vec::new();
        let mut current = BTreeMap::new();
        for line in data(&raw)
            .text()
            .unwrap_or("")
            .lines()
            .chain(std::iter::once(""))
        {
            if line.trim().is_empty() {
                if current.contains_key("processor") {
                    cpus.push(std::mem::take(&mut current));
                } else {
                    current.clear()
                }
            } else if let Some((k, v)) = line.split_once(':') {
                current.insert(k.trim(), v.trim());
            }
        }
        if cpus.is_empty() {
            return unknown(src, "malformed");
        }
        let mut common: Option<BTreeSet<String>> = None;
        let mut any = BTreeSet::new();
        let mut flags_ok = true;
        let mut top = Vec::new();
        let mut sockets = BTreeSet::new();
        let mut cores = BTreeSet::new();
        let mut models = BTreeSet::new();
        let mut ids = BTreeSet::new();
        let mut complete = true;
        let mut vendors = BTreeSet::new();
        for c in &cpus {
            let flags: BTreeSet<String> = c
                .get("flags")
                .or_else(|| c.get("Features"))
                .unwrap_or(&"")
                .split_whitespace()
                .filter(|x| safe_name(x))
                .map(str::to_owned)
                .collect();
            flags_ok &= !flags.is_empty();
            any.extend(flags.iter().cloned());
            common = Some(match common {
                Some(old) => old.intersection(&flags).cloned().collect(),
                None => flags,
            });
            models.insert(
                c.get("model name")
                    .or_else(|| c.get("Processor"))
                    .unwrap_or(&"unknown")
                    .to_string(),
            );
            if let Some(v) = c.get("vendor_id") {
                vendors.insert(v.to_string());
            }
            let id = match c["processor"].parse::<i64>() {
                Ok(x) if x >= 0 && ids.insert(x) => x,
                _ => {
                    complete = false;
                    continue;
                }
            };
            let base = format!("/sys/devices/system/cpu/cpu{}/topology", id);
            let socket = self.number(&format!("{}/physical_package_id", base));
            let core = self.number(&format!("{}/core_id", base));
            match (data(&socket).int(), data(&core).int()) {
                (Some(a), Some(b)) if a >= 0 && b >= 0 => {
                    sockets.insert(a);
                    cores.insert((a, b));
                }
                _ => complete = false,
            };
            top.push(obj([
                ("logical_cpu", n(id)),
                ("socket", socket),
                ("core", core),
                (
                    "thread_siblings",
                    self.read(&format!("{}/thread_siblings_list", base)),
                ),
            ]));
        }
        let mut isa = BTreeMap::new();
        if self.root == Path::new("/") {
            isa.insert("Architecture".into(), s(env::consts::ARCH));
            isa.insert(
                "Byte Order".into(),
                s(if cfg!(target_endian = "little") {
                    "Little Endian"
                } else {
                    "Big Endian"
                }),
            );
        }
        if vendors.len() == 1 {
            isa.insert("Vendor ID".into(), s(vendors.into_iter().next().unwrap()));
        }
        let isa = if isa.is_empty() {
            unknown("native CPU interfaces", "not_observed")
        } else {
            ok(J::Obj(isa), "native CPU interfaces")
        };
        ok(
            obj([
                ("logical_cpus", n(cpus.len() as i64)),
                ("online", self.read("/sys/devices/system/cpu/online")),
                (
                    "socket_count",
                    if complete {
                        n(sockets.len() as i64)
                    } else {
                        J::Null
                    },
                ),
                (
                    "core_count",
                    if complete {
                        n(cores.len() as i64)
                    } else {
                        J::Null
                    },
                ),
                ("topology", arr(top)),
                ("models", strings(models)),
                ("flags_status", s(if flags_ok { "ok" } else { "unknown" })),
                ("flags_common", strings(common.unwrap_or_default())),
                ("flags_any", strings(any)),
                ("isa", isa),
            ]),
            "/proc/cpuinfo; /sys/devices/system/cpu",
        )
    }
    fn numa(&self) -> J {
        let src = "/sys/devices/system/node";
        let nodes = self.entries(src, |x| prefnum(x, "node"));
        if status(&nodes) != "ok" {
            return nodes;
        }
        let mut rows = Vec::new();
        for node in data(&nodes).list() {
            let name = node.text().unwrap();
            let id = match name[4..].parse::<i64>() {
                Ok(v) => v,
                Err(_) => continue,
            };
            let base = format!("{}/{}", src, name);
            let p = format!("{}/meminfo", base);
            let m = self.read(&p);
            let bytes = if status(&m) != "ok" {
                m
            } else {
                match mem_bytes(data(&m).text().unwrap_or("")) {
                    Some(v) => ok(n(v), &p),
                    None => unknown(&p, "malformed"),
                }
            };
            rows.push(obj([
                ("node", n(id)),
                ("cpus", self.read(&format!("{}/cpulist", base))),
                ("distance", self.read(&format!("{}/distance", base))),
                ("memory_bytes", bytes),
            ]));
        }
        if rows.is_empty() {
            unknown(src, "malformed")
        } else {
            ok(arr(rows), src)
        }
    }
    fn memory(&self) -> J {
        let src = "/proc/meminfo";
        let m = self.read(src);
        if status(&m) != "ok" {
            return m;
        }
        let cap = match mem_bytes(data(&m).text().unwrap_or("")) {
            Some(v) => v,
            None => return unknown(src, "malformed"),
        };
        let p = "/sys/firmware/dmi/tables/DMI";
        let (ecc, dimms) = match self.bytes(p) {
            Err(e) => {
                let st = if status(&e) == "permission_denied" {
                    "permission_denied"
                } else {
                    "unknown"
                };
                (
                    obs(st, J::Null, "SMBIOS type 16", Some("not_observed")),
                    obs(st, J::Null, "SMBIOS type 17", Some("not_observed")),
                )
            }
            Ok(v) => {
                let mut out = vec![
                    Dimm {
                        size_mib: 0,
                        kind: 0,
                        speed: 0,
                        configured_speed: 0,
                        total_width: 0,
                        data_width: 0
                    };
                    1024
                ];
                let (mut count, mut mask) = (0usize, 0u32);
                let rc = unsafe {
                    hs_smbios(
                        v.as_ptr(),
                        v.len(),
                        out.as_mut_ptr(),
                        out.len(),
                        &mut count,
                        &mut mask,
                    )
                };
                if rc != 0 || count > out.len() {
                    (
                        unknown("SMBIOS type 16", "malformed_or_limit"),
                        unknown("SMBIOS type 17", "malformed_or_limit"),
                    )
                } else {
                    let labels = [
                        "",
                        "Other",
                        "Unknown",
                        "None",
                        "Parity",
                        "Single-bit ECC",
                        "Multi-bit ECC",
                        "CRC",
                    ];
                    let vals: BTreeSet<String> = (1..8)
                        .filter(|i| mask & (1 << i) != 0)
                        .map(|i| labels[i].to_owned())
                        .collect();
                    let ecc = if vals.is_empty() {
                        unknown("SMBIOS type 16", "not_reported")
                    } else {
                        obs(
                            if mask & 6 != 0 { "unknown" } else { "ok" },
                            strings(vals),
                            "SMBIOS type 16",
                            None,
                        )
                    };
                    let ds: Vec<J> = out[..count]
                        .iter()
                        .map(|d| {
                            obj([
                                (
                                    "Size",
                                    if d.size_mib == 0 {
                                        s("No Module Installed")
                                    } else {
                                        unit(d.size_mib, "MiB")
                                    },
                                ),
                                ("Type", s(dimm_type(d.kind))),
                                ("Speed", unit(d.speed, "MT/s")),
                                ("Configured Memory Speed", unit(d.configured_speed, "MT/s")),
                                ("Total Width", unit(d.total_width, "bits")),
                                ("Data Width", unit(d.data_width, "bits")),
                            ])
                        })
                        .collect();
                    let dims = if ds.is_empty() {
                        unknown("SMBIOS type 17", "not_reported")
                    } else {
                        ok(arr(ds), "SMBIOS type 17")
                    };
                    (ecc, dims)
                }
            }
        };
        ok(
            obj([
                ("usable_bytes", n(cap)),
                ("ecc_reported", ecc),
                ("dimms", dimms),
                (
                    "edac_controllers",
                    self.entries("/sys/devices/system/edac/mc", |x| prefnum(x, "mc")),
                ),
            ]),
            src,
        )
    }
    fn pci(&self) -> J {
        let src = "/sys/bus/pci/devices";
        let ds = self.entries(src, |_| true);
        if status(&ds) != "ok" {
            return ds;
        }
        let rows = data(&ds)
            .list()
            .iter()
            .map(|x| {
                let name = x.text().unwrap();
                let base = format!("{}/{}", src, name);
                let mut row = BTreeMap::from([
                    ("address".into(), s(name)),
                    ("driver".into(), self.link(&format!("{}/driver", base))),
                ]);
                for field in [
                    "vendor",
                    "device",
                    "class",
                    "revision",
                    "numa_node",
                    "current_link_speed",
                    "current_link_width",
                    "max_link_speed",
                    "max_link_width",
                ] {
                    row.insert(field.into(), self.read(&format!("{}/{}", base, field)));
                }
                J::Obj(row)
            })
            .collect();
        ok(arr(rows), src)
    }
    fn storage(&self) -> J {
        let src = "/sys/class/block";
        let ds = self.entries(src, |_| true);
        if status(&ds) != "ok" {
            return ds;
        }
        let rows = data(&ds)
            .list()
            .iter()
            .map(|x| {
                let name = x.text().unwrap();
                let base = format!("{}/{}", src, name);
                let p = format!("{}/size", base);
                let raw = self.number(&p);
                let size = if status(&raw) != "ok" {
                    raw
                } else {
                    match data(&raw)
                        .int()
                        .filter(|x| *x >= 0)
                        .and_then(|x| x.checked_mul(512))
                    {
                        Some(v) => ok(n(v), &p),
                        None => unknown(&p, "malformed"),
                    }
                };
                obj([
                    ("name", s(name)),
                    ("size", data(&size).clone()),
                    ("size_bytes", size),
                    ("read_only", self.number(&format!("{}/ro", base))),
                    (
                        "rotational",
                        self.number(&format!("{}/queue/rotational", base)),
                    ),
                ])
            })
            .collect();
        ok(arr(rows), src)
    }
    fn filesystems(&self) -> J {
        let src = "/proc/mounts";
        let r = self.read(src);
        if status(&r) != "ok" {
            return r;
        }
        let types: BTreeSet<String> = data(&r)
            .text()
            .unwrap_or("")
            .lines()
            .filter_map(|l| l.split_whitespace().nth(2))
            .filter(|x| safe_name(x))
            .map(str::to_owned)
            .collect();
        ok(obj([("mounted_types", strings(types))]), src)
    }
    fn network(&self) -> J {
        let src = "/sys/class/net";
        let ds = self.entries(src, |_| true);
        if status(&ds) != "ok" {
            return ds;
        }
        let mut rows = Vec::new();
        for x in data(&ds).list() {
            let name = x.text().unwrap();
            let base = format!("{}/{}", src, name);
            let idx = self.number(&format!("{}/ifindex", base));
            let private = (name.starts_with("enx") || name.starts_with("wlx"))
                && name.len() == 15
                && name[3..].bytes().all(|c| c.is_ascii_hexdigit());
            let label = if private {
                format!(
                    "interface-{}",
                    data(&idx)
                        .int()
                        .map(|x| x.to_string())
                        .unwrap_or_else(|| "unknown".into())
                )
            } else {
                name.into()
            };
            let p = format!("{}/speed", base);
            let mut speed = self.number(&p);
            if data(&speed).int().map(|v| v < 0).unwrap_or(false) {
                speed = unknown(&p, "not_reported")
            }
            let mut row = BTreeMap::from([
                ("name".into(), s(label)),
                ("ifindex".into(), idx),
                (
                    "driver".into(),
                    self.link(&format!("{}/device/driver", base)),
                ),
                (
                    "operstate".into(),
                    self.read(&format!("{}/operstate", base)),
                ),
                ("mtu".into(), self.number(&format!("{}/mtu", base))),
                ("speed_mbps".into(), speed),
                ("type".into(), self.number(&format!("{}/type", base))),
            ]);
            if private {
                for v in row.values_mut() {
                    if let J::Obj(o) = v {
                        if let Some(J::Str(src)) = o.get_mut("source") {
                            *src = src.replace(&base, "/sys/class/net/<interface>");
                        }
                    }
                }
            }
            rows.push(J::Obj(row));
        }
        ok(arr(rows), src)
    }
    fn thermal(&self) -> J {
        let src = "/sys/class/hwmon";
        let ds = self.entries(src, |x| prefnum(x, "hwmon"));
        if status(&ds) != "ok" {
            return ds;
        }
        let mut rows = Vec::new();
        let mut errors = Vec::new();
        for x in data(&ds).list() {
            let name = x.text().unwrap();
            let base = format!("{}/{}", src, name);
            let ts = self.entries(&base, |x| {
                x.strip_suffix("_input")
                    .map(|x| prefnum(x, "temp"))
                    .unwrap_or(false)
            });
            if !matches!(status(&ts), "ok" | "absent") {
                errors.push(status(&ts).to_owned());
            }
            for t in data(&ts).list() {
                let temp = t.text().unwrap();
                rows.push(obj([
                    ("sensor", s(format!("{}/{}", name, temp))),
                    ("driver", self.read(&format!("{}/name", base))),
                    (
                        "millidegrees_celsius",
                        self.number(&format!("{}/{}", base, temp)),
                    ),
                ]));
            }
        }
        if !errors.is_empty() {
            obs(
                if rows.is_empty() {
                    &errors[0]
                } else {
                    "unknown"
                },
                arr(rows),
                src,
                Some("partly_unreadable"),
            )
        } else {
            obs(
                if rows.is_empty() { "absent" } else { "ok" },
                arr(rows),
                src,
                None,
            )
        }
    }
    fn board(&self) -> J {
        let mut m = BTreeMap::new();
        for field in [
            "sys_vendor",
            "product_name",
            "board_vendor",
            "board_name",
            "bios_vendor",
            "bios_version",
        ] {
            m.insert(
                field.into(),
                self.read(&format!("/sys/class/dmi/id/{}", field)),
            );
        }
        ok(J::Obj(m), "DMI sysfs")
    }
    fn virtualization(&self, board: &J, cpu: &J) -> J {
        let mut text = String::new();
        for k in [
            "sys_vendor",
            "product_name",
            "board_vendor",
            "board_name",
            "bios_vendor",
        ] {
            if let Some(v) = data(data(board).get(k)).text() {
                text.push_str(&v.to_ascii_lowercase());
                text.push(' ');
            }
        }
        for (needle, label) in [
            ("qemu", "qemu"),
            ("kvm", "kvm"),
            ("bochs", "qemu"),
            ("virtualbox", "oracle"),
            ("vmware", "vmware"),
            ("microsoft corporation virtual machine", "microsoft"),
            ("xen", "xen"),
            ("parallels", "parallels"),
        ] {
            if text.contains(needle) {
                return ok(s(label), "DMI virtualization evidence");
            }
        }
        let h = self.read("/sys/hypervisor/type");
        if status(&h) == "ok" {
            if let Some(v) = data(&h).text() {
                if matches!(v, "xen" | "kvm" | "qemu") {
                    return ok(s(v), "/sys/hypervisor/type");
                }
            }
        }
        if data(cpu)
            .get("flags_any")
            .list()
            .iter()
            .any(|x| x.text() == Some("hypervisor"))
        {
            return unknown(
                "native virtualization evidence",
                "hypervisor_present_type_unknown",
            );
        }
        unknown("native virtualization evidence", "not_observed")
    }
    fn security(&self) -> J {
        let src = "/sys/devices/system/cpu/vulnerabilities";
        let vs = self.entries(src, |_| true);
        let vulns = J::Obj(
            data(&vs)
                .list()
                .iter()
                .map(|x| {
                    let k = x.text().unwrap();
                    (k.to_owned(), self.read(&format!("{}/{}", src, k)))
                })
                .collect(),
        );
        let p = "/sys/firmware/efi/efivars";
        let ds = self.entries(p, |x| {
            x.eq_ignore_ascii_case("SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c")
        });
        let mut sb = unknown("EFI SecureBoot", "not_exposed");
        if status(&ds) == "permission_denied" {
            sb = obs("permission_denied", J::Null, "EFI SecureBoot", None)
        } else if data(&ds).list().len() == 1 {
            let name = data(&ds).list()[0].text().unwrap();
            match self.bytes(&format!("{}/{}", p, name)) {
                Ok(v) if v.len() == 5 && v[4] <= 1 => sb = ok(J::Bool(v[4] == 1), "EFI SecureBoot"),
                Err(e) => sb = obs(status(&e), J::Null, "EFI SecureBoot", None),
                _ => sb = unknown("EFI SecureBoot", "malformed"),
            }
        } else if data(&ds).list().len() > 1 {
            sb = unknown("EFI SecureBoot", "ambiguous")
        };
        ok(
            obj([
                (
                    "unprivileged_bpf_disabled",
                    self.number("/proc/sys/kernel/unprivileged_bpf_disabled"),
                ),
                ("lockdown", self.read("/sys/kernel/security/lockdown")),
                (
                    "iommu_groups",
                    self.entries("/sys/kernel/iommu_groups", digits),
                ),
                (
                    "tpm_devices",
                    self.entries("/sys/class/tpm", |x| prefnum(x, "tpm")),
                ),
                ("secure_boot", sb),
                (
                    "cpu_vulnerabilities",
                    obs(
                        status(&vs),
                        if status(&vs) == "ok" { vulns } else { J::Null },
                        src,
                        None,
                    ),
                ),
            ]),
            "Linux interfaces",
        )
    }
    fn tools(&self) -> J {
        use std::os::unix::fs::PermissionsExt;
        let mut m = BTreeMap::new();
        for tool in [
            "lscpu",
            "lsblk",
            "findmnt",
            "lspci",
            "lsusb",
            "dmidecode",
            "numactl",
            "lstopo-no-graphics",
            "sensors",
            "ip",
            "systemd-detect-virt",
            "smartctl",
            "nvme",
            "udevadm",
            "lshw",
        ] {
            let r = if !self.tools {
                obs("unsupported", J::Null, "executable", Some("disabled"))
            } else {
                let path = ["/usr/sbin", "/usr/bin", "/sbin", "/bin"]
                    .iter()
                    .map(|p| format!("{}/{}", p, tool))
                    .find(|p| {
                        fs::metadata(p)
                            .map(|x| x.is_file() && x.permissions().mode() & 0o111 != 0)
                            .unwrap_or(false)
                    });
                match path {
                    Some(p) => ok(
                        obj([("path", s(p)), ("probe", s("availability_only"))]),
                        "executable",
                    ),
                    None => obs(
                        "absent",
                        J::Null,
                        "executable",
                        Some("not_found_or_inaccessible"),
                    ),
                }
            };
            m.insert(tool.into(), r);
        }
        J::Obj(m)
    }
    fn collect(&self) -> J {
        let cpu = self.cpu();
        let board = self.board();
        let mut virt = self.virtualization(&board, &cpu);
        let mut storage = self.storage();
        let mut tools = self.tools();
        if self.diagnostics && self.tools {
            diagnostics::probe(&mut tools, &mut storage, &mut virt);
        }
        let pci = self.pci();
        let acc: Vec<J> = data(&pci)
            .list()
            .iter()
            .filter(|x| {
                data(x.get("class"))
                    .text()
                    .map(|x| ["0x03", "0x12", "0x0b40"].iter().any(|p| x.starts_with(p)))
                    .unwrap_or(false)
            })
            .cloned()
            .collect();
        let accel = obs(
            if !acc.is_empty() {
                "ok"
            } else if status(&pci) == "ok"
                && data(&pci)
                    .list()
                    .iter()
                    .any(|x| status(x.get("class")) != "ok")
            {
                "unknown"
            } else if matches!(status(&pci), "ok" | "absent") {
                "absent"
            } else {
                status(&pci)
            },
            arr(acc),
            "PCI classes 03, 12, 0b40",
            None,
        );
        let modules = self.read("/proc/modules");
        let modules = if status(&modules) == "ok" {
            let names: BTreeSet<String> = data(&modules)
                .text()
                .unwrap_or("")
                .lines()
                .filter_map(|x| x.split_whitespace().next())
                .filter(|x| safe_name(x))
                .map(str::to_owned)
                .collect();
            ok(strings(names), "/proc/modules")
        } else {
            modules
        };
        obj([
            ("schema_version", s("1.1")),
            ("collector", s("homestead-hardware")),
            (
                "privacy",
                obj([
                    ("persistent_identifiers", s("excluded")),
                    ("raw_tool_output", s("excluded")),
                ]),
            ),
            ("cpu", cpu),
            ("numa", self.numa()),
            ("memory", self.memory()),
            ("pci", pci),
            ("accelerators", accel),
            ("storage", storage),
            ("filesystems", self.filesystems()),
            ("network", self.network()),
            ("board", board),
            ("thermal", self.thermal()),
            ("modules", modules),
            (
                "firmware",
                unknown("Linux", "loaded_firmware_not_generally_exposed"),
            ),
            ("virtualization", virt),
            ("security", self.security()),
            ("tools", tools),
        ])
    }
}
fn main() {
    let mut diagnostics = false;
    let mut args = env::args().skip(1);
    let (mut root, mut tools, mut compact) = (PathBuf::from("/"), true, false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--root" => match args.next() {
                Some(p) => root = PathBuf::from(p),
                None => {
                    eprintln!("--root requires a directory");
                    process::exit(2)
                }
            },
            "--diagnostics" => diagnostics = true,
            "--no-tools" => tools = false,
            "--compact" => compact = true,
            "--help" | "-h" => {
                println!(
                    "homestead-hardware [--root DIR] [--no-tools | --diagnostics] [--compact]"
                );
                return;
            }
            _ => {
                eprintln!("Unknown argument");
                process::exit(2)
            }
        }
    }
    let root = match root.canonicalize() {
        Ok(p) if p.is_dir() => p,
        _ => {
            eprintln!("Invalid inventory root");
            process::exit(2)
        }
    };
    tools &= root == Path::new("/");
    let inv = Inventory {
        root,
        tools,
        diagnostics,
    };
    let mut output = String::new();
    inv.collect().json(&mut output, !compact, 0);
    println!("{}", output);
}
