//! Resolve hardware profiles from signed components. Only the kernel's own
//! matching built-ins and installed modules can satisfy a driver declaration.
use crate::{
    auth::Operation,
    catalogue::{Catalogue, Hardware, Names, Plan},
    fail,
    store::{Active, Selection},
    Context, Result,
};
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

impl Selection {
    pub fn safe() -> Self {
        Self {
            profile: "safe".into(),
            ..Self::default()
        }
    }
    pub fn automatic(cat: &Catalogue, hw: &Hardware) -> Result<Self> {
        let mut profiles = Names::new();
        for p in cat.packages.values() {
            let m = &p.manifest;
            if m.kind == "profile" && hw.compatible(m) {
                profiles.insert(m.name.clone());
            }
        }
        // No priority is inferred between two distinct compatible profiles.
        let mut selection = Self::safe();
        if profiles.len() == 1 {
            selection.choose_profile(profiles.first().unwrap(), cat, hw)?;
        }
        Ok(selection)
    }
    pub fn choose_profile(&mut self, spec: &str, cat: &Catalogue, hw: &Hardware) -> Result<()> {
        if self.profile != "safe" {
            self.roots.remove(&self.profile);
        }
        self.profile = if spec == "safe" {
            "safe".into()
        } else {
            let id = cat.select(spec, hw)?;
            if cat.package(&id)?.manifest.kind != "profile" {
                return fail("not_a_profile");
            }
            self.roots.insert(id.clone());
            id
        };
        Ok(())
    }
    pub fn check_profile(&self, plan: &Plan, cat: &Catalogue, hw: &Hardware) -> Result<()> {
        let mut allowed = Names::new();
        if self.profile != "safe" {
            if !self.roots.contains(&self.profile)
                || cat.package(&self.profile)?.manifest.kind != "profile"
            {
                return fail("invalid_profile");
            }
            let selected = cat.resolve(Names::from([self.profile.clone()]), hw)?;
            allowed.extend(selected.order);
        }
        for id in &plan.order {
            let m = &cat.package(id)?.manifest;
            if (m.kind == "profile" && self.profile != *id)
                || (matches!(m.kind.as_str(), "driver" | "firmware") && !allowed.contains(id))
            {
                return fail("use_profile");
            }
        }
        Ok(())
    }
}

fn module_name(path: &str) -> Option<String> {
    let file = Path::new(path).file_name()?.to_str()?;
    let (name, extension) = file.split_once(".ko")?;
    if !matches!(extension, "" | ".xz" | ".zst" | ".gz") {
        return None;
    }
    Some(name.replace('-', "_"))
}

impl Context {
    pub fn provision(&self, active: &Active, hw: &Hardware, load: bool) -> Result<Value> {
        let mut expected = Names::new();
        let mut firmware = Names::new();
        for p in active.catalogue.packages.values() {
            let m = &p.manifest;
            if m.kind == "driver" {
                expected.extend(m.modules.iter().map(|s| s.replace('-', "_")));
            }
            if m.kind == "firmware" {
                firmware.insert(m.id());
            }
        }
        let mut builtin = Names::new();
        let mut loadable = Names::new();
        if !expected.is_empty() {
            let modules = self.root.join("usr/lib/modules").join(&hw.kernel);
            let builtins: Names = fs::read_to_string(modules.join("modules.builtin"))?
                .lines()
                .filter_map(module_name)
                .collect();
            let available: Names = fs::read_to_string(modules.join("modules.dep"))?
                .lines()
                .filter_map(|s| module_name(s.split_once(':')?.0))
                .collect();
            for name in expected {
                if builtins.contains(&name) {
                    builtin.insert(name);
                } else if available.contains(&name) {
                    loadable.insert(name);
                } else {
                    return fail("driver_unavailable");
                }
            }
            for name in &loadable {
                if self.root != Path::new("/") {
                    continue;
                }
                let ok = Command::new("/usr/sbin/modprobe")
                    .env_clear()
                    .args(["--use-blacklist", "--ignore-install"])
                    .args(if load { vec![] } else { vec!["--dry-run"] })
                    .arg(name)
                    .output()?
                    .status
                    .success();
                if !ok || (load && !self.root.join("sys/module").join(name).is_dir()) {
                    return fail("module_provision_failed");
                }
            }
        }
        Ok(
            json!({"profile":active.receipt.selection.profile,"built_in":builtin,"loadable":loadable,"firmware":firmware}),
        )
    }

    pub fn profile(&self, args: &[String], hw: &Hardware) -> Result<Value> {
        if args.is_empty() {
            return self.provision(&self.current(hw, true)?, hw, false);
        }
        if args.len() != 1 {
            return fail("usage");
        }
        let _lock = self.lock(Operation::Profile)?;
        let active = self.current(hw, true)?;
        let mut selection = active.receipt.selection.clone();
        let cat = self.catalogue()?;
        let profile = if args[0] == "auto" {
            Selection::automatic(&self.base_catalogue()?, hw)?.profile
        } else {
            args[0].clone()
        };
        selection.choose_profile(&profile, &cat, hw)?;
        if selection == active.receipt.selection {
            return self.provision(&active, hw, true);
        }
        self.commit(
            selection,
            &cat,
            hw,
            Some(&active.receipt.generation),
            "profile",
        )
    }

    pub fn first_boot(&self, hw: &Hardware) -> Result<Value> {
        let _lock = self.lock(Operation::Profile)?;
        if self.state.join("current").is_symlink() && self.pointer("current").is_err() {
            return self.recover_locked("auto", hw);
        }
        if let Some(id) = self.pointer("current")? {
            if let Ok(active) = self.inspect(&id, hw, true) {
                if self.provision(&active, hw, true).is_ok()
                    && self.resume_services(&active).is_ok()
                {
                    return Ok(
                        json!({"generation":id,"changed":false,"profile":active.receipt.selection.profile}),
                    );
                }
            }
            return self.recover_locked("auto", hw);
        }
        if let Ok(cat) = self.base_catalogue() {
            if let Ok(selection) = Selection::automatic(&cat, hw) {
                if let Ok(result) = self.commit(selection, &cat, hw, None, "first-boot") {
                    return Ok(result);
                }
            }
        }
        self.commit(
            Selection::safe(),
            &Catalogue::default(),
            hw,
            None,
            "safe-boot",
        )
    }
}
