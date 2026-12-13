//! The offline profile owns one inet table. No operation flushes other rules.
use super::command;
use homestead_core::{fail, Result};
use serde_json::{json, Value};
const NFT: &str = "/usr/sbin/nft";
const TABLE: &str = "homestead_offline";
const POLICY: &str = r#"table inet homestead_offline {
    chain input { type filter hook input priority 0; policy drop; iifname "lo" accept counter drop }
    chain output { type filter hook output priority 0; policy drop; oifname "lo" accept counter drop }
    chain forward { type filter hook forward priority 0; policy drop; counter drop }
}"#;

fn matches_policy(list: &str) -> bool {
    list.split_whitespace().eq(POLICY.split_whitespace())
}
fn transaction(replace: bool) -> String {
    let mut text = String::new();
    if replace {
        text.push_str(&format!("delete table inet {TABLE}\n"));
    }
    text.push_str(&format!("create table inet {TABLE}\n"));
    for chain in ["input", "output", "forward"] {
        text.push_str(&format!("add chain inet {TABLE} {chain} {{ type filter hook {chain} priority 0; policy drop; }}\n"));
        if chain != "forward" {
            let field = if chain == "input" {
                "iifname"
            } else {
                "oifname"
            };
            text.push_str(&format!(
                "add rule inet {TABLE} {chain} {field} \"lo\" accept\n"
            ));
        }
        text.push_str(&format!("add rule inet {TABLE} {chain} counter drop\n"));
    }
    text
}
fn snapshot() -> Result<String> {
    let data = command(NFT, &["-s", "-n", "list", "table", "inet", TABLE], None)
        .map_err(|_| "firewall_unavailable")?;
    Ok(String::from_utf8(data)?)
}
pub(super) fn status() -> Result<Value> {
    if !matches_policy(&snapshot()?) {
        return fail("firewall_drift");
    }
    Ok(json!({"table":TABLE,"family":"inet","loopback":true,
        "input":"drop","output":"drop","forward":"drop"}))
}
pub(super) fn install(repair: bool) -> Result<Value> {
    let existing = snapshot();
    if let Ok(list) = &existing {
        if matches_policy(list) {
            return status();
        }
        if !repair {
            return fail("firewall_drift");
        }
    }
    // nft commits the entire batch as a single transaction. A failed
    // create or replacement leaves the prior ruleset unchanged.
    command(
        NFT,
        &["-f", "-"],
        Some(transaction(existing.is_ok()).as_bytes()),
    )
    .map_err(|_| "firewall_install")?;
    status()
}

#[cfg(test)]
mod tests {
    use super::*;
    const SNAPSHOT: &str = r#"table inet homestead_offline {
        chain input {
            type filter hook input priority 0; policy drop;
            iifname "lo" accept
            counter drop
        }
        chain output {
            type filter hook output priority 0; policy drop;
            oifname "lo" accept
            counter drop
        }
        chain forward {
            type filter hook forward priority 0; policy drop;
            counter drop
        }
    }"#;

    #[test]
    fn reject_any_rule_or_hook_drift() {
        assert!(matches_policy(SNAPSHOT));
        for bad in [
            SNAPSHOT.replace("drop;", "accept;"),
            SNAPSHOT.replace("\"lo\"", "\"eth0\""),
            SNAPSHOT.replace("priority 0", "priority 1"),
            SNAPSHOT.replace("counter drop", "accept"),
            SNAPSHOT.replace("counter drop", "counter drop accept"),
            String::new(),
        ] {
            assert!(!matches_policy(&bad));
        }
    }
    #[test]
    fn only_manage_our_three_fixed_chains() {
        let initial = transaction(false);
        let replacement = transaction(true);
        assert!(!initial.contains("delete"));
        assert_eq!(
            replacement,
            format!("delete table inet homestead_offline\n{initial}")
        );
        assert_eq!(initial.matches("policy drop;").count(), 3);
        assert_eq!(initial.matches("counter drop").count(), 3);
        assert_eq!(initial.matches("accept").count(), 2);
        assert!(!replacement.contains("flush"));
        assert!(replacement
            .lines()
            .all(|s| s.contains(" inet homestead_offline")));
    }
}
