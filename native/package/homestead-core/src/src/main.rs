//! Offline Homestead component manager. All commands return a single JSON object.
mod auth;
mod catalogue;
mod forge;
use homestead_core::crypto;
mod hardware;
mod managed;
mod profile;
mod store;

use catalogue::{Catalogue, Hardware, Names};
use serde_json::{json, Value};
use std::{
    env,
    fs::{File, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn fail<T>(code: &'static str) -> Result<T> {
    Err(code.into())
}

fn open_file(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return fail("regular_file_required");
    }
    Ok(file)
}
fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    open_file(path)?.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return fail("file_limit");
    }
    Ok(data)
}

struct Context {
    root: PathBuf,
    base: PathBuf,
    state: PathBuf,
    keys: Vec<Vec<u8>>,
}

impl Context {
    fn new(root: PathBuf) -> Result<Self> {
        let base = root.join("usr/share/homestead");
        let state = root.join("var/lib/homestead");
        let mut keys = vec![];
        for (file, history) in [
            (base.join("release.pub"), false),
            (base.join("release-history.pub"), true),
            (root.join("etc/homestead/owner.pub"), false),
        ] {
            if file.is_symlink() {
                return fail("invalid_public_key");
            }
            if file.try_exists()? {
                store::checked_dir(file.parent().ok_or("untrusted_key_directory")?)?;
                let mut trusted = open_file(&file)?;
                let meta = trusted.metadata()?;
                #[cfg(not(feature = "fixture"))]
                if meta.uid() != 0 {
                    return fail("untrusted_key_owner");
                }
                if (if history {
                    meta.len() > 15 * 32 || meta.len() % 32 != 0
                } else {
                    meta.len() != 32
                }) || meta.mode() & 0o022 != 0
                {
                    return fail("invalid_public_key");
                }
                let mut key = vec![0; meta.len() as usize];
                trusted.read_exact(&mut key)?;
                keys.extend(key.chunks_exact(32).map(|k| k.to_vec()));
            }
        }
        if keys.is_empty() {
            return fail("no_trusted_public_key");
        }
        Ok(Self {
            root,
            base,
            state,
            keys,
        })
    }

    fn base_catalogue(&self) -> Result<Catalogue> {
        let mut cat = Catalogue::default();
        cat.load(&self.base.join("catalogue"), &self.keys)?;
        Ok(cat)
    }
    fn catalogue(&self) -> Result<Catalogue> {
        let mut cat = self.base_catalogue()?;
        let local = self.state.join("catalogue");
        if local.try_exists()? {
            store::checked_dir(&local)?;
            for entry in std::fs::read_dir(&local)? {
                let source = entry?.path();
                if source.file_name().and_then(|s| s.to_str()) == Some(".preparing") {
                    continue;
                }
                if !source
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(catalogue::checksum)
                {
                    return fail("invalid_source");
                }
                store::checked_dir(&source)?;
                cat.load(&source, &self.keys)?;
            }
        }
        Ok(cat)
    }
}

fn run(mut args: Vec<String>) -> Result<Value> {
    #[cfg(feature = "fixture")]
    let root = {
        if args.len() < 3 || args.remove(0) != "--fixture" || unsafe { libc::geteuid() } == 0 {
            return fail("nonroot_fixture_only");
        }
        let path = PathBuf::from(args.remove(0)).canonicalize()?;
        if path == Path::new("/") {
            return fail("invalid_fixture");
        }
        path
    };
    #[cfg(not(feature = "fixture"))]
    let root = PathBuf::from("/");
    if args.is_empty() {
        return fail("usage");
    }
    let action = args.remove(0);
    let emergency = (action == "recover" && args.as_slice() == ["safe"])
        || (action == "first-boot"
            && args.is_empty()
            && std::fs::read_to_string(root.join("proc/cmdline"))
                .unwrap_or_default()
                .split_whitespace()
                .any(|s| s == "homestead.recovery=safe"));
    let boot = action == "first-boot" && args.is_empty();
    let trusted = Context::new(root.clone());
    if emergency || (boot && trusted.is_err()) {
        // No missing verifier, inventory or recovery flag can grant components.
        // Stop the live units even when both selection receipts are unreadable.
        let ctx = trusted.unwrap_or_else(|_| Context {
            base: root.join("usr/share/homestead"),
            state: root.join("var/lib/homestead"),
            root,
            keys: Vec::new(),
        });
        let _lock = ctx.safe_lock()?;
        return ctx.recover_locked("safe", &Hardware::detect(&ctx.root).unwrap_or_default());
    }
    let ctx = trusted?;
    let hw = match Hardware::detect(&ctx.root) {
        Ok(hw) => hw,
        Err(_) if boot => {
            let _lock = ctx.safe_lock()?;
            return ctx.recover_locked("safe", &Hardware::default());
        }
        Err(error) => return Err(error),
    };
    match action.as_str() {
        "forge" if args.is_empty() => return ctx.forge(&hw),
        "first-boot" if args.is_empty() => return ctx.first_boot(&hw),
        "profile" => return ctx.profile(&args, &hw),
        "config" => return ctx.config(&args, &hw),
        "service" => return ctx.service(&args, &hw),
        "history" if args.is_empty() => return ctx.history(&hw),
        "recover" if args.len() == 1 => {
            let _lock = ctx.lock(auth::Operation::Recovery)?;
            return ctx.recover_locked(&args[0], &hw);
        }
        "install" | "remove" | "update" if !args.is_empty() => {
            return ctx.change(&action, &args, &hw)
        }
        "import" if args.len() == 1 => return ctx.import(Path::new(&args[0])),
        "rollback" if args.is_empty() => return ctx.rollback(&hw),
        "status" | "verify" | "capabilities" if args.is_empty() => {
            let active = ctx.current(&hw, action != "status")?;
            if action == "capabilities" {
                return Ok(
                    json!({"capabilities":active.plan.capabilities,"generation":active.receipt.generation}),
                );
            }
            return Ok(
                json!({"receipt":active.receipt,"plan":active.plan,"verified_payloads":action=="verify","packages":active.catalogue.packages.len()}),
            );
        }
        _ => {}
    }
    let cat = ctx.catalogue()?;
    match action.as_str() {
        "catalogue" if args.is_empty() => {
            let packages:Vec<_>=cat.packages.iter().map(|(id,p)|json!({
                "id":id,"digest":p.digest,"kind":p.manifest.kind,"compatible":hw.compatible(&p.manifest),
                "capabilities":p.manifest.capabilities,"dependencies":p.manifest.dependencies,
                "bytes":p.manifest.files.iter().map(|f|f.size).sum::<u64>(),
                "source":if p.source.starts_with(&ctx.base){"base"}else{"local"}
            })).collect();
            Ok(json!({"packages":packages}))
        }
        "plan" if !args.is_empty() => {
            let roots = args
                .iter()
                .map(|a| cat.select(a, &hw))
                .collect::<Result<Names>>()?;
            Ok(serde_json::to_value(cat.resolve(roots, &hw)?)?)
        }
        "providers" if args.is_empty() => {
            let mut providers = BTreeRegistry::new();
            for (id, p) in &cat.packages {
                if hw.compatible(&p.manifest) {
                    for cap in &p.manifest.capabilities {
                        providers.entry(cap.clone()).or_default().insert(id.clone());
                    }
                }
            }
            Ok(json!({"providers":providers}))
        }
        _ => fail("usage"),
    }
}

type BTreeRegistry = std::collections::BTreeMap<String, Names>;
fn main() {
    // Shared active files are read-only. Private audit/lock files use 0600.
    unsafe {
        libc::umask(0o022);
    }
    let args: Vec<_> = env::args().skip(1).collect();
    if let [worker, phase] = args.as_slice() {
        if worker == "forge-worker" {
            forge::worker::main(phase);
        }
    }
    match run(args) {
        Ok(data) => println!("{}", json!({"schema":1,"ok":true,"data":data})),
        Err(e) => {
            // No filesystem paths, manifest bytes, credentials or child output in errors.
            let code = if let Some(io) = e.downcast_ref::<std::io::Error>() {
                format!("io_{:?}", io.kind()).to_ascii_lowercase()
            } else {
                let value = e.to_string();
                if catalogue::token(&value) {
                    value
                } else {
                    "invalid_data".into()
                }
            };
            println!("{}", json!({"schema":1,"ok":false,"error":code}));
            process::exit(1);
        }
    }
}
