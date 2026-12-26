// Portable, unprivileged settings store. No shell evaluation or desktop writes.
use serde_json::{json, Map, Value};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Fields = Map<String, Value>;
const LIMIT: u64 = 1024 * 1024;
const SCHEMA: &str = include_str!("settings-v1.json");

fn read(path: &Path, limit: u64) -> Result<Value> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err("regular file required".into());
    }
    let mut bytes = vec![];
    f.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("settings file too large".into());
    }
    Ok(serde_json::from_slice(&bytes).map_err(|_| "invalid settings JSON")?)
}

fn text(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        !s.is_empty() && s.chars().count() <= 256 && !s.chars().any(char::is_control)
    })
}

fn checked(data: &Value, schema: &Value) -> Result<Fields> {
    let fields = data.as_object().ok_or("settings object required")?;
    for (name, value) in fields {
        let rule = &schema["settings"]["properties"][name];
        let valid = match rule["type"].as_str() {
            Some("array") => value
                .as_array()
                .is_some_and(|a| (1..=128).contains(&a.len()) && a.iter().all(text)),
            Some("string") => text(value),
            Some("integer") => value.is_i64(),
            Some("boolean") => value.is_boolean(),
            Some("number") => value.is_number(),
            _ => false,
        };
        if !valid {
            return Err("unknown setting or invalid value".into());
        }
    }
    Ok(fields.clone())
}

fn selection(args: &[String], schema: &Value) -> Result<Fields> {
    let input = read(Path::new(args.first().ok_or("profile required")?), LIMIT)?;
    if input["schema"] != schema["schema"]["const"] || input.as_object().map(Map::len) != Some(2) {
        return Err("wrong profile schema".into());
    }
    let mut items = checked(&input["settings"], schema)?;
    if items.is_empty() || args[1..].iter().any(|k| !items.contains_key(k)) {
        return Err("empty profile or unavailable selection".into());
    }
    if args.len() > 1 {
        items.retain(|k, _| args[1..].contains(k));
    }
    Ok(items)
}

fn timezone(values: &Fields) -> Option<&str> {
    let tz = values.get("time_zone")?.as_str()?;
    if !tz.split('/').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
    }) {
        return None;
    }
    let path = Path::new("/usr/share/zoneinfo").join(tz);
    let mut header = [0; 4];
    File::open(path).ok()?.read_exact(&mut header).ok()?;
    (header == *b"TZif").then_some(tz)
}

fn report(values: &Fields, preview: bool) {
    let mut result = json!({"applied":[],"deferred":[],"translated":[],"unsupported":[]});
    for key in values.keys() {
        let mut status = "deferred";
        if key == "time_zone" {
            if let Some(tz) = timezone(values) {
                result["translated"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(key));
                if !preview && env::var("TZ").as_deref() == Ok(tz) {
                    status = "applied"
                }
            } else {
                status = "unsupported"
            }
        }
        result[status].as_array_mut().unwrap().push(json!(key));
    }
    if preview {
        result["preview"] = json!(values);
    }
    println!("{result}");
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [op, dir, rest @ ..] = args.as_slice() else {
        return Err("preview PROFILE [KEY ...] | import DIR PROFILE [KEY ...] | status|timezone|rollback DIR".into());
    };
    let schema = serde_json::from_str::<Value>(SCHEMA)?;
    let spec = &schema["properties"];
    if op == "preview" {
        report(&selection(&args[1..], spec)?, true);
        return Ok(());
    }
    let root = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    let md = root.metadata()?;
    // Lock an owner-only directory for the whole read/modify/rename operation.
    if md.mode() & 0o077 != 0
        || md.uid() != unsafe { libc::geteuid() }
        || unsafe { libc::flock(root.as_raw_fd(), libc::LOCK_EX) } != 0
    {
        return Err("private state directory required".into());
    }
    env::set_current_dir(format!("/proc/self/fd/{}", root.as_raw_fd()))?;
    let path = Path::new("settings-state-v1.json");
    let mut current = Fields::new();
    let mut prior = None;
    if path.try_exists()? {
        let state = read(path, 2 * LIMIT + 4096)?;
        if state["schema"] != "homestead-settings-state-v1"
            || state.as_object().map(Map::len) != Some(3)
            || state.get("previous").is_none()
        {
            return Err("bad state".into());
        }
        current = checked(&state["current"], spec)?;
        if !state["previous"].is_null() {
            prior = Some(checked(&state["previous"], spec)?)
        }
    }
    match op.as_str() {
        "import" => {
            let selected = selection(rest, spec)?;
            prior = Some(current.clone());
            current.extend(selected);
        }
        "rollback" if rest.is_empty() => current = prior.take().ok_or("nothing to roll back")?,
        "status" if rest.is_empty() => {
            report(&current, false);
            return Ok(());
        }
        "timezone" if rest.is_empty() => {
            println!("{}", timezone(&current).ok_or("no supported timezone")?);
            return Ok(());
        }
        _ => return Err("invalid action".into()),
    }
    let state = json!({"schema":"homestead-settings-state-v1","current":current,"previous":prior});
    let bytes = serde_json::to_vec(&state)?;
    if bytes.len() as u64 > 2 * LIMIT + 4096 {
        return Err("state too large".into());
    }
    let tmp = format!(".settings-{}.tmp", std::process::id());
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    out.write_all(&bytes)?;
    out.sync_all()?;
    fs::rename(tmp, path)?;
    root.sync_all()?;
    report(&current, false);
    Ok(())
}
