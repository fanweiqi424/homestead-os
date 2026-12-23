#!/bin/bash
# Use Buildroot's patched GRUB and its host tools. Never rebuild the live system.
set -euo pipefail
test "$(id -un)" = builder
here=$(cd "$(dirname "$0")" && pwd)
work=/workspace/homestead-dev/efi
exec 9>>/workspace/homestead-dev/build.lock
flock -n 9 || { echo "Builder is busy" >&2; exit 1; }
cd "$work"
(cd "$here" && /usr/bin/python3 -B -c 'import sources; sources.stage_tools()')
cd buildroot-2025.02.20
export PATH=/usr/bin:/bin LC_ALL=C
make O="$work/tools" BR2_DEFCONFIG="$here/boot_defconfig" defconfig
make O="$work/tools" host-genimage host-dosfstools host-mtools grub2
test -x "$work/tools/host/bin/grub-mkimage"
test -f "$work/tools/build/grub2-2.12/build-x86_64-efi/grub-core/linux.mod"
