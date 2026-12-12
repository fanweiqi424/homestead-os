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

## Release trust

The offline builder stores its signing keys and atomic trust record in
`/workspace/homestead-dev/trust`, separate from source stages and Buildroot
output. The directory is private to the builder. An explicit `trust-init`
creates it once. To migrate from the prior ephemeral signing scheme, supply
`--key-id` with the independently checked SHA-256 of that installation's
32-byte release public key. Only a matching prior public key is retained.
A missing or changed signing key stops builds. Restore the protected trust
directory from owner-controlled backup if it is lost. An empty replacement
directory cannot recover trust. No private signing key is needed in the guest.

Use `python3 scripts/homestead.py trust --docker-context desktop-linux` to list
public fingerprints. For an authorized rollover, use `trust-rollover --key-id CURRENT`
with the same Docker context, then rebuild Core and optional SDK media. The
previous keys remain accepted. Each guest reads the active key and up to 15
previous raw 32-byte public keys concatenated in `release-history.pub` under
the same root-owned directory. Existing installed images must receive this
updated trust through an authenticated image update before using new media.
A prior image does not automatically recognize future signers.

Only an explicit `trust-retire --key-id INACTIVE` drops a prior public key from
subsequent builds. First replace or re-sign any catalogue and rollback state
relying on that key. Retiring it can make old generations unverifiable.
The operation leaves private files in the builder intact. Never transfer
the trust directory through Git, the SDK or a guest filesystem.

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

One nonblocking flock serializes writers. Signed manifests, configuration,
a receipt and a payload tree are assembled in private staging. Core syncs
the contents and directories, saves the previous pointers and actual
running service names in a durable intent, then publishes the relative
`/var/lib/homestead/current` symlink by rename. A pending transition blocks
verified capability queries. The previous pointer changes only after the
requested services start and only to a generation that passed verification.

A failed activation stops partially started units, restores both pointers
and restarts only the formerly running services still authorized by the
verified prior generation. After an interruption the next writer or boot
reconciles the intent before accepting further changes. Forced safe recovery
never resumes an interrupted optional service. The audit log rotates at
1 MiB with one prior file. Local audit records cannot protect against a
malicious administrator.

## Content and capacity

The installer copies external regular files into the cache after checking
their signed SHA-256 and length. It never hard-links removable media.
A separate pool backs installed files using one immutable inode per digest
and mode (0444 for data, 0555 for executables). Before reuse Core checks
ownership, mode, length and hash. It verifies the complete staged tree
before activation. Configuration changes create new metadata and links.
A corrupt shared inode can affect multiple generations. Automatic recovery
can reconstruct a pinned prior selection from independently verified cache
objects in a new generation. A missing or untrusted source cannot supply a
replacement. Explicit rollback still requires a fully intact destination.

`history` reports capacity and generation IDs. On this 4 GiB VM profile,
normal operations budget 2.5 GiB and 131,072 distinct inodes for the managed
store. The preflight uses filesystem blocks available to an unprivileged
caller, counts hard links once and accounts for new metadata, directories
and payloads. It preserves 64 MiB and 1,024 spare inodes. An empty emergency
selection can use that reserve. Other writers may consume space during
staging, so a successful estimate cannot guarantee allocation.

At most eight managed generations are retained after successful publication.
Core protects the active and prior good pointers regardless of age, keeps
the initial generation and favors recent machine profiles before filling
other slots with recent changes. Collection skips unknown directories and
links. Only pool entries with no remaining payload links are reclaimed.
Imported versions remain pinned in up to 64 catalogues under the store
budget. Imports exceeding the budget fail without evicting approved material.

## Boot, profiles, services and recovery

`homestead-core.service` is a systemd oneshot before multi-user.target.
It verifies the current generation and resumes enabled services. First boot
selects one unambiguous compatible signed base profile. No match, an ambiguous
match, an unavailable module or an unusable initial catalogue falls back to
a minimal safe generation. The included virtio profile matches 1af4:1001 or
1af4:1042 and the shipped kernel. Its storage drivers are built in.

- `profile` shows selected modules and firmware. `profile auto`, `profile safe`
  or `profile NAME[@VERSION]` switches the hardware selection. Driver and
  firmware components must come through the active profile. Kmod resolves
  installed kernel modules after a dry run. Built-ins are read from the
  running kernel's module index. No out-of-tree driver installer runs.
  Signed firmware files are exposed in the `updates/homestead` namespace for
  matching kernel firmware requests. No firmware is flashed. Switching a
  profile does not unload live drivers or reverse kernel state. Reboot to
  test a clean hardware selection.
- `config [COMPONENT]` reads settings. `config COMPONENT KEY VALUE` sets a
  choice from the signed manifest. `--reset` as the value restores the first
  choice. Generated per-service environment files contain only validated
  `HOMESTEAD_` settings. They are public configuration, never secrets.
- `service status|enable|disable|start|stop|restart NAME` acts only on signed
  service payloads through `homestead-managed@.service`. The template uses
  a dynamic unprivileged account, no new privileges, a private network,
  restricted devices and read-only system paths. Enable and disable persist.
  Safe recovery obtains managed instances directly from systemd, stops them
  and checks for remaining activity even when both receipts are unreadable.
  Disable a service and reset explicit settings before removing it.
- `history` lists retained generation IDs and metadata validity. `recover ID`
  verifies and selects a retained tree. `recover auto` tries the prior tree
  and otherwise uses `recover safe` semantics. The latter creates an empty
  component selection without consulting damaged import catalogues. These
  commands recover components on a bootable OS. Independent boot recovery
  still requires protected media.

See [release trust](#release-trust) for signing continuity and rollover.
