//! Offline Homestead component manager. All commands return a single JSON object.
mod catalogue;
mod crypto;
mod hardware;

use catalogue::{Catalogue, Hardware, Names};
use serde_json::{json, Value};
use std::{
    env,
    fs::{File, OpenOptions},
    io::Read,
    os::unix::fs::OpenOptionsExt,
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
        for file in [
            base.join("release.pub"),
            root.join("etc/homestead/owner.pub"),
        ] {
            if file.try_exists()? {
                let key = read_file(&file, 32)?;
                if key.len() != 32 {
                    return fail("invalid_public_key");
                }
                keys.push(key);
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

    fn catalogue(&self) -> Result<Catalogue> {
        let mut cat = Catalogue::default();
        cat.load(&self.base.join("catalogue"), &self.keys)?;
        let local = self.state.join("catalogue");
        if local.try_exists()? {
            cat.load(&local, &self.keys)?;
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
    let ctx = Context::new(root)?;
    let hw = Hardware::detect(&ctx.root)?;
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
    match run(env::args().skip(1).collect()) {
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
