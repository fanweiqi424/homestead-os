use super::*;
use homestead_core::{
    audit::Journal,
    resources::{Limits, Plan as Budget},
    sandbox::{self, Role},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn budget(limits: Limits) -> Result<Budget> {
    if limits.render.is_some()
        || limits.memory_mib > 512
        || limits.tasks > 32
        || limits.runtime_seconds > 120
        || limits.cpu_percent > 50
        || limits.reserve_mib < 256
    {
        return fail("forge_limits");
    }
    let mut plan = limits.plan()?;
    plan.cpu_quota = plan.cpu_quota.min(100);
    Ok(plan)
}

// The exact SDK manifest is pinned, but a C build needs neither Rust nor
// CMake nor C++ headers. The compiler sees only this read-only projection.
fn input(prefix: &str, path: &str) -> bool {
    path.starts_with(prefix)
        || matches!(path, "sdk/bin/gcc" | "sdk/bin/as" | "sdk/bin/ld")
        || path.starts_with("sdk/x86_64-homestead-linux-gnu/sysroot/")
        || path.starts_with("sdk/x86_64-homestead-linux-gnu/bin/")
        || path.starts_with("sdk/lib/gcc/")
        || (path.starts_with("sdk/libexec/gcc/") && !path.ends_with("cc1plus"))
        || matches!(
            path,
            "sdk/lib/libmpc.so.3"
                | "sdk/lib/libmpfr.so.6"
                | "sdk/lib/libgmp.so.10"
                | "sdk/lib/libz.so.1"
                | "sdk/lib/libzstd.so.1"
        )
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    job: String,
    plan_sha256: String,
    phase: String,
    generation: String,
    error: Option<String>,
}

fn state(dir: &Path) -> Result<State> {
    Ok(serde_json::from_slice(&private::read(
        &dir.join("status"),
        2048,
    )?)?)
}
impl State {
    fn save(&self, dir: &Path) -> Result<()> {
        private::atomic(&dir.join("status"), &serde_json::to_vec(self)?)
    }
    fn cancellable(&self) -> bool {
        matches!(self.phase.as_str(), "staging" | "compiling" | "testing")
    }
}

struct Job {
    dir: PathBuf,
    state: State,
    deadline: Instant,
    budget: Budget,
}
impl Job {
    fn check(&self) -> Result<()> {
        if Instant::now() >= self.deadline {
            return fail("forge_timeout");
        }
        let current = state(&self.dir)?;
        if current.job != self.state.job || current.phase == "cancelling" {
            return fail("owner_cancelled");
        }
        if current.phase != self.state.phase {
            return fail("forge_state");
        }
        Ok(())
    }
    // Serialize a cancel request with the change to publishing. No
    // cancellation can be acknowledged across the transaction boundary.
    fn phase(&mut self, phase: &str) -> Result<()> {
        let _guard = private::lock(&self.dir.join("control"))?;
        self.check()?;
        self.state.phase = phase.into();
        self.state.save(&self.dir)
    }
    fn qualify(
        &mut self,
        ctx: &Context,
        plan: &Resolved,
        pin: &Recipe,
    ) -> Result<(Vec<u8>, Value)> {
        let mut stats = Value::Null;
        let binary = if let Some(build) = &plan.build {
            let prefix = pin.prefix();
            let (_stage, staged) = ctx.stage_inputs(
                &plan.cat,
                build,
                |path| input(&prefix, path),
                || self.check(),
            )?;
            self.phase("compiling")?;
            let start = Instant::now();
            let result = sandbox::run_with(
                None,
                Role::ForgeBuild,
                pin.component.as_bytes().to_vec(),
                &self.budget,
                || self.check(),
            )?;
            let (header, binary) = result.split_first_chunk::<8>().ok_or("invalid_build")?;
            let peak = u64::from_le_bytes(*header);
            if !(1..=(self.budget.memory_mib << 20)).contains(&peak) {
                return fail("invalid_build");
            }
            stats = json!({"peak_bytes":peak,"elapsed_us":start.elapsed().as_micros() as u64,
                         "staged_bytes":staged});
            binary.to_vec()
        } else {
            let package = plan.cat.package(&pin.component)?;
            read_file(
                &package.source.join("objects").join(&pin.binary_sha256),
                pin.binary_bytes,
            )?
        };
        pin.verify_binary(&binary)?;
        self.phase("testing")?;
        let mut payload = format!("{}\n", pin.component).into_bytes();
        payload.extend_from_slice(&binary);
        let trial = sandbox::run_with(None, Role::ForgeTest, payload, &self.budget, || {
            self.check()
        })?;
        let benchmark = worker::validate(pin, &trial, &self.budget)?;
        Ok((
            binary,
            json!({"component":pin.component,"plan_sha256":self.state.plan_sha256,
            "job":self.state.job,"reused":plan.reuse,"build":stats,"benchmark":benchmark,
            "binary_sha256":pin.binary_sha256,"binary_bytes":pin.binary_bytes,
            "archive_sha256":pin.archive_sha256,"limits":self.budget,
            "added_bytes":plan.runtime.bytes.saturating_sub(plan.active.plan.bytes)}),
        ))
    }
}

impl Context {
    pub(super) fn forge_status(&self) -> Result<Value> {
        let dir = self.state.join("forge");
        if !dir.try_exists()? {
            return Ok(json!({"phase":"idle"}));
        }
        private::directory(&dir, unsafe { libc::geteuid() }, true)?;
        if !dir.join("status").try_exists()? {
            return Ok(json!({"phase":"idle"}));
        }
        let mut current = state(&dir)?;
        if current.cancellable() || matches!(current.phase.as_str(), "cancelling" | "publishing") {
            // No live writer can still complete this recorded operation.
            if private::shared(&self.state.join("store.lock")).is_ok() {
                current.phase = "interrupted".into();
            }
        }
        Ok(serde_json::to_value(current)?)
    }
    pub(super) fn cancel_forge(&self, job: &str) -> Result<Value> {
        if !private::digest(job) {
            return fail("invalid_job");
        }
        let dir = self.state.join("forge");
        private::directory(&dir, unsafe { libc::geteuid() }, true)?;
        let _guard = private::lock(&dir.join("control"))?;
        let mut current = state(&dir)?;
        if current.job != job
            || !current.cancellable()
            || private::shared(&self.state.join("store.lock")).is_ok()
        {
            return fail("not_cancellable");
        }
        current.phase = "cancelling".into();
        current.save(&dir)?;
        Ok(json!({"job":job,"cancel_requested":true}))
    }
    pub(super) fn integrate(
        &self,
        pin: &Recipe,
        hw: &Hardware,
        expected: &str,
        id: String,
        limits: Limits,
    ) -> Result<Value> {
        if !private::digest(&id) || !private::digest(expected) {
            return fail("invalid_job");
        }
        let budget = budget(limits)?;
        self.screen_forge(pin)?;
        let _lock = self.lock(Operation::Components)?;
        let plan = self.resolve_forge(pin, hw)?;
        if plan.fingerprint(pin)? != expected {
            return fail("stale_plan");
        }
        let previous = plan.active.receipt.generation.clone();
        if plan.active.receipt.selection == plan.selection {
            return Ok(json!({"generation":previous,"changed":false,"reused":true}));
        }
        let dir = self.state.join("forge");
        private::mkdir(&dir)?;
        let mut journal = Journal::open(&dir.join("audit"))?;
        let mut job = Job {
            dir,
            state: State {
                job: id,
                plan_sha256: expected.into(),
                phase: "staging".into(),
                generation: previous.clone(),
                error: None,
            },
            deadline: Instant::now() + Duration::from_secs(u64::from(budget.runtime_seconds)),
            budget,
        };
        {
            let _control = private::lock(&job.dir.join("control"))?;
            if job.dir.join("status").try_exists()? && state(&job.dir)?.job == job.state.job {
                return fail("duplicate_job");
            }
            journal.event(
                "forge_start",
                &job.state.job,
                &serde_json::to_vec(&(expected, &job.budget))?,
            )?;
            job.state.save(&job.dir)?;
        }
        let outcome = (|| -> Result<Value> {
            let (binary, mut report) = job.qualify(self, &plan, pin)?;
            self.screen_forge(pin)?;
            journal.event(
                "forge_qualified",
                &job.state.job,
                &serde_json::to_vec(&report)?,
            )?;
            job.phase("publishing")?;
            if !plan.reuse {
                self.cache_result(&plan.cat, &pin.component, &binary)?;
            }
            // Reload the independently copied and signed cache. No reference to
            // a worker's scratch space can be published in a generation.
            let cat = self.catalogue()?;
            for name in &plan.runtime.order {
                if cat.package(name)?.digest != plan.cat.package(name)?.digest {
                    return fail("manifest_changed");
                }
            }
            let result = self.commit(plan.selection, &cat, hw, Some(&previous), "forge")?;
            report["changed"] = json!(true);
            report["generation"] = result["generation"].clone();
            report["previous"] = json!(previous);
            Ok(report)
        })();
        match outcome {
            Ok(mut report) => {
                job.state.phase = "committed".into();
                job.state.generation = report["generation"]
                    .as_str()
                    .ok_or("invalid_generation")?
                    .into();
                // Core has committed and journaled activation. Never report
                // an unchanged system if secondary evidence storage fills up.
                let recorded = journal
                    .event(
                        "forge_commit",
                        &job.state.job,
                        &serde_json::to_vec(&report)?,
                    )
                    .is_ok();
                let saved = job.state.save(&job.dir).is_ok();
                report["evidence_saved"] = json!(recorded && saved);
                Ok(report)
            }
            Err(e) => {
                let code = homestead_core::code(e.as_ref());
                job.state.phase = if code == "owner_cancelled" {
                    "cancelled"
                } else {
                    "failed"
                }
                .into();
                job.state.error = Some(code.clone());
                job.state.save(&job.dir)?;
                journal.event("forge_abort", &job.state.job, code.as_bytes())?;
                Err(e)
            }
        }
    }
    pub(super) fn undo_forge(
        &self,
        pins: &[Recipe],
        hw: &Hardware,
        generation: &str,
    ) -> Result<Value> {
        let _lock = self.lock(Operation::Recovery)?;
        let active = self.current(hw, false)?;
        if active.receipt.generation != generation {
            return fail("stale_generation");
        }
        let previous = self.pointer("previous")?.ok_or("no_previous_generation")?;
        let prior = self.inspect(&previous, hw, true)?;
        let mut expected = prior.receipt.selection;
        let mut added = active.receipt.selection.roots.difference(&expected.roots);
        let component = added.next().ok_or("unrelated_generation")?;
        let pin = select(pins, component).map_err(|_| "unrelated_generation")?;
        if added.next().is_some()
            || active.receipt.previous.as_deref() != Some(previous.as_str())
            || !expected.roots.insert(pin.component.clone())
            || expected != active.receipt.selection
            || active.receipt.packages.get(&pin.component) != Some(&pin.approval(self)?.digest)
        {
            return fail("unrelated_generation");
        }
        self.rollback_locked(hw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_build_ceiling_and_compiler_projection() {
        let mut limits = Limits::default();
        assert!(budget(limits.clone()).is_err());
        limits.memory_mib = 256;
        limits.runtime_seconds = 121;
        assert!(budget(limits.clone()).is_err());
        limits.runtime_seconds = 90;
        limits.reserve_mib = 128;
        assert!(budget(limits).is_err());
        for name in [
            "sdk/bin/cargo",
            "sdk/bin/rustc",
            "sdk/bin/g++",
            "sdk/lib/rustlib/a",
            "services/demo",
            "share/forge/openblas/kernel/x86_64/ddot.c",
        ] {
            assert!(!input("share/forge/gmp/", name));
        }
        for name in [
            "sdk/bin/gcc",
            "sdk/lib/gcc/include/a",
            "share/forge/gmp/mini-gmp/binomial.c",
        ] {
            assert!(input("share/forge/gmp/", name));
        }
    }
}
