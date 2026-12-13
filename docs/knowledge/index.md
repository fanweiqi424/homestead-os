# Homestead project knowledge

Read the owner's local `AGENTS.md` and [active checklist](../../DEVELOPMENT_STATUS.md)
first. Keep verified results in the [evidence log](../STATUS.md). This index
points to the current sources. An observation in a VM applies only to that VM.

| Question | Start here |
| --- | --- |
| What is built and where does it run? | [Build and boot](../BUILD.md), [hardware](../HARDWARE.md), [signed Core](../CORE.md), [optional SDK](../DEVELOPMENT-TOOLS.md), [Pilot](../PILOT.md) |
| Why these boundaries? | [Decisions and rejected approaches](decisions.md) |
| What changed in performance? | [Benchmarks and work counts](benchmarks.md) |
| Where did validation fail? | [Known defects and reproducers](issues.md) |
| What development practices were reviewed? | [Source review](sources.md) and [pins](upstream.lock.json) |

## Security constraints

The owner's instructions govern permissions. Keep private media and secrets
out of Git. Use the existing non-root builder and disposable offline VMs.
No operation here authorizes physical devices, host disk changes, private
key changes, paid calls, merging or expansion beyond Phase 4.

The [broker](../../native/package/homestead-core/src/src/bin/homestead-broker.rs)
owns delegation. A [Covenant proof](../../native/package/homestead-core/src/src/authority/covenant.rs)
has a bounded lifetime. Workers do not decide permissions. The injected test
simulator is excluded from the installed guest. Check the [builder's Core
scan](../../scripts/builder.py) after every image change.

## Development checks

The [local skill](../../.agents/skills/homestead-development/SKILL.md)
is repository-scoped. Run `python3 tools/dev/check.py` for host regression
checks, `python3 -m unittest discover -s tools/dev -v` for tooling tests,
and `python3 tools/dev/knowledge.py` for local links and commit references.
The full-history checkout supplies those commits. No tool here is installed
in the OS. Keep one authoritative entry for a fact and link to it.
