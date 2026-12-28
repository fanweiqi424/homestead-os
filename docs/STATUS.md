# Homestead OS evidence and resumable plan

The [active checklist](../DEVELOPMENT_STATUS.md) tracks the ordered milestones.

## Compact EFI results

**The time limit failed.** All 30 functional cases passed, including 14
intact boots and 16 deliberate corruption tests. The v3 runner still
returned failure because every normal USB boot exceeded one second.

| Edition | GPT image bytes | Complete export bytes | Linux to multi-user, three runs in ms |
| --- | ---: | ---: | ---: |
| MacBook T2 | 271,314,944 | 343,169,423 | 3019.486, 3144.035, 3049.031 |
| Lupercal | 232,214,528 | 232,219,242 | 2866.912, 3136.863, 2986.604 |

The [runner](../scripts/efi_vm.py) used QEMU 11.1.1, HVF, OVMF, four
virtual CPUs and 4 GiB RAM. Linux reports the monotonic timestamp for
entry into `multi-user.target`. Each sample must be under 1,000 ms.
Firmware, boot menu, idle measurement and shutdown are outside that
interval. The [size budget](EFI.md#compact-efi-candidate) is strictly
below 1,000,000,000 bytes per edition, including its separately packaged
files. Both exports passed it.

The data partition stores 105,906,176 bytes of nonzero chunks. Device
mapper reconstructs a read-only 4 GiB address space before dm-verity.
The host streamed the reconstructed root and matched the original
generation 6 SHA-256 for both editions. The signed export matched the
current EFI recipe and Core input. During publication review the recorded
report was checked against all 30 console transcripts, ordered guest
events, exit statuses and image hashes. The time limit failure reproduced
from those measurements. No OS rebuild or fresh VM run was involved.

The earlier three-edition result below applies to its original images.
Only those runs cover the generic edition. Local filenames and public
verification fingerprints in the historical notes identify the tests.
Private receipts, boot media, owner configuration and console logs are
excluded from this repository. See [build and replay](EFI.md) for the
procedure with your own artifacts.

## Phase 6A final editions, 2026-12-26 UTC

Local implementation `3af481c`. All 39 firmware boots passed with zero
unexpected exits. All three independent report replays passed. The
software gate is complete. Physical tests remain pending. No deployment,
firmware change, restricted firmware extraction or later phase started.

Read-only host inventory identified MacBookPro16,1, Core i9-9880H at
2.3 GHz, eight cores and 16 threads, 32 GB DDR4-2667, Radeon Pro 5500M
8 GB, Intel UHD 630 and Apple T2, macOS 26.5.1 (25F80). This describes
the development host and provides no Linux device validation.

The final [EFI build](EFI.md) used `python3 -B scripts/efi.py build --profile all`
on the unprivileged builder. One signed export covers three independent
disks. Each contains the generation 6 root, the common settings command
and its own hardware profile. No automatic provisioning. The two original
kernel receipts below matched again. The EFI signing identities are
disposable, separate from the established release keys.

### Verify the local exports and firmware reports

Run from the checkout. The two required editions passed all 15 checks
in the [matrix](#phase-6a-firmware-acceptance-2026-12-26-utc). Each
report covers 13 fresh OVMF boots and whole-disk hashes before and after.
The evidence verifier also replays the private console logs against the
expected transport, mode, markers, failures and shutdown.

```sh
MEDIA="$PWD/.artifacts/efi-1798288025702752000"
PIN=972a5e162e1e0e9e89af3a071deb5981e323af4a754ae427bd668df18a5c524b
verify_edition() {
    python3 -B scripts/efi.py verify "$MEDIA" --anchor "$PIN" --profile "$1" \
        --evidence "$PWD/.artifacts/$2/evidence.json" --evidence-sha256 "$3"
}
verify_edition generic uefi-1798288465642448000 10224c16d7d8f78489972dec559492190d5bec87d9bb7036682d84c682c383cc
verify_edition apple-t2-compat uefi-1798288471673051000 5e4b950717f0bee83df82dbbf6825e87f20b90daf662aa971054ee8dafd5d6c4
verify_edition lupercal uefi-1798288723801163000 a5e4073331ec078b9bbd9690c589b1128bf77e5fa55c54c32ad5fa7fea4b75e0
```

Use `python3 -B scripts/efi.py test "$MEDIA" --anchor "$PIN" --profile NAME`
only to create fresh evidence. Store the pin and report hashes apart
from the images. The unsigned EFI executable and initial firmware path
require offline verification. No physical disks or firmware were changed.

| File under MEDIA | SHA-256 |
| --- | --- |
| `generic/homestead.img` | `c3c5d95e1a21fd283d4596c9fc30b69a45dc068e1c771f7229476c5394ac50b6` |
| `apple-t2-compat/homestead.img` | `ee027d63b7bae6b3c8faf1d1da0bfebbfe6827c8acd14fefac8ea9bb14f0d0be` |
| `apple-t2-compat/apple-t2-compat-1.1.0.tar` | `e1e81c175eb828726a9458100ae00eca3b3b35a967fa835c33f6ea188a0b3e47` |
| `lupercal/homestead.img` | `5d1a354c0c0b9167a903115f8d78c33776e149228ffb42356d4a11c4fee947ef` |
| `SHA256SUMS` | `3e67f892f56efe8a242744cce10a634680e74380ddabb92a5d4fcbea3a926492` |

### Final measurements

Sizes in bytes. Normal USB boot measures Linux to multi-user, then idle
memory and resident service count after five seconds. QEMU elapsed time
also includes firmware, menu, checks and shutdown. One observation per
edition, with independent guests overlapping. These timings do not support
speedup claims against the Phase 5 direct-kernel median.

| Edition | Kernel | Kit | ESP used / 67,108,864 | Logical / allocated disk | Linux / QEMU s | Idle KiB | Services |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Phase 5 | 7,877,632 | — | — | — | 2.278 / — | 200,172 | 7 |
| Generic | 8,315,904 | 24,309,760 | 12,502,528 | 4,421,275,648 / 460,324,864 | 5.937 / 23.32 | 223,380 | 5 |
| MacBook | 8,381,440 | 63,410,176 | 12,585,472 | 4,460,376,064 / 229,638,144 | 5.376 / 22.03 | 217,460 | 5 |
| Lupercal | 8,315,904 | 24,309,760 | 12,503,040 | 4,421,275,648 / 195,035,136 | 5.247 / 22.23 | 247,528 | 5 |

Root use remains 101,126,144 bytes. The initramfs is about 2.44 MB.
The larger generic allocation comes from a long allocated extent in the
otherwise identical root partition. Sparse file allocation varies on APFS.
The field is independent of installed size. The Apple-only services occupy
about 7.33 MB in the kit, with six shared Core libraries and seven new
ones. No additional default resident service or target Python runtime.
The guest logged a RETBleed mitigation warning under HVF. Hardware-specific
mitigation and microcode checks remain prerequisites for production.

### What changed after the first accepted pair

- `025ca27` completed the firmware gate. `ce2659f` added settings transfer.
  The final images include that command and keep the signed Core root
  and hash tree byte-identical. The original acceptance receipts below
  remain independently verifiable.
- Two intermediate profiles reached the login prompt without completing
  QA. The serial getty resets the terminal on startup. QA now checks
  that getty is active before opening the serial descriptor. A failed
  test service powers down and cannot supply a success receipt.
- Mac diagnostics ran DHCP on a restricted e1000e network, restored
  the offline firewall, loaded apple_bce, hid_apple, bcm5974, amdgpu,
  i915, brcmfmac, hci_bcm4377 and btusb, queried BlueZ over D-Bus,
  pinged wpa_supplicant and enumerated ALSA's null PCM. No radio
  association, physical device binding or speaker test is implied.
  [Hardware limits and operator controls](EFI.md#macbook-kit-operation).
- Lupercal uses an independent disk identity with the same generic
  kernel. A reader ordering defect initially rejected its VM transcript.
  The regression test now requires the two-socket, two-node marker
  after the vault checks. The complete Lupercal run passed with the
  identical image. Neither EPYC hardware nor ECC or GPUs were tested.
- For progress reporting, MacBook software covers the configuration
  contract, verified package, module loads and safe absence of hardware.
  The Lupercal profile covers its definition, kernel contract, disk
  selection and emulated topology. Connectivity and settings follow
  the four checks each in the [checklist](../DEVELOPMENT_STATUS.md).
- Host regression passed 102 tests with seven platform skips. Native
  regression passed 158 tests with 16 skips. Both had 15 reference passes.
  The unchanged generation 6 verification remains 8/8. The 10 tooling
  tests and the knowledge index check passed.

## Settings migration, 2026-12-26 UTC

The [portable settings workflow](SETTINGS.md) exports only allowlisted
preferences. Four synthetic host cases passed. On this Mac a private
default export validated 24 of 38 fields, including nine translations.
Four sensitive inventory fields were excluded. A sanitized copy passed
preview, import, time zone activation and rollback in the Linux builder.
No personal profile is part of the repository or the boot media.

The 453,088-byte `homestead-settings` command reuses existing Rust crate
outputs. SHA-256 `63e0ab834eeb8bcb227010831cb04e74da6e605f338fe3312f7fa96b33cbcd7a`.
The first 1.1.0 MacBook EFI boots also passed the shared guest fixture.
Only the current shell time zone is applicable. Desktop and network
settings are stored for later, with one previous version for rollback.

## Phase 6A firmware acceptance, 2026-12-26 UTC

The owner restored Docker. The original builder account, generation 6
evidence, both kernel caches and module inventories revalidated. No
kernel rebuild or key rotation. The first real boots exposed a GRUB
rescue parser limitation and a reserved hotkey. The signed embedded
menu now runs in normal mode and uses `q` for the disposable VM check.
The last verity device is released after pivoting to the shutdown helper.

From the repository root, audit the exported copies and every console
without rerunning QEMU. Keep this fingerprint separate from the media.

```sh
MEDIA="$PWD/.artifacts/efi-1798285587246027000"
PIN=e446f57a927800ed61e479d10a119f0437dfe39edcea73d3e5496e7c4f997084
REPORT="$PWD/.artifacts/uefi-1798285930702732000/evidence.json"
REPORT_SHA=c0df4bc1163f4e1ff4700f4c1f9c3cd0f6c5c9d2aaac46473d5c3f7184b4e433
python3 -B scripts/efi.py verify "$MEDIA" --anchor "$PIN" --evidence "$REPORT" --evidence-sha256 "$REPORT_SHA"
```

Use [the EFI guide](EFI.md) for the build, full retest, trust boundary,
physical precautions and rollback. Each edition's `homestead.img`,
`manifest.json` and detached signatures are under its profile name.
`SHA256SUMS` also covers the standalone Apple archive. SHA-256 for each disk

- generic `3b1ac61de09a419a981eb0c3db54c617a4b5f89bcc1d23be4bd3731d58c439aa`
- apple-t2-compat `b7af48e1855051a2daab7be9357e587b41c57a86bc4e31c6b13c8801746db30e`

**15/15 virtual checks** on the same pair, 26 firmware boots with fresh
EDK II variables, QEMU 11.1.1 HVF, 4 vCPUs, 4 GiB and no network.
The numbering matches the acceptance packet.

| Checks | Evidence for each applicable edition |
| --- | --- |
| 1–4 | Firmware fallback path, GRUB kernel and signed initrd, GPT matching with verified mappings, multi-user target and no failed services |
| 5 | Wrong password denied, disposable non-root user login confirmed by UID on a private PTY |
| 6–7 | Generic lacks BCE and Navi firmware. T2 boots its separate kernel with resolvable modules and graphics files |
| 8 | No parent digest change or SATA overlay allocation. Guest writes disappear from the RAM overlay |
| 9–10 | Diagnostics on the second SATA drive, safe recovery on NVMe and USB, Forge mutating request denied |
| 11 | Manifest, menu, kernel, initrd, kernel signature, root data, hash tree and kit mutations all rejected |
| 12 | No emulated T2, internal GPU or radio required for a healthy target |
| 13–14 | Temporary LUKS workspace provision, broker capabilities, Forge OpenBLAS discovery, lock, reopen and relock |
| 15 | Final mapper removal, ordered power down or expected early rejection, clean process exit and no panic |

The two disks use the same 4 GiB generation 6 filesystem as Phase 5,
SHA-256 `e0bb998a90c6d509fd6f50a18501a62cca2ba5bddea864d02c6e087e2ae2b502`.
Installed root usage remains 101,126,144 bytes. No added Core packages,
Python or persistent QA service. Boot components reuse Linux, GRUB,
BusyBox, util-linux and device-mapper. Bytes below include all hardware
filesystem space and verity blocks in the kit column.

| Edition | Kernel | Kit | ESP used of 67,108,864 | Logical / allocated disk | Boot s | Idle KiB | Services |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Phase 5 | 7,877,632 | — | — | — | 2.278 | 200,172 | 7 |
| Generic | 8,315,904 | 24,309,760 | 12,501,504 | 4,421,275,648 / 195,035,136 | 5.053 | 219,568 | 5 |
| MacBook | 8,381,440 | 56,012,800 | 12,571,648 | 4,452,978,688 / 228,589,568 | 4.986 | 223,392 | 5 |

The Phase 5 reference was a three-run direct-kernel median. EFI samples
are single normal USB runs and measure Linux to multi-user, excluding
firmware and the six-second GRUB countdown. Idle used memory is measured
five seconds later. Compare as observations under different boot paths.
No change to signed releases, previous checkpoints or physical devices.
Firmware Secure Boot, physical MacBook and Lupercal remain unqualified.

Regression commands included `python3 -B scripts/homestead.py test`
(92 tests, 7 skips), `native-test --docker-context desktop-linux`
(148 tests, 16 skips, native checks passed) and 15 reference passes on
each platform. The existing eight Phase 5 reports still apply to the
unchanged Core input. They do not qualify physical hardware.

## Previous Phase 6A resumption, 2026-12-26 UTC

The earlier exit 1 followed the requested stop during image assembly.
The interrupted builder log ended with a verified generic kernel cache hit.
No image receipt was issued. On resumption, the retry under
`.artifacts/efi-1798283953508852000` failed before assembly. Docker could
not resolve the builder user. Its group database and container image
store returned I/O errors. A kernel receipt read failed on a read-only
Docker filesystem. The only running container was the idle original
builder with `qilin-build` mounted at `/workspace`. No reset or repair.

Core inputs still hash to `9b5fcb1b190b`. The signed generation 6
manifest and eight local reports revalidated using the existing readers.
The pristine builder pair and cached EFI kits still need a fresh hash
check after recovery. The older boot-004 root digest differs. Preserve it.
The original EFI implementation score is 13/24, with 0/15 virtual checks
accepted and 15 pending. Both physical trials remain pending.

Host verification used `python3 -B scripts/homestead.py test` (91 cases,
seven Linux-only skips and 15 reference passes). The nine EFI cases
cover independent edition selection, native staging, FAT accounting and
strict guest evidence. No firmware result is inferred from host tests.

After owner-approved Docker recovery, check the original builder account
and files first. If I/O errors persist, stop before writing to the volume.

```sh
docker --context desktop-linux exec -u builder homestead-builder id -un
docker --context desktop-linux exec -u builder homestead-builder bash -ec 'cd /workspace/homestead-dev/efi && for d in generic-b20cdcc36bd85a2d apple-t2-compat-ee65e8f029adfc38; do (cd "$d" && sha256sum --quiet -c installed); done'
python3 -B scripts/homestead.py verify-evidence --docker-context desktop-linux --generation 6 --anchor d9f6c6504083f6eaee0aa172efdf7bfcca5bf7ba99ba83c92e5b6725f4b0a6d9
python3 -B scripts/efi.py build --profile generic
python3 -B scripts/efi.py verify "$MEDIA" --anchor "$PIN"
python3 -B scripts/efi.py test "$MEDIA" --anchor "$PIN"
```

Take MEDIA and PIN from the new build. After diagnosing the first
firmware boot, use `build --profile both` and repeat verification on the
new pair. The historical cache paths and hashes follow.

## Phase 6A owner stop checkpoint, 2026-12-23 04:08 UTC

Paused at owner request before EFI acceptance. Implementation 54% (13/24).
Each non-QEMU objective has four milestones. Generic and Apple each have
kernel and recipe, pending assembled disk and verified export. Hardware
has pins, modules and aliases, pending packaged verification. Integrity
has Core signature, loader and verity/recovery implementation, pending
negative boots. Regression has baseline and targeted tests, pending full
tests and metrics. Documentation has the guide, pending reports, final
status and accepted commits. QEMU 0/15, 0 failed, 15 pending. Physical 0%.

Generation 6 accepted all eight original suites again on 9b5fcb1b190b.
The six targeted EFI tests passed before the latest guest QA edits.
Rechecked every cached module, kernel hash and alias inventory.
Builder paths below are relative to /workspace/homestead-dev/efi.
- generic-b20cdcc36bd85a2d/bzImage 8315904 bytes, 82 modules.
  SHA256 6d63a35e5e0ec804190922b7b60b6c911a2d9c1a3e795f715d684d3a695232d1
- apple-t2-compat-ee65e8f029adfc38/bzImage 8381440 bytes, 115 modules.
  SHA256 cfbdfab02e7a934195ed86b3f151c991a22647049b4169b0c130873167fffaf3
- tools contains GRUB and genimage. Verified generic cache hit during
  interrupted run efi-1797998841130140000. Stopped the image job and
  confirmed free build lock. No active job, no accepted EFI disk.
  Keep the partial run and all previous outputs.

Resume from this branch. No kernel rebuild or download is needed.
Run the following commands from the checkout.

```sh
python3 -B -m unittest discover -s tests -p test_efi.py
python3 -B scripts/efi.py build --profile generic
python3 -B scripts/efi.py verify "$MEDIA" --anchor "$PIN"
python3 -B scripts/efi.py test "$MEDIA" --anchor "$PIN"
```

Use the new build's directory and independent fingerprint for MEDIA
and PIN. Diagnose the first real firmware boots. Check the latest untried
QA target, idle samples, transient login and vault reopen. Extend the
host parser to require metrics, login and vault evidence, zero failed
units and clean exit. Include efi sources only in native test staging
and guard host-only cryptography tests on the builder. Run the final
build with --profile both and repeat verify/test on its output. Complete
the 15 checks, size and performance comparison and final documentation.
Keep private AGENTS.md and all generated media outside Git.

## Phase 5 complete, 2026-12-22 UTC

Resumed `dev/phase5-forge` at `3b682e5`. Local `9509112` restores the
bounded sandbox wait. `71db9c6` records the [two reviewed components](FORGE.md)
and host checks. `e338dfc` adds the isolated comparison and rejects
ambiguous evidence. All 85 indexed build files matched the staged input.
The original three Forge boots passed revalidation before any new VM ran.
Only the other seven suites needed new reports. No rebuild, download,
export, trust rotation, tag or push.

| Core receipt | SHA-256 |
| --- | --- |
| Staged input | `9b5fcb1b190b23268a3dd8fe4f4068ebfbee75bbd4cd042b755b6022929a07ae` |
| Pristine bzImage | `77666a2fd9e421e81026f303e36cfff9a1e62dadadbaf7397e86e92f75a37ef8` |
| Pristine rootfs.ext2 | `e0bb998a90c6d509fd6f50a18501a62cca2ba5bddea864d02c6e087e2ae2b502` |
| Detached SDK with sources | `f3337fa543df2b8584ecec5b9a05d8cfb9921ae5918990bb30caa425fbfff436` |

Run the read-only check below from this checkout. The generation 6
fingerprint came from the verified boot command. Its ephemeral signing
identity is separate from component release trust.

```sh
python3 scripts/homestead.py verify-evidence --docker-context desktop-linux --generation 6 --anchor d9f6c6504083f6eaee0aa172efdf7bfcca5bf7ba99ba83c92e5b6725f4b0a6d9
```

The builder rehashed the pristine files. All eight suites matched both
digests and the input above. Each action used `python3 scripts/homestead.py
ACTION --docker-context desktop-linux --revision INPUT` with the full staged
input. The 17 disposable HVF boots used four vCPUs, 4096 MiB and no NIC.
Private reports remain under `.artifacts/`.

| Action | Verified result | Report |
| --- | --- | --- |
| `forge --runs 3 --timeout 600` | Reused 44 checks on each boot. Two pinned builds, exact results, cancellation, blocked inputs, detached reuse, coexistence and scoped rollback. | `vm-1797855425134465000` |
| `smoke --timeout 420` | 40 checks and three host-validated inventories. | `vm-1797935372716838000` |
| `cycle --timeout 480` | Three boots sealed the workspace, reopened it through interruption and repaired and restored it in recovery. | `vm-1797935478655593000` |
| `smoke --sdk --timeout 1200` | 46 checks and three inventories, including the guest rebuild and rollback. | `vm-1797935673942992000` |
| `pilot --timeout 420` | 38 checks. Socket and virtual USB revocation took 171 and 169 ms. | `vm-1797935878878838000` |
| `security --timeout 600` | 43 checks. Two encrypted checkpoint totals were 76 and 83 MiB. | `vm-1797935987797814000` |
| `verified-boot --generation 6 --timeout 360` | Ten checks across normal boot, two required verity refusals and safe recovery. | `vm-1797936204646331000` |
| `benchmark --runs 3 --timeout 420` | 99 inventory and 33 capability calls, zero errors, seven services, no resident Core manager. | `vm-1797936341617210000` |

### Checks and audit

The non-root `homestead-builder` retained `qilin-build`, 12 CPUs, 20 GB
RAM and 653 GiB free. Compared the prior and final release records.
The accepted keys and active key matched. The eight-job build preserved
authentication and checked 382 ELF files. The existing private
`.artifacts/phase5-8947a2b/candidate-*.log` records cover `forge-source`,
`forge-test`, `sdk-test`, `build`, `inference` and `sdk --with-forge`.
Both cached archives and the SDK generator matched. Each reference ELF
was reproduced twice and needed only libc. The SDK test covered C, C++,
Rust, CMake, Ninja and CTest.

- `python3 scripts/homestead.py native-test --docker-context desktop-linux`
  passed 40 Rust cases, the hardware diagnostic, C++ ASan/UBSan, schema
  validation and 15 reference cases. Python ran 138 cases with 14 skips.
  The Linux fixture independently corrupted each cached adapter and
  verified that the other recipe stayed usable.
- `python3 scripts/homestead.py test` ran 82 host cases (seven Linux
  fixture skips) and 15 reference cases. `python3 tools/dev/check.py`
  passed 32 workflow, five boot and 15 reference checks. The 11 host
  security contracts and 13 Forge tests passed. `python3 -m unittest
  discover -s tools/dev -v` passed ten tests. `python3 tools/dev/knowledge.py`
  and `git diff --check` passed. [Regression notes](knowledge/issues.md)
  record incomplete evidence and recipe-selection failures fixed during review.
- `python3 scripts/summarize.py .artifacts/vm-1797810928018205000 .artifacts/vm-1797936341617210000 .artifacts/vm-1797855425134465000`
  gives the [comparison and limits](knowledge/benchmarks.md). Median
  equal-work GMP batching ratio was 10.30×. All 18 timed OpenBLAS results
  matched independent integer sums. Service overhead dominated both.
- `python3 scripts/homestead.py forge-compare --docker-context desktop-linux --runs 3 --timeout 420`
  ran twice, including a repeat after tightening the exit checks. Both
  `compare-1797941233181674000` and `compare-1797941537390747000`
  used the pair above. The supplemental kernel comparison checked
  all lengths 1–256 and timed matched scalar and OpenBLAS calls at 64
  and 256. These six boots are separate from the acceptance matrix.

Compared to `v0.2.0-vm`, Cargo dependencies, build configuration and
package makefiles were unchanged. The two recipes share one compiler
site and one verified child site. `readelf -d` on all six commands found
only the existing runtime libraries. The target's Forge directory held
26,941 bytes of search metadata, manifests and signatures. No compiler,
Forge payload, test harness, Python or full BLAS library was added.
Pristine installed size rose by 564 KiB to 101,126,144 bytes.

Read-only SHA-256 checks of the kernel and disk in both `checkpoint-001`
and `checkpoint-002` matched their original manifests. The
[generation 5 verification](#media-and-recovery) and
`shasum -a 256 ../boot-004/SHA256SUMS` matched the recorded values.
No Phase 5 acceptance blocker remains. The branch is ready for the
Phase 6 development handoff. Evidence covers the bounded integer domain
and offline VM only. Native UEFI, Covenant deployment, desktop and Qwen
work remain deferred.

## Batched control, 2026-12-22 NZDT

On `9c1e6a6`, staged input `90f92f1496f8645765ffdb2091cdc33a586c4528e42eede8f82ed52bfba2b241`,
ran `build`, `sdk --with-forge`, `forge --runs 3 --timeout 600` through
the desktop-linux workflow below. Supply the complete `--revision` for
SDK and guest commands. Authentication preserved, 382 ELF checks, 101,015,552
installed bytes. Original kernel, root SHA-256
`a8e25edc08d3e2e97d1a37ba140669cc8cfec92813aa54b71e30f66389c7c268`.
All three boots passed 31 checks each (`vm-1797853485386334000`).
The [equal-work comparison](knowledge/benchmarks.md) includes all 33
single calls, three groups of eleven and no arithmetic errors.

The adapter change first failed the previous source and ELF pins as
expected. Reviewed and pinned the new 30,776-byte ELF. `forge-test`
reproduced it twice. The first `native-test` exposed a premature SSL
import in the offline Buildroot interpreter. After fixing the endpoint
guard it passed 39 Core tests, the diagnostic, ASan/UBSan, inventory
schema, 127 Python cases (13 skips) and 15 reference cases. The host
`test` command ran 72 cases (seven Linux fixture groups skipped) and 15
reference cases. All ten tooling tests passed. Read-only `verify-media`
with the recorded generation-5 anchor and the `SHA256SUMS` digest
reconfirmed the original boot-004.

Repeated the same build, SDK and three-boot sequence for input
`dc8011a9149fdd0642cb1fea3c4eb670c9703d69469016facb336a03dff03707`.
Root `2cf8f314040194195574a1dc117adb3496ba71add3f24cd9d70d2919b7009ad2`,
same kernel, 382 ELF checks, 101,019,648 installed bytes. All 32 checks
passed on each boot, including 16 copies of C(4096,2048)
(`vm-1797854086155246000`). Median compiler cancellation was 250,840 µs.
The single verified child reduced launch overhead. Remove the inconclusive
pidfd experiment before the two-component image.

## Resumed Forge acquisition, 2026-12-22 NZDT

Resumed `8947a2b` and the four interrupted edits. The builder was idle
on desktop-linux (uid 1001, 12 CPUs, 19 GiB RAM and 652 GiB free). For
the following workflow commands use `python3 scripts/homestead.py ACTION
--docker-context desktop-linux`. `doctor`, `forge-source` and `forge-test`
passed on input `90f92f1496f8645765ffdb2091cdc33a586c4528e42eede8f82ed52bfba2b241`.
Six reviewed members came from the existing archive. The scratch check
refused overwrite and single-byte damage and reproduced the 30,776-byte
libc-only executable twice. No external download was used for these checks.

A file occupying the cache directory initially looked like a cache miss.
The [acquisition workflow](FORGE.md#source-selection) now rejects it before
network access. `python3 -m unittest discover -s tests` ran 72 cases with
seven skips, including nine Forge cases. The ten security contracts, ten
tooling tests, `python3 tools/dev/check.py` (29/5/15) and
`python3 tools/dev/knowledge.py` passed. Next compare the batched guest
with the original eleven calls and keep the same workload on the final pair.

## First Forge guest, 2026-12-21 NZDT

`6969253` records the single-input measurement. On the same original
Forge pair `pilot --timeout 420` passed 38 checks in 58.85 s, virtual
USB revocation in 166 ms (`vm-1797812684964654000`). The updated native
interface binds an ordered list of one to sixteen pairs to each approval.
Its host contract failed initially, then all ten security contracts,
49 fast checks and the full `native-test` passed (38 Rust cases, 122
Python cases including 13 skips, 15 reference cases and sanitizer and
inventory checks). Timings for the grouped calls require the new image.

Local `4321d90` plus the guest harness produced staged input
`0ac81edc4ca4cb5752883fe7210098466d7eba30e6c6e3f31c4ffa4ff478b078`.
Ran `build`, `sdk --with-forge` and `forge --timeout 600` with the
desktop-linux workflow below, supplying this full revision for both
media actions. Original kernel, 382 ELF checks, authentication preserved,
100,995,072 installed bytes. Root SHA-256
`63905045b5d867f981d0628a819597981c3bd7600ce428d99467f09c646e7572`.
All 28 checks passed on the first guest in 59.53 s
(`vm-1797812507630260000`). No simulated provider or component was
attached. The real compiler ran in the guest with an enforced budget.
Cancellation during cc1 took 299,102 µs. The successful worker used
41,742,336 peak bytes and 2,456,507 µs including transient service launch.
The signed executable matched the independent pin. License substitution,
digest blocks, rollback, requalification without SDK and cache damage
were checked. The host matched the 153-digit result to math.comb.

`python3 scripts/summarize.py .artifacts/vm-1797812507630260000`
reported 11 broker calls with median 203.911 ms, including a 1.092 ms
median child execution. The paired difference was 202.927 ms. Seven
256-call batches inside qualification took 15.650–16.223 ms each.
The two workloads differ. Measure bounded multi-input calls with equal
work to address high per-request overhead. Host checks passed 29 workflow,
five boot and 15 reference cases after extending the export gate fixture
for the eighth suite. The full host discovery ran 67 cases with seven
skips, and all ten development tooling tests passed.

## Phase 5 preflight, 2026-12-21 NZDT

On `9fedf7f` plus the two broker tools, `native-test` passed 38 Rust
tests and the diagnostic, sanitizer and schema checks. Python ran
121 cases including 13 skips and 15 reference cases. All ten host
security contracts passed. The initial host schema rejected the new
action. It now accepts only the two bounded Forge tool shapes.

On `fb65c23` plus the bounded build, qualification and publication changes,
the first Rust compile caught a moved plan with a borrowed generation ID.
Retaining the ID independently fixed it. `native-test` then passed 37 Rust
tests, ASan/UBSan, diagnostic and inventory checks, 119 Python cases
including 11 skips and 15 reference cases. `python3 -m unittest discover
-s tests -p test_security_contracts.py` passed nine contracts. These
are preliminary checks. The compiler, isolation and transaction still
require a real guest.

Source packaging landed in `02d24f2`. New native discovery, media and
approval regressions initially failed against the old command as expected.
After implementing resolution, `native-test` passed 34 Rust cases,
C++ ASan/UBSan, the hardware diagnostic and host schema checks, 118
Python cases including 11 skips, and 15 reference cases. The cases include
signed but substituted inputs, a changed search index, a corrupt signature,
missing dependencies, unsupported CPU and refusal of an authority field.

Local `7d443f0` records the measurements. For the next increment
`python3 scripts/homestead.py forge-test --docker-context desktop-linux`
verified the pinned archive, members and adapter, packaged eight files
with a temporary key, and reproduced the registered 30,776-byte ELF
twice with the existing cross compiler. Only libc.so.6 is needed.
The builder never ran the result. The four `test_forge.py` cases,
two `test_release.py` cases, `tools/dev/check.py` and the knowledge
check passed. See [source selection](FORGE.md) for the pin and limits.

`git status --short --branch`, `git log -5 --oneline --decorate` and
`git rev-parse HEAD v0.2.0-vm^{commit} v0.1.0-baseline^{commit}` confirmed
`dev/native-rewrite` and the VM tag at `7aa9758`, baseline `0063c79`,
expected origin and only the owner's untracked AGENTS.md. Created
`dev/phase5-forge`. No network query or push. The original
`verify-media` command below and `shasum -a 256 ../boot-004/SHA256SUMS`
matched the independent generation 5 pin and prior checksum.

The original Docker Desktop container was stopped (exit 255, no OOM
flag). Verified its image and named volume, then used
`docker --context desktop-linux start homestead-builder`. Ran
`python3 scripts/homestead.py ACTION --docker-context desktop-linux`
with `doctor` and `bootstrap`. Ubuntu 24.04.5, UID 1001, 12 CPUs,
19,998 MiB RAM, 4,095 MiB swap and 652.4 GiB free. All 14,985 files
matched the pinned Buildroot archive. No competing make or ninja.
Prior Core input, image digests and installed bytes matched the matrix
below. The Intel Mac reported 16 threads, 32 GiB, AC power, 1.7 TiB free,
Python 3.13.1 and QEMU 11.1.1. Host `python3 tools/dev/check.py`
passed 28 workflow, five boot and 15 reference checks.
The [checklist](../DEVELOPMENT_STATUS.md) records the remaining sequence.

The first benchmark preparation was interrupted by a session restart.
There was no completed report or running VM. After the replacement
passed, the revision-checked `release-image` removed only that interrupted
copy. Extended the injected harness to count all six installed commands
and time a verified `homestead-core capabilities` read. The incomplete
sample test initially failed as expected, then passed with the host
validator. Reran the 48 checks and `python3 tools/dev/knowledge.py`.

`benchmark --runs 3 --timeout 420 --revision` with the full `7130d3a8`
input below passed on the original pair (`vm-1797810928018205000`).
The six executables totaled 4,450,240 bytes and the pristine filesystem
used 100,548,608 installed bytes. All three offline HVF guests powered off
with seven running services and no resident Core. Median multi-user entry
was 2.304 s (2.264–2.423), idle memory 198,616 KiB (197,648–199,840)
and first boot service memory peak 4,444,160 bytes (4,378,624–4,452,352).
One busy tick in 6,000. One warm-up and 11 timed calls per operation
per boot, 99 inventory calls and 33 registry calls, zero errors.
Median registry read 8,757 µs (8,342–10,142).

## Phase 3–4 integration, 2026-12-14 NZDT

Start at [the development checklist](../DEVELOPMENT_STATUS.md). This
matrix uses the same pristine Core pair for every row. Earlier results
below are diagnostic history.

- Input `7130d3a85a4f3ef2f111aafeb5044d22fbc251f29bc7af37a5d67ac19913415b`
- Kernel `77666a2fd9e421e81026f303e36cfff9a1e62dadadbaf7397e86e92f75a37ef8`
- Root `a35918650422305aa2c4e56697b8d67e773e1e823b9b470340c32fd71b6e895c`
- Verified boot generation and local minimum **5**. Independent public
  key SHA-256 from the signed boot run before export
  `348f00c05e37f7245b0b67aa886008ba46b76ae3886e5cf47b1bd1f07ac18498`.
  This ephemeral VM signing identity is separate from the builder's
  established component release trust. Previous QA used generation 4.

Run `python3 scripts/homestead.py ACTION --docker-context desktop-linux`.
Add `--revision` with the full input above for guest actions, SDK packaging
and export. Guests use HVF, four vCPUs, 4096 MiB and no external NIC. The
runner checks for poweroff and retains private reports under `.artifacts`.

| Action | Observations | Local report |
| --- | --- | --- |
| `native-test` | 34 Core Rust tests, hardware diagnostic, C++ ASan and UBSan, 109 Python cases including 10 skips, 15 reference cases and host inventory schema passed. | Non-root builder |
| `build` | Eight jobs, preserved authentication and release pins, 382 ELF checks, 100,548,608 installed bytes. | Core |
| `pilot --timeout 420` | 38 checks passed in 56.58 s. Includes actual server exit after virtual USB disconnect and refusal of unsupported offload. | `vm-1797183225076439000` |
| `cycle --timeout 480` | Three boots passed in 42.39, 25.58 and 55.23 s. The same writable overlay preserved the encrypted workspace, task evidence, audit and quotas. | `vm-1797183336283789000` |
| `security --timeout 600` | 43 checks passed in 137.83 s. Includes enforced firewall, quota and owner boundaries, restricted advisor, rotated journal tampering, encrypted block repair, committed restore recovery, retention and clean refusal to collect damaged data. | `vm-1797183513579775000` |
| `smoke --timeout 420` | 40 checks and three host-validated inventories passed in 40.77 s. No Python, optional engineering stack or failed services. | `vm-1797183706790318000` |
| `sdk`, then `smoke --sdk --timeout 1200` | 46 checks and three inventories passed in 147.32 s. Read-only SDK, signed import, isolated guest compilation, detached tools, shared payload and rollback. | `vm-1797183881923760000` |
| `verified-boot --generation 5 --timeout 360` | Ten checks passed in 86.24 s. Wrong key, stale generation, forged entry and changed kernel or initramfs rejected. Four boots covered normal, corrupt root, corrupt verity tree and safe recovery. | `vm-1797184142046598000` |
| `benchmark --runs 3 --timeout 420` | Three clean boots. Median multi-user entry 2.235 s and idle memory 191.39 MiB. One busy tick in 6,005. | `vm-1797184292797906000` |

The host recomputed the staged input digest and revalidated all seven
suite records with `scripts/homestead.py`'s `evidence` function before
export. The 14 boots all powered off. The two deliberate verity faults
were required to refuse startup. The [benchmark table](knowledge/benchmarks.md)
records work counts and ranges.

The separate [SDK](DEVELOPMENT-TOOLS.md) reused the approved builder
trust and the prepared engineering tools. Generator revision
`784e9860d499e9178344bf599062295604965abd84f6d9a8e5d2cfafee638c58`,
media SHA-256
`59a6b195b5781e818ea0bd57c6a47a1876e22942b4535f0083bcad142a2c4e9b`.
No release key changes or SDK content in the Core export.

Boot two damaged a newer manifest and killed the actual restore process
after the intent was durable. Boot three blocked unlock and repair while
pending, cancelled the incomplete trial, returned idle on retry, rejected
the damaged backup and refused collection. It repaired the exact generation
from the unchanged encrypted active copy, verified the newer text, then
restored the older checkpoint and denied Pilot in safe recovery. Shutdown
was clean on each boot. This tests process failure across restarts.

Host checks passed `python3 tools/dev/check.py` (28 workflow, five boot,
15 reference), `python3 -m unittest discover -s tests -p test_security_contracts.py`
(eight contracts), `python3 -m unittest discover -s tools/dev` (ten)
and `python3 tools/dev/knowledge.py`. They include the host-only schema and
signature cases skipped by the builder. After the native run, extra
host-only regressions covered unreviewed inference source edits and
rejection of altered suite evidence before media transfer. A matching
image marker cannot substitute for a missing check or wrong engine pin.
The shared owner challenge schema initially rejected the broker's valid
object. The added contract now requires its exact domain and ten fields.
These host tests and schemas are outside the Core build input.

The final Core kernel configuration confirmed built-in USB storage, UAS,
VFAT, exFAT, virtio DRM, virtio input and evdev. The Buildroot configuration
selects systemd as the udev provider and the target contains systemd-udevd.
Both recipe inventories matched the recorded Human plan fingerprint.

The [source review](knowledge/phase4-sources.md), [measurements](knowledge/benchmarks.md),
[Pilot contract](PILOT.md), [recovery boundaries](SECURITY.md) and
[Human plan](knowledge/human.md) describe what these checks cover.

### Media and recovery

The following commands succeeded using the independent public pin above.
The export creates a new directory exclusively. Do not repeat it into
the existing destination.

```sh
python3 scripts/homestead.py export --docker-context desktop-linux --revision 7130d3a85a4f3ef2f111aafeb5044d22fbc251f29bc7af37a5d67ac19913415b --boot-id 004 --generation 5 --anchor 348f00c05e37f7245b0b67aa886008ba46b76ae3886e5cf47b1bd1f07ac18498
python3 scripts/homestead.py verify-media --boot-id 004 --generation 5 --anchor 348f00c05e37f7245b0b67aa886008ba46b76ae3886e5cf47b1bd1f07ac18498
```

The private sibling `boot-004` passed sparse transfer and read-back.
An independent Python hashlib pass checked all seven SHA-256 entries,
the original kernel and root digests, signed data, generation and all
seven local report references in `installation.json`. The directory
and regular files deny group and other access. Allocated size at export
was 149.85 MiB, including the sparse 4 GiB root. The SHA-256 of
`SHA256SUMS` is
`8ce7080ec5834cd4861d37fe228e539ee07c4fa31ded39bda2ea1c2d9d6c93b0`.
The pristine root excludes injected test workloads. The signed initramfs
retains explicit verification entries. Keep this bundle private.

Keep the independently rechecked `boot-003` pair and all earlier boot
and checkpoint directories. The [consolidation plan](knowledge/human.md#conservative-storage-consolidation)
records measured builder usage and what needs to survive. No build
environment, recovery image or owner key was retired.

### Physical deployment remains unverified

The removable-device test used QEMU USB storage, VFAT and ephemeral
independent signers. No real Covenant was provisioned. Test hardware
transport, disk changes, signer custody, real UAS and exFAT separately.
The two virtual DRM nodes tested isolation and a real kernel ioctl.
CPU inference used a generated test model. Driver compatibility, GPU
offload, model quality, NUMA and ECC remain unmeasured on target machines.
The offline nftables results cover the VM. Networked deployment, firmware
Secure Boot, TPM-backed rollback, physical power loss and independent
external backup recovery require separate validation.

### Integration history

### Resume at 06:10 NZDT

Retained the entire working tree on `dev/native-rewrite` at `136fcf8`.
No active Homestead jobs. An unrelated QEMU managed by Lima was left
untouched. `doctor --docker-context desktop-linux` confirmed builder UID
1001, 12 CPUs and 663.6 GiB free. The incoming input was
`22d36bf3c8614c7b95b04f0e5c8448192443aa841a14f4f810cfd6ede95850a6`.
It differed from the builder's most recent input only in four encrypted
recovery files. Host checks passed 26 workflow, five verified boot, 15
reference and seven security contract cases.

`python3 scripts/homestead.py pilot --docker-context desktop-linux --timeout 420 --revision ae9779a9f7fccd7ca91868cc052ce5c30b3d648dd8e5bef939c11b79911c2f1f`
stopped at `llama_model_pin` after 21 completed checks. This run used
the protocol fixture. A new host assertion requiring real inference,
isolation and cleanup failed against the old parser. The builder had no
llama.cpp cache or package. See [the reviewed source](knowledge/phase4-sources.md).

The snapshot-only diagnostic observed exit 74 before model verification
and clean shutdown. The worker now checks interface flags in its own
namespace. `inference` completed the 326-step CPU server cross-build with
eight jobs, an isolated cache (291 MiB including source and output) and
no target installation. The stripped binary is 10,334,576 bytes. Its
ELF dependencies are libatomic, libstdc++, libm, libgcc_s, libc and the
loader. The [QA pins](../build/recipe.json) bind that binary and a
104,032-byte generated one-layer test vector. A separate regression test
showed that the original host accepted missing inference metrics.

Read-only Python hashlib verification of `boot-003` compared both files
with SHA256SUMS and all four original independent VM report markers
for `101b751e`. Kernel `6df0390e20f0c60932a96a5198a78a65b1fde1113b815ea755bb46511cd3f6c4`
and root `f89e37a5e4c290d6948a8adc5cf1532b2eaa01d7fc7d03165934a7909f9df79e`
matched. No recovery or earlier failed test image was altered.

### Optional engine qualification

Input `0359a3f28a88b028d1fc5be3aaa0a307b0258437515daa00a6cc6dd822fb3096`
passed the incremental eight-job Core build. The scan covered 382 ELFs
and the installed footprint was 100,544,512 bytes. All actions use
`python3 scripts/homestead.py ACTION --docker-context desktop-linux`
with the complete `--revision` for each guest. Both guests ran offline
on four HVF vCPUs with 4 GiB RAM and powered down cleanly.

- `pilot --timeout 420` passed 36 cases in 46.23 s, report
  `vm-1797182651482507000`. The isolated worker saw the disabled sit0
  fallback and loopback. Both invalid pins produced the expected refusal.
  The real pinned engine evaluated the generated GGUF in two tasks. The
  first completed directly. The second requested inventory, awaited approval,
  used its observation and completed. The guest checked the live server
  process and both processes had exited before completion.
- `security --timeout 600` passed 42 cases in 130.16 s, report
  `vm-1797182754014468000`. This covered detection and repair of an actual
  damaged ciphertext object with an exact source digest and rejection of
  two mismatched sources. [Measurements](knowledge/benchmarks.md) record
  the work counts and limits.
- Review found that b10702 treats layer count alone as advisory and
  collection skipped rechecking live blocks with zero garbage. Adding
  host assertions for missing checks produced two failures. Added checks
  for CPU fallback on a scoped virtual device, USB disconnect while the
  real engine awaits approval and a damaged block during collection with
  nothing to prune.

### Persistent process and scoped acceleration

Input `a3967b0d454cb02182ba5c8568ef3d15ac11aceb8b7318d4f273c33c38d51bbb`
passed `build` with 382 ELF checks and 100,483,072 installed bytes.
`python3 scripts/homestead.py pilot --revision <input> --timeout 420 --docker-context desktop-linux`
passed all 29 cases in 53.54 s, `vm-1797165459358466000`.
One deterministic process handled three turns, with a second invocation
repeating the work on one of two virtio DRM render nodes. The real driver
answered a capability ioctl. No GPU inference, accelerator performance or
physical device behavior was measured. The suite also rejected a stale
pin, missing accelerator consent and an extra frame, and checked process
exit after cancellation and removable disk disconnect.

The pre-integration `native-test` ran 32 Rust tests, 107 Python cases
(nine skips), 15 reference cases and sanitizers. Mac checks passed
26+5+15 and six security contract cases. No engine was in the pinned
source cache. The adapter and engine must be qualified separately.

### Signed USB transport and independently authenticated grant

Input `caf8f4be195f8ffcb61c83a1e73ca25108aaf25a9122ce6e95ccde0bc6711ef7`
passed the incremental build, kernel capability gate and Python-free
scan of 382 ELFs. Installed size was 100,315,136 bytes. The cached Linux
archive matched the reviewed local Buildroot recipe. See the
[source record](knowledge/phase4-sources.md).

`python3 scripts/homestead.py pilot --docker-context desktop-linux --revision <input> --timeout 420`
passed 23 checks in 50.36 s on four HVF vCPUs with 4 GiB RAM.
See `vm-1797164894002533000`. A read-only QEMU FAT disk carried only
the public manifest and detached signature. An independent pin arrived
through the injected QA boot arguments. A different ephemeral owner key
signed the task challenge in guest memory. Generation rollback, wrong
signer, identical issuer and owner, truncated grant, replay, policy
separation and live owner key replacement were exercised. The real guest
USB driver observed QMP removal, and the broker revoked the task with
neither the runner nor its child left running. See the
[measurements](knowledge/benchmarks.md). No real USB operation occurred.

Before implementation the new manifest and binding examples failed the
Pilot schema and the five required USB checks were absent. Host
`python3 tools/dev/check.py` passed 26+5+15 and five security contract
tests passed after correction. `native-test` ran 31 Rust tests and 106
Python cases (eight skips), plus sanitizers and the archived suite. A
QEMU 11.1.1 control-only check with CPUs stopped passed. Replacing its
deprecated monitor flag with the supported monitor object removed the
warning. The guest test used the latter. A resident-worker policy was
still rejected by the schema before the next increment.

### Storage and recovery

Input `863a4a4294f2c41c24eb5093906781fc47b63555d018d6ccf87f8139d86610bc`
passed `build` with eight jobs, 384 ELF checks and 100,388,864 installed bytes.
Use `python3 scripts/homestead.py ACTION --docker-context desktop-linux`
and add `--revision <input>` for guest checks. Both runs used HVF, four
vCPUs and 4 GiB RAM. The workflow released both disposable copies.

- `security --timeout 600` passed 40 checks in 127.42 seconds,
  `vm-1797164225756311000`. Configurable capacity, hard limits, explicit
  retirement with a verified fallback, ciphertext reuse, undo, failed
  preflight, committed-intent replay, verified rotation, assessment
  continuity, archive damage and emergency lock all passed.
- `cycle --timeout 420` passed in 45.21, 39.50 and 31.62 seconds,
  `vm-1797164407607334000`. The second boot deliberately stopped the
  restore process during materialization. The third boot blocked unlock,
  reconciled the intent twice, rejected a truncated manifest, verified the
  unmodified newer data, restored the older good backup and denied Pilot
  in recovery. These are process interruption and reboot tests. No
  simulated power-loss guarantee or physical validation follows.
- During development `native-test` passed 29 Rust tests, the sanitizer
  checks, 104 builder Python cases (six skips), 15 reference cases and
  the schema sample. Host `python3 tools/dev/check.py` passed 25+5+15,
  and `python3 -m unittest discover -s tests -p test_security_contracts.py`
  passed four. Final integration still requires all suites on one pair.

### Starting tree

Resumed `dev/native-rewrite` at `136fcf8` with eight edited files, the
owner instructions and two untracked catalogue files. No branch change.
Automatic review declined a host-wide process listing. No busy builder
processes appeared in the authorized container, and none of nine existing
repository VM disks had an active file lock. This is a check of project
media only. The builder had 12 CPUs, 19,998 MiB RAM and 663.7 GiB free.
The [Human plan](knowledge/human.md) records the two matching recipe
inventories and a preservation-first storage plan.

The uncommitted input was
`e46cc6bd1e0f4625c98fbfe3befd8f5cc07630b8c91fa2b43f0e7540f8f5a052`.
Run the following through `python3 scripts/homestead.py` with
`--docker-context desktop-linux`. For VM suites add `--revision <input>`.

- `python3 tools/dev/check.py` passed 25 workflow, five boot and 15
  reference checks on the Mac. `doctor` and `native-test` passed. The
  builder ran 103 Python cases with five skips, 15 archived cases,
  the Rust unit tests, C++ sanitizers and inventory schema validation.
- `build` used eight jobs, preserved local authentication and passed
  the 384-ELF Python-free scan. The installed size was 100,290,560 bytes.
- `cycle --timeout 420` passed three HVF boots on the same disposable
  disk. Sealing, reopening after restart and safe restoration took
  50.62, 36.75 and 46.04 seconds including shutdown. Task evidence,
  Pilot audit head, a project file and quotas survived. The workflow
  released the test copies. See `vm-1797163464412903000` locally.
- `security --timeout 600` passed all 34 inherited cases in 129.75 s
  under HVF on that input. The deliberately unusable allocation failed
  preflight without changing the active image. Restoring the retained
  image succeeded. See `vm-1797163661472002000` locally.
- Before extending the gates, all six new security omission probes
  incorrectly passed the host parser. A storage settings example also
  failed schema validation. These are tests for the next change.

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
