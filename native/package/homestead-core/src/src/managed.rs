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

#[cfg(any(not(feature = "fixture"), test))]
fn parse_units(text: &str) -> Result<(Names, Names)> {
    let mut running = Names::new();
    let mut failed = Names::new();
    for line in text.lines().filter(|s| !s.trim().is_empty()) {
        let mut columns = line.split_whitespace();
        let name = columns
            .next()
            .and_then(|s| s.strip_prefix("homestead-managed@"))
            .and_then(|s| s.strip_suffix(".service"))
            .filter(|s| catalogue::token(s))
            .ok_or("invalid_managed_unit")?;
        let state = columns.nth(1).ok_or("invalid_managed_unit")?;
        match state {
            "inactive" => (),
            "failed" => {
                failed.insert(name.to_owned());
            }
            _ => {
                running.insert(name.to_owned());
            }
        }
    }
    Ok((running, failed))
}

impl Active {
    pub(crate) fn services(&self) -> Names {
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
                    if self.root.join("fail-start").try_exists()?
                        || self.root.join(format!("fail-start-{name}")).try_exists()?
                    {
                        return fail("service_failed");
                    }
                    fs::write(marker, b"running")?;
                }
                "stop" | "reset-failed" => {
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
            if !out.status.success()
                && !(action == "is-active" && matches!(out.status.code(), Some(3 | 4)))
            {
                return fail("service_failed");
            }
            Ok(out.status.success())
        }
    }
    // This list comes from the actual service manager, never from a possibly
    // corrupt generation. No caller can pass a glob or an arbitrary system unit.
    fn managed_units(&self) -> Result<(Names, Names)> {
        #[cfg(feature = "fixture")]
        {
            let mut running = Names::new();
            for item in fs::read_dir(&self.state)? {
                let item = item?;
                let file = item.file_name();
                if let Some(name) = file.to_str().and_then(|s| s.strip_prefix("test-")) {
                    if catalogue::token(name)
                        && item.file_type()?.is_file()
                        && read_file(&item.path(), 32)? == b"running"
                    {
                        running.insert(name.to_owned());
                    }
                }
            }
            Ok((running, Names::new()))
        }
        #[cfg(not(feature = "fixture"))]
        {
            let out = std::process::Command::new("/usr/bin/systemctl")
                .env_clear()
                .env("LC_ALL", "C")
                .env("SYSTEMD_COLORS", "0")
                .args([
                    "--no-pager",
                    "--plain",
                    "--no-legend",
                    "--full",
                    "--all",
                    "list-units",
                    "homestead-managed@*.service",
                ])
                .output()?;
            if !out.status.success() {
                return fail("service_inventory_failed");
            }
            parse_units(std::str::from_utf8(&out.stdout)?)
        }
    }

    pub fn running_services(&self) -> Result<Names> {
        Ok(self.managed_units()?.0)
    }

    pub fn stop_managed(&self) -> Result<()> {
        let (running, failed) = self.managed_units()?;
        if running.is_empty() && failed.is_empty() {
            return Ok(());
        }
        for name in running {
            // Attempt every stop even if one job races with unit teardown.
            let _ = self.systemd("stop", &name);
        }
        let (remaining, failed) = self.managed_units()?;
        for name in &failed {
            let _ = self.systemd("reset-failed", name);
        }
        if !remaining.is_empty()
            || (!failed.is_empty() && self.managed_units()? != (Names::new(), Names::new()))
        {
            return fail("service_stop_failed");
        }
        Ok(())
    }

    pub fn start_managed(&self, desired: &Names) -> Result<()> {
        for name in desired {
            if self.systemd("start", name).is_err()
                || !self.systemd("is-active", name).unwrap_or(false)
            {
                self.stop_managed()?;
                return fail("service_failed");
            }
        }
        Ok(())
    }

    pub fn resume_services(&self, active: &Active) -> Result<()> {
        self.start_managed(&active.receipt.selection.enabled)
    }

    pub fn desired_services(&self, old: Option<&Active>, new: &Active, running: &Names) -> Names {
        let mut desired = new.receipt.selection.enabled.clone();
        if let Some(prior) = old {
            let previous = prior.services();
            let available = new.services();
            for name in running.intersection(&available) {
                if previous.contains(name) && !prior.receipt.selection.enabled.contains(name) {
                    desired.insert(name.clone());
                }
            }
        }
        desired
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manager_list_includes_pending_units_and_excludes_other_services() {
        let result=parse_units("homestead-managed@one.service loaded activating start desc\nhomestead-managed@two.service loaded failed failed desc\nhomestead-managed@three.service loaded inactive dead desc\nhomestead-managed@four.service loaded active running desc\n").unwrap();
        assert_eq!(result.0, Names::from(["one".to_owned(), "four".to_owned()]));
        assert_eq!(result.1, Names::from(["two".to_owned()]));
        assert!(parse_units("sshd.service loaded active running").is_err());
        assert!(parse_units("homestead-managed@*.service loaded active running").is_err());
    }
}
