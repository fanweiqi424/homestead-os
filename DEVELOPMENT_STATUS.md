# Homestead OS development status

Updated 2026-12-13 on `dev/native-rewrite`. The owner authorized incremental commits
and pushes to this development branch. Keep `main` and the recovery resources intact.

## Resume order

The overnight session did not run. Work resumed at `ce6ca3d` with the existing
Core validation changes, including the untracked Rust recovery tests. Keep
the local owner instructions in `AGENTS.md` out of Git. Follow the evidence
in [STATUS](docs/STATUS.md) and stop before Phase 5. The
[project index](docs/knowledge/index.md) links decisions, constraints,
benchmarks, known defects and the development source review.

1. Phase 2 accepted on the existing Core image. Verified `boot-003` stays
   private. GitHub confirmed the development branch through `54da5b2`.
2. [Pilot](docs/PILOT.md) passed the expanded 18-check VM suite on
   `edd1bea1`, including interruption, resume, removal, process cleanup and
   loopback HTTPS. Recheck after Phase 4 changes. No physical devices or paid calls.
3. Exercise owner allocations, encrypted storage, verified boot and recovery
   on disposable VM media. Test isolation, audit, integrity and firewall
   enforcement. Keep physical deployment and owner keys outside the work.

## Active milestones

1. Native migration, pushed as `8f61ec9`. Buildroot cross-compile, all 30 tests, Rust diagnostic
   projection, ASan/UBSan, 34 QEMU checks and three full VM inventory schema
   validations passed. See [migration evidence](docs/NATIVE-MIGRATION.md).
2. Core infrastructure. Signed catalogue and resolver (`610656b`), verified active
   capabilities and transaction engine (`94e4bf9`), signed profiles, first boot,
   service and configuration management, and component recovery (`39e18e6`)
   passed 44 engineering guest checks. The optional development SDK passed
   48 checks including an unprivileged guest rebuild of both native commands.
   The Pilot interface denies all requests. See [Core](docs/CORE.md) and
   [development tools](docs/DEVELOPMENT-TOOLS.md). The new trust-directory
   checks and rollover pass in the 68-case builder suite.
3. Core consolidation in `b839dd9`. The isolated Core defaults to `build/core_defconfig`.
   The isolated image passed the Python-free scan, 40 offline smoke checks,
   three inventory validations and three benchmark boots. It occupies
   92.08 MiB before first boot. Median idle memory was 189.64 MiB and
   median multi-user entry was 2.301 seconds. No busy ticks were observed
   out of 6,000. Profile isolation and release trust are in `2d92356`.
   Bounded storage and activation recovery are in `ce6ca3d`. The separate
   SDK passed 46 guest checks including the CMake and CTest rebuild.

### Acceptance checklist

- [x] Establish a three-boot engineering reference and identify the CMake ABI failure.
- [x] Initialize protected release trust with the pinned prior image verification key.
- [x] Validate rebuild continuity and explicit rollover on temporary keys.
- [x] Validate payload reuse, retention, capacity and reserves in the Linux fixture.
- [x] Exercise lost metadata, partial activation and interrupted transactions in the fixture.
- [x] Verify these cases against live systemd in QEMU.
- [x] Run Core, SDK and three-boot recovery checks on the consolidated image.
- [x] Measure Core installed size, RAM, CPU and boot latency.
- [x] Export verified media and retire only confirmed disposable copies.
- [x] Publish validated development commits with Pilot disabled for Phase 2.

### Phase 3 checks

- [x] Typed tool, task and policy contract, independent decision logic and
  fresh Ed25519 challenge on the simulated transport in Linux unit tests.
- [x] Unprivileged adapters, owner controls, persistent state and evidence.
- [x] Live guest isolation, owner decisions and removal during work.
- [ ] Revalidate and publish the integrated Python-free guest.

No USB presence check grants access. No private Covenant key is stored.

### Phase 4 checks

- [x] Encrypted workspace, owner quota changes, lock, checkpoint, restore
  and offline firewall enforcement passed 25 checks on `9237872c`.
- [x] Verify integrity, damaged blocks and safe recovery on signed VM media.
- [x] Exercise content checks, emergency lock and a constrained
  independent security assessment. All 32 guest checks passed on `0519f6bb`.
- [ ] Rehearse recovery with an unusable encrypted checkpoint and across guest restarts.
- [ ] Rerun the integrated acceptance matrix and publish the development branch.

## Historical Python milestone

Updated: 2026-12-11. Branch: `dev/phase2-build-discovery`.

## Current objective

Completed the bounded Phase 2 prerequisite: a repeatable, pinned, incremental
build/sync/VM test workflow and the first read-only hardware inventory engine.
The authoritative backlog is `AGENTS.md`. Detailed evidence is in
[`docs/STATUS.md`](docs/STATUS.md).

## Milestones

- [x] Read the full development plan; inspect checkout, baseline tag, host and builder.
- [x] Create a development branch; preserve the untracked user-owned `AGENTS.md`.
- [x] Verify cached Buildroot archive checksum/signature and extracted source files.
- [x] Implement and unit-test safe bootstrap, sync, incremental build and test entry points.
- [x] Validate workflow against the existing builder; committed as `60007d3`.
- [x] Implement versioned hardware discovery with privacy and failure-state tests.
- [x] Compile, rebuild incrementally and run automated QEMU integration tests.
- [x] Validate isolated fresh-source bootstrap, including safe target symlinks.
- [x] Record milestone 2 validation and the next bounded objective in this commit.

## Verified environment

Baseline commit `0063c79`; tag `v0.1.0-baseline` present. Origin matches the
intended repository; remote upload and visibility have not been checked.
Docker `homestead-builder` is running as Ubuntu 24.04.5 with user `builder`
(UID 1001), volume `qilin-build`, 12 CPUs, 19998 MiB RAM, 4095 MiB swap and
684 GiB available. No active build was observed. Mac is x86_64, 16 logical CPUs,
32 GiB RAM, on AC power. QEMU 11.1.1 and Python 3.13.1 are available.
No host installations performed. All initiated build/VM/test processes completed;
there is no pending or stalled process to poll.

## Tests and outstanding issues

- Cached Buildroot 2025.02.20: SHA256 and GPG signed checksum verified;
  all 14,985 archive files match the extracted source tree.
- Buildroot uses an in-tree `.config`, not `output/.config`.
- Live configuration contains private local authentication; values were not printed.
- Fifteen hardware fixture/safety tests and eleven workflow tests passed (26 total);
  Python byte-compilation passed. JSON Schema Draft
  2020-12 validation passed against a populated fixture.
- Offline incremental Buildroot build passed with eight jobs; local authentication
  preservation verified. No downloads or toolchain clean were required.
- Final QEMU HVF integration passed: 29 checks, zero failed services, PostgreSQL,
  scientific imports/solve, cgroup v2/BPF setting, root and unprivileged discovery,
  CPU/memory/storage/PCI checks and clean shutdown; 63.68 s total VM lifetime
  (not a boot-time benchmark). Discovery took 0.259 s as root and 0.155 s as
  `nobody` in this one run; unprivileged dmidecode reported permission denied.
- Initial VM result parsing failed on terminal formatting; fixed with regression
  coverage and a passing full workflow rerun.
- Preliminary hardware VM test passed CPU/memory/storage/PCI/tool and root/user
  checks; an overly strict interface-list assertion failed. The offline check now
  permits software tunnel devices while requiring no hardware-backed NIC.
- Docker's global context changed externally to an empty Colima context; the
  original Docker Desktop builder is intact. `--docker-context desktop-linux`
  selects it explicitly without changing host settings.
- Final build/VM validation passed for revision
  `0cebf023834b1de96f5aee23d67e091763a2305b7c0e23091fd13fa381e1b810`.
- `lsusb` and `sensors` ran but returned status unknown in the VM; physical
  USB/sensor support remains unvalidated. SMART/NVMe/lshw/udev checks were versions only.
- Fresh-source bootstrap passed in an isolated builder scratch directory. Fixed
  rejection of legitimate target-root symlinks and duplicate archive directories;
  extraction never writes through archived symlinks. This extraction-only fix
  was tested after the passing VM run; target code and images did not change.
- Bit-identical clean rebuilds, physical hardware and production security remain unvalidated.
- Both files in each recovery checkpoint passed SHA256 revalidation; untouched.
