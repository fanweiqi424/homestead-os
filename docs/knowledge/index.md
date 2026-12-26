# Homestead project knowledge

Read the owner's local `AGENTS.md` and [active checklist](../../DEVELOPMENT_STATUS.md)
first. Keep verified results in the [evidence log](../STATUS.md). This index
points to the current sources. An observation in a VM applies only to that VM.

| Question | Start here |
| --- | --- |
| What is built and where does it run? | [Build and boot](../BUILD.md), [hardware](../HARDWARE.md), [signed Core](../CORE.md), [optional SDK](../DEVELOPMENT-TOOLS.md), [Pilot](../PILOT.md) |
| Why these boundaries? | [Decisions and rejected approaches](decisions.md) |
| How do quotas, checkpoints and audit work? | [Security and recovery](../SECURITY.md) |
| What changed in performance? | [Benchmarks and work counts](benchmarks.md) |
| Where did validation fail? | [Known defects and reproducers](issues.md) |
| What development practices were reviewed? | [Source review](sources.md) and [pins](upstream.lock.json) |
| Which local runtime sources were checked? | [Phase 3–4 dependencies](phase4-sources.md) |
| How does Forge qualify components? | [Source selection and owner controls](../FORGE.md), [reviewed recipes](../../native/package/homestead-core/src/src/forge/recipe.json), [guest checks](../../native/package/homestead-core/src/src/bin/homestead-check/forge.rs) |
| How do I recheck the final pair? | [Eight suites and generation 6 fingerprint](../STATUS.md), [same-image checks](../../scripts/homestead.py) |
| How do I build and check the EFI disks? | [Image recipe, hardware kits, trust and recovery](../EFI.md), [host verifier](../../scripts/efi.py), [firmware-only runner](../../scripts/efi_vm.py) |
| How do I transfer preferences? | [Read-only export, import and rollback](../SETTINGS.md), [schema](../../schemas/settings-v1.json) |
| What can the separate Human profile reuse? | [Local package decision and storage plan](human.md), [upstream catalogue](upstream-catalogue.md) |

## Security constraints

The owner's instructions govern permissions. Keep private media and secrets
out of Git. Use the existing non-root builder and disposable offline VMs.
No operation here authorizes physical devices, host disk changes, private
key changes, paid calls, merging or work beyond Phase 6A.

The [broker](../../native/package/homestead-core/src/src/bin/homestead-broker.rs)
owns delegation. A [Covenant proof](../../native/package/homestead-core/src/src/authority/covenant.rs)
has a bounded lifetime. The [USB path](../../native/package/homestead-core/src/src/authority/media.rs)
requires a separate owner signature. Workers do not decide permissions. The injected test
simulator is excluded from the installed guest. Check the [builder's Core
scan](../../scripts/builder.py) after every image change.

## Development checks

The [local skill](../../.agents/skills/homestead-development/SKILL.md)
is repository-scoped. Run `python3 tools/dev/check.py` for host regression
checks, `python3 -m unittest discover -s tools/dev -v` for tooling tests,
and `python3 tools/dev/knowledge.py` for local links and commit references.
The full-history checkout supplies those commits. No tool here is installed
in the OS. Keep one authoritative entry for a fact and link to it.
