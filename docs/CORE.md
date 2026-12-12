# Homestead Core

## Offline catalogue and resolution

The Rust binary accepts a versioned JSON [component manifest](../schemas/component-v1.json).
Each package has a `manifests/NAME@MAJOR.MINOR.PATCH.json` file and a detached
64-byte Ed25519 signature with suffix `.sig` in the same directory. Sign the exact
UTF-8 bytes. Values reference regular files in `objects/SHA256` by their lower-case
hex digests and byte sizes. Payload paths are relative to the selected component
tree. They cannot name absolute paths, traverse parents, use external links or
specify setuid bits. Modes are fixed by the installer. The Rust validator also
enforces component-specific path rules and version components within u32.

The base catalogue lives at `/usr/share/homestead/catalogue`. The image release
key at `/usr/share/homestead/release.pub` and optional owner key at
`/etc/homestead/owner.pub` are 32-byte **public** keys. Keep signing credentials
off the target. The packaging helper accepts an explicitly supplied offline
signing key and a payload-only directory. Its output contains no signing key.
The keys authorize signed components. They confer no Pilot authority.

The public query interface emits a single object on stdout. Schema 1 uses
`ok: true` plus `data` on success and `ok: false` plus a stable `error` code
on failure. No raw signature, command output or source path is returned.

- `homestead-core catalogue` verifies signed entries and reports compatibility.
- `homestead-core providers` lists compatible available providers per capability.
- `homestead-core plan ID ...` produces a dependency-first order, exact roots,
  projected capability bindings and total payload bytes without writing state.

A bare component name selects its highest numerically matching compatible
version. Dependencies require exact pins. Plans deduplicate shared packages
and reject missing dependencies, cycles, conflicting versions, capability
collisions and file or parent-path conflicts. A constrained component requires
positive observations. CPU flags must be common to all CPUs, PCI vendor and
device must be observed together, and a kernel pin must match exactly.

## Build inputs

The project uses Rust 1.82, OpenSSL 3 EVP and the Buildroot-pinned
`ripgrep-14.1.1-cargo2.tar.gz` archive as a local library source. The extraction
helper checks the full pinned SHA-256 before unpacking only the eleven
dependencies recorded in Cargo.lock. Cargo runs offline with a private home,
locked versions and the vendored checksums. No crate registry fetch occurs.
Serde, serde_json, libc, itoa, proc-macro2, quote, serde_derive and syn permit
MIT or Apache-2.0. memchr permits MIT or Unlicense, ryu permits Apache-2.0
or BSL-1.0, and unicode-ident requires Unicode-DFS-2016 in addition to MIT
or Apache-2.0. Buildroot provides libcrypto. Preserve upstream notices when
distributing images. No Homestead distribution license has been selected.

The Linux fixture binary requires the explicit Cargo `fixture` feature. It runs
only as a non-root user with a separate temporary root, synthetic inventory
and temporary test key. Release builds use fixed paths and real Linux data.

## Component transactions

The installed CLI uses fixed system locations. Mutations require both real
and effective UID 0. No setuid launcher or arbitrary command hook is included.
The future Covenant boundary is the Core authorization interface in
`auth.rs`. Pilot requests always fail closed. A future independent verifier
must bind approved keys, policies, model identity and operations to a revocable
grant. Core must revoke grants and terminate the corresponding process groups
on removal. Device presence cannot authenticate this grant. There is no
device watcher or active Pilot grant in this release.

- `import ABSOLUTE_BUNDLE_DIRECTORY` verifies offline signed manifests,
  copies verified objects once per digest into a temporary local catalogue,
  and publishes the complete catalogue by rename. An ID cannot be rebound
  to different bytes. The original removable source can then go away.
- `install NAME[@VERSION] ...` adds explicit roots. `update NAME[@VERSION] ...`
  advances installed roots. Request related changes in one invocation.
- `remove NAME ...` removes roots and dependencies no longer needed by any
  root. A request to remove a required package fails as a unit.
- `status` revalidates signed metadata. `verify` also walks files, verifying
  paths, sizes, modes and hashes. `capabilities` exposes verified active
  bindings, distinct from the available catalogue's providers.
- `rollback` verifies the previous generation against its own signed metadata
  and the current hardware. It works without the original catalogue.

One nonblocking flock serializes writers. Each private staging directory
contains a receipt, exact signed manifests and a new payload tree. Files
are hashed during copy and after installation, then synced along with the
directories. The manager renames a relative symlink over
`/var/lib/homestead/current` after the complete generation is durable. The
previous pointer, old generations and a root-only audit journal remain
separate. A failed pre-publication operation cannot change the active tree.
After a crash, use the current pointer and `verify` to determine the active
generation. A prepared audit entry alone does not indicate activation. This
journal is local and is not a defense against a malicious root account.
