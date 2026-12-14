# Security and recovery in the development VM

The owner-only [security CLI](../native/package/homestead-core/src/src/bin/homestead-security.rs)
requires both the offline profile and QEMU or KVM. It accepts no host
device or caller-supplied mount path. Only the guest's private store at
`/var/lib/homestead-security` holds volume files. The [schema](../schemas/security-v1.json)
and [guest checks](../native/package/homestead-core/src/src/bin/homestead-check/security.rs)
specify the protocol and expected failures.

## Capacity and access

The defaults for root's protected `/etc/homestead/storage.json` are

```json
{"schema":1,"reserve_mib":512,"max_volume_mib":2048,"checkpoint_mib":1024,"checkpoints":4,"retained":2}
```

`provision SIZE HUMAN PILOT EXCHANGE` uses MiB. It creates a new regular
file, LUKS2 with AES-XTS and Argon2id, and ext4 with project and UID
limits. `unlock` mounts at `/srv/homestead`. Key input uses a protected
pipe. Keep it out of arguments, environment, logs and task data. `lock`
closes the volume even if audit has failed. The broker requires an active
workspace and releases its shared lock before exclusive owner operations.

`resize` takes the expected allocation digest and new allocation on stdin.
Reducing Human space requires explicit `approve_human_reduction`. The
kernel limits apply independently of Pilot and the advisor. Capacity for
the outer store, checkpoint objects and rollback copies is separate from
the quotas inside the workspace.

## Recovery with the workspace locked

- `checkpoint` identifies the entire encrypted image by SHA-256. The
  store shares verified 1 MiB ciphertext blocks and omits zeros. Equality
  and change patterns remain observable to a store reader. `checkpoints`
  reports valid and damaged generations. Shared damage may affect several.
- `restore ID` verifies the candidate, opens a private trial copy and checks
  allocations and journals before an atomic exchange. `restore-retained NAME SHA256`
  uses an exact previous copy. The result stays locked. Retain the prior
  name and digest for undo.
- After an interruption, inspect `status` and run `recover-restore` if
  pending. It cancels an uncommitted trial or finishes retaining the old
  copy after a committed exchange. A repeated call returns idle. Stop on
  ambiguous or damaged transaction state and preserve evidence.
- `repair-checkpoint ID [NAME]` requires an exact digest match from the
  locked active volume or named prior copy. If none exists, use another
  verified generation or independent recovery media. Never guess blocks.
- `retire-checkpoint ID KEEP` and `retire-retained NAME SHA256 KEEP`
  require preflight of a distinct fallback checkpoint. `collect-checkpoints`
  verifies integrity before removing unreferenced blocks. Retention limits
  block further additions until the owner makes space.

## Independent controls

The offline nftables table accepts loopback and drops other traffic.
`firewall-status` checks drift and `repair-firewall` targets just this
table. Digest rules apply to owner and Pilot workspace actions. An
optional isolated advisor receives six bounded signals. `assess` cannot
reduce the deterministic alert level or authorize an operation.

`audit` checks the local hash chain. `rotate-audit` seals the current
segment once it contains at least 128 events. Automatic rotation bounds
segment size at 512 KiB and retains
four sealed segments. Assessment includes recent events across rotations.
A privileged rewrite of all local evidence requires an independent witness
to detect. Keep recovery media separate.

The [workflow](BUILD.md) exercises recovery across three persistent
virtual boots. The signed verity suite has a volatile write layer. It
tests a different failure boundary. Physical power loss, key custody,
firmware trust, networked deployment and external backup recovery still
require separate validation.
