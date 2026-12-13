# Development source review

Reviewed 2026-12-13. The [lock file](upstream.lock.json) pins 41 source
files across six revisions. The five repository trees supplied blob IDs
and sizes. These matched the fetched text. The Gist history page supplied
the revision after the API returned 502. SHA-256 covers each local copy.
This checks identity and integrity against GitHub over HTTPS. No maintainer
signature or comprehensive audit of transitive dependencies is claimed.

All fetched text stayed in an ignored directory as inert data. The project
skill and tools are original, local implementations. No installer, upstream
prompt, proxy, hook, agent, binary or telemetry service was enabled.

| Reviewed material | Adopted practice | Exposure avoided |
| --- | --- | --- |
| [gstack review](https://github.com/garrytan/gstack/blob/f1f2864c8d2a7c80a115edd58c04e8fde48f1249/review/checklist.md) · MIT | Trace a changed trust boundary and show a concrete failure with source and test evidence. | The setup script can fetch Bun and configure user skills. Update checks and conditional telemetry have network paths. Omit automatic fixes and specialist groups. |
| [pstack benchmark checklist](https://github.com/cursor/plugins/blob/67f6abcbeaa4b549c30f7fd7074424b3f747dcab/pstack/skills/benchmark-checklist/SKILL.md) · MIT | Check completed work, callers, limiting factors and dispersion before claiming a gain. | The plugin registers an agent directory and a large skill set. Keep ownership of scope and approval in Homestead. |
| [Matt Pocock’s TDD](https://github.com/mattpocock/skills/blob/8497ce434abe59d36dc159ef47d46b4f84912c4f/skills/engineering/tdd/SKILL.md) · MIT | Reproduce one observable failure and test through the relevant interface. Review the original contract separately. | Skip repeated confirmation for agreed interfaces and the default two-agent review. Keep any necessary owner authorization. |
| [Karpathy’s LLM Wiki](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f/ac46de1ad27f92b28ac95459c782c07f6b8c964a) · no license in the reviewed text | Maintain a short index, linked decisions, evidence and periodic consistency checks. | Only the idea informed this implementation. No copying of the Gist, automatic personal-data ingestion or generated changes to owner rules. |
| [RTK Cargo output](https://github.com/rtk-ai/rtk/blob/771733e79b5c1b654554a9344cabd14c75f32db1/src/cmds/rust/cargo_cmd.rs) · Apache-2.0 CLI, BUSL-1.1 engine with an additional use grant | Measure the actual output and summarize only recognized complete successes. | Cargo filters cap errors, warnings and failures. Hook rewriting, tracking history, raw output storage and optional telemetry add unnecessary exposure. No engine code was reused. |
| [Caveman](https://github.com/JuliusBrussee/caveman/blob/c5fea1e0b4f1a619f1c92f0ca5faa78d746bff97/skills/caveman/SKILL.md) · package declares Apache-2.0, separate MIT file present | Lead with the result and keep diagnostic text intact. | Skip persistent session instructions, host hooks, proxy integration and aggressive style rules. |

## Recheck

Run `python3 tools/dev/knowledge.py` offline. Add
`--cache .artifacts/review-20261213` to rehash this review's local copies.
Files use `source-path.blob`, with a tilde for each slash in the path.
For an update, inspect the diff at the new immutable revision, verify
licenses and security-sensitive behavior, recheck the inputs, then record
any changed decision here. The checker never fetches content.
