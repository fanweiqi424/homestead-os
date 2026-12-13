# Homestead OS

Homestead is a Linux engineering operating system. Core uses Rust for hardware
discovery, component management and recovery, with a bounded C++ SMBIOS parser.
It targets x86-64 with Buildroot 2025.02.20, Linux 6.12.27 and systemd 256.17.

## Development

Start with [project knowledge](docs/knowledge/index.md),
[development status](DEVELOPMENT_STATUS.md), the [build workflow](docs/BUILD.md)
and the [test evidence](docs/STATUS.md). This checkout uses a non-root Docker
builder and disposable offline QEMU images. On this workstation append
`--docker-context desktop-linux` to each builder or VM command.

```sh
python3 scripts/homestead.py test
python3 scripts/homestead.py native-test
python3 scripts/homestead.py bootstrap
python3 scripts/homestead.py trust
python3 scripts/homestead.py build
python3 scripts/homestead.py smoke
python3 scripts/homestead.py cycle
python3 scripts/homestead.py benchmark --runs 3
```

The default `core` profile has separate build outputs. The `engineering`
profile keeps the scientific Python environment and PostgreSQL available
for compatibility testing. [Optional development media](docs/DEVELOPMENT-TOOLS.md)
provides native compilers and build tools independently of Core construction.

- [Hardware inventory and privacy](docs/HARDWARE.md)
- [Native migration and Python comparison](docs/NATIVE-MIGRATION.md)
- [Signed components, release trust, services and recovery](docs/CORE.md)
- [Pilot, owner decisions and simulated Covenant sessions](docs/PILOT.md)

## Operating boundaries

Keep credentials, private signing material, disk images and recovery copies
outside Git. Configure authentication locally. Pilot ships without a provider
or grant. Physical machine support, production security and full OS self-hosting
require separate validation. See the local `AGENTS.md` for the agreed scope.
