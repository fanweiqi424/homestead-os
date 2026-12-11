# Homestead OS development status

Updated: 2026-12-11. Branch: `dev/phase2-build-discovery`.

## Current objective

Complete the bounded Phase 2 prerequisite: a repeatable, pinned, incremental
build/sync/VM test workflow and the first read-only hardware inventory engine.
The authoritative backlog is `AGENTS.md`. Detailed evidence is in
[`docs/STATUS.md`](docs/STATUS.md).

## Milestones

- [x] Read the full development plan; inspect checkout, baseline tag, host and builder.
- [x] Create a development branch; preserve the untracked user-owned `AGENTS.md`.
- [x] Verify cached Buildroot archive checksum/signature and extracted source files.
- [x] Implement and unit-test safe bootstrap, sync, incremental build and test entry points.
- [x] Validate workflow against the existing builder (milestone 1).
- [ ] Implement versioned hardware discovery with privacy and failure-state tests.
- [ ] Compile, rebuild incrementally and run automated QEMU integration tests.
- [ ] Commit milestone 2 and record the next bounded objective.

## Verified environment

Baseline commit `0063c79`; tag `v0.1.0-baseline` present. Origin matches the
intended repository; remote upload and visibility have not been checked.
Docker `homestead-builder` is running as Ubuntu 24.04.5 with user `builder`
(UID 1001), volume `qilin-build`, 12 CPUs, 19998 MiB RAM, 4095 MiB swap and
684 GiB available. No active build was observed. Mac is x86_64, 16 logical CPUs,
32 GiB RAM, on AC power;
QEMU 11.1.1 and Python 3.13.1 are available. No host installations performed.

## Tests and outstanding issues

- Cached Buildroot 2025.02.20: SHA256 and GPG signed checksum verified;
  all 14,985 archive files match the extracted source tree.
- Buildroot uses an in-tree `.config`, not `output/.config`.
- Live configuration contains private local authentication; values were not printed.
- Target inventory utility paths exist; runtime behavior awaits guest tests.
- Eight workflow unit tests and Python byte-compilation passed.
- Offline incremental Buildroot build passed with eight jobs; local authentication
  preservation verified. No downloads or toolchain clean were required.
- Complete QEMU HVF smoke passed: 16 checks, zero failed services, PostgreSQL,
  scientific imports/solve, cgroup v2/BPF setting and clean shutdown; 63.33 s
  total VM lifetime (not a boot-time benchmark).
- Initial VM result parsing failed on terminal formatting; fixed with regression
  coverage and a passing full workflow rerun.
- Bit-identical clean rebuilds, physical hardware and production security remain unvalidated.
- Both files in each recovery checkpoint passed SHA256 revalidation; untouched.

## Next action

Complete the hardware inventory increment, build it into the target and validate
root/unprivileged execution, utility behavior and privacy in a disposable QEMU VM.
