# Repeating the development build

For full-disk UEFI media, use the [Phase 6A build, OVMF test and
recovery guide](EFI.md). The earlier direct-kernel guests below validate
the Core pair separately.

Use Python 3.11 or newer on the host, host jsonschema for full validation, Docker access to the existing
`homestead-builder` container and QEMU/qemu-img for VM tests. Container operations
run as `builder`, never root. The existing container/volume are reused. No host
packages, Docker settings, checkpoints or original `/workspace/homestead_*`
inputs are changed. Obtain Docker permission in the execution environment first.

Core is the default profile. It has its own Buildroot tree and outputs under
`/workspace/homestead-dev/core`. Select `--profile engineering` to use
the original tree and the optional Python/scientific stack. Both use the
same offline cache, private signing state and builder lock. The minimal
target needs neither Python nor SDK media.

Run the following in the repository root. For a first build on a new
builder, initialize [release trust](CORE.md#release-trust) after bootstrap.
Keep an existing trust directory across subsequent builds.

```sh
python3 scripts/homestead.py test
python3 scripts/homestead.py native-test
python3 scripts/homestead.py doctor
python3 scripts/homestead.py bootstrap
python3 scripts/homestead.py trust
python3 scripts/homestead.py sync
python3 scripts/homestead.py build
python3 scripts/homestead.py inference
python3 scripts/homestead.py smoke
python3 scripts/homestead.py cycle --timeout 480
python3 scripts/homestead.py pilot --timeout 420
python3 scripts/homestead.py security --timeout 600
python3 scripts/homestead.py verified-boot --generation 6 --timeout 360
python3 scripts/homestead.py benchmark --runs 3

# Detached development and Forge validation
python3 scripts/homestead.py sdk-test
python3 scripts/homestead.py forge-source
python3 scripts/homestead.py forge-test
python3 scripts/homestead.py sdk --with-forge
python3 scripts/homestead.py forge --runs 3 --timeout 600
python3 scripts/homestead.py smoke --sdk --timeout 1200
```

`bootstrap` verifies the cached, pinned Buildroot archive and every original
source file. In a new builder, place that archive at
`/workspace/buildroot-2025.02.20.tar.xz`; bootstrap extracts it only if the source
directory does not already exist. It never downloads, installs packages, erases
or replaces a source tree. See `build/recipe.json` and `docs/STATUS.md` for
provenance. The [Buildroot manual](https://buildroot.org/downloads/manual/manual.html)
documents host prerequisites and package license collection. A fresh container
and cold toolchain build have not yet been validated by this project.
Fresh-source extraction from the cached archive has been validated separately.
The extractor preserves target-root symlinks, creates them after all regular
files and rejects archive entries that would write through a link.

Use `--docker-context desktop-linux` to select the existing Docker Desktop builder
explicitly on this workstation, regardless of the host's active context. The
workflow never changes the host's default context. Omit it to use Docker's current
context elsewhere. Use `--container NAME --workspace /absolute/path` to select another prepared
builder. Workspace paths must not contain spaces or shell metacharacters.
`--accel hvf` is the macOS default, `kvm` is the Linux default, and `tcg` is an
explicit portable fallback. `smoke --timeout 600 --accel tcg` allows slower hosts.
Use `smoke --revision SHA256` to test the last built staged revision after local
inputs have changed. The digest must match the recorded successful build.

Sync sends only the defconfig, kernel fragment, overlay, native packages, recipe,
the upstream catalogue JSON and required
builder/test scripts. A deterministic tar SHA256 identifies the input revision.
The SDK scripts travel only during the separate `sdk` action. Its generator
digest, image checksum and associated Core build are recorded together.
Inputs are staged under `/workspace/homestead-dev/revisions/`; original live
inputs are untouched. Build scripts reject credential file names, links and
archive traversal. Only versioned sanitized build inputs belong in these trees.

The effective Buildroot `.config` is updated for the staged paths. Existing root
login settings are retained privately. The first isolated Core build
takes those two settings from the local engineering configuration if present.
Without an existing local configuration, root login remains disabled. The original effective configuration is saved once in the private
development directory. Authentication is never printed or exported as metadata.
To provision physical deployment authentication, the owner must use Buildroot's
local configuration interface; never put credentials in the repository. The VM
test requires no authentication and does not change any password.

Builds use eight jobs, a pinned SOURCE_DATE_EPOCH, a shared nonblocking lock,
and a 16 GiB builder free-space reserve. Legacy make/ninja processes are detected
before starting. All contributors must use this entry point to avoid races with
manual builds. Download commands are disabled: missing cached dependencies fail
and require a separately authorized acquisition step. Incremental output and
compiler cache are reused; no clean or full rebuild is performed automatically.

The minimal configuration keeps device mapper for cryptsetup and leaves
the full LVM management suite in engineering. A Buildroot finalization hook
excludes GCC's Python debugger helper, the `routel` Python wrapper and
continuous smartd monitoring. Use `ip route` and `smartctl` for on-demand
queries. The hook runs before the owner overlay. It removes packaged smartd
configuration only when byte-identical to the upstream default.

The Core build selects Buildroot's cached `host-gettext-gnu` provider
on the make command line. This keeps target NLS disabled while supplying
the build host's message tool without a separate gettext-tiny download.

Build logs and configuration backups stay private in the builder. Image SHA256s
and the input revision are recorded in `last-build.json`. Only successful builds
can produce test images, and their hashes are checked before copying.
Test injection modifies a new sparse copy, never the original generated image.
The host transfers images compressed and preserves sparse zero regions. It stores
a private export in ignored `.artifacts/vm-*/`; QEMU writes to a
disposable snapshot. The test timer/service exist only in that test image, are
gated by `homestead.test=1`, use no network adapter and shut down through systemd.
Timeouts fail the test and stop only the disposable VM. Successful tests require
one passing JSON result, QEMU exit zero and a kernel power-down marker.

Raw serial output is kept in memory and not published, since boot output may
contain identifiers. Only the sanitized report is saved. Keep artifacts local;
they inherit local authentication from the existing build. After all boots pass, the workflow removes the exported kernel and disk and
the matching builder-side test copy. It retains reports on the host.
The verified boot suite also retains the signed metadata, verity tree and
initramfs required for export.
The cleanup validates the run ID, revision and directory contents. Failed
tests retain their disposable copies for diagnosis. Recovery checkpoints
are outside the workflow.

This is a repeatable recipe and verified incremental workflow, not yet a claim
that independent clean builds produce byte-identical images. That requires
two isolated clean builds and comparison, including filesystem metadata.

## Exporting a validated installation

The builder records the clean ext4 allocation and checks minimal target files
for Python interpreters, launchers, bytecode and ELF dependencies. The VM
runner binds successful evidence to both pristine image digests and the
profile. Run `smoke`, `cycle` and `benchmark --runs 3` on the same image pair.
Core additionally requires the SDK, Pilot, security, Forge and verified boot
reports for that exact build. The SDK remains separate from the system
image. The Phase 2 export predates these additional gates.

Record the public fingerprint printed by `verified-boot` independently.
Recheck the current checkout and builder without staging inputs or exporting
media using `python3 scripts/homestead.py verify-evidence --docker-context desktop-linux --generation 6 --anchor SHA256`.
Supply the expected generation floor and the recorded public fingerprint
for this run. The command hashes the pristine pair and uses the same
report checks as export. It prints the accepted suite IDs and run counts.
See the [Phase 5 receipt](STATUS.md) for the exact command.

For an authorized export, choose an unused three-digit number in place
of `NNN`. Keep the original `boot-004` and its generation 5 pin.
`python3 scripts/homestead.py export --boot-id NNN --docker-context desktop-linux --generation 6 --anchor SHA256`
exports the original, uninjected files into a new sibling `boot-NNN` directory.
Transfer is sparse and SHA-256 verified.
The command reads back the SSD files, writes local checksums and provenance,
and publishes the new directory by rename. It cannot replace any existing
boot or checkpoint directory. The exported root inherits local authentication
and must stay private.

## Security and verified boot

`security` provisions an encrypted regular file on a disposable guest
disk. Only the guest formats the newly created virtual volume. No host
device is accepted. The runner uses synthetic key material and tests
enforcement as both locked workspace users. See [storage and recovery](SECURITY.md)
for the transaction boundaries and the separate persistent `cycle` test.

`verified-boot` uses the builder's target veritysetup and a minimal
initramfs. The host requires the existing Python cryptography library,
QEMU, qemu-img and qemu-io. The guest needs no interpreter beyond BusyBox
for early boot. The test signs a manifest with a new in-memory Ed25519 key.
Keep the printed public fingerprint separately from the media. The suite
tests a normal entry, two read-only fault overlays and a safe entry.
Each VM gets a fresh volatile writable layer.

Check an already exported directory without Docker or network access
using `python3 scripts/homestead.py verify-media --boot-id 004 --generation 5 --anchor SHA256`.
Supply the separately recorded fingerprint and minimum accepted generation.
Trusting a fingerprint from the same untrusted directory defeats pinning.
These offline entries assume a trusted host verifier and kernel handoff.
They provide no firmware Secure Boot, hardware rollback counter or TPM proof.

## Native validation

The [Forge check](FORGE.md) uses `sdk --with-forge` for the existing
compiler package and two signed source bundles on a separate read-only disk.
Run `forge-source` to verify the cached GMP and OpenBLAS archives. See
[source verification](FORGE.md#source-verification) for the owner-only
download option. Ordinary `sdk` excludes both bundles. The guest builds and
qualifies both components. The host independently checks binomial results
with `math.comb` and dot products with integer sums, rejects incomplete timings and
revalidates those fields at export. Use `python3 scripts/summarize.py
.artifacts/vm-RUN` for either benchmark or Forge timing distributions.
The marker must match the numbered reports for the profile and revision.
The summarizer retains support for historical inventory samples taken
before profiles existed. Only current, complete evidence qualifies for
Core acceptance. The [comparison](knowledge/benchmarks.md) subtracts
nested intervals within each request to separate broker, transient service,
worker and child costs. Child time includes launch and result handling.

For a separate kernel comparison on the current Core pair, run
`python3 scripts/homestead.py forge-compare --docker-context desktop-linux --runs 3 --timeout 420`,
then `python3 scripts/summarize.py .artifacts/compare-RUN`. This uses
the verified cached OpenBLAS source and the same compiler flags as Forge.
The builder only compiles the [test](../tests/forge_compare.c). A
[disposable guest](../scripts/guest_dot.rs) runs it as an unprivileged
transient service with network calls denied. Python checks the answers
for all 256 lengths. This measurement excludes the broker and adapter
and cannot substitute for a Forge acceptance report.

Use `native-test` on this Mac to run the Rust/C++ fixtures with the cached
Buildroot compiler and a temporary Linux working tree. It requires the native
tests, exercises the C++ parser under ASan and UBSan, and sends a synthetic
inventory to host jsonschema. `fmt` uses the cached vendor rustfmt. Neither
installs a compiler on the Mac. The local `test` command can skip the native
suite when rustc is unavailable and cannot substitute for `native-test`.

A smoke pass requires the exact expected checks, schema validation of all
three VM inventories on the host, and clean poweroff. `benchmark` injects a
standalone Rust measurement program into a different disposable image.
For separate SDK media, the guest rebuild and the recovery cycle, see
[development tools](DEVELOPMENT-TOOLS.md). See [native migration](NATIVE-MIGRATION.md)
for discovery methodology and results.

## Pilot qualification

After the Core toolchain is ready, `inference` uses the reviewed
[llama.cpp archive](knowledge/phase4-sources.md) already staged in the
builder at `/workspace/homestead-dev/inference/b10702.tar.gz`. It checks
the source and license and cross-compiles the CPU server offline. It
can reuse a matching cached result. No installer runs. The separate
`pilot` action checks both SHA-256 pins in `build/recipe.json` against the
server and a deterministic GGUF generated on the builder. A pin mismatch
requires investigation before testing.

The [Pilot suite](PILOT.md) uses the same isolated profile and no NIC.
Only disposable QA copies get this engine and vector, the synthetic
protocol runners, Covenant simulator and single-use loopback provider.
QEMU supplies a temporary USB storage device, hot-unplug via a local QMP
socket and two virtual DRM devices. The owner CLI and model workers ship
without a signing key, configured model or API credential.
The VM success marker requires every check and a clean power-down. The
three-second removal limit includes polling the persisted terminal state
and checking that the model and its child have exited. It is a VM test
bound, not a physical device latency guarantee.
