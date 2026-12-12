# Native hardware discovery migration

The prior collector is in commit `b94f437`. The replacement is a Rust 2021
executable using the standard library and a statically linked C++17 SMBIOS
type 16/17 parser. The parser exports numeric records through a bounded C ABI.
It rejects truncated tables and capacity overflow. There are no fetched crates,
long-running agents, shell commands or elevation in the collector.

## Compatibility

The [1.1 contract](HARDWARE.md) retains the 1.0 sections, nested observation
states, CLI and privacy exclusions. The default avoids child processes and
reports tool availability. Use `--diagnostics` to run the previous command
probes, recover lsblk transport, type, filesystem and direct child data, and
obtain systemd's VM classification. Missing data stays unknown or null.
Consumers should read the flat kernel block list to handle multiple parents.
DIMM sizes use MiB and speeds use MT/s. Neither ECC reports nor PCI classes
certify working hardware. Unrecognized virtualization evidence remains unknown.

Buildroot installs the executable through the local `native/` BR2_EXTERNAL
tree. The incremental workflow rebuilds the local package and removes only
the retired collector and its matching bytecode. The built 64-bit x86 ELF
depends on libgcc_s.so.1, libc.so.6 and ld-linux-x86-64.so.2. The engineering
image still contains Python, scientific packages and PostgreSQL.

## Reproduction

Use the builder and [workflow](BUILD.md). The two compared images were
tested sequentially while each was the last successful build. The revision
argument selects already-built inputs and does not restore a previous image.

```sh
python3 scripts/homestead.py benchmark --docker-context desktop-linux --revision 0cebf023834b1de96f5aee23d67e091763a2305b7c0e23091fd13fa381e1b810 --runs 3
python3 scripts/homestead.py fmt --docker-context desktop-linux
python3 scripts/homestead.py native-test --docker-context desktop-linux
python3 scripts/homestead.py build --docker-context desktop-linux
python3 scripts/homestead.py smoke --docker-context desktop-linux --revision 5a04e952a7cdaa874a251c4a1ea153600c6645713d4e705115dadaca1d33451f
python3 scripts/homestead.py benchmark --docker-context desktop-linux --revision 5a04e952a7cdaa874a251c4a1ea153600c6645713d4e705115dadaca1d33451f --runs 3
```

Each boot uses QEMU pc, HVF, host CPU, four vCPUs, 4096 MiB RAM, virtio
storage, no NIC, and a fresh write-discarding snapshot. A disposable service
runs a small standalone Rust benchmark after multi-user startup and a
12-second timer. Boot is systemd's multi-user.target ActiveEnterTimestampMonotonic.
Idle CPU is non-idle, non-iowait ticks divided by total ticks over five seconds
across all CPUs. Memory is MemTotal minus MemAvailable at the end of that
interval. Disk is used KiB from `df -kP /`, including the injected benchmark.
Collector size counts the native executable or both Python source and launcher.
It excludes interpreter, libraries and utilities already shared in the image.

Latency includes starting the collector and capturing its compact JSON as
root. Discard one warm-up per mode per boot and pool eleven measurements
per mode per boot. The Python default runs external tools. Compare that to
native diagnostics, and compare both `--no-tools` paths separately. VM boot
times, memory and CPU are representative observations for this setup only.

## Measured results on 2026-12-12

The engineering image passed all 34 smoke checks and three VM inventory
schema validations. Each benchmark image powered off cleanly three times.
The values below give medians with observed ranges where useful.

| Measurement | Python 1.0 | Rust/C++ 1.1 |
| --- | ---: | ---: |
| Collector bytes | 21,726 | 616,760 |
| Root used (MiB) | 620.52 | 621.09 (621.09–621.15) |
| Boot to multi-user (s) | 3.480 (3.462–3.483) | 3.679 (3.602–3.696) |
| Idle RAM (MiB) | 253.37 (251.04–254.26) | 252.95 (249.49–255.04) |
| Idle CPU busy (%) | 0.000 | 0.000 (0.000–0.150) |
| Default discovery (ms) | 125.643 (122.844–149.446) | 3.349 (2.922–5.980) |
| Without tools (ms) | 83.676 (81.782–99.040) | 3.337 (2.912–4.354) |
| With probes (ms) | 125.643 (122.844–149.446) | 43.797 (41.304–49.752) |

The median without tools fell by a factor of 25.1 and the median with probes
by a factor of 2.9. Default modes perform different work. The standalone
executable adds 595,034 bytes over the previous launcher and source. The
native guest had a 199.3 ms longer median boot. The collector runs
after boot, so these observations do not establish causality. Three boots and
five-second CPU intervals cannot establish a steady-state resource saving.

Recalculate from the private local reports with
`python3 scripts/summarize.py .artifacts/vm-1797035841772196000 .artifacts/vm-1797036304996193000`.
The first benchmark runner recorded the Python default as the probe mode.
The summary tool handles those records as well as the explicit diagnostics
field in the native runner.
