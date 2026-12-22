use super::*;
use crate::catalogue::version;
use std::cmp::Reverse;

type Entry = (String, String, String, String);

// Rank by readiness, match quality and incremental bytes. A numerical
// version breaks ties within the same package. Lexical IDs stabilize output.
#[derive(Eq, PartialEq, Ord, PartialOrd)]
struct Rank(u8, u8, u64, String, Reverse<[u32; 3]>);

fn relevance(value: &str, query: &str) -> Option<u8> {
    let text = value.to_ascii_lowercase();
    if text == query {
        Some(0)
    } else if text.starts_with(query) {
        Some(1)
    } else if text.contains(query) {
        Some(2)
    } else {
        None
    }
}

impl Context {
    pub(super) fn discover(&self, pins: &[Recipe], hw: &Hardware, query: &str) -> Result<Value> {
        if !homestead_core::authority::search_query(query) {
            return fail("invalid_query");
        }
        let query = query.to_ascii_lowercase();
        let data = read_file(&self.base.join("forge/upstreams.json"), 131072)?;
        let index = crypto::hash(&data)?;
        if pins.iter().any(|p| p.index_sha256 != index) {
            return fail("upstream_index");
        }
        let entries: Vec<Entry> = serde_json::from_slice(&data)?;
        let active = self.current(hw, true)?;
        let mut cat = self.catalogue()?;
        let mut approvals = Catalogue::default();
        approvals.load(&self.base.join("forge"), &self.keys)?;
        let mut cached = Names::new();
        for pin in pins {
            let approved = pin.take_approval(&mut approvals)?;
            if let Some(local) = cat.packages.get(&pin.component) {
                if local.digest != approved.digest {
                    return fail("approval_mismatch");
                }
                cached.insert(pin.component.clone());
            } else {
                cat.packages.insert(pin.component.clone(), approved);
            }
        }
        if !approvals.packages.is_empty() {
            return fail("approval_mismatch");
        }
        let mut candidates = Vec::new();
        let mut hits = Vec::new();
        for (name, url, purpose, priority) in entries {
            let quality =
                relevance(&name, &query).or_else(|| relevance(&purpose, &query).map(|_| 3));
            if let Some(quality) = quality {
                let start = hits.len();
                for pin in pins
                    .iter()
                    .filter(|p| p.project == name && p.homepage == url)
                {
                    hits.push((
                        !active.receipt.packages.contains_key(&pin.component),
                        quality,
                        pin.component.clone(),
                    ));
                }
                if hits.len() != start {
                    continue;
                }
                candidates.push((
                    Rank(5, quality, 0, name.clone(), Reverse([0; 3])),
                    json!({"id":name,"url":url,"purpose":purpose,"priority":priority,
                    "status":"review_required","eligible":false}),
                ));
            }
        }
        for (id, p) in &cat.packages {
            let m = &p.manifest;
            if let Some(quality) = m
                .capabilities
                .iter()
                .chain([&m.name, id])
                .filter_map(|s| relevance(s, &query))
                .min()
            {
                hits.push((
                    !active.receipt.packages.contains_key(id),
                    quality,
                    id.clone(),
                ));
            }
        }
        // Bound solver work independently of catalogue size.
        hits.sort();
        let mut seen = Names::new();
        hits.retain(|(_, _, id)| seen.insert(id.clone()));
        let truncated = hits.len() > 64;
        for (_, quality, id) in hits.into_iter().take(64) {
            let p = cat.package(&id)?;
            let m = &p.manifest;
            let reviewed = pins.iter().find(|pin| pin.component == id);
            let installed = active.receipt.packages.get(&id) == Some(&p.digest);
            let mut roots = active.receipt.selection.roots.clone();
            roots.insert(id.clone());
            let plan = cat.resolve(roots, hw);
            let mut cost = 0;
            let (rank, status) = if installed {
                (0, "active".into())
            } else if !hw.compatible(m) {
                (6, "incompatible_hardware".into())
            } else if reviewed.is_some_and(|p| !cat.packages.contains_key(&p.source)) {
                (3, "source_required".into())
            } else {
                match plan {
                    Err(e) => (6, homestead_core::code(e.as_ref())),
                    Ok(plan) => {
                        cost = plan.bytes.saturating_sub(active.plan.bytes);
                        if let Some(pin) = reviewed {
                            pin.check_source(cat.package(&pin.source)?, true)?;
                            if cached.contains(&id) {
                                (1, "cached".into())
                            } else {
                                (2, "build_required".into())
                            }
                        } else if matches!(m.kind.as_str(), "tool" | "library") {
                            (4, "signed_only".into())
                        } else {
                            (6, "core_only".into())
                        }
                    }
                }
            };
            let mut value = json!({"id":id,"status":status,"kind":m.kind,"eligible":reviewed.is_some() && rank<4,
                "capabilities":m.capabilities,"dependencies":m.dependencies,"added_bytes":cost,
                "manifest_sha256":p.digest});
            if let Some(pin) = reviewed {
                value["provenance"] = json!({"project":pin.project,"url":pin.archive_url,
                    "archive_sha256":pin.archive_sha256,"license":pin.license,
                    "build_dependency":pin.sdk,"binary_bytes":pin.binary_bytes});
            }
            candidates.push((
                Rank(
                    rank,
                    quality,
                    cost,
                    m.name.clone(),
                    Reverse(version(&m.version)?),
                ),
                value,
            ));
        }
        candidates.sort_by(|a, b| a.0.cmp(&b.0));
        let more = truncated || candidates.len() > 16;
        let rows: Vec<_> = candidates.into_iter().take(16).map(|(_, v)| v).collect();
        Ok(json!({"generation":active.receipt.generation,"candidates":rows,"truncated":more}))
    }
}
