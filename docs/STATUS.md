# Phase 2 evidence and resumable plan

See [`../DEVELOPMENT_STATUS.md`](../DEVELOPMENT_STATUS.md) for the current checklist.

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

The initial recipe predates the hardware collector. That collector remains a
separate milestone requiring its own build and guest validation.
