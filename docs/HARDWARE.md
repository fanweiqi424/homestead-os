# Hardware discovery v1

Run `homestead-hardware` inside Homestead. `--compact` emits one JSON line;
`--no-tools` reads Linux interfaces only. A fixture directory can be supplied
with `--root DIR`, which automatically disables all external commands. The
collector needs Python 3.11 or later and no third-party Python packages. It is
installed by the existing Buildroot root filesystem overlay.

The stable envelope is [`../schemas/hardware-inventory-v1.json`](../schemas/hardware-inventory-v1.json).
Each observation contains `status`, `data`, `source`, and optionally a fixed
`reason`. `ok` means a source provided a value; `absent` means the queried file,
device list or executable was not present; `unsupported` means a facility or
probe is unavailable/disabled; `permission_denied` preserves access restrictions;
`unknown` means evidence is missing or malformed; `error` means an operational
failure, including a bounded timeout. An absent interface does not prove absent
physical hardware. Consumers must inspect nested field statuses, not just the
section status. Null topology counts mean incomplete evidence.

| Section | Evidence and units |
| --- | --- |
| CPU | Online logical CPUs, socket/core/SMT topology, model, ISA, flags common to all observed CPUs and their union |
| NUMA | Exposed node membership, distance text, node memory in bytes |
| Memory | Kernel usable capacity in bytes; SMBIOS DIMM fields and reported ECC type; EDAC controller availability |
| PCI/accelerators | Local bus addresses, numeric vendor/device/class IDs, driver, PCIe widths/speeds and NUMA association |
| Storage | lsblk allowlisted fields, or sysfs sector count converted to bytes (512-byte sectors) |
| Filesystems | Mounted filesystem types only |
| NICs | Local interface names, operational state, MTU, speed in Mbit/s, type and driver |
| Board | Product/board/vendor and BIOS model/version, excluding serial/UUID fields |
| Thermal | Exposed hwmon temperature channels in millidegrees Celsius |
| Modules/firmware | Loaded module names; loaded firmware is explicitly unknown |
| Virtualization | systemd-detect-virt VM classification; no physical hardware inference |
| Security | Reported BPF setting, lockdown, TPM interfaces, IOMMU groups, EFI SecureBoot and CPU vulnerability states |

Device names, PCI addresses, CPU/node indices and numeric PCI product IDs are
local topology locators/classification, not persistent asset identifiers. Serial
numbers, DMI UUIDs, filesystem UUIDs, disk WWNs, MAC/IP addresses, hostnames,
mount sources/paths/options and raw tool output are excluded. Do not expose raw
diagnostic tool output when extending adapters. Inventory still describes a
machine's capabilities; publishing it is a separate owner decision.
MAC-derived interface names are replaced with a local interface-index alias.
Negative unknown NIC speeds and unreadable thermal/NUMA observations retain
explicit unknown or permission states.

Tools run through a fixed argument list without a shell, fixed system PATH and
C locale. Each has a four-second timeout and a one-MiB combined output bound;
children are terminated on timeout/overflow. No sudo, device writes, firmware
changes, network calls or sensor probing is performed. SMART/NVMe/lshw/udev probes
check versions only and say so in their metadata. Other optional tools execute
read-only queries. All raw stdout/stderr are discarded after projection.

ECC is a firmware report, not a tested integrity guarantee. Missing EDAC does
not imply no ECC. PCI class identifies candidate accelerators, not usable CUDA,
ROCm or compute APIs. IOMMU groups and kernel settings do not establish enforced
isolation. VM topology describes the guest. Physical ECC, temperatures, firmware,
GPU workloads, security enforcement and production performance remain untested.

The first increment intentionally leaves loaded firmware provenance and hardware
health/self-tests unknown. It does not install a daemon or privileged broker.
An unprivileged caller gets available evidence and explicit access limitations.
Future adapters must preserve this contract and privacy behavior.
