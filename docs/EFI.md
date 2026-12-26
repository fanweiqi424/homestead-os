# Homestead x86-64 EFI media

Use the [local acceptance record](STATUS.md) for the independent image
fingerprint and measured results. These are temporary offline boot images.
They do not install an OS, enroll keys, configure a model or unlock a workspace.

## Build, verify and retest

Run from the repository root on the [existing development installation](BUILD.md).
The generation 6 private receipt, exact Core build output, Core kernel config
and matching Buildroot toolchain must still be present. The first command
rechecks all eight Phase 5 suites. The builder does the same check before
accepting any EFI inputs. Keep the Mac on AC power and the builder idle.

```sh
python3 scripts/homestead.py verify-evidence --docker-context desktop-linux --generation 6 --anchor d9f6c6504083f6eaee0aa172efdf7bfcca5bf7ba99ba83c92e5b6725f4b0a6d9
python3 scripts/efi.py build --profile both
```

Use `--profile generic` for an independent build with no Apple package inputs.
Use `--profile apple-t2-compat` to build just that variant. Only add `--fetch`
when authorized to fill missing pinned sources over HTTPS. A changed file
fails verification. The [source list](../efi/sources.py) and Buildroot hashes
cover host tools. Buildroot draws remaining packages from the local download
cache. The Linux archive, seed config and Buildroot archive are pinned in
[the kernel builder](../efi/kernel.sh) and [the existing recipe](../build/recipe.json).
All Docker commands use the existing builder account. Scratch files stay
under `/workspace/homestead-dev/efi`. The builder serializes compilations
with the same lock as Core, using eight jobs.

Keep the printed path and key fingerprint independently. Each build creates
a fresh private directory and disposable signing identities. Rebuilding
produces new signatures and image checksums. Substitute the recorded values
in the following commands.

```sh
python3 scripts/efi.py verify "$MEDIA" --anchor "$PIN"
python3 scripts/efi.py test "$MEDIA" --anchor "$PIN"
```

To audit an existing run without booting again, use its private evidence
file and the digest recorded outside that directory.

```sh
python3 -B scripts/efi.py verify "$MEDIA" --anchor "$PIN" --evidence "$REPORT" --evidence-sha256 "$REPORT_SHA"
```

This checks each expected case, exit status, console digest, event sequence
and measurement against the pinned report and authenticated images. A
report covers the selected edition or the entire pair. It is local QA
evidence and has no authority to sign or install a release.

For a single edition, keep the top-level receipt and checksum list with
its directory and add `--profile generic` or `--profile apple-t2-compat` to
either command. The signed inventory must include that profile. Keep the
recorded fingerprint separate from the media.

The [host verifier](../scripts/efi.py) authenticates the receipt, checks
both GPT copies, the FAT32 identifier, partition payloads and full file
hashes. The test command also checks the current recipe. The
[firmware runner](../scripts/efi_vm.py) uses QEMU, qemu-img and qemu-io.
The MacPorts firmware directory is the default. Set `--firmware DIR` for a
different directory with matching `edk2-x86_64-code.fd` and
`edk2-i386-vars.fd`. Select `--accel hvf`, `kvm` or `tcg` as appropriate.
Each guest starts with a fresh copy of the variable store, four vCPUs,
4 GiB RAM and no NIC. No direct kernel or initrd injection is used.
A QEMU firmware flag enables a fixed health check and automatic shutdown
in the temporary overlay. It accepts no commands. Logs stay private.
The VM-only entry also tests a rejected and accepted private PTY login
with a disposable non-root account, provisions a RAM-backed encrypted
workspace, checks the broker and Forge, then locks, reopens and locks it.
No existing user's password or storage is used. The reader requires
ordered markers, a healthy multi-user target, zero failed units and
clean shutdown. It checks for panic or service failures through process
exit. The shutdown helper runs after systemd leaves the overlay. A busy
root mapping during the first detach attempt is expected only before this
pivot. The helper must confirm the verity devices have been removed before
power-off. Each accepted row records a digest of the console transcript.

Each edition runs 13 fresh firmware boots. USB normal, SATA diagnostics
behind a blank disk and NVMe recovery exercise three transports. The VM
check (`q`) uses NVMe. Eight private USB overlays each flip a byte in
the manifest, menu, kernel, initramfs, kernel signature, root data, verity
tree or kit. Recovery then boots the intact USB parent. USB and NVMe use
read-only QEMU drives. SATA requires a writable front end, so an empty
copy-on-write layer is checked for writes after exit. Linux sets the
device and partitions read-only on all transports. The runner rehashes
the image after the last guest.

Measure guest boot using the monotonic timestamp of multi-user.target.
After five idle seconds, report MemTotal minus MemAvailable and running
services excluding the temporary check. The full QEMU elapsed time also
includes firmware, menu delay, validation work and shutdown. Physical
file allocation is measured at the export location and can change with
copying and filesystem behavior.

Each selected profile has a `homestead.img`, a signed `manifest.json` and
its verification key. The Apple output also contains the versioned
`apple-t2-compat-1.0.0.tar` with the kernel, protected hardware partition
and matching signed metadata. The top level holds `SHA256SUMS`, `media.json`,
`media.pub` and `media.sig`. Keep all outputs local. The root contains the
owner's existing authentication configuration. Never commit or publish it.

## Boot and integrity

1. UEFI loads `EFI/BOOT/BOOTX64.EFI` from the GPT disk's 64 MiB FAT32
   system partition. No boot entry, fixed disk number or Apple service is
   needed. Use a machine that supports x86-64 UEFI and the selected transport.
2. The signed [embedded GRUB configuration](../efi/loader.cfg) runs in
   GRUB normal mode from its internal memory disk and resolves the FAT ID.
   GRUB includes a per-image public key, requires signatures and restricts
   menu editing. It authenticates the component manifest and [menu](../efi/grub.cfg)
   and checks the kernel and initramfs as it loads them. See the
   [GRUB 2.12 manual, section 19.2](https://www.gnu.org/software/grub/manual/grub/grub.pdf#page=122).
3. The [initramfs](../efi/init) locates a single disk by GPT disk GUID and
   its four partition GUIDs. The kernel makes the selected devices read-only.
   The original 4 GiB Core filesystem and separate hash tree use the
   generation 6 verity root and salt. A second
   [dm-verity](https://docs.kernel.org/admin-guide/device-mapper/verity.html)
   mapping protects the hardware partition and its appended hash tree.
   Both filesystems mount read-only with journal replay disabled. Verity
   checks blocks on demand. Full offline verification covers unaccessed data.
4. Changes live in a RAM overlay capped at 1 GiB. Component state has its
   own 256 MiB tmpfs. Neither allocation reserves its entire limit at boot.
   A shutdown discards changes. Kernel modules and firmware come from the
   protected kit. The existing Core catalogue and firmware update path remain
   intact. The EFI hardware choice is separate from Core's signed component
   profile. With no eligible signed driver package Core selects `safe`.
5. Network startup is disabled and a one-shot nftables policy allows
   loopback only. Native boots keep the existing VM-only vault gate.
   The broker denies tasks while the workspace is locked. Booting never
   provisions a vault, creates a grant or installs a compiler or provider.

**Firmware trust.** This development loader has no firmware Secure Boot
signature. Verify the external Ed25519 receipt using the independently
recorded fingerprint before use. An attacker able to replace the first EFI
executable can also replace its embedded key. The firmware, variable store,
boot selection, GPT and FAT parsing and first EFI executable run before
Homestead can authenticate external payloads. The trust check for these
disk bytes is the independent offline receipt. Internal signatures and verity
cannot establish firmware trust or an owner-enforced hardware rollback floor.
The generation 6 pin and EFI validation keys are independent of component
release keys. No release secret is loaded or rotated.

## Hardware profiles

| Profile | Drivers and scope |
| --- | --- |
| [Generic](../efi/generic.config) | Linux 6.12.27, x86-64 Intel and AMD, SMP, x2APIC, NUMA, ACPI, P-state and idle support, microcode loader, MCE, EDAC, APEI, IOMMUs, PCIe hotplug and AER. Includes AHCI, NVMe, xHCI, USB storage, UAS, HID, USB4 and Thunderbolt. SimpleDRM and EFI framebuffer provide a console. Common Intel, Realtek, Broadcom and USB Ethernet modules load through normal Linux modaliases. |
| [apple-t2-compat 1.0.0](../efi/apple-t2-compat/kernel.config) | Separate kernel release and modules with staging apple-bce, HID Apple, bcm5974, applesmc, gmux, amdgpu, i915, Broadcom PCIe Wi-Fi and Bluetooth drivers. Uses the same EFI recipe, root and Core interfaces. Return to generic media to remove the kit. Never mix the two kernels' modules. |

Generic support includes the Linux microcode loader. No CPU update payload
or motherboard firmware update is supplied. Linux USB4 selects its upstream
Apple EFI property parser on x86. Generic boot requires no T2 patch or
vendor firmware. The same PCI and NUMA discovery can enumerate multiple
EPYC sockets and discrete PCIe GPUs. Lupercal topology, NVIDIA drivers,
acceleration, NUMA locality and ECC behavior remain untested.

The [twelve patch digests](../efi/apple-t2-compat/patches.sha256) select
the [t2linux 6.12 series](https://github.com/t2linux/linux-t2-patches/tree/7a48a744e190400606a032d4d2b8704ee908fb2c).
The source commit was unsigned. Review covered upstream Git blob identities,
paths, Kconfig, driver bindings and scope. No APFS, battery-limit or Touch Bar
patches are applied. The upstream BCE module includes audio code alongside
its virtual USB controller. This does not establish working audio. Newer
[t2linux build instructions](https://wiki.t2linux.org/guides/kernel/) describe
a different driver layout. The selected driver is out of tree and requires
physical testing.

[Linux firmware 20250211](https://git.kernel.org/pub/scm/linux/kernel/git/firmware/linux-firmware.git/tree/?id=5bc5868b7ee5a243abdd73cfcd3bbf7166f4f42f)
provides [pinned Navi 14 and Kaby Lake firmware](../efi/apple-t2-compat/firmware.sha256).
The latter matches the Coffee Lake i915 requests in this kernel. Keep the
unmodified files with `LICENSE.amdgpu` and `LICENSE.i915` in the kit.
The Buildroot hashes for both notices and WHENCE were checked during review.
No macOS or Apple radio files are included. Wi-Fi and Bluetooth may be
unavailable. Consult [t2linux's radio guide](https://wiki.t2linux.org/guides/wifi-bluetooth/)
and obtain separate owner approval and a license review before any extraction.

## Owner-only physical trial and rollback

**No disk has been flashed.** Use only a separately approved, positively
identified disposable target with a verified backup. Do not select the
Mac internal disk, QILIN, Covenant, a recovery device or a disk containing
needed data. The raw image expects 512-byte logical sectors and a UEFI
implementation able to discover the fallback path. This workflow never
resizes a GPT on larger media or writes an ESP on an existing installation.

1. Recheck the signed output. A later imaging operation requires explicit
   authorization and a full read-back comparison. Once approved media exists,
   disconnect other copies and unnecessary storage. Have a wired USB keyboard,
   reliable power and independent recovery available. Keep the air vents clear.
2. On a standard PC, use the one-time UEFI boot picker and the generic
   disk. If firmware policy forbids this loader, stop for owner review.
3. On the T2 Mac, use Apple-profile media. Only the owner may change
   startup policy. Record the initial settings. In macOS Recovery
   (Command-R), open Utilities → Startup Security Utility and authenticate
   locally. This unsigned loader may require **No Security** and **Allow
   booting from external or removable media**. These lower startup protection.
   Follow [Apple's instructions](https://support.apple.com/en-us/102522).
   Leave firmware passwords and the default boot disk alone. Use
   [Option at power-on](https://support.apple.com/en-us/102603) to select
   EFI Boot for this session.
4. Start with **Recovery** (`r`) for a conservative framebuffer and safe Core
   selection. **Normal** (`n`) is the timeout default. **Diagnostics** (`d`)
   enables verbose boot status. The VM check entry is gated to the test
   runner. Use the existing local console authentication. No login bypass
   or temporary password is supplied.
5. Check the console, internal and external input, USB storage, PCI and
   NVMe enumeration, fan speed and temperature before any load. Keep
   automatic fan control. Stop on a missing thermal reading, rising heat,
   fan failure, display loss or unstable input. Use `systemctl poweroff`
   from an authorized console. Do not mount internal storage or run write
   tests. Keep graphics switching at firmware defaults. The
   [T2 support matrix](https://wiki.t2linux.org/state/) and
   [hybrid graphics notes](https://wiki.t2linux.org/guides/hybrid-graphics/)
   describe display instability and conditional iGPU access. Suspend, audio,
   Touch Bar, camera, Touch ID and advanced power management are outside
   first-boot acceptance.
6. After shutdown remove the test media and boot the prior trusted disk.
   Restore the original startup policy in Recovery. For a signature or
   verity failure, leave the suspect image untouched. Verify a separate
   known-good image or return to an existing trusted checkpoint.
   Recovery mode still requires valid data and signatures.
