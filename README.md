# Homestead OS

**An experimental x86-64 Linux operating system for engineering computation.**

Homestead lets a user or an AI assistant request a numerical tool, check its results and roll back the installation. Signed components establish provenance. A broker enforces the user’s permissions. Independent calculations check the answers before a tool is activated.

[Run the checks](#run-the-checks) · [Architecture](#architecture) · [Measured results](#measured-results) · [Build guide](docs/BUILD.md) · [Security boundaries](#security-boundaries)

> **Development status**
>
> The compact EFI images passed **30/30 functional cases** in QEMU. **All six timed boots missed the one-second target.** Physical hardware testing is pending. This is a source release. Boot images and private test records are excluded.

## Architecture

Buildroot 2025.02.20, Linux 6.12.27 and systemd 256.17 provide the base system. The generic x86-64, MacBook T2 and dual-socket Lupercal profiles share one Core. Hardware kits and the engineering SDK are packaged separately.

| Subsystem | Responsibility | Implementation |
| --- | --- | --- |
| [EFI boot](docs/EFI.md) | Start from USB, SATA or NVMe. Locate partitions by identity, verify the root and hardware kit, and keep temporary writes in RAM. | [Early boot](efi/init) · [Firmware tests](scripts/efi_vm.py) |
| [Core](docs/CORE.md) | Discover hardware, resolve signed dependencies, activate a generation atomically and roll it back. | [Inventory](native/package/homestead-hardware/src/main.rs) · [Component interface](schemas/component-v1.json) |
| [Pilot](docs/PILOT.md) | Route model requests through owner policy. Keep model execution and tool execution in separate unprivileged workers. | [Broker](native/package/homestead-core/src/src/bin/homestead-broker.rs) · [Authority checks](native/package/homestead-core/src/src/authority.rs) |
| [Forge](docs/FORGE.md) | Build reviewed tools in isolation, test their answers and qualify them for activation. | [Recipes](native/package/homestead-core/src/src/forge/recipe.json) · [Worker](native/package/homestead-core/src/src/forge/worker.rs) |
| [Storage and recovery](docs/SECURITY.md) | Separate human and Pilot allocations, enforce quotas, encrypt the workspace and restore checkpoints in the offline VM. | [Vault](native/package/homestead-core/src/src/bin/homestead-security/vault.rs) · [Checkpoints](native/package/homestead-core/src/src/bin/homestead-security/checkpoints.rs) |

### How Forge qualifies a dot product

A user can ask Forge which component supplies `math.dot`. On a running Homestead guest, this read-only query requires no compiler or network access.

```sh
printf '%s\n' '{"schema":1,"action":{"op":"discover","query":"math.dot"}}' | homestead-core forge
```

1. **Discover.** The catalogue identifies a candidate. Only a reviewed recipe can select source code for a build.
2. **Authorize.** An approval binds the selected recipe, dependencies and resource limits. A component signature alone grants no authority to Pilot.
3. **Build and check.** A restricted worker compiles the OpenBLAS routine using a detached SDK. The test harness compares its answers with independently calculated integer sums.
4. **Activate or roll back.** Core commits a verified generation. A failed qualification leaves the previous selection intact.

The adapter accepts two equal-length vectors of 1–256 signed 16-bit integers. Even the worst-case absolute sum is at most 2³⁸. Every product and partial sum fits exactly in binary64, so the test requires exact equality. See the [comparison driver](tests/forge_compare.c) and [host verifier](scripts/forge_compare.py).

## Measured results

### Firmware boot

The test runner starts QEMU with OVMF and a fresh firmware variable store. Firmware discovers `EFI/BOOT/BOOTX64.EFI` on a GPT disk. No direct kernel injection contributes to these results.

| Compact edition | Complete export | Functional cases | Linux to multi-user, three normal USB boots |
| --- | ---: | ---: | --- |
| MacBook Pro 2019, Apple T2 | 343.17 MB | 15/15 | 3.019 s · 3.144 s · 3.049 s |
| Lupercal, dual-socket NUMA profile | 232.22 MB | 15/15 | 2.867 s · 3.137 s · 2.987 s |

Both exports met the 1 GB limit. The [image builder](efi/image.py) stores 105.9 MB of nonzero root data. At boot, device mapper restores the original 4 GiB address space beneath dm-verity without unpacking it into RAM.

The performance test requires **every** normal boot to reach the multi-user target in under one second, excluding firmware and GRUB. The acceptance command returned failure and retained the measurements.

The 30 cases included 14 intact boots and 16 deliberate corruptions. The earlier full-size layout passed 39 firmware cases across generic x86-64, MacBook and Lupercal. The compact generic edition has no recorded boot result. [Test conditions and evidence](docs/STATUS.md#compact-efi-results)

### Numerical validation

Across six VM boots, all **1,536** OpenBLAS prefix results matched the integer reference. With preloaded inputs, the median paired scalar-to-OpenBLAS time ratio was **1.79×** at length 64 and **2.71×** at length 256. The scalar loop won one of the 48 length-64 comparisons.

Those ratios measure the computation alone. In a separate end-to-end test, service overhead consumed 75–83% of grouped request time. [Method, ranges and controls](docs/knowledge/benchmarks.md#openblas-kernel-control-2026-12-23-nzdt)

### System regression

Core generation 6 passed [eight acceptance suites](docs/STATUS.md#phase-5-complete-2026-12-22-utc) on one kernel and root filesystem pair. The installed root occupied **101,126,144 bytes**. Compilers, the full BLAS library and a Python interpreter are absent from the minimal Core profile.

## Run the checks

On a Unix-like host with Python 3.11+ and a POSIX shell, start with the offline checks. Use `cryptography` and `jsonschema` for signature and schema coverage. Review any reported skips.

```sh
git clone https://github.com/fanweiqi424/homestead-os.git
cd homestead-os
python3 -B tools/dev/check.py
```

The [compact media tests](tests/test_compact_efi.py) reconstruct a synthetic root, reject modified data and exercise the time limit. These checks need no VM, boot image or credentials. Run `python3 -B scripts/homestead.py test` for the broader host suite with native toolchains.

## Reproducing a build

1. Follow the [builder prerequisites](docs/BUILD.md) and verify the [pinned Buildroot archive](build/recipe.json). The workflow uses an existing non-root Linux builder and a populated source cache.
2. Establish [your own release trust](docs/CORE.md#release-trust) on a fresh builder. Keep existing installations and their signing identities separate.
3. Build Core and collect the [same-image regression evidence](docs/BUILD.md#exporting-a-validated-installation). The [EFI workflow](docs/EFI.md) additionally requires a matching generation 6 receipt and an independently recorded trust anchor.

The public checkout supports the host checks. Reproducing the recorded EFI build also requires private local inputs. A cold build from an empty cache remains unverified. Fresh signatures change the image hashes.

## Security boundaries

- **Boot trust.** The first EFI executable is unsigned for firmware Secure Boot. Verify the external media receipt before use. GRUB signatures and dm-verity protect subsequent stages relative to that initial trust decision.
- **Authority.** Pilot ships without a model, configured provider or default grant. The broker checks authorization separately from component integrity.
- **Physical hardware.** VM tests establish guest behavior. They cannot qualify T2 input, cooling, graphics, wireless operation, physical EPYC topology or ECC. Restricted Apple radio firmware and NVIDIA acceleration are absent.
- **Distribution.** Keep generated media, authentication data, signing keys and raw QA records private.

[Development status](DEVELOPMENT_STATUS.md) · [Hardware discovery](docs/HARDWARE.md) · [Settings migration](docs/SETTINGS.md) · [Design decisions](docs/knowledge/decisions.md) · [Known issues](docs/knowledge/issues.md)

## Licence

Original Homestead OS code is licensed under the [Apache License, Version 2.0](LICENSE)
(`Apache-2.0`). [NOTICE](NOTICE) records attribution. The
[third-party inventory](THIRD_PARTY.md) identifies separate dependency
terms and the additional obligations that apply to generated distributions.
