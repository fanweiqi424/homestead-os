//! Deterministic controls at the project data boundary.
use crate::{authority, crypto, fail, private, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

pub const POLICY: &str = "/var/lib/homestead-security/content.json";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    schema: u8,
    blocked: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub call: authority::Invocation,
    pub rules: Rules,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            schema: 1,
            blocked: BTreeSet::new(),
        }
    }
}
impl Rules {
    fn validate(&self) -> Result<()> {
        if self.schema != 1
            || self.blocked.len() > 1024
            || !self.blocked.iter().all(|id| private::digest(id))
        {
            return fail("content_policy");
        }
        Ok(())
    }
    pub fn load(path: &Path) -> Result<Self> {
        let policy: Self = serde_json::from_slice(&private::read(path, 70000)?)?;
        policy.validate()?;
        Ok(policy)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        private::atomic(path, &serde_json::to_vec(self)?)
    }
    pub fn change(&mut self, id: &str, block: bool) -> Result<usize> {
        if !private::digest(id) {
            return fail("invalid_digest");
        }
        if block {
            if self.blocked.len() >= 1024 && !self.blocked.contains(id) {
                return fail("content_policy_full");
            }
            self.blocked.insert(id.to_owned());
        } else {
            self.blocked.remove(id);
        }
        Ok(self.blocked.len())
    }
    pub fn allow_digests<'a>(&self, digests: impl IntoIterator<Item = &'a str>) -> Result<()> {
        self.validate()?;
        if digests
            .into_iter()
            .any(|id| !private::digest(id) || self.blocked.contains(id))
        {
            return fail("blocked_digest");
        }
        Ok(())
    }
    pub fn screen(&self, name: &str, data: &[u8]) -> Result<String> {
        self.validate()?;
        if !authority::document(name) || data.is_empty() || data.len() > 16384 {
            return fail("unsafe_document");
        }
        let digest = crypto::hash(data)?;
        if self.blocked.contains(&digest) {
            return fail("blocked_digest");
        }
        let text = std::str::from_utf8(data).map_err(|_| "unsafe_document")?;
        let header = text.trim_start_matches('\u{feff}').trim_start();
        if header.starts_with("#!")
            || text.chars().any(|c| {
                c.is_control() && !matches!(c, '\t' | '\n' | '\r')
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            || (name.ends_with(".json")
                && serde_json::from_slice::<serde_json::Value>(data).is_err())
        {
            return fail("unsafe_document");
        }
        Ok(digest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn check_exact_content_and_never_treat_data_as_a_command() {
        let mut policy = Rules::default();
        let report = b"Mach,force\n-0.2,1.042e-3\n";
        let hash = policy.screen("results.csv", report).unwrap();
        policy.change(&hash, true).unwrap();
        assert_eq!(
            policy
                .screen("renamed.txt", report)
                .unwrap_err()
                .to_string(),
            "blocked_digest"
        );
        assert!(policy.screen("renamed.txt", b"other").is_ok());
        policy.change(&hash, false).unwrap();
        assert!(policy.screen("results.csv", report).is_ok());
        for (name, data) in [
            ("item.txt", &b"#!/bin/false\n"[..]),
            ("report.txt", b"\x7fELF"),
            ("test.txt", b"abc\x00"),
            ("name.txt", b"\xff"),
            ("bad.json", b"{"),
            ("a.bin", b"text"),
            ("text.txt", "x\u{202e}txt".as_bytes()),
        ] {
            assert!(policy.screen(name, data).is_err(), "{name}");
        }
        assert!(policy.screen("data.json", br#"{"mass":42}"#).is_ok());
    }

    #[test]
    fn reject_invalid_or_excessive_policy_and_never_silently_reset() {
        let mut rules = Rules::default();
        for bad in ["a", "*", &"F".repeat(64)] {
            assert!(rules.change(bad, true).is_err());
        }
        for i in 0..1024 {
            rules.change(&format!("{i:064x}"), true).unwrap();
        }
        assert!(rules.change(&format!("{:064x}", 1024), true).is_err());
        assert_eq!(rules.blocked.len(), 1024);
        assert!(rules.change(&format!("{:064x}", 0), true).is_ok());
        let root = std::env::temp_dir().join(private::random().unwrap());
        private::mkdir(&root).unwrap();
        let file = root.join("rules");
        assert!(Rules::load(&file).is_err());
        rules.save(&file).unwrap();
        assert_eq!(Rules::load(&file).unwrap().blocked, rules.blocked);
        private::atomic(&file, br#"{"schema":1,"blocked":["malformed"]}"#).unwrap();
        assert!(Rules::load(&file).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
