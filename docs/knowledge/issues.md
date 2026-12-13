# Known defects and reproducers

Run the listed actions through the [host workflow](../BUILD.md). The
[evidence log](../STATUS.md) keeps full input digests and outcomes.

| State | Reproducer and next check |
| --- | --- |
| Resolved | On `7ad27fbd`, `security` failed at `quota_probe`. The test child attempted to clear supplementary groups after dropping UID. [Probe](../../native/package/homestead-core/src/src/bin/homestead-check/security.rs) now sets groups, GID and UID in that order. All 21 checks on `5c4a75f8` passed, including EDQUOT and reserved human access. |
| Corrected, awaiting rerun | On `7ad27fbd`, `pilot` reached HTTPS completion, then `api_audit` used the pre-encryption path. Both checks now share [one audit path](../../native/package/homestead-core/src/src/bin/homestead-check/pilot.rs). Rebuild before retesting. |
| Resolved | The first `pilot` build failed with systemd 226/NAMESPACE. A disposable reproduction identified a missing message queue filesystem. [Kernel configuration](../../homestead-kernel/base.config) and [worker commit](https://github.com/fanweiqi424/homestead-os/commit/d32c7f74f32f485d4604f6e688dfab72dab512a7) retain private IPC. The original 13 checks passed. |
| Resolved | Initial CMake media lacked a compatible OpenSSL library. [SDK notes](../DEVELOPMENT-TOOLS.md) record the private library fix. [Consolidated acceptance](https://github.com/fanweiqi424/homestead-os/commit/54da5b2bc4d79f38ca352b79c54560fe5ea78805) revalidated the guest rebuild and rollback. |
