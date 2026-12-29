# Third-party software and attribution

This inventory covers the public source tree. The [Apache licence](LICENSE)
covers original Homestead contributions. It grants no rights to separate
upstream code, trademarks, data, models or firmware. References, package
names, checksums and generated dependency metadata identify upstream
inputs. The project does not claim ownership of those facts.

The source checkout contains configuration, packaging logic, adapters
and tests. It contains no downloaded crate sources, OS images, upstream
kernel patches, vendor firmware or model weights. Preserve the applicable
copyright, licence, attribution and modification notices when redistributing
dependencies. The table below is not a binary distribution clearance.

## Native Rust dependencies

These declarations were checked against the cached package manifests
for the [locked versions](native/package/homestead-core/src/Cargo.lock).
Include the selected licence text and applicable notices with any binaries.
An OR permits selection. An AND requires both parts.

| Packages | Upstream SPDX expression |
| --- | --- |
| itoa 1.0.11, libc 0.2.158, proc-macro2 1.0.86, quote 1.0.37, serde and serde_derive 1.0.210, serde_json 1.0.128, syn 2.0.77 | MIT OR Apache-2.0 |
| memchr 2.7.4 | Unlicense OR MIT |
| ryu 1.0.18 | Apache-2.0 OR BSL-1.0 |
| unicode-ident 1.0.12 | (MIT OR Apache-2.0) AND Unicode-DFS-2016 |

The Unicode data notice remains required with the covered data or
derived software regardless of the Rust licence selected.

## External build and runtime inputs

| Input | Terms and scope |
| --- | --- |
| [Buildroot](https://buildroot.org/) | GPL-2.0-or-later build framework. Its packages carry individual terms. |
| [Linux](https://www.kernel.org/doc/html/latest/process/license-rules.html), BusyBox, GRUB | Linux and BusyBox are GPL-2.0-only. Respect the Linux syscall exception where applicable. GRUB is GPL-3.0-or-later. Treat each as a separate work. |
| [Security, system and inference dependencies](docs/knowledge/phase4-sources.md) | See the versioned inventory for systemd, util-linux, cryptsetup, e2fsprogs, nftables, libseccomp, libcurl, OpenSSL and the optional MIT-licensed llama.cpp source. Model rights are separate. |
| [Forge](docs/FORGE.md) | GMP offers LGPL-3.0-or-later or GPL-2.0-or-later. OpenBLAS uses BSD-3-Clause with component notices. Honour the chosen terms, including relinking rights where applicable. |
| [Development tools](docs/DEVELOPMENT-TOOLS.md) | GCC and binutils have GPL terms. Runtime exceptions apply only to eligible files. Rust has MIT and Apache terms and additional component notices. CMake and Ninja retain their package licences. |
| [EFI and hardware](docs/EFI.md) | Keep component-specific terms for OVMF, QEMU, GRUB tools, genimage, radio and audio packages, T2 patches and Linux firmware. A firmware hash supplies no redistribution permission. Check the vendor licence for every blob. |

Before distributing any generated image, SDK or optional kit, run the
[Buildroot legal information workflow](https://buildroot.org/downloads/manual/manual.html#legal-info)
for each actual configuration. Review its warnings and supplement it for
external toolchains, manually staged packages, firmware and other inputs
outside Buildroot. Provide corresponding source, build scripts, notices,
licence texts and installation or relinking information where required.
Review any combination of Apache-2.0 and GPL-2.0-only code in a single
work before distribution. This source release makes no such licence grant.
