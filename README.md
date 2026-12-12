# Homestead OS

An AI-native engineering operating system.

## Development baseline

- Buildroot 2025.02.20
- Linux 6.12.27
- systemd 256.17
- PostgreSQL 17.11
- Python scientific computing environment

## Validated milestone

Build 002, December 11, 2026.

- QEMU startup: 3.483 seconds
- Idle memory: 255 MiB
- Filesystem usage: 621 MiB
- Failed services: zero

## Development status

Phase 1: Offline VM Linux foundation validated.
Phase 2: Homestead Core infrastructure.

Physical hardware and production security validation remain pending.

## Security

Configure authentication locally before deployment.
Never commit passwords, tokens, private keys or disk images.

## Development

Read `AGENTS.md` for the authoritative plan and
[DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md) for resumable progress.
The [build workflow](docs/BUILD.md) reuses the existing builder and preserves
local authentication and recovery checkpoints.

```sh
python3 scripts/homestead.py test
python3 scripts/homestead.py native-test
python3 scripts/homestead.py doctor
python3 scripts/homestead.py bootstrap
python3 scripts/homestead.py build
python3 scripts/homestead.py smoke
```

Build/smoke require authorized Docker/QEMU access. Images and logs stay local.
Independent clean-build bit reproducibility remains to be measured.
On this workstation, append `--docker-context desktop-linux` to select the
existing Docker Desktop builder explicitly.

The first Homestead Core command is `homestead-hardware`, a read-only,
versioned JSON inventory. See the [interface and privacy contract](docs/HARDWARE.md).

## Native runtime migration

See [Native migration](docs/NATIVE-MIGRATION.md) for the Rust/C++ collector, build integration, compatibility changes, and validation gates. Offline QEMU passed the 34 native engineering image checks.
