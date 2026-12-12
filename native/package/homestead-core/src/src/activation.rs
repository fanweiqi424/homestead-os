//! Durable intent for pointer changes and live systemd activation. Recovery
//! rolls an uncommitted transaction back, except for forced safe mode, which
//! can only complete towards an empty selection.
use super::{checked_dir, generation, sync_dir, write_new, Active, Stage};
use crate::{
    catalogue::{self, Hardware, Names},
    fail, read_file, Context, Result,
};
use serde::{Deserialize, Serialize};
use std::fs;

const INTENT: &str = "activation.json";
const TEMP: &str = ".activation-new";
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    candidate: String,
    prior: Option<String>,
    previous: Option<String>,
    running: Names,
    created: bool,
    safe: bool,
}

impl Intent {
    fn validate(&self) -> Result<()> {
        generation(&self.candidate)?;
        for id in [self.prior.as_ref(), self.previous.as_ref()]
            .into_iter()
            .flatten()
        {
            generation(id)?;
        }
        if self.running.len() > 4096 || !self.running.iter().all(|s| catalogue::token(s)) {
            return fail("invalid_intent");
        }
        Ok(())
    }
}

impl Context {
    pub(super) fn interrupt(&self, _step: &str) {
        #[cfg(feature = "fixture")]
        if fs::read_to_string(self.root.join("crash-at")).is_ok_and(|s| s.trim() == _step) {
            // Test-only abrupt exit. Deliberately skip Rust destructors.
            std::process::exit(86);
        }
    }
    pub(super) fn pending(&self) -> Result<bool> {
        Ok(self.state.join(INTENT).try_exists()? || self.state.join(INTENT).is_symlink())
    }
    fn begin(&self, tx: &Intent) -> Result<()> {
        tx.validate()?;
        if self.pending()? {
            return fail("activation_pending");
        }
        let temp = self.state.join(TEMP);
        write_new(&temp, &serde_json::to_vec(tx)?, 0o600)?;
        fs::rename(temp, self.state.join(INTENT))?;
        sync_dir(&self.state)
    }
    fn complete(&self) -> Result<()> {
        fs::remove_file(self.state.join(INTENT))?;
        sync_dir(&self.state)
    }
    fn restore_pointer(&self, name: &str, id: Option<&str>) -> Result<()> {
        if let Some(id) = id {
            return self.point(name, id);
        }
        let path = self.state.join(name);
        if path.is_symlink() {
            fs::remove_file(path)?;
            sync_dir(&self.state)?;
        }
        Ok(())
    }
    fn confirm(&self, id: &str) -> Result<()> {
        let folder = self.state.join("generations").join(id);
        let marker = folder.join(".candidate");
        if marker.try_exists()? {
            if read_file(&marker, 20)? != id.as_bytes() {
                return fail("invalid_candidate");
            }
            fs::remove_file(marker)?;
            sync_dir(&folder)?;
        }
        Ok(())
    }
    pub(super) fn cleanup_candidate(&self, id: &str, recorded: bool) -> Result<()> {
        generation(id)?;
        let parent = self.state.join("generations");
        let dir = parent.join(id);
        checked_dir(&dir)?;
        if !recorded && !read_file(&dir.join(".candidate"), 20).is_ok_and(|b| b == id.as_bytes()) {
            return Ok(());
        }
        if self.pointer("current")?.as_deref() == Some(id)
            || self.pointer("previous")?.as_deref() == Some(id)
        {
            return Ok(());
        }
        if read_file(&dir.join(".managed"), 20)? != id.as_bytes() {
            return fail("invalid_candidate");
        }
        fs::remove_dir_all(dir)?;
        sync_dir(&parent)?;
        self.clean_objects()
    }

    fn restore(&self, tx: &Intent, hw: &Hardware, allow_start: bool) -> Result<()> {
        self.stop_managed()?;
        self.restore_pointer("current", tx.prior.as_deref())?;
        self.restore_pointer("previous", tx.previous.as_deref())?;
        if allow_start && !tx.running.is_empty() {
            // Reverify the prior selection. The journal alone cannot authorize
            // a service or bypass an intervening key retirement.
            if let Some(before) = tx
                .prior
                .as_ref()
                .and_then(|id| self.inspect(id, hw, true).ok())
            {
                let allowed = before.services();
                let resume = tx.running.intersection(&allowed).cloned().collect();
                self.provision(&before, hw, true)?;
                self.start_managed(&resume)?;
            }
        }
        self.complete()?;
        if tx.created {
            self.cleanup_candidate(&tx.candidate, true)?;
        }
        Ok(())
    }

    pub(super) fn reconcile(&self, force_safe: bool) -> Result<()> {
        if self.pending()? {
            self.stop_managed()?;
            let read = || -> Result<Intent> {
                let tx: Intent =
                    serde_json::from_slice(&read_file(&self.state.join(INTENT), 1024 * 1024)?)
                        .map_err(|_| "invalid_intent")?;
                tx.validate()?;
                Ok(tx)
            };
            match read() {
                Ok(tx) if tx.safe => {
                    let folder = self.state.join("generations").join(&tx.candidate);
                    let active =
                        self.inspect_path(&folder, &tx.candidate, &Hardware::default(), true);
                    if active.is_ok_and(|a| {
                        a.plan.order.is_empty() && a.receipt.selection.profile == "safe"
                    }) {
                        self.point("current", &tx.candidate)?;
                        if let Some(id) = tx.prior.as_deref() {
                            let hw = Hardware::detect(&self.root).unwrap_or_default();
                            if self.inspect(id, &hw, true).is_ok() {
                                self.point("previous", id)?;
                            }
                        }
                        self.confirm(&tx.candidate)?;
                        self.complete()?;
                    } else if force_safe {
                        self.complete()?;
                    } else {
                        return fail("safe_recovery_required");
                    }
                }
                Ok(tx) => {
                    let hw = if force_safe {
                        Hardware::default()
                    } else {
                        Hardware::detect(&self.root).unwrap_or_default()
                    };
                    self.restore(&tx, &hw, !force_safe)?;
                    self.audit("interrupted_reverted", &tx.candidate, tx.prior.as_deref())?;
                }
                Err(_) if force_safe => {
                    self.complete()?;
                }
                Err(err) => return Err(err),
            }
        }
        let temp = self.state.join(TEMP);
        if temp.try_exists()? && fs::symlink_metadata(&temp)?.is_file() {
            fs::remove_file(temp)?;
        }
        let parent = self.state.join("generations");
        let mut stale = parent.join(".preparing").try_exists()?;
        Stage::clear(&parent)?;
        let catalogue = self.state.join("catalogue");
        if !force_safe && catalogue.try_exists()? {
            checked_dir(&catalogue)?;
            stale |= catalogue.join(".preparing").try_exists()?;
            Stage::clear(&catalogue)?;
        }
        if stale {
            self.clean_objects()?;
        }
        if !force_safe && self.pointer("current").is_ok() && self.pointer("previous").is_ok() {
            for item in fs::read_dir(&parent)? {
                let entry = item?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if generation(&name).is_ok()
                    && entry.file_type()?.is_dir()
                    && entry.path().join(".candidate").try_exists()?
                {
                    self.cleanup_candidate(&name, false)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn activate(
        &self,
        event: &str,
        new: &Active,
        old: Option<&str>,
        hw: &Hardware,
    ) -> Result<()> {
        let id = &new.receipt.generation;
        let former = old.and_then(|prior| self.inspect(prior, hw, true).ok());
        let safe = event == "recover-safe";
        self.provision(new, hw, false)?;
        let running = self.running_services()?;
        let desired = self.desired_services(former.as_ref(), new, &running);
        let tx = Intent {
            candidate: id.clone(),
            prior: old.map(str::to_owned),
            previous: self.pointer("previous").unwrap_or(None),
            running,
            created: self
                .state
                .join("generations")
                .join(id)
                .join(".candidate")
                .try_exists()?,
            safe,
        };
        self.audit("prepared", id, old)?;
        self.begin(&tx)?;
        self.interrupt("before-publish");
        let attempt = || -> Result<()> {
            if !tx.running.is_empty() || safe {
                self.stop_managed()?;
            }
            self.point("current", id)?;
            self.interrupt("after-publish");
            self.provision(new, hw, true)?;
            self.start_managed(&desired)?;
            self.interrupt("after-services");
            if let Some(prior) = former
                .as_ref()
                .filter(|a| a.receipt.generation != *id && event != "recover-auto")
            {
                self.point("previous", &prior.receipt.generation)?;
            }
            self.interrupt("after-previous");
            self.confirm(id)?;
            self.audit(event, id, old)?;
            self.complete()
        };
        if let Err(error) = attempt() {
            if safe {
                self.stop_managed()?;
                return Err(error);
            }
            if self.pending()? {
                if self.restore(&tx, hw, true).is_err() {
                    self.audit("service_recovery_required", id, old)?;
                    return fail("service_recovery_required");
                }
                self.audit("activation_reverted", id, old)?;
            }
            return Err(error);
        }
        if self.retain().is_err() {
            self.audit("retention_deferred", id, old)?;
        }
        Ok(())
    }
}
