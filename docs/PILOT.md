# Pilot and Covenant

The image contains the owner CLI, an enforcement service and two unprivileged
workers. There is no default grant, configured provider, local model, private
device key or always-running Pilot. The only simulated Covenant and model used
in acceptance live in the injected test executable. They have no USB paths.

## Owner contract

[Schema 1](../schemas/pilot-v1.json) describes policy, task and action objects.
The owner supplies a mode 0600 root-owned `/etc/homestead/pilot.json`. The
directory must be root-owned and protected from other writers. The owner
pins a separate raw 32-byte Ed25519 public key at
`/etc/homestead/covenant.pub`. Component signatures confer no Pilot grant.

A local policy can take this shape. The placeholder digest needs the SHA-256
of the approved runner, which is a regular root-owned, non-writable-by-others
ELF at `/usr/libexec/homestead-local`.

```json
{
  "schema": 1,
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

## Grant lifetime and evidence

The owner-controlled simulator endpoint is a filesystem Unix socket at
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

Private state lives under `/srv/homestead/.control/pilot` on the encrypted
workspace. The broker acquires a shared lock and checks the active device
and control records. An absent volume or an unfinished quota operation
blocks access. Locking, recovery and quota edits require exclusive access.
The bounded audit
stream commits each event to its predecessor and stores a separate durable
head. It records hashes, event types, sequence numbers and times. A full,
inconsistent or unavailable journal blocks further work. Local integrity
does not protect against a privileged rewrite of both stream and head.
No external witness or hardware attestation is assumed.
