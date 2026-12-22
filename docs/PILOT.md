# Pilot and Covenant

The image contains the owner CLI, an enforcement service and separate
unprivileged model and tool workers. It ships without a default grant,
configured provider, local model, private device key or always-running
Pilot. The [acceptance harness](BUILD.md) adds its own test adapters,
model and virtual devices only to disposable copies.

## Owner contract

[Schema 1](../schemas/pilot-v1.json) describes policy, task and action objects.
The owner supplies a mode 0600 root-owned `/etc/homestead/pilot.json`. The
directory must be root-owned and protected from other writers. The owner
pins two independent raw 32-byte Ed25519 public keys in that directory.
The issuer uses `covenant-media.pub` and the owner uses `covenant-owner.pub`.
Component signatures confer no Pilot grant.

A local policy can take this shape. The placeholder digest needs the SHA-256
of the approved runner, which is a regular root-owned, non-writable-by-others
ELF at `/usr/libexec/homestead-local`.

```json
{
  "schema": 1,
  "covenant": {
    "manifest_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
    "minimum_generation": 1
  },
  "adapter": {
    "kind": "local",
    "model": "local-engineering",
    "runner_sha256": "0000000000000000000000000000000000000000000000000000000000000000"
  },
  "permissions": {
    "inventory": "autonomous",
    "capabilities": "autonomous",
    "read": "autonomous",
    "write": "ask",
    "publish": "manual"
  },
  "max_steps": 8,
  "ttl_seconds": 300
}
```

Only the local administrator with real and effective UID 0 can invoke
`homestead-broker`. The broker runs no user shell and never interprets
model output as a program, environment, pathname or permission. Each
`start` takes one explicit delegation on stdin and returns a random task ID.

```json
{"schema":1,"project":"beam","goal":"Summarize the data in results.csv in report.txt","tools":["read","write"]}
```

- `tasks` lists task IDs and states. `status ID` includes private task
  details, the latest observation and the exact pending action. Inspect
  these details locally before deciding. They can include project data.
- `grant ID` reads a detached 64-byte owner signature on stdin while
  the task is `awaiting_grant`. See the exact signed bytes below.
- `devices` returns available render minors and local fingerprints.
  `limits` resolves the protected resource policy against current hardware.
  Task status includes the limits selected when the grant was established.
- `approve ID DIGEST` and `deny ID DIGEST` act on a single pending request.
  Its fingerprint binds the session, step and canonical typed arguments.
  Another request, a new session or a repeated decision cannot reuse it.
- `cancel ID` signals the broker. Wait for the terminal state. Interrupting
  an operation can leave an already committed result. Check the tool and
  evidence before deciding to repeat work.
- `reconcile ID` closes stale state after a broker crash. A stopped task
  with an operation in progress enters review because its result is uncertain.
  A task interrupted between operations can resume. Old approvals cannot.
- `resume ID` requires a fresh session and unchanged policy. It creates a
  new task retaining evidence and observation. Pending side effects require
  owner review. The service never automatically restarts model execution.
- `invoke` is a direct owner action using the same worker and arguments as
  delegated tasks. For example, supply
  `{"project":"beam","action":{"tool":"read","name":"results.csv"}}`
  on stdin. A manual request ends the model turn without dispatch. The owner
  can review and separately invoke an action. A blocked or undelegated call
  terminates the task. Missing policy entries default to blocked.
- `audit` verifies the journal and returns its head while the writer is idle.
  A model cannot approve itself, access the journal or override Core mutation
  checks. Owner invocations have a separate journal so human takeover does
  not require access to the active writer lock.

## Model and tool separation

One local turn reads a JSON object with `model`, `instruction` and `context`
on stdin. Context contains a schema number, project, goal, delegated tool
names, step, prior evidence digests and the last observation. Return one strict
action object on stdout. `{"tool":"finish","answer":"done"}` ends the task.
The adapter hashes and executes the same open runner file. The runner is
responsible for binding the requested model name to its own model resources.
Homestead does not inspect or certify model weights.

### Task-scoped resident inference

The `resident` adapter pins `/usr/libexec/homestead-resident` and uses
one newline-delimited request and response per turn. A single isolated
process serves one authorized task. No model process or conversation
state is shared between delegations. Oversized, malformed and extra
response frames are rejected.

For `llama_cpp`, the owner selects a short model alias, the SHA-256 of
`/usr/libexec/homestead-llama-server` in `runner_sha256`, a separate
`model_sha256` and `gpu_layers` (zero for CPU). The model is a root-owned
regular file under the private `/var/lib/homestead-models` directory,
named `<model_sha256>.gguf`. Only the selected file is bound read-only,
readable by the dynamic worker. The store remains inaccessible. The
worker rechecks the bound file and executes the hashed server descriptor.
A private IPv4 loopback serves health and non-streaming chat requests.
No external URL, proxy, API credential, UI, shell or server-defined tool
is needed. The broker independently validates and authorizes every action.
See the [qualified CPU build and limitations](knowledge/phase4-sources.md).

The optional `resources` policy sets `cpu_percent`, `memory_mib`,
`reserve_mib`, `tasks` and `runtime_seconds`. Defaults are 50%, 1024 MiB,
512 MiB, 32 tasks and 90 seconds. Effective CPU and memory account for
available parallelism, current memory and enclosing cgroup limits. The
worker checks applied CPU, memory, zero swap and process limits. A request
that cannot preserve the memory reserve at admission fails. Availability
can change later. The model cannot raise its limits.

Render access requires a resident adapter, an explicit owner-selected
`resources.render` pair of minor and fingerprint, and task consent through
`allow_accelerator`. Only that node is exposed. The fingerprint covers its
kernel path, driver and modalias. The broker rechecks it while running.
Positive llama.cpp offload also requires exactly one visible Vulkan backend
and a matching open render device in the server. The qualified CPU build
cannot offload. A device descriptor does not establish GPU computation.

The optional `api` adapter replaces the runner pin with a fixed HTTPS
`endpoint` for a Chat Completions-compatible provider. The task must also
set `allow_api` to true. This authorizes sending its goal and delegated tool
observations to that provider. Keep confidential data outside those tasks.
The owner provisions a protected `/etc/homestead/provider.token` containing
a single bearer authorization header. systemd loads it only into the API
worker. [curl](https://curl.se/docs/manpage.html) reads the header from the
credential file and the request from stdin. The adapter requires a single
complete assistant JSON response matching the configured model. There is
no fallback from local to API. Owners of private endpoints can set
`ca_sha256` to bind the exact public CA file `/etc/homestead/provider.crt`
to the policy. The adapter rechecks that file in the worker's credential
directory. TLS verification stays enabled. The VM suite supplies a
single-use synthetic header and in-memory TLS key for its own loopback server.

The broker starts each worker with [systemd-run](https://www.freedesktop.org/software/systemd/man/latest/systemd-run.html).
Model processes run as dynamic users. Local models and file tools have
private networking and a syscall filter. Workspace tools use the dedicated
locked `hsworkspace` account. Both check seccomp, empty effective capabilities,
non-root UID and no-new-privileges. The system and kernel views are restricted.
CPU, memory, task count, open files and runtime are bounded per worker.
Only the file worker can write the Pilot and exchange trees. Both owner
and Pilot requests use the [content checks](../native/package/homestead-core/src/src/content.rs).
The worker rejects blocked SHA-256 digests, control characters, script
headers and malformed JSON on reads, writes and delivery. It supports
flat 16 KiB text, CSV and JSON documents in a single named project.
`write` needs the current SHA-256 to replace a document. `publish` checks
an exact digest and refuses replacement. The inventory tool returns a
small projection. The capabilities tool reads the actual verified registry.

The [Forge interface](FORGE.md#broker-tools) provides three independently
delegated tools, `forge_discover`, `forge_binomial` and `forge_dot`. Policies that omit
these permissions keep them blocked. An arithmetic request binds the
provider generation and all ordered inputs. The native validator requires
equal lengths for each vector pair and k ≤ n for each binomial.
These dynamic workers have no workspace write,
network or accelerator grant. The broker intersects each worker ceiling
with the task budget. Installation and rollback remain with the owner.

## Removable Covenant and grant lifetime

The [transport](../native/package/homestead-core/src/src/authority/media.rs)
expects an independently mounted VFAT or exFAT root at
`/run/homestead-covenant/media`. Its parent and mount must be private to
root. Both the filesystem and mount must be read-only, with `nosuid`,
`nodev` and `noexec` on the mount. The kernel block device must have a
USB mass-storage or UAS ancestor. The broker checks mount identity,
device number, disk sequence and source of both files. It never searches,
formats, enrolls or writes media.

The only inputs are bounded public `COVENANT.MAN` bytes and detached
Ed25519 `COVENANT.SIG`. The [schema](../schemas/pilot-v1.json) requires
the media domain, a positive generation and an identity digest. The
issuer signature covers the exact file bytes. The protected policy pins
their SHA-256 and a generation floor. Replace both example digests before
use. A copied manifest cannot authenticate the owner.

After verification the broker generates a fresh nonce, session and
boot-clock deadline. The [owner challenge schema](../schemas/pilot-v1.json#/$defs/owner_challenge)
describes the decoded object. Validation checks its shape only. The
owner's independent signer must review the task and policy, check the
bindings and sign the **decoded UTF-8 bytes** of the `grant_request`
string from `status ID`, without a newline or JSON reserialization. Its
domain is `homestead.covenant.owner.v1`. It includes the task ID, task
and policy hashes, issuer-signed manifest hash and generation, owner key
hash, session, nonce and deadline. The task hash covers the serialized
task ID, delegation, prior evidence and observation. The broker verifies
the signature again in the live session. No private key passes to Pilot or
resides on the disk. A new session, including resume, requires a new grant.
Media removal, changed trust, expiry or cancellation stops the task.

### Virtual test transport

Only the offline QA command line permits the separate simulator path
when a policy omits `covenant`. A configured media grant never falls
back to the simulator. Its test pin is `/etc/homestead/covenant.pub`
and the endpoint is a filesystem Unix socket at
`/run/homestead-covenant/device.sock` in a private root-owned directory.
The broker checks Linux peer credentials. Each proof signs exact, compact
JSON bytes excluding the newline, under the domain
`homestead.covenant.grant.v1`. The response is a 64-byte Ed25519 signature.
A new random nonce, session, policy digest including model and permissions,
task binding, operation digest, sequence number and boot-clock deadline
prevent reusing an earlier response. Initial proof, fresh operations and
heartbeats all use this channel. Removal means loss of the simulated
transport or disappearance/replacement of its socket. Reconnection cannot
renew an interrupted grant.

The broker checks for removal and cancellation while workers run and while
awaiting the owner. It uses [cgroup.kill](https://docs.kernel.org/admin-guide/cgroup-v2.html)
and stops the transient service, then checks for remaining processes. The
worker also has [BindsTo and After](https://www.freedesktop.org/software/systemd/man/latest/systemd.unit.html)
on the broker service so losing the controller stops the worker. Stopping a
local client cannot recall data or cancel a remote provider's computation.

## Persistent evidence

Private state lives under `/srv/homestead/.control/pilot` on the encrypted
workspace. The broker acquires a shared lock and checks the active device
and control records. An absent volume or an unfinished quota operation
blocks access. Locking, recovery and quota edits require exclusive access.
The bounded audit
stream commits each event to its predecessor and stores a separate durable
index. It records hashes, event types, sequence numbers and times. Rotation
seals segments at 512 KiB, retains four and advances the verified floor.
The latest 128 events still inform security assessment across rotation. A full,
inconsistent or unavailable journal blocks further work. Local integrity
does not protect against a privileged rewrite of both stream and head.
No external witness or hardware attestation is assumed.
