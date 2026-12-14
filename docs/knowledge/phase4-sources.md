# Phase 3–4 dependency review

The local Buildroot 2025.02.20 release and signature are pinned in the
[recipe](../../build/recipe.json) and [evidence](../STATUS.md). On
2026-12-14 NZDT the authorized non-root builder recomputed each cached
archive SHA-256 and matched it to the corresponding local hash file.
The kernel hash is in `board/qemu/patches/linux/linux.hash`. The remaining
paths are `package/NAME/NAME.hash` in the verified release. Versions,
upstreams and license labels come from its recipes and the kernel COPYING
file. No new independent archive signatures are claimed.

| Recipe and version | Principal license and role | SHA-256 |
| --- | --- | --- |
| [linux 6.12.27](https://kernel.org/) | GPL-2.0-only with Linux syscall note. Reuse USB storage, UAS, VFAT, exFAT, device mapper, quotas, cgroups and virtio DRM. | `8f4655a4cc7f93d72f515bbca54756de26ddaf5949790da6a17f766e3c33dc79` |
| [libopenssl 3.5.9](https://github.com/openssl/openssl) | Apache-2.0. Existing EVP Ed25519 and SHA-256. | `603f5602e2eef00d77fbd429d34dcd5822bb301757a1bc9cdb24c670f1eb859a` |
| [systemd 256.17](https://github.com/systemd/systemd) | LGPL-2.1+, GPL-2.0+ udev and additional files per recipe. Transient services and namespaces. | `72568721e2f373463054875fb788190e367327e1a46eef7de6bc73657aa7cbcb` |
| [util-linux 2.40.4](https://www.kernel.org/pub/linux/utils/util-linux/) | GPL-2.0+, BSD-4-Clause and library-specific licenses. Mount utilities. | `5c1daf733b04e9859afdc3bd87cc481180ee0f88b5c0946b16fdec931975fb79` |
| [cryptsetup 2.8.4](https://gitlab.com/cryptsetup/cryptsetup) | GPL-2.0+ programs, LGPL-2.1+ library, Apache-2.0 and CC-BY-SA-4.0. LUKS2 and verity. | `443e46f8964c9acc780f455afbb8e23aa0e8ed7ec504cfc59e04f406fa1e8a83` |
| [e2fsprogs 1.47.2](https://git.kernel.org/pub/scm/fs/ext2/e2fsprogs.git/) | GPL-2.0 and MIT-like advertising terms for libss and libet. ext4 quotas. | `08242e64ca0e8194d9c1caad49762b19209a06318199b63ce74ae4ef2d74e63c` |
| [libseccomp 2.6.1](https://github.com/seccomp/libseccomp) | LGPL-2.1. Worker filters. | `501f66c667225d53791b97e1d7cf85ab764c297d04881f60f38f451c4b0ee1be` |
| [nftables 1.1.0](https://git.netfilter.org/nftables/) | GPL-2.0. Offline firewall. | `ef3373294886c5b607ee7be82c56a25bc04e75f802f8e8adcd55aac91eb0aa24` |
| [libcurl 8.23.0](https://curl.se/) | curl license. Existing HTTPS adapter. | `8dadd7d2536a314f982ad05a651b713f426bf7d02cc2c76cffb9796f2218e6c5` |

Target qualification uses the existing x86-64 glibc toolchain and Rust
1.82 with locked, offline Cargo dependencies. The host uses its existing
QEMU 11.1.1 and Python cryptography installation for disposable public-key
fixtures. No installer ran. Before distribution collect Buildroot
legal-info, corresponding sources, license texts, notices and any
required relinking materials. The above review covers development reuse.

## Optional local CPU inference

The pinned tree lacks a llama.cpp recipe. Follow the newer [Buildroot
recipe](https://github.com/buildroot/buildroot/blob/master/package/llama-cpp/llama-cpp.mk)
and [hash list](https://github.com/buildroot/buildroot/blob/master/package/llama-cpp/llama-cpp.hash)
for [ggml-org b10702](https://github.com/ggml-org/llama.cpp/tree/e42214804794fca6abb61b1a5f9adae2a845f0be).
The tag resolved to `e42214804794fca6abb61b1a5f9adae2a845f0be`. The
37,081,320-byte [source archive](https://codeload.github.com/ggml-org/llama.cpp/tar.gz/refs/tags/b10702)
and MIT LICENSE matched the two SHA-256 pins in the [offline build
helper](../../native/package/homestead-core/inference.py). No independent
signature was verified. The builder cache is
`/workspace/homestead-dev/inference/b10702.tar.gz`. No installer or model download.

| Input | SHA-256 checked at qualification |
| --- | --- |
| b10702 source | `ff9ba2d1d7435f44c259361fbde6ea7bcb74e2d2581ad89e9fa4d7625f703cd7` |
| MIT license | `94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d` |

The [recipe](../../build/recipe.json) separately pins the resulting
CPU executable and the [locally generated GGUF](../../native/package/homestead-core/qa_gguf.py).
The test vector drives input-dependent tool and completion responses.
It has no training corpus and makes no model-quality claim.

Use the Core GCC 13.4.0 C++ toolchain, glibc and Core2 baseline, CMake
3.28.3 and Ninja. Build only the server target with in-tree ggml. Keep
server UI, asset fetching, subprocess tools, RPC, dynamic inference
backends, TLS, OpenMP and optional GPU libraries disabled. Preserve the
MIT notices for llama.cpp, json, cpp-httplib and rotate-bits and the
BSD-2-Clause notice for xxHash. Bundled miniaudio offers MIT-0, stb offers
MIT or public domain and the bundled SHA implementations are public domain.
Review [upstream advisories](https://github.com/ggml-org/llama.cpp/security/advisories)
again before deployment. Only separately approved and hashed GGUF inputs
belong in the worker. Never expose its HTTP server to the host.
