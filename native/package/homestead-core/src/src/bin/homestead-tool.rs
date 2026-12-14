//! Fixed worker used by both the owner and broker. Never run with privileges.
use homestead_core::{
    authority::{self, Action, Invocation},
    content::{Request, Rules},
    crypto, fail, private, Result,
};
use serde_json::{json, Value};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn query(program: &str, args: &[&str]) -> Result<Value> {
    let child = Command::new(program)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/usr/sbin:/bin:/sbin")
        .output()?;
    if !child.status.success() || child.stdout.len() > 2 * 1024 * 1024 {
        return fail("query_failed");
    }
    Ok(serde_json::from_slice(&child.stdout)?)
}

fn execute(base: &Path, request: Invocation, rules: &Rules) -> Result<Value> {
    if !authority::name(&request.project) {
        return fail("invalid_project");
    }
    request.action.validate()?;
    match &request.action {
        Action::Capabilities {} => {
            let value = query("/usr/bin/homestead-core", &["capabilities"])?;
            if value["ok"] != true || !value["data"]["capabilities"].is_object() {
                return fail("unverified_components");
            }
            return Ok(value["data"].clone());
        }
        Action::Inventory {} => {
            let v = query("/usr/bin/homestead-hardware", &["--no-tools", "--compact"])?;
            if v["schema_version"] != "1.1" {
                return fail("inventory_schema");
            }
            return Ok(json!({"logical_cpus":v["cpu"]["data"]["logical_cpus"],
                "memory_bytes":v["memory"]["data"]["usable_bytes"],"virtualization":v["virtualization"]["status"]}));
        }
        Action::Finish { .. } => return fail("not_a_tool"),
        _ => (),
    }
    let uid = unsafe { libc::geteuid() };
    let pilot = base.join(".pilot");
    private::directory(&pilot, uid, true)?;
    let dir = pilot.join(&request.project);
    if matches!(request.action, Action::Write { .. }) {
        private::mkdir(&dir)?;
    }
    private::directory(&dir, uid, true)?;
    let _guard = private::lock(&dir.join(".lock"))?;
    match request.action {
        Action::Read { name } => {
            let data = private::read(&dir.join(&name), 16384)?;
            let digest = rules.screen(&name, &data)?;
            Ok(json!({"name":name,"sha256":digest,"text":std::str::from_utf8(&data)?}))
        }
        Action::Write {
            name,
            text,
            previous_sha256,
        } => {
            let path = dir.join(&name);
            if path.try_exists()? || path.is_symlink() {
                let previous = crypto::hash(&private::read(&path, 16384)?)?;
                if previous_sha256.as_ref() != Some(&previous) {
                    return fail("conflict");
                }
            } else if previous_sha256.is_some() {
                return fail("conflict");
            }
            let data = text.as_bytes();
            let digest = rules.screen(&name, data)?;
            private::atomic(&path, data)?;
            Ok(json!({"name":name,"sha256":digest,"bytes":data.len()}))
        }
        Action::Publish { name, sha256 } => {
            let data = private::read(&dir.join(&name), 16384)?;
            if rules.screen(&name, &data)? != sha256 {
                return fail("changed_document");
            }
            let exchange = base.join("exchange");
            private::directory(&exchange, uid, false)?;
            let dst = exchange.join(format!("{}-{}", request.project, name));
            // Content-addressed approval. Never overwrite an existing delivery.
            let staging = exchange.join(format!(".publish-{}", private::random()?));
            private::atomic(&staging, &data)?;
            let publish = (|| -> Result<()> {
                fs::set_permissions(&staging, fs::Permissions::from_mode(0o640))?;
                fs::hard_link(&staging, &dst)?;
                Ok(())
            })();
            fs::remove_file(&staging)?;
            publish?;
            fs::File::open(exchange)?.sync_all()?;
            Ok(json!({"published":true,"name":name,"sha256":sha256}))
        }
        _ => fail("invalid_action"),
    }
}

fn run() -> Result<Value> {
    authority::sandbox_user()?;
    if homestead_core::resources::Plan::enforced()?
        .render
        .is_some()
    {
        return fail("accelerator_scope");
    }
    let base = Path::new("/srv/homestead");
    private::directory(base, 0, false)?;
    let request: Request = serde_json::from_slice(&private::stdin(131072)?)?;
    execute(base, request.call, &request.rules)
}

fn main() {
    unsafe {
        libc::umask(0o077);
    }
    match run() {
        Ok(data) => println!("{}", json!({"ok":true,"data":data})),
        Err(e) => println!(
            "{}",
            json!({"ok":false,"error":homestead_core::code(e.as_ref())})
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_before_writing_and_before_publishing() {
        let dir = std::env::temp_dir().join(private::random().unwrap());
        for d in [&dir, &dir.join(".pilot"), &dir.join("exchange")] {
            private::mkdir(d).unwrap();
        }
        let invoke = |action| {
            execute(
                &dir,
                Invocation {
                    project: "p".into(),
                    action,
                },
                &Rules::default(),
            )
        };
        let name = "values.csv".to_owned();
        let write = |previous_sha256| Action::Write {
            name: name.clone(),
            text: "one".into(),
            previous_sha256,
        };
        let sum = crypto::hash(b"one").unwrap();
        assert!(invoke(write(Some(sum.clone()))).is_err());
        assert!(invoke(write(None)).is_ok());
        assert!(invoke(write(None)).is_err());
        assert!(invoke(write(Some(sum.clone()))).is_ok());
        assert_eq!(
            invoke(Action::Read { name: name.clone() }).unwrap()["text"],
            "one"
        );
        let publish = |sha256| Action::Publish {
            name: name.clone(),
            sha256,
        };
        assert!(invoke(publish("0".repeat(64))).is_err());
        invoke(publish(sum.clone())).unwrap();
        assert!(invoke(publish(sum)).is_err());
        let target = dir.join(".pilot/p/values.csv");
        fs::remove_file(&target).unwrap();
        std::os::unix::fs::symlink(dir.join("exchange/p-values.csv"), &target).unwrap();
        assert!(invoke(write(None)).is_err());
        assert!(invoke(Action::Read { name: name.clone() }).is_err());
        assert_eq!(fs::read(dir.join("exchange/p-values.csv")).unwrap(), b"one");
        fs::remove_dir_all(dir).unwrap();
    }
}
