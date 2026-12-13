//! An optional, isolated model sees bounded counters. It cannot lower deterministic
//! risk, authorize a tool, modify policy or supply executable output.
use super::{firewall, vault, WORK};
use homestead_core::{
    audit::Journal,
    authority::Adapter,
    content, fail, private,
    sandbox::{self, Role},
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

const SETTINGS: &str = "/etc/homestead/advisor.json";
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
enum Level {
    Normal,
    Review,
    Alert,
}

#[derive(Serialize)]
struct Signals {
    firewall_ok: bool,
    policy_ok: bool,
    recent_failures: u16,
    content_denials: u16,
    revocations: u16,
    workspace_locked: bool,
}
impl Signals {
    fn floor(&self) -> Level {
        if !self.firewall_ok || !self.policy_ok {
            Level::Alert
        } else if self.recent_failures > 0 || self.content_denials > 0 || self.revocations > 0 {
            Level::Review
        } else {
            Level::Normal
        }
    }
    fn collect(journal: &Journal) -> Result<Self> {
        let mut signals = Self {
            firewall_ok: firewall::status().is_ok(),
            policy_ok: content::Rules::load(Path::new(content::POLICY)).is_ok(),
            recent_failures: journal.recent("security_failed")?,
            content_denials: 0,
            revocations: 0,
            workspace_locked: vault::active().is_err(),
        };
        if !signals.workspace_locked {
            let base = Path::new(WORK).join(".control/pilot");
            for name in ["audit", "owner-audit"] {
                let path = base.join(name);
                if path.try_exists()? {
                    private::directory(&base, 0, true)?;
                    private::directory(&path, 0, true)?;
                    let j = Journal::open(&path)?;
                    signals.content_denials += j.recent("content_denied")?;
                    signals.revocations += j.recent("revoked")?;
                }
            }
        }
        Ok(signals)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Advice {
    level: Level,
}
fn parse(bytes: &[u8]) -> Result<Level> {
    if bytes.len() > 128 {
        return fail("advice_size");
    }
    Ok(serde_json::from_slice::<Advice>(bytes)?.level)
}
fn decide(signals: &Signals, suggestion: Option<Level>) -> Level {
    signals.floor().max(suggestion.unwrap_or(Level::Normal))
}
fn advisory(signals: &Signals) -> Result<Option<Level>> {
    let path = Path::new(SETTINGS);
    if !path.try_exists()? && !path.is_symlink() {
        return Ok(None);
    }
    private::directory(path.parent().ok_or("advisor_path")?, 0, false)?;
    let adapter: Adapter = serde_json::from_slice(&private::read(path, 4096)?)?;
    adapter.validate()?;
    if !matches!(adapter, Adapter::Local { .. }) {
        return fail("advisor_local_only");
    }
    let request = serde_json::to_vec(&json!({"adapter":adapter,"context":signals}))?;
    let reply = sandbox::run(None, Role::Advisor, request, || Ok(()))?;
    Ok(Some(parse(&reply)?))
}
pub(super) fn run(journal: &Journal) -> Result<Value> {
    let signals = Signals::collect(journal)?;
    let result = advisory(&signals);
    let state = match &result {
        Ok(None) => "disabled",
        Ok(Some(_)) => "evaluated",
        Err(_) => "rejected",
    };
    let advice = result.ok().flatten();
    let mut level = decide(&signals, advice);
    if state == "rejected" {
        level = level.max(Level::Review);
    }
    Ok(
        json!({"signals":signals,"minimum":signals.floor(),"advisor":state,
        "suggestion":advice,"level":level,"actions":[]}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn advisory_can_escalate_attention_but_never_clear_a_finding() {
        let mut s = Signals {
            firewall_ok: true,
            policy_ok: true,
            recent_failures: 0,
            content_denials: 0,
            revocations: 0,
            workspace_locked: false,
        };
        assert_eq!(s.floor(), Level::Normal);
        s.content_denials = 1;
        assert_eq!(s.floor(), Level::Review);
        assert_eq!(decide(&s, Some(Level::Normal)), Level::Review);
        assert_eq!(decide(&s, Some(Level::Alert)), Level::Alert);
        s.firewall_ok = false;
        assert_eq!(decide(&s, None), Level::Alert);
        assert_eq!(decide(&s, Some(Level::Normal)), Level::Alert);
        s.firewall_ok = true;
        s.policy_ok = false;
        assert_eq!(decide(&s, Some(Level::Review)), Level::Alert);
    }
    #[test]
    fn a_model_has_no_action_or_permission_channel() {
        for body in [
            r#"{"level":"normal","approved":true}"#,
            r#"{"level":"alert","tool":"publish"}"#,
            r#"{"level":"normal","level":"alert"}"#,
            r#"{"level":"allow"}"#,
            "[]",
            "null",
        ] {
            assert!(parse(body.as_bytes()).is_err());
        }
        assert_eq!(parse(br#"{"level":"review"}"#).unwrap(), Level::Review);
    }
}
