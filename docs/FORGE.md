# Forge

## Source selection

Core searches a 26,148-byte projection of 253 [upstream entries](knowledge/upstream-catalogue.json).
A search hit grants no authority to download, build or install software.
Only the [reviewed recipes](../native/package/homestead-core/src/src/forge/recipe.json)
compiled into Core can select code.

| Component | Upstream computation | Domain | License included in the source package |
| --- | --- | --- | --- |
| `gmp-binomial@6.3.0` | [GMP](https://gmplib.org/) mini-gmp `mpz_bin_uiui` | Exact C(n,k), 0 ≤ k ≤ n ≤ 4096 | LGPL-3.0-or-later OR GPL-2.0-or-later |
| `openblas-dot@0.3.30` | [OpenBLAS](https://github.com/OpenMathLib/OpenBLAS) x86-64 `ddot.c` | Equal length vectors of 1–256 signed 16-bit integers | BSD-3-Clause |

The [binomial adapter](../native/package/homestead-core/adapters/gmp/binomial.c)
calls the self-contained subset. The [dot adapter](../native/package/homestead-core/adapters/openblas/dot.c)
uses a minimal [configuration header](../native/package/homestead-core/adapters/openblas/common.h)
for the unmodified, single-threaded double-precision kernel. Neither
recipe ships a full library, invokes a build script or selects a CPU-specific
microkernel. The signed GCC component and libc suffice.

For the dot product, every product and every possible partial sum has
magnitude at most 256 × 32768² = 2³⁸. All are exactly representable as
binary64 integers. Python arbitrary-precision integer sums and a separate
guest i64 calculation check the results. The tests include cancellation,
negative values, the unrolled path, its remainder and the positive bound.
These results say nothing about unrestricted floating-point accuracy.
The supplemental [kernel comparison](knowledge/benchmarks.md) checks
every supported length against integer arithmetic. Its scalar control
and driver exist only in the disposable test image.

## Source verification

Use the existing non-root builder. Both archives are available locally.

```sh
python3 scripts/homestead.py forge-source --docker-context desktop-linux
python3 scripts/homestead.py forge-test --docker-context desktop-linux
```

The first action verifies the pinned Buildroot tree and each package's
archive and license hashes. Add `--component gmp-binomial@6.3.0` or
`--component openblas-dot@0.3.30` to select one. Only an owner who
approves an external transfer may add `--allow-download` to a single
component request. Downloads are disabled on all other paths.

On a miss the command can make one HTTPS GET for the reviewed
[GNU release](https://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz) or the
[Buildroot mirror](https://sources.buildroot.net/openblas/openblas-0.3.30.tar.gz)
of the [OpenBLAS release](https://github.com/OpenMathLib/OpenBLAS/releases/tag/v0.3.30).
It accepts no arbitrary URL, credentials, proxy, redirect, encoded body or
ambiguous length. A failure leaves existing archives in place. The
[packager](../native/package/homestead-core/forge_media.py) opens directories
without following links, verifies size and hash before parsing, checks
unique regular members by exact path, then publishes a verified temporary
file by exclusive hard link. It reopens and rechecks the cached data.
Corrupt entries require inspection. Builds never replace them.

Buildroot 2025.02.20 records upstream signature verification for GMP
and locally calculated SHA-256 values for OpenBLAS. No independent upstream
signature verification was performed here. Keep notices, license texts,
the adapters and corresponding sources with the results. Distribution
of combined works still needs review.

## Adding a reviewed recipe

The common section pins the index, compiler manifest and compiler flags.
Each entry binds a component, a private source package, the approved origin,
archive and license files, exact member and adapter digests, working
directory, ordered C translation units, typed operation, qualification
vectors, benchmark index and expected ELF size and SHA-256. Entries cannot
override common fields. Each signed source includes its own canonical
expanded `recipe.json`. Unrelated recipes stay out of its digest.

Keep adapter files in `adapters/<package>/`. Update the owner schema's
allowed component and matching approval triple and extend the independent
tests. Reuse an existing typed operation when possible. A new argument
shape needs a bounded native validator, independent numerical oracle and
an explicit permission. There is no general command or installation tool.

`forge-test` builds each reference twice in temporary storage with the
existing GCC 13.4.0 cross compiler and checks the output and linkage.
It never executes the results or changes a pin automatically. Inspect
a changed digest before reviewing an update. Use `sdk --with-forge`
after the Core build. Ordinary SDK media contains no Forge sources.
Both signed source packages remain off the pristine Core filesystem.

## Discovery and acquisition

Pass one bounded JSON request on standard input to `homestead-core forge`.
The [owner schema](../schemas/forge-v1.json) defines all allowed fields.

```json
{"schema":1,"action":{"op":"discover","query":"math.dot"}}
```

Discovery evaluates signed providers against the active generation and
observed hardware. It considers up to 64 matching packages, returns at
most 16 results and signals truncation. Active and reusable providers
rank first. Unreviewed and protected system components remain ineligible.

Mount the detached SDK at `/run/homestead-sdk` read-only with
`nodev,nosuid,noexec`. The `acquire` action requires the exact `component`,
`archive_sha256` and `license` from discovery. Only that signed source
package is imported. Repeat acquisition checks the cached bytes. Request
`plan` with the component to see the current generation and separate build
and runtime graphs. Only the build graph depends on the signed compiler.

## Owner control

Submit `integrate` with the returned component, `plan_sha256`, a fresh
64-character lowercase hexadecimal job ID and explicit limits. The digest
binds the recipe, manifests, both graphs and existing generation and receipts.
Re-plan after a selection change. Safe recovery denies mutations.

The component writer lock covers staging through activation. Core checks
capacity and stages only the selected sources and the C compiler projection.
Separate unprivileged compiler and test services verify their limits, denied
network access and 16 MiB private scratch. The controller and test worker
verify the ELF digest. The controller checks all six outputs and one warm-up
and seven timed batches of 256 calls against independent references.
Successful qualification enters the signed cache and normal activation
transaction. Reuse requires fresh qualification without the SDK.

Poll `status` or submit `cancel` with the exact job ID. Cancellation is
serialized with publication. After publication, `rollback` requires the
exact generation and a single reviewed addition to the previous selection.
Other active roots are preserved. Core retains durable intent, receipts and
audit evidence. A verified cache object may survive a failed activation.

## Broker tools

Use `homestead-broker invoke` in an unlocked workspace. Pilot uses the same
[typed actions](../schemas/pilot-v1.json). Each tool defaults to blocked for
Pilot and requires a separate grant. The fingerprint binds the generation,
every input and the order. Workers receive no workspace, network or
accelerator grant. Owner digest blocks cover the archive, source files,
adapters, recipe, SDK manifest and executable.

```json
{"project":"engineering","action":{"tool":"forge_discover","query":"math.dot"}}
```

Substitute the actual active generation in either request.

```json
{"project":"engineering","action":{"tool":"forge_dot","generation":"1234567890123456789","inputs":[{"x":[1,2,3],"y":[4,5,6]}]}}
```

```json
{"project":"engineering","action":{"tool":"forge_binomial","generation":"1234567890123456789","inputs":[{"n":100,"k":50},{"n":512,"k":256}]}}
```

One to sixteen ordered inputs share one authorization, isolated service and
verified child. Every input runs, including duplicates. The worker requires
one canonical decimal string per input, rejects partial output and checks
the generation again before returning. The [measurements](knowledge/benchmarks.md)
separate the broker, service, worker and child intervals.
