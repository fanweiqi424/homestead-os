# Forge

## Source selection

The [upstream catalogue](knowledge/upstream-catalogue.json) supplies 253
search candidates. Core carries a 26,148-byte projection of names, URLs,
purposes and priorities. Its SHA-256 is in the [reviewed recipe](../native/package/homestead-core/src/src/forge/recipe.json).
A project link supplies no authority to fetch, build or install anything.

The first use case is an exact binomial coefficient. [GMP](https://gmplib.org/)
6.3.0 includes the self-contained mini-gmp C implementation of
`mpz_bin_uiui`. The [adapter](../native/package/homestead-core/binomial.c)
only checks bounded integers, repeats the upstream call for timing and
formats its decimal result. OpenBLAS and Reference LAPACK address a different
numerical problem. The full GMP build would require a larger tool environment,
including m4. The subset uses the existing signed GCC component and libc.
No speed advantage over full GMP or other implementations is assumed.

The reviewed source is [GNU's release archive](https://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz)
in the existing builder cache. Its SHA-256 and two license file checksums
match `package/gmp/gmp.hash` in the verified Buildroot 2025.02.20 tree.
Buildroot records checking the upstream signature. This workflow did not
independently verify a GNU signature. The recipe pins the archive, the
individual source, header, README, license texts, local adapter, compiler
component manifest, flags and expected executable. The upstream notices
offer LGPL-3.0-or-later OR GPL-2.0-or-later. Keep the license texts, recipe
and corresponding sources alongside the executable. Distribution terms
for Homestead and any combined work still require review.

Run `python3 scripts/homestead.py forge-source --docker-context desktop-linux`
to verify the pinned Buildroot tree, package hashes and cached source as
the non-root builder. Only an owner who approves network use may add
`--allow-download` to that command. On a cache miss this permits one HTTPS
GET from the reviewed origin. No proxy, redirect, alternative mirror or
installer is used. Validate the exact length, digest and selected files
before linking a private temporary file into the cache without replacement.
The reader opens each directory without following links and verifies the
published bytes again. A corrupt or linked entry needs owner inspection.
Build, SDK, guest and Pilot actions cannot opt in to a download.

`python3 scripts/homestead.py forge-test --docker-context desktop-linux`
checks the detached source package and the independent binary pin twice in
temporary builder storage. It executes no output. The reference uses the
existing GCC 13.4.0 cross compiler. A differing result fails closed. Inspect
differences before reviewing a new version. No automated pin update exists.

Use `sdk --with-forge` after a Core build to include the signed source
bundle on read-only SDK media. Ordinary SDK generation remains independent.
The [packager](../native/package/homestead-core/forge_media.py) hashes the
archive before parsing it, reads only unique regular members by exact path
and copies only pinned data to generated paths. It runs no install script.
Core has a signed expected manifest outside the normal catalogue.
Neither the upstream payload nor the SDK is in the pristine Core image.

## Discovery and acquisition

Pass one bounded JSON request on standard input to `homestead-core forge`.
It returns Core's versioned single-object envelope. For example,

```json
{"schema":1,"action":{"op":"discover","query":"math.binomial"}}
```

The registry and local signed manifests are evaluated against observed
hardware and the current selection. Discovery considers up to 64 matching
packages, returns at most 16 results and signals truncation. It prefers
active providers, then reusable artifacts and reviewed sources. Match
quality, incremental installed bytes, name and descending version break
ties. An unrelated signed component still uses the existing owner tools.
Unreviewed upstreams, failed resolutions and protected system components
cannot be selected as new Forge installations.

The owner mounts the detached SDK at `/run/homestead-sdk` read-only with
`nodev,nosuid,noexec`. The `acquire` action requires the exact `component`,
`archive_sha256` and `license` from discovery. It admits one signed
source component. Every path and digest must match the reviewed set,
including all licenses. Core verifies length and content on import.
Repeat acquisition rechecks the cached bytes. A `plan` request with
`component` reports the current generation and separate build and runtime
dependency graphs. It checks the compiler manifest against the same SDK
pin used by the media generator. No compiler is added to the runtime graph.

## Owner control

The [request schema](../schemas/forge-v1.json) describes the exact fields.
Use `integrate` with the returned `component` and `plan_sha256`, a fresh
64-character lowercase hexadecimal job ID and explicit limits. The digest
binds both graphs, the current generation, existing package receipts,
recipe and source and result manifests. Re-plan after a selection change.
The component writer lock covers staging through activation. Read-only
queries can continue. Safe recovery denies Forge mutations.

The controller stages the pinned C subset of the detached SDK in a
private directory using Core's capacity preflight and verified object pool.
The preflight reserves space conservatively for the entire signed SDK.
Compiler and test services run on demand as separate unprivileged users.
Only the compiler sees the read-only projection. Both verify their effective
limits, denied networking and 16 MiB private scratch. The controller and
test worker both check the executable digest. The controller compares six
exact results against independent values, including a 4096-bit input range
boundary, and validates one warm-up and seven timed batches. A successful
trial enters the existing signed cache and activation transaction.
Reactivating a cached result repeats qualification without the compiler.

Read `status` or submit `cancel` with the exact job ID. Cancellation is
serialized with entry into publication. When publication has begun, inspect
the resulting generation and request `rollback` with that exact generation.
This refuses unrelated selections. Core's durable intent covers interruptions
during activation. A verified cache object can remain after a failed
activation. The private Forge journal records intent, qualification and
completion or failure. Core's receipt and audit remain authoritative if
storing secondary evidence fails.

## Broker tools

Human callers use `homestead-broker invoke` in the unlocked workspace.
Pilot selects the same typed actions under the [existing policy](PILOT.md).
Both permissions default to blocked for Pilot. An owner must explicitly
delegate each tool and select its mode. The action fingerprint includes
the exact generation, n and k. These tools have no system mutation verbs.
The broker denies workspace and accelerator access to both workers.
Owner digest blocks apply to the pinned archive, source members, adapter,
SDK manifest and output. The [Pilot schema](../schemas/pilot-v1.json)
describes the actions. The native validator also checks k ≤ n.

```json
{"project":"engineering","action":{"tool":"forge_discover","query":"math.binomial"}}
```

Use the actual active generation string from the reply in the next call.

```json
{"project":"engineering","action":{"tool":"forge_binomial","generation":"1234567890123456789","inputs":[{"n":100,"k":50},{"n":512,"k":256}]}}
```

An active and verified registration is required. One to sixteen input
pairs share one authorization, isolated service and verified child.
The child performs every upstream call, including repeated pairs. The
worker requires exactly one canonical decimal line per input and discards
partial output. The ordered results use strings for lossless JSON.
Execution rechecks the
generation after computing. Stale generations and blocked content
produce errors. No action accepts a command, path or download URL.
