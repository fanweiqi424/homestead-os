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
dependencies. This audit covers source publication. Distribution of
generated media needs a separate review.

## Source licensing and verified inputs

[NOTICE](NOTICE) credits the original contributors. The
[REUSE annotations](REUSE.toml) assign the SPDX identifier `Apache-2.0`
to original files without inserting headers into byte-verified inputs,
scripts with fixed formats or JSON schemas. The root [LICENSE](LICENSE)
and [REUSE licence file](LICENSES/Apache-2.0.txt) contain the same text.
These terms apply to the original work in this release. They do not
relicense upstream material.

The generation 6 build pins both local Buildroot recipes and Cargo.toml.
Their historical metadata predates licence selection. In particular,
`Not specified` in those two recipes describes the old package metadata.
Use the explicit grant here for the original code. Include this release's
LICENSE and NOTICE when preparing attribution for either local package.
Update the package metadata at the next independently qualified Core build.

## Native Rust dependencies

These declarations were checked against the cached package manifests
for the [locked versions](native/package/homestead-core/src/Cargo.lock).
Include the selected licence text and applicable notices with any binaries.
An OR permits selection. An AND requires both parts.

| Packages | Upstream SPDX expression |
| --- | --- |
| itoa 1.0.11, libc 0.2.158, proc-macro2 1.0.86, quote 1.0.37, serde 1.0.210, serde_derive 1.0.210, serde_json 1.0.128, syn 2.0.77 | MIT OR Apache-2.0 |
| memchr 2.7.4 | Unlicense OR MIT |
| ryu 1.0.18 | Apache-2.0 OR BSL-1.0 |
| unicode-ident 1.0.12 | (MIT OR Apache-2.0) AND Unicode-DFS-2016 |

The Unicode data notice remains required with the covered data or
derived software regardless of the Rust licence selected.

## External build and runtime inputs

The [Buildroot recipe inventory](third-party/buildroot.tsv) lists 292
distinct recipes and 453 configuration memberships. It preserves
Buildroot's licence descriptions verbatim as metadata, including
multi-licence notes and older identifiers. These fields are not all
machine-parseable SPDX expressions. The last column names the existing
configurations inspected with `make -s show-info` on 2026-12-29.

| Configuration | Inputs | Scope |
| --- | --- | --- |
| core | [Minimal Core](build/core_defconfig) | Runtime and build dependencies |
| baseline | [Earlier engineering profile](homestead_defconfig) | Optional tools and scientific software |
| efi | [EFI tool profile](efi/boot_defconfig) | Loader and image construction |
| radio | [Apple service selections](efi/apple-t2-compat/services.config) | Optional radio and audio support |

Names prefixed with `host-` are builder tools. The inventory records
recipe declarations, not proof of installation in any image. It omits
virtual providers, skeleton and toolchain wrapper targets, generated
rootfs targets and Homestead's own packages. In-tree helper scripts
without a separate archive are marked as such. Notice paths are relative
to upstream package sources. The table is a guide to locating the
required texts, not a substitute for them.

| Input | Terms and scope |
| --- | --- |
| [Buildroot](https://buildroot.org/) | GPL-2.0-or-later build framework. Its packages carry individual terms. |
| [Linux](https://www.kernel.org/doc/html/latest/process/license-rules.html), BusyBox, GRUB | Linux is GPL-2.0-only with the Linux syscall exception where applicable. BusyBox carries GPL-2.0-only and component-specific terms. GRUB is GPL-3.0-or-later. Treat each as a separate work. |
| [Security, system and inference dependencies](docs/knowledge/phase4-sources.md) | See the versioned inventory for systemd, util-linux, cryptsetup, e2fsprogs, nftables, libseccomp, libcurl, OpenSSL and the optional MIT-licensed llama.cpp source. Model rights are separate. |
| [Forge](docs/FORGE.md) | [GMP](https://gmplib.org/manual/Copying) offers LGPL-3.0-or-later or GPL-2.0-or-later. [OpenBLAS](https://github.com/OpenMathLib/OpenBLAS/blob/develop/LICENSE) uses BSD-3-Clause with component notices. Honour the chosen terms, including relinking rights where applicable. |
| [Development tools](docs/DEVELOPMENT-TOOLS.md) | GCC and binutils have GPL terms. Runtime exceptions apply only to eligible files. Rust has MIT and Apache terms and additional component notices. CMake and Ninja retain their package licences. |
| [EFI and hardware](docs/EFI.md) | Keep component-specific terms for OVMF, QEMU, GRUB tools, genimage, radio and audio packages, T2 patches and Linux firmware. A firmware hash supplies no redistribution permission. Check the vendor licence for every blob. |
| [Host checks](tools/dev/check.py) | Python, cryptography and jsonschema are independently installed. Python carries PSF and component notices. Cryptography uses Apache-2.0 OR BSD-3-Clause, jsonschema uses MIT. Retain the notices for the actual installed versions if distributing a test environment. |

The [source-review references](docs/knowledge/sources.md) and
[upstream catalogue](docs/knowledge/upstream-catalogue.md) are research
links. They do not authorise copying external assets, plugins or code.

Before distributing any generated image, SDK or optional kit, run the
[Buildroot legal information workflow](https://buildroot.org/downloads/manual/manual.html#legal-info)
for each actual configuration. Review its warnings and supplement it for
external toolchains, manually staged packages, firmware and other inputs
outside Buildroot. Provide corresponding source, build scripts, notices,
licence texts and installation or relinking information where required.
Do not combine Apache-2.0 and GPL-2.0-only code into one derivative work
on the strength of this grant. See the Apache Software Foundation's
[GPL compatibility guidance](https://www.apache.org/licenses/GPL-compatibility.html).
