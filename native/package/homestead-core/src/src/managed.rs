//! Project only signed, enumerated settings. Units run through one fixed,
//! sandboxed systemd template. No user-supplied unit text or command strings.
use crate::{
    auth::Operation,
    catalogue::{self, Catalogue, Hardware, Names, Plan, Registry},
    fail, read_file,
    store::{write_new, Active, Selection},
    Context, Result,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

pub fn valid_setting(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}
pub fn valid_value(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-+.".contains(&c))
}

impl Selection {
    fn project(&self, plan: &Plan, cat: &Catalogue) -> Result<BTreeMap<String, Registry>> {
        let mut configs = BTreeMap::new();
        let mut services = Names::new();
        let mut used = Names::new();
        for id in &plan.order {
            let m = &cat.package(id)?.manifest;
            if m.kind == "service" {
                services.insert(m.name.clone());
            }
            if !m.settings.is_empty() {
                let mut values = Registry::new();
                for (key, allowed) in &m.settings {
                    let path = format!("{}/{key}", m.name);
                    let value = if let Some(v) = self.settings.get(&path) {
                        if !allowed.contains(v) {
                            return fail("setting_not_allowed");
                        }
                        used.insert(path);
                        v
                    } else {
                        &allowed[0]
                    };
                    values.insert(key.clone(), value.clone());
                }
                configs.insert(m.name.clone(), values);
            }
        }
        if !self.enabled.is_subset(&services) {
            return fail("disable_service_first");
        }
        if used.len() != self.settings.len() {
            return fail("reset_setting_first");
        }
        Ok(configs)
    }

    pub fn config_files(
        &self,
        folder: &Path,
        plan: &Plan,
        cat: &Catalogue,
        write: bool,
    ) -> Result<()> {
        let configs = self.project(plan, cat)?;
        let dir = folder.join("config");
        if write {
            fs::create_dir(&dir)?;
        } else {
            crate::store::checked_dir(&dir)?;
            if fs::read_dir(&dir)?.count() != configs.len() {
                return fail("config_mismatch");
            }
        }
        for (name, values) in configs {
            let path = dir.join(format!("{name}.env"));
            let body: String = values
                .iter()
                .map(|(k, v)| format!("HOMESTEAD_{}={v}\n", k.to_ascii_uppercase()))
                .collect();
            if write {
                write_new(&path, body.as_bytes(), 0o444)?;
            } else if read_file(&path, 32768)? != body.as_bytes() {
                return fail("config_mismatch");
            }
        }
        Ok(())
    }
}

impl Active {
    fn services(&self) -> Names {
        self.catalogue
            .packages
            .values()
            .filter(|p| p.manifest.kind == "service")
            .map(|p| p.manifest.name.clone())
            .collect()
    }
}

impl Context {
    pub fn config(&self, args: &[String], hw: &Hardware) -> Result<Value> {
        if !matches!(args.len(), 0 | 1 | 3) {
            return fail("usage");
        }
        let _lock = if args.len() == 3 {
            Some(self.lock(Operation::Configuration)?)
        } else {
            None
        };
        let active = self.current(hw, true)?;
        let configs = active
            .receipt
            .selection
            .project(&active.plan, &active.catalogue)?;
        if args.is_empty() {
            return Ok(json!({"configuration":configs}));
        }
        let values = configs.get(&args[0]).ok_or("unknown_configuration")?;
        if args.len() == 1 {
            return Ok(json!({"configuration":values}));
        }
        if !values.contains_key(&args[1]) {
            return fail("unknown_setting");
        }
        let key = format!("{}/{}", args[0], args[1]);
        let mut selection = active.receipt.selection.clone();
        if args[2] == "--reset" {
            selection.settings.remove(&key);
        } else {
            selection.settings.insert(key, args[2].clone());
        }
        selection.project(&active.plan, &active.catalogue)?;
        if selection == active.receipt.selection {
            return Ok(json!({"changed":false}));
        }
        self.commit(
            selection,
            &self.catalogue()?,
            hw,
            Some(&active.receipt.generation),
            "configure",
        )
    }

    fn systemd(&self, action: &str, name: &str) -> Result<bool> {
        if !catalogue::token(name) {
            return fail("invalid_service");
        }
        #[cfg(feature = "fixture")]
        {
            let marker = self.state.join(format!("test-{name}"));
            match action {
                "is-active" => return Ok(marker.try_exists()?),
                "start" | "restart" => {
                    if self.root.join("fail-start").try_exists()? {
                        return fail("service_failed");
                    }
                    fs::write(marker, b"running")?;
                }
                "stop" => {
                    if marker.try_exists()? {
                        fs::remove_file(marker)?;
                    }
                }
                _ => return fail("invalid_service_operation"),
            }
            Ok(true)
        }
        #[cfg(not(feature = "fixture"))]
        {
            let out = std::process::Command::new("/usr/bin/systemctl")
                .env_clear()
                .args([
                    "--no-pager",
                    "--no-ask-password",
                    action,
                    &format!("homestead-managed@{name}.service"),
                ])
                .output()?;
            if !out.status.success() && action != "is-active" {
                return fail("service_failed");
            }
            Ok(out.status.success())
        }
    }
    pub fn resume_services(&self, active: &Active) -> Result<()> {
        for name in &active.receipt.selection.enabled {
            self.systemd("start", name)?;
        }
        Ok(())
    }
    pub fn transition_services(&self, old: Option<&Active>, new: &Active) -> Result<()> {
        let mut running = Names::new();
        if let Some(old) = old {
            for name in old.services() {
                if self.systemd("is-active", &name)? {
                    running.insert(name);
                }
            }
        }
        let mut desired = new.receipt.selection.enabled.clone();
        let available = new.services();
        for name in &running {
            if available.contains(name)
                && !old.is_some_and(|a| a.receipt.selection.enabled.contains(name))
            {
                desired.insert(name.clone());
            }
        }
        for name in running.difference(&desired) {
            self.systemd("stop", name)?;
        }
        for name in desired {
            self.systemd(
                if running.contains(&name) {
                    "restart"
                } else {
                    "start"
                },
                &name,
            )?;
        }
        Ok(())
    }
    pub fn service(&self, args: &[String], hw: &Hardware) -> Result<Value> {
        if args.len() != 2
            || !matches!(
                args[0].as_str(),
                "status" | "enable" | "disable" | "start" | "stop" | "restart"
            )
        {
            return fail("usage");
        }
        let action = args[0].as_str();
        let name = &args[1];
        let _lock = if action != "status" {
            Some(self.lock(Operation::Service)?)
        } else {
            None
        };
        let active = self.current(hw, true)?;
        if !active.services().contains(name) {
            return fail("unmanaged_service");
        }
        let mut selection = active.receipt.selection.clone();
        match action {
            "enable" | "disable" => {
                if action == "enable" {
                    selection.enabled.insert(name.clone());
                } else {
                    selection.enabled.remove(name);
                }
                if selection != active.receipt.selection {
                    return self.commit(
                        selection,
                        &self.catalogue()?,
                        hw,
                        Some(&active.receipt.generation),
                        action,
                    );
                }
            }
            "status" => {}
            _ => {
                self.systemd(action, name)?;
                self.audit(action, name, Some(&active.receipt.generation))?;
            }
        }
        Ok(
            json!({"name":name,"enabled":selection.enabled.contains(name),"running":self.systemd("is-active",name)?}),
        )
    }
}
