# Homestead OS evidence and resumable plan

The [active checklist](../DEVELOPMENT_STATUS.md) tracks the ordered milestones.

## Independent boot trust at export, 2026-12-13

Review found that rechecking the report's own public fingerprint at export
could accept a replacement report and signer together. Core export now
requires the anchor and generation floor from the separate operator record.
`python3 tools/dev/check.py --count .artifacts/review-20261213/o200k_base.tiktoken`
passed 24 workflow, 5 boot and 15 reference cases on the Mac. Test output
was 1,404 tokens verbose and 33 summarized. A fixture with all seven
reports exported successfully. A missing or wrong anchor and a higher
generation floor each failed before transfer.

## Security assessment and content controls, 2026-12-13

Input `0519f6bb47d67909286aa7130469616fadf75af3cc35292212fb94464acee997`
passed the eight-job Core build and 384-ELF Python-free scan. On this input
`python3 scripts/homestead.py security --revision <input> --timeout 600 --docker-context desktop-linux`
passed 32 checks in 72.53 s with HVF. See the private report in
`.artifacts/vm-1797146772515112000`. The guest rejected five unsafe
operations. The independent local test runner saw six aggregate signals.
A lower suggestion could not clear a warning. An action or wrong runner
pin invalidated the advice. The content block survived volume rollback.
An incomplete event blocked assessment while the owner could still lock.

Before the new host gate, omitting any of the seven new checks incorrectly
passed. All seven omission cases now fail closed. `native-test` passed 98
Python tests with one host-only skip, 15 reference tests, native tests and
C++ sanitizers. The Mac ran the skipped Ed25519 test. Three additional host
schema tests passed with `python3 -m unittest discover -s tests -p test_security_contracts.py -v`.

## Pilot and verified boot acceptance, 2026-12-13

Run actions with `python3 scripts/homestead.py` and
`--docker-context desktop-linux --revision <input>`. Use the complete
digest for the pinned build. The [workflow and knowledge base](knowledge/index.md)
landed locally in `fd44048`.

- `edd1bea1c29494ae36b8ab1835334a81471b652e8b4386a9e39d6a3ced3a29ad` passed
  `pilot --timeout 420`. All 18 checks completed under HVF in 33.06 s.
  Simulated disconnect to confirmed process-tree exit took 111 ms.
  `.artifacts/vm-1797145294211272000` contains the private report.
  Controller termination, explicit resume, transport unlink, loopback
  HTTPS and refusal without per-task consent passed. All models and
  credentials were synthetic.
- The first `verified-boot --generation 4` on that input mapped the verified
  root, then failed the guest health gate. A separately signed diagnostic
  clone confirmed a valid read-only mapper and an `unsupported_store_layout`
  error. The overlay presented different device IDs for files and directories.
  Keep strict component accounting. A 256 MiB temporary store keeps the
  component state on a single filesystem for this volatile boot.
- `42c0b92fccef9789b4a894ab92510bd85c13a96d199350096c1eec3a1500d550` passed
  `verified-boot --generation 4 --timeout 240` in 84.26 s. All ten checks
  passed with clean poweroffs. The normal guest verified active payloads
  and the virtio profile. Separate throwaway QEMU overlays changed the
  first data block and first hash block. The kernel rejected each read as
  corrupt before mounting the lower image. The final boot used the fully
  checked media and selected the safe profile. Private evidence lives in
  `.artifacts/vm-1797145772492361000`. No firmware trust or hardware-backed
  anti-rollback is implied.
- The same `42c0b92f` build passed `security --timeout 600` with 24 checks
  in 66.37 s, private run `vm-1797145846791959000`. A probe on two virtual
  Ethernet interfaces connected the offline guest to its own isolated
  network namespace. A baseline ping passed before filtering. The integrated
  guest verified the active nftables rules, input and output drop counters,
  loopback traffic, detection of a redundant deny, scoped repair and
  preservation of a separate table. No host adapter was attached.
- A follow-up quota test exposed a gap in project-only limits. In a throwaway
  guest an ordinary file owner in the initial user namespace changed a file's
  project and a 20 MiB write exceeded its 16 MiB project limit. A private
  user namespace prevented reassignment. The kernel's `fs/ioctl.c` and
  `fs/quota/dquot.c` also justify separate UID limits and dropping the
  broker's quota override.
- `9237872c7ef5cae76a95524e983c4bad6e05d9ede8ac17f05fb0a676452dd475` passed
  `security --timeout 600` (25 checks, 67.60 s) and `pilot --timeout 420`
  (18 checks, 46.50 s). The kernel returned EDQUOT even after the probe
  reassigned its project. The isolated tool worked in a private user namespace.
  Simulated removal to confirmed process-tree exit took 57 ms. Reports remain
  in `.artifacts/vm-1797146106815446000` and `.artifacts/vm-1797146188971467000`.

## Workflow review and Phase 4 progress, 2026-12-13

The [project knowledge index](knowledge/index.md) links the decisions and
the [review of six development upstreams](knowledge/sources.md). The
repository-local skill passed the system skill validator. No owner instruction
changed. `python3 tools/dev/knowledge.py --cache .artifacts/review-20261213`
verified 41 pinned files. The Core input archive contained none of the new
workflow, knowledge or skill files. The optional host runner and full logs
completed identical work in the [measurement](knowledge/benchmarks.md).

An independent read-only review repeated those measurements. It exposed
an export gate dependent on a staging file, an incomplete citation check
and early exit between independent suites. Tests reproduced those gaps
and loss of early diagnostic codes. The fixes require all additional Core
checks regardless of staging, validate the full reviewed URLs, run all
independent suites and retain every structured guest error code.
`python3 -m unittest discover -s tools/dev -v` passed ten tests.

The security build `7ad27fbd7940772fe69ff3c240fce9502ed73bfd42a6bd223fe8ace53792ae1c`
passed the 384-ELF scan. `security --timeout 420` failed when the test
helper cleared groups after switching UID. An isolated probe verified a
LUKS2 mapping mounted with noexec, nosuid, nodev and project quotas, then
locked it. `pilot --timeout 420` passed 14 checks, including interrupted
controller cleanup and resume. The HTTPS task completed but its audit test
still read the old plaintext path. The checks now share one encrypted path.

On input `5c4a75f82877be1f721df9dac61c957b08e35030fa6135e74f1ff3224744bb16`,
`security --timeout 600` passed all 21 checks under HVF in 81.35 s.
See private report `.artifacts/vm-1797144978637863000`. Tests used an
exclusive 256 MiB guest file, synthetic credentials and separate UIDs.
The pilot received EDQUOT while human writes remained possible. An approved
change allowed a 20 MiB write. Shrinking below usage, stale edits, damaged
backup and wrong keys failed. Verified rollback retained the prior image.

The [boot foundation](https://github.com/fanweiqi424/homestead-os/commit/d9d997f5acdf1d0438642a93b88b7df7c104834a)
passed three host tests. `verified-boot --generation 4` on `5c4a75f8`
failed during dependency collection after the verity format and verify
steps. The loader itself is a glibc dependency. Readelf confirmed the exact
five permitted names. The new closure test passed and rejects unexpected
libraries. `python3 tools/dev/check.py` now passes 23 workflow, four boot
and 15 archived tests.

## Pilot contract and authorization, 2026-12-13

GitHub accepted the Phase 2 evidence commit `54da5b2`. The Phase 3
[contract](../schemas/pilot-v1.json) passed Draft 2020-12 schema validation,
four positive examples and rejection of traversal, injected approval and
arbitrary commands. Rust checks byte limits, control characters, host
syntax and delegation in addition to the structural schema.

`python3 scripts/homestead.py native-test --docker-context desktop-linux`
passed nine shared library tests, four manager and one collector tests,
91 integration cases, 15 archived tests, C++ sanitizers and fixture schema
validation. Tests used ephemeral OpenSSL keys on connected Linux sockets.
They rejected unsolicited data, wrong keys, incomplete signatures and replay,
and observed revocation after disconnect. The audit test detected edits
and truncation against a separate head. This step covered the primitives.
It did not run a model or establish guest process termination.

The interface commit is `b6d1564`. The following [broker and adapters](PILOT.md)
use the same offline Rust libraries and the cached Buildroot curl 8.23.0
archive. Its SHA-256 matched the pinned Buildroot libcurl hash. The package
declares the curl license and OpenSSL backend. Core disables proxy, cookie
and extra-protocol options. The builder reported systemd +SECCOMP, -TPM2
and -BPF_FRAMEWORK. The adapter parser, stale writes, changed publication
hashes, linked files and sandbox arguments passed Linux tests. The host
workflow suite passed 22 cases including malformed or incomplete guest QA
results, removal latency limits and no-network checks.

The first integrated build (`088629fd` input prefix) preserved authentication,
passed the Python-free scan of 386 ELF files and occupied 99,299,328 bytes
excluding ext4 overhead. `pilot --timeout 360` confirmed the default deny
and owner gates, then failed before the first model operation. An isolated
reproduction using the same transient service properties with `/usr/bin/true`
failed with 226/NAMESPACE. The guest journal identified a failed mount of
`/dev/mqueue`. The generated Linux configuration lacked POSIX message queues.
The fix enables `CONFIG_POSIX_MQUEUE` and retains `PrivateIPC=yes`.

The rebuilt input `e0bcbd0bf4eaaccd2b6c8867cf7818953c95a7088d254d7eaa1d06a3ecb9c5e0`
passed the Core build and the 383-ELF scan. Installed files occupied 99,504,128
bytes excluding filesystem overhead. `pilot --timeout 360 --revision <input>`
passed all 13 original checks in 41.05 seconds under HVF. Simulated Covenant
disconnect stopped the in-flight model and its child in 58 ms in this run.
The private report is in `.artifacts/vm-1797128264871454000`. The following
expanded suite adds controller loss, explicit resume, API consent, loopback
HTTPS and simulated device unlink while the connection remains open. Those
five checks need a new integrated build. Native and host tests passed again.

## Resume and Phase 2 acceptance, 2026-12-13

Resumed at `ce6ca3d` on `dev/native-rewrite` after the thread-store conflict.
The local worktree included changes to 16 tracked files, the new recovery
test and the owner's untracked instructions. `gh repo view` reported a
private repository. `git ls-remote` matched the local remote-tracking branch
at `39e18e6`, `main` at `0063c79` and the local annotated baseline tag.

The host reported AC power, 16 logical CPUs, 32 GiB RAM and QEMU 11.1.1.
`python3 scripts/homestead.py doctor --docker-context desktop-linux` found
the prepared Core tree, UID 1001, 12 CPUs and 664.4 GiB free. Ubuntu 24.04.5
reported 20,478,248 KiB RAM and 4,194,300 KiB swap. No existing make, ninja,
rustc or cargo process was observed. No configuration or credentials were
printed. The staged input digest matched the prior Core build below and
the SDK generator digest matched the recorded media.

The earlier `cycle` already had three passing, powered-down reports in
`.artifacts/vm-1797071690345102000`. A repeat is part of acceptance.
The exporter now checks each report against its suite and the build record,
includes references to matching runs, and uses exclusive directory rename.
`python3 -m unittest discover -s tests -p test_workflow.py -q` passed 21 tests,
including incomplete evidence, changed digests and an empty destination race.

Each command below used `python3 scripts/homestead.py` with
`--docker-context desktop-linux` for Docker and HVF operations. The Core
input revision is `101b751e21b305161e848b2bb826d31faf356e2a261569ece1a0a6599c9a12b2`.

- `test` passed 24 host tests with seven native classes skipped, followed by
  all 15 archived tests. Both kernels and both root files in checkpoint-001
  and checkpoint-002 independently matched their existing SHA256SUMS using
  read-only Python hashlib checks.
- `smoke --sdk --timeout 1200` passed all 46 checks and three inventory schema
  validations in 151.78 s on HVF, with a clean shutdown. The builder checked
  the 1 GiB read-only SDK against its recorded digest before injection and
  the host verified the transfer. The guest rebuilt the hardware collector
  and manager as nobody, ran CMake/Ninja/CTest, detached the media, reused
  the same compiler inode across configuration changes with less than 16 MiB
  store growth and restored the original generation. See the private report
  in `.artifacts/vm-1797125627136631000`. This resolves the earlier CMake
  compatibility failure.
- The first `native-test` passed 91 integration cases, then two archived
  subprocess tests reached a 200 ms deadline before producing their expected
  output. The deliberate timeout test still uses 200 ms. The other two now
  use the reference runner's ordinary four seconds. The full rerun passed
  91 cases, 15 archived tests, six Core tests, one collector Rust test,
  C++ ASan/UBSan and the inventory schema check. `sdk-test` passed C, C++,
  Rust, CMake, Ninja and CTest on 4,108 allowlisted files (769,611,197 bytes).
  The tested implementation, including the previously untracked live
  recovery scenarios, is in `b839dd9`.
- `cycle --timeout 360` repeated the three-boot HVF test on the same build
  in 34.03, 36.35 and 20.65 seconds. It successfully corrupted only test
  data, recovered the prior service and configuration on the next boot,
  then booted safe and explicitly restored the good generation. Each guest
  reported zero failed units and powered down. The runner retired the
  successful test media including the shared overlay and retained reports in
  `.artifacts/vm-1797125875581365000`. Older failed diagnostic copies were
  left intact. The older host and builder root copies differ, and some
  earlier copies lack revision metadata.
- `export --boot-id 003` created a new mode 0700 sibling directory with
  the pristine kernel and sparse 4 GiB root (113 MiB on disk together).
  The exporter verified transport and SSD read-back. A separate
  `cd ../boot-003 && shasum -a 256 -c SHA256SUMS` passed for both files.
  The private provenance record references all four matching test suites.
  Keep this directory private. No test executable or SDK disk was exported.
- After checking the outgoing history for accidental artifacts and key
  material, `git push origin HEAD:refs/heads/dev/native-rewrite` published
  `2d92356`, `ce6ca3d` and `b839dd9`. `git ls-remote` confirmed that
  development tip, unchanged main and unchanged baseline tag.

## Isolated Core validation, 2026-12-12

Core revision `101b751e21b305161e848b2bb826d31faf356e2a261569ece1a0a6599c9a12b2` was built with
`python3 scripts/homestead.py build --profile core --docker-context desktop-linux`.
Each following command used the same context and that revision. No SDK
generator ran during the build. The target scan checked 381 ELF files and
found no Python linkage, launcher, runtime or bytecode. A separate check
resolved all 43 distinct ELF dependency names in the target. The build
retained the configured local authentication settings.

The first target scan caught a GCC debugger helper, then the iproute2
`routel` wrapper. Target finalization now excludes these Python files and
the smartd daemon, keeping `ip` and `smartctl`. The isolated configuration
selects device mapper for cryptsetup without the full LVM suite. The old
generated LVM and libaio paths were moved aside using the isolated tree's
package file lists before regenerating device mapper. The engineering target
was not used for these removals.

- `smoke --timeout 360` passed 40 checks and three schema validations on HVF
  in 53.75 s. With two damaged receipts and a running managed process, safe
  recovery stopped the process, reported no managed units and restored a
  verified selection on request. A missing service interpreter exercised
  partial startup failure. Killing the manager during a real systemd job
  blocked pending capabilities and preserved both old pointers after recovery.
  No failed services remained. Private report in
  `.artifacts/vm-1797071405119038000`.
- `benchmark --runs 3` passed three clean HVF boots. Reports in
  `.artifacts/vm-1797071523873345000`. Use
  `python3 scripts/summarize.py .artifacts/vm-1797071523873345000`.
- `sdk` independently generated signed compiler and CMake media for this
  Core build. Both images were rechecked against their original digests.

| Core metric | Median | Observed range |
| --- | ---: | ---: |
| Installed, clean ext4 | 92.08 MiB | one image |
| Used root after boot | 100.64 MiB | 100.64–100.64 MiB |
| Idle RAM | 189.64 MiB | 188.57–192.08 MiB |
| Guest busy CPU | 0.00% | 0/6,000 busy ticks |
| Kernel to multi-user target | 2.301 s | 2.268–3.205 s |
| Core first-boot CPU | 44.198 ms | 42.447–45.883 ms |
| Core first-boot peak | 4.44 MiB | 4.21–4.51 MiB |

The 4 GiB sparse root allocated 239,456,256 bytes including 142,901,248 bytes
of ext4 overhead. The 96,555,008-byte clean footprint uses `dumpe2fs -h`
block counts and excludes that overhead. The separate 7 MiB class kernel
and optional media are excluded. The guest root figure uses `df -kP /` and
includes first-boot files and the disposable measurement executable.

QEMU ran offline with HVF, four vCPUs and 4 GiB RAM. Each guest reported
no failed units, seven running services and MainPID 0 for the Core oneshot.
Idle RAM uses MemTotal minus MemAvailable. CPU samples use five-second
differences in the first eight aggregate `/proc/stat` counters, with idle
and iowait excluded from busy time. Zero ticks is a limit of resolution,
not proof of zero work. Boot time is systemd's multi-user target monotonic
entry time. Startup CPU and peak memory come from the Core service cgroup.
These VM measurements do not establish performance on physical machines.

## Bounded component storage and recovery, 2026-12-12

`python3 scripts/homestead.py native-test --docker-context desktop-linux`
passed on a temporary Linux source copy with locked offline dependencies.
The integrated suite passed 90 unittest cases, all 15 archived Python hardware
tests, six Core and one collector Rust tests, C++ ASan/UBSan and inventory
schema validation. The host workflow suite separately passed 20 tests.

The non-root fixture exercises inode reuse with mode isolation, input and
cache tampering, previous-selection reconstruction after shared damage,
refusal under low space and inode pressure, emergency reserve use, rollback
across retention, reclaiming unused links and bounded audit rotation.
Failure injection covers abrupt exit before staging completes, after staging,
before and after publication, after service starts and after the previous
pointer changes. It also interrupts import, rollback and safe recovery.
Tests check both prior pointers and the actual running set, including manual
stops, startup failure, unreadable receipts, missing trust and missing
inventory. The deployed binary excludes the fault switches. Live systemd
checks remain pending until the isolated image finishes.

## Core profiles and release trust, 2026-12-12

Commands below use `python3 scripts/homestead.py` with
`--docker-context desktop-linux`. The older runs used the engineering configuration
before `--profile core` became the default.

- `benchmark --runs 3 --revision ab8bd96829e027c025491d7781f6ee7a32ec66d523aa1bc2e412b6632cc7b5d8`
  passed on HVF. Private reports in `.artifacts/vm-1797066267237406000` give
  median 636,832 KiB root use, 260,180 KiB idle RAM, 0% CPU (range 0–0.05%)
  and 3,658,059 µs to multi-user. First-boot service CPU was 38,898,000 ns
  and its peak memory was 3,502,080 bytes. All three VMs powered down.
- The CMake extension to the compiler media failed the guest configuration
  step on that revision. An isolated reproduction in the failed VM copy
  identified missing `ENGINE_init` in target OpenSSL, required by Ubuntu
  libcurl. The SDK generator now pins the matching private Ubuntu libraries.
  Guest revalidation is pending.
- `bootstrap --profile core` extracted and verified 14,985 Buildroot files
  in a separate directory. `trust-init --key-id PUBLIC_SHA256` retained the
  public key matched between the last engineering target and its root image.
  No private material entered the checkout. `build --profile core` started
  offline after correcting a configuration guard that misidentified
  `MAKEDUMPFILE_ARCH_SUPPORTS` as Make.
- The clean build installed both native commands without generating SDK media.
  The offline fetch guard then stopped at an uncached `host-gettext-tiny`.
  Buildroot's `make -s BR2_PACKAGE_PROVIDES_HOST_GETTEXT=host-gettext-gnu printvars VARS="HOST_GETTEXT_DEPENDENCIES HOST_GETTEXT_GNU_VERSION BR2_SYSTEM_ENABLE_NLS"`
  selected cached GNU gettext 0.22.4 with target NLS still disabled.
  The profile now passes this setting during both package and image builds.
- `native-test` on the profile and signing changes passed 68 unittest
  cases, four Core and one collector Rust tests, C++ ASan/UBSan and schema
  validation. Two temporary assemblies produced identical signed catalogues.
  A test rollover retained the prior public key. Missing, substituted and
  broadly readable signing keys were rejected. Using `openssl pkeyutl -verify`
  with the isolated target's public keys also verified both base signatures
  in the existing engineering tree and both in the new target tree.
- `sdk-test` passed for the updated private CMake libraries and compiler set.
  The allowlist now totals 4,108 files and 769,611,197 bytes before
  deduplication. Recomputing the compiler manifest matched the 2,820-file
  manifest in the old development media. `native-cmake@3.28.3001` carries
  the CMake fix under a separate component identity.

## Native development and recovery, 2026-12-12

- `python3 scripts/homestead.py sdk-test --docker-context desktop-linux`
  exposed an initial C++ linker error in the relocated SDK. Installing
  libstdc++ in the relocated compiler's actual search path fixed the error.
  The final test ran C, C++ and Rust applications and a CMake/Ninja/CTest
  project from a temporary tree. Its allowlist contains 4,105 files totaling
  763,602,742 bytes including notices before filesystem compression or object
  deduplication. The two component manifests pin the emitted file contents.
- `python3 scripts/homestead.py smoke --sdk --timeout 900 --docker-context desktop-linux --revision 1b057827b0f1ac5c548b4dfcc47db762ac8a780e1040c2bf7bc7c77f7cfce2d7`
  passed 48 checks and three schemas in 84.48 s on HVF. The initial signed
  compiler package was imported from a separate read-only filesystem.
  `nobody` rebuilt both native commands offline with GCC, C++, Rust,
  Cargo, Make and Ninja. The guest ran the rebuilt inventory and queried
  verified capabilities using its new Core command. SDK rollback passed.
  This run preceded adding CMake and CTest.
- `python3 scripts/homestead.py native-test --docker-context desktop-linux`
  passed 60 unittest cases, four Core Rust tests, one collector Rust test,
  C++ sanitizers and fixture schema validation. This includes rejecting
  writable trust keys and directories and forced recovery without keys
  or inventory. The last trust-mode guard and explicit compiler selection
  were added after the engineering image was built. The next clean Core
  build includes these changes.

- `python3 scripts/homestead.py cycle --docker-context desktop-linux --revision ab8bd96829e027c025491d7781f6ee7a32ec66d523aa1bc2e412b6632cc7b5d8`
  passed three isolated HVF boots on a shared disposable qcow2 overlay. After
  a deliberately corrupted test update, normal boot restored version 1.0.0,
  the enabled service and its configuration. Forced safe boot had no optional
  roots, then explicit recovery of the prior good generation passed. Each boot
  reported zero failed services and powered down cleanly. The host and builder
  removed all test media, including the overlay, retaining private reports in
  `.artifacts/vm-1797038668255091000`.

## Core integration, 2026-12-12

`python3 scripts/homestead.py native-test --docker-context desktop-linux`
passed 56 cases, the four Core and one collector Rust tests, ASan/UBSan
and schema validation. New cases cover signed configuration constraints,
ambiguous profiles, missing modules, changed hardware, rollback after
activation failure and recovery with a damaged pointer or base catalogue.
`python3 scripts/homestead.py build --docker-context desktop-linux` passed
with authentication preserved. `python3 scripts/homestead.py smoke --docker-context desktop-linux --revision 1c20cedf9d2021132de929e3ccb2dac1aa07bb045b2a6b28700637e53a694f2b`
passed 44 checks and three schema validations on QEMU HVF. The additional
ten checks exercised first boot, built-in virtio drivers, unprivileged query
and denied mutation, signed local import, dependency deduplication, dynamic
user service execution, configuration, update, rollback, removal and recovery.
The test binary and synthetic signed catalogue were injected only into the
disposable disk. VM lifetime was 67.19 s with clean shutdown. Report retained
privately in `.artifacts/vm-1797037764364643000`. No physical firmware or
loadable hardware driver behavior was inferred.

## Generation and rollback tests, 2026-12-12

`python3 scripts/homestead.py native-test --docker-context desktop-linux`
passed 49 unittest cases, four Core Rust tests, Rust diagnostics, C++
sanitizers and schema checks. Added nine Linux integration fixtures for
atomic cache import, staged operations, rollback independent of a damaged
catalogue, shared dependency ownership, lock contention, unsafe links and
interrupted staging. Authorization tests reject Pilot, a non-owner real UID
and a non-owner effective UID. No USB authentication exists.

## Signed catalogue, 2026-12-12

The native migration was pushed to the requested branch as `8f61ec9`.
`python3 scripts/homestead.py lock --docker-context desktop-linux` generated
the Cargo lock from the pinned local cache. `python3 scripts/homestead.py
native-test --docker-context desktop-linux` passed 40 Python cases, three
Core Rust tests, the Rust storage projection test, ASan/UBSan and inventory
schema validation. Ten catalogue cases use a real temporary signing key,
including tampering, symlink rejection, hardware filtering, exact versions,
duplicate providers, missing dependencies, cycles and diamond graphs.
The component JSON schema passed Draft 2020-12 meta-validation. This increment
was tested in the builder. Target integration follows transaction tests.

## Native migration on dev/native-rewrite, 2026-12-12

The supplied patch was compiled using the existing builder. No host packages
were installed. The owner supplied the baseline integrity, compiler version
and checkpoint verification. The development branch was based on `b94f437`.
`git ls-remote --heads origin refs/heads/dev/native-rewrite refs/heads/dev/phase2-build-discovery`
confirmed the prior development tip and no conflicting native branch.

- `python3 scripts/homestead.py native-test --docker-context desktop-linux`
  passed 30 unittest cases, the Rust diagnostic projection test, the C++17
  parser with ASan/UBSan and the populated fixture against the 1.1 schema.
  `python3 -m unittest discover -s tests -p test_workflow.py -q` passed 13
  host cases. Both schema documents passed Draft 2020-12 meta-validation.
- The incremental engineering build completed with eight jobs and preserved
  authentication. The collector is an x86-64 PIE with immediate binding and
  no Python linkage. See the [commands and benchmark](NATIVE-MIGRATION.md).
- Offline HVF smoke passed all 34 checks, including the original 31, the
  diagnostic probes, detailed vda metadata and VM evidence. Host jsonschema
  accepted root, diagnostic and unprivileged output. The guest showed four
  CPUs, six PCI devices, a 4 GiB ext4 virtio disk, no PCI NIC, zero failed
  services, functional PostgreSQL, imports and numerical solve. USB and
  sensors remained unknown. The 66.58 s VM lifetime includes shutdown.
- The final Python benchmark cleanup encountered the next build's lock.
  Cleanup now validates the private run ID, revision and exact file set
  independently of the build lock. The Python test copies were released,
  and smoke cleanup completed automatically. The two original checkpoint
  directories were untouched.

## Historical Phase 2 evidence

## Inspection, 2026-12-11

Commands: `git status --short --branch`, `git log -5 --oneline`,
`git tag --list`, `git ls-files`, full `cat AGENTS.md`, sanitized Python reads
of Buildroot configuration, `docker inspect` with explicit fields,
`docker exec -u builder ...` for `id`, `nproc`, `free -m`, `df -h`, process
names and tool paths. No environment dump or credential output was used.

The initial branch was `main`, baseline commit `0063c79`. `AGENTS.md` was
untracked and is preserved unchanged. Development is on
`dev/phase2-build-discovery`; no publish or merge is authorized.

The existing Buildroot source is `/workspace/buildroot-2025.02.20`, with an
in-tree `.config`; output occupies 25 GiB, downloads 2.5 GiB and ccache 991 MiB.
The ext4 image has a 4 GiB logical size. Original live inputs and checkpoints
must not be overwritten by synchronization.

Available host tools include Docker 28.5.1, QEMU/qemu-img 11.1.1, Python 3.13.1,
Git, Clang, make, rsync and curl. ShellCheck is absent. Builder has Python 3.12,
GCC/G++, make, patch, tar, xz, gzip, bzip2, Perl, rsync, cpio, unzip, wget,
file, bc, flock, debugfs and e2fsck. Target GCC, CMake and Ninja are absent.

Target paths exist for Python, lscpu, lspci, lsusb, dmidecode, lshw, lsblk,
findmnt, sensors, smartctl, nvme, numactl, lstopo, lstopo-no-graphics, ip,
udevadm and systemd-detect-virt. Presence alone is not runtime validation.

## Dependency provenance

The [official release page](https://buildroot.org/download.html) lists
2025.02.20 as the 2025.02 LTS release. The cached archive SHA256 is
`fa79fa606387b3d485a6cfd30eb2302b2cc30775ffb668f2a1269ff4c9674b6b`.
Its clear-signed checksum verifies with cached release public key fingerprint
`18C7DF2819C1733D822D599EA500D6EE9CB0E540`. This pins the existing trust
anchor; independent out-of-band identity verification has not been performed.
All 14,985 archive files match the extracted source. Buildroot is GPL-2.0-or-later;
individual bundled packages retain their own licenses. Distribution requires
the Buildroot legal-info workflow and a complete license review.

An initial detached-signature command failed because `.sign` is a clear-signed
checksum message. `gpg --decrypt` in a temporary keyring verified the signature
and recovered the matching SHA256. No existing keyring was modified.

## Bounded plan

1. Pin the recipe and cached archive; stage only declared inputs under a separate
   development directory. Serialize builds, retain local authentication privately,
   enforce free-space checks and disable download commands by default.
2. Automate fresh disposable VM tests without credentials or a network adapter.
   Collect only bounded, sanitized results and require clean shutdown.
3. Add a Python standard-library discovery adapter using Linux interfaces and
   existing utilities; explicit unknown/absent/unsupported/permission states,
   versioned JSON, fixture tests and actual guest checks.
4. Record exact validation results and commit each independently validated milestone.

## Deferred validation

Clean build bit reproducibility, independent remote verification, release signing,
firewall enforcement, native GPU/NUMA/ECC/firmware support and physical hardware
testing. Do not interpret VM evidence as production validation.

## Milestone 1 validation

- `python3 -m unittest discover -s tests -p test_workflow.py -v`: 8 tests passed.
  Covers authentication preservation/default lockout, portable paths, unsafe
  archive rejection, deterministic inputs, no-network disposable VM arguments,
  sparse export and strict smoke-result/shutdown handling.
- `python3 -m compileall -q scripts tests` and `git diff --check`: passed.
- `python3 scripts/homestead.py doctor`, `bootstrap`, `sync`, `build`: passed
  against the existing builder. Eight jobs, cached dependencies only. No full
  rebuild, downloads, host installation or original-input overwrite.
- Built revision `518d9a1031246a472412838ca4de6d805b3d953db9c4481f2e98fb1602d88311`.
  `python3 scripts/homestead.py smoke --revision 518d9a1031246a472412838ca4de6d805b3d953db9c4481f2e98fb1602d88311`
  passed all 16 checks, QEMU exit zero and clean power-down. VM lifetime 63.33 s,
  HVF, four vCPUs, 4096 MiB, no network adapter. Compressed sparse export verified
  against image SHA256s. A private JSON report is retained under `.artifacts/`.
- Initial smoke parsing rejected a valid guest report because terminal control
  output preceded the marker. Diagnostic rerun confirmed all guest checks passed;
  parser and regression test were corrected, then the full workflow passed.
- Read-only SHA256 checks for `bzImage` and `rootfs.ext2` in both `checkpoint-001`
  and `checkpoint-002`: all four passed. No checkpoint files were changed.
- `sysctl -n hw.logicalcpu hw.memsize`: 16 threads, 34359738368 bytes (32 GiB).
  `git rev-parse v0.1.0-baseline^{}` resolves to the unchanged baseline commit.

Milestone 1 is commit `60007d3`. The initial recipe predates the hardware collector,
which is validated and committed separately.

## Selected pinned versions

Read from the verified Buildroot source package declarations; these are recipe
versions, not a claim that every optional utility has passed a runtime test.
Cross-GCC was also executed with `--version`.

| Component | Version |
| --- | --- |
| Buildroot / Linux | 2025.02.20 / 6.12.27-homestead |
| Cross-GCC / binutils | 13.4.0 / 2.43.1 |
| glibc | 2.41-167-gf247c0a2fb5b3e48a771d2d23efc9a45c64e957d |
| systemd / PostgreSQL | 256.17 / 17.11 |
| Python | 3.12.16 |
| NumPy / SciPy / SymPy | 1.25.0 / 1.11.4 / 1.13.3 |
| hwloc / util-linux | 2.11.2 / 2.40.4 |
| pciutils / usbutils / dmidecode | 3.13.0 / 018 / 3.6 |
| lshw | d76afbaaf40e953243da921844cddff8185324f3 |
| lm-sensors / smartmontools / nvme-cli | 3.6.0 / 7.4 / 1.12 |
| numactl / iproute2 | 2.0.19 / 6.14.0 |

## Milestone 2 validation and handoff

Implemented `homestead-hardware`, the schema v1 envelope, documented field and
privacy semantics, fixtures, bounded optional utility execution and root/user
guest checks. It uses Python's standard library, sysfs/procfs and installed tools.

- `python3 scripts/homestead.py test`: 26 passing tests (15 inventory, 11 workflow).
- `python3 -m compileall -q scripts tests homestead-overlay/usr/lib/homestead`:
  passed. Subsequent extraction-only changes also passed `py_compile` and all
  workflow tests. `git diff --check`: passed.
- Draft 2020-12 JSON Schema validation of the schema and populated fixture: passed
  using the already available host jsonschema package; no dependency installation.
- `python3 scripts/homestead.py build --docker-context desktop-linux` and
  `python3 scripts/homestead.py smoke --docker-context desktop-linux`: passed.
  Guest-tested revision:
  `0cebf023834b1de96f5aee23d67e091763a2305b7c0e23091fd13fa381e1b810`.
  All 29 checks passed; QEMU exit zero, clean shutdown, no failed services.
  VM lifetime 63.68 s. Private report:
  `.artifacts/vm-1796978828555762000/report.json`.
- Guest observations: 4 logical CPUs, 4133638144 usable memory bytes, 6 PCI
  devices, expected 4 GiB virtio disk, VM classification `qemu`. Only `lo` and
  software tunnel `sit0` were present; no hardware-backed NIC. An initial
  overly strict test expecting only `lo` failed and was corrected based on this
  distinction, then the complete integration test passed.
- Root discovery completed in 0.259 s and unprivileged discovery in 0.155 s
  (single observations, not a benchmark claim). `nobody` could collect inventory;
  dmidecode explicitly returned permission denied. CPU and capacity agreed.
- Actual read-only queries succeeded for dmidecode, findmnt, ip, lsblk, lscpu,
  lspci, lstopo-no-graphics, numactl and systemd-detect-virt. Version probes
  succeeded for lshw, nvme, smartctl and udevadm. lsusb and sensors each exited 1
  and remained `unknown`; no physical USB/sensor support is claimed.
- Docker's current context changed externally to `colima-seclusion`, which had
  no containers. A build attempt therefore failed before any mutation. Explicit
  `desktop-linux` selection recovered the original running builder. Added a
  context option and regression test; no host context setting was changed.
- Isolated bootstrap initially rejected Buildroot's absolute target-skeleton
  symlinks; a stricter extractor also exposed repeated upstream directory headers.
  The corrected extractor validates all paths, rejects writes through links,
  creates files before links and accepts repeated directory headers only.
  `python3 scripts/homestead.py bootstrap --docker-context desktop-linux --workspace /workspace/homestead-dev/bootstrap-validation-final-001`
  passed: fresh extraction and verification of 14,985 regular files. Only the
  cached signed/pinned archive was used. Existing source/output were untouched.
  This extraction-only fix followed the VM test; guest source and image content
  were unchanged, so no duplicate build/boot was required.
- Credential-pattern review found no private-key/password-hash/token patterns
  in the implementation, tests or documentation. This is a scoped review, not a
  general secret-scanner guarantee. No logs or image files are committed.

All initiated processes have completed; none is pending or stalled. Recovery
checkpoints and the baseline tag remain unchanged. No remote publish/merge,
host settings changes, model access or host software installation occurred.
Scratch bootstrap directories and private VM artifacts remain under
`/workspace/homestead-dev/` and `.artifacts/`; do not treat them as recovery
checkpoints. See DEVELOPMENT_STATUS.md for the next bounded objective.
