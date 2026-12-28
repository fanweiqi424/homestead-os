# Homestead OS development status

## Current result

The [compact EFI candidate](docs/STATUS.md#compact-efi-results) passed
30/30 functional firmware cases across MacBook T2 and Lupercal. Both
editions met the 1 GB export limit. **The sub-second performance target
failed on all six normal USB starts.** The full acceptance command
therefore returns a nonzero exit. The compact generic build remains
untested. Physical MacBook and Lupercal validation are pending.

## Phase 6A — Universal EFI boot and temporary Apple hardware kit

The [original EFI checkpoint](docs/STATUS.md#phase-6a-final-editions-2026-12-26-utc)
met its 15 virtual acceptance criteria. Each of the three editions passed
13 firmware cases with the original layout. Those results predate the
compact layout and its new performance target.

1. [x] Recheck Phase 5, inspect the Intel Mac read-only and isolate all new outputs.
2. [x] Separate the [generic profile](efi/generic.config) and
   [versioned T2 kit](efi/apple-t2-compat/kernel.config) from Core.
3. [x] Build both signed GPT media sets with the original protected root.
4. [x] Verify normal, recovery and diagnostic UEFI boots, storage selection,
   read-only operation, negative cases and subsystem checks through OVMF.
5. [x] Document [image verification, owner-only physical trials and rollback](docs/EFI.md).
6. [ ] Physical Apple and Lupercal validation remains outside the VM milestone.

### Original checkpoint scope

All editions share one source tree and Core. The build selects the hardware.
Automatic cross-device provisioning is out of scope. Each objective below
adds four implementation items and four software checks. Total 40/40
implemented and 31/31 verified, with no failed or pending software checks.
These counts exclude physical trials and restricted radio firmware.

| Objective | Four items to implement and verify | Status |
| --- | --- | --- |
| 2. Hardware profiles | Explicit edition selection, generic isolation, MacBook kit compatibility, Lupercal dual EPYC/NUMA profile without NVIDIA or CUDA | 4/4 software checks |
| 3. Optional services | Ethernet backend, Wi-Fi and firmware policy, BlueZ, power/input/desktop integration contracts | [4/4 software checks](docs/EFI.md#macbook-kit-operation) |
| 4. Settings | Versioned read-only export, selective preview, supported imports with deferred fields preserved, rollback | [4/4 software checks](docs/SETTINGS.md) |
| 5. Regression | Offline integrity failures and recovery, profile isolation, sanitized and authorized settings cases, final measured handoff | 4/4 software checks |

## Phase 5 — Forge

1. [x] Verify the checkout, boot-004, non-root builder and pinned source tree.
2. [x] Measure the unchanged Core pair, including signed capability queries.
3. [x] Project the upstream catalogue into metadata. Review, pin and package
   the small GMP source subset with licenses and an exact SDK dependency.
4. [x] Rank and resolve candidates. Compile in a bounded offline guest worker.
   Verify the binary, check independent integer results and measure throughput
   before activating it.
5. [x] Exercise the shared broker calls, cancellation, refusal paths,
   component reuse and rollback in QEMU. The [first run](docs/STATUS.md)
   passed 28 checks. Address the measured per-request cost and recheck.
6. [x] Finish offline source verification and exclusive cache publication.
   Gate any network acquisition on the owner's explicit opt-in.
7. [x] Measure equal broker workloads, retain generation and sandbox checks.
8. [x] Generalize [reviewed recipes](docs/FORGE.md) and qualify OpenBLAS
   0.3.30 with independent guest and host integer checks.
9. [x] Audit [overhead and dependencies](docs/knowledge/benchmarks.md),
   pass native checks and revalidate [all eight VM suites](docs/STATUS.md)
   on one pristine pair.

Native UEFI boot, Covenant deployment, the desktop and early Qwen
self-hosting remain deferred to the owner's next milestone.

## Phase 3–4 development acceptance (historical)

Historical input `7130d3a8`. The [evidence log](docs/STATUS.md) has the full
input and image hashes, exact commands and private report references.
The [Human dependency and storage plan](docs/knowledge/human.md) uses
both local Buildroot inventories. No Human implementation or Phase 5.

- [x] Python-free Core and detached SDK passed 40 and 46 checks, each
  with three inventory validations.
- [x] All 38 Pilot checks passed. Real CPU inference used a generated
  test model. Virtual USB removal revoked the active task in 222 ms.
- [x] All 43 security checks and three persistent recovery boots passed.
  Two checkpoints of a 256 MiB test volume used 99 MiB of unique ciphertext.
- [x] Ten signed boot checks and three benchmark boots passed. All seven
  suites used one pair. Median multi-user entry was 2.235 s and idle
  memory was 191.39 MiB. Installed size was 95.89 MiB.
- [x] Export and independently verify private media as `boot-004`.
  Preserve the independently checked `boot-003`.

Physical deployment remains separate. Validate real USB transport and
signer custody, actual GPU computation and driver isolation, firmware
and rollback trust, hardware power-loss recovery, network policy, NUMA
and ECC on the intended machines. No real Covenant was provisioned.

## Earlier implementation checkpoints

Work resumed at `136fcf8` plus the working tree. The local owner
instructions remain outside Git. Both upstream catalogue files are retained.

1. [x] Verify three encrypted boots on input `e46cc6bd`. Recheck preflight with storage changes.
2. [x] Bound encrypted storage, retention and verified journal rotation.
   Input `863a4a42` passed 40 security checks and three boots with an
   interrupted restore and a damaged checkpoint. Revalidate on final media.
3. [x] Exercise signed removable media plus a separate owner grant and revocation.
   Input `caf8f4be` passed 23 Pilot checks, including a QEMU USB disconnect.
4. [x] Exercise resource policy, isolated resident workers and scoped devices.
   Input `a3967b0d` passed 29 checks with two virtual DRM nodes.
   Cross-build b10702 and qualify CPU inference on `0359a3f2`.
   Confirm refusal of unsupported offload and unplug during real inference.
   The 38-check Pilot suite passed on `7130d3a8`.

Physical USB, GPU, firmware and deployment trust require separate validation.
No real Covenant enrollment, desktop code or Forge work.
The local Buildroot inventory and conservative storage plan are recorded.
The incoming tree hashed to `22d36bf3`. The earlier `llama_model_pin`
failure was corrected. On `0359a3f2`, Pilot passed 36 checks and security
passed 42, including damaged-block repair. On `7130d3a8` the 43 security
checks and all three recovery boots passed. The original `boot-003` matched
all four prior VM report markers and both SHA-256 digests on read-back.
The optional `inference` action uses the verified b10702 source cache
in the builder. [Evidence and resume notes](docs/STATUS.md) record the pins.

### Previous handoff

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

## Milestone history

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
- [x] Rehearse recovery with an unusable encrypted checkpoint and across guest restarts.
  On `7130d3a8`, restart recovered the interrupted transaction, repaired
  a matching generation and restored the older one in safe mode.
- [ ] Rerun the integrated acceptance matrix and publish the development branch.

## Historical Python milestone

Updated: 2026-12-11. Branch: `dev/phase2-build-discovery`.

### Objective at the Python milestone

Completed the bounded Phase 2 prerequisite: a repeatable, pinned, incremental
build/sync/VM test workflow and the first read-only hardware inventory engine.
Detailed evidence is in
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
