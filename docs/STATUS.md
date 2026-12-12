# Homestead OS evidence and resumable plan

The [active checklist](../DEVELOPMENT_STATUS.md) tracks the ordered milestones.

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
