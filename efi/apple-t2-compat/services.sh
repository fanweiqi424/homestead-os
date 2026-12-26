#!/bin/bash
# Build only the optional radio and sound tools. Never modify Core's output.
set -euo pipefail
test "$(id -un)" = builder
here=$(cd "$(dirname "$0")" && pwd)
work=/workspace/homestead-dev/efi
exec 9>>/workspace/homestead-dev/build.lock
flock -n 9 || { echo "Builder is busy" >&2; exit 1; }
export PATH=/usr/bin:/bin LC_ALL=C
cd "$work/dl"
sha256sum -c "$here/services.sha256"
cd "$work/buildroot-2025.02.20"
cfg="$here/../boot_defconfig"
key=$(cat "$cfg" "$here"/services.{config,sha256} | sha256sum | cut -c1-16)
out=$work/services-$key
mkdir -p "$out"
cat "$cfg" "$here/services.config" > "$out/edition_defconfig"
make O="$out" BR2_DEFCONFIG="$out/edition_defconfig" defconfig
grep '^BR2_.*=y$' "$here/services.config" | while read -r line; do
    grep -Fxq "$line" "$out/.config" || { echo "Unresolved: $line"; exit 1; }
done
make O="$out" wpa_supplicant wireless-regdb bluez5_utils alsa-utils
cd "$out"
inventory() {
    find target -type f -print0 | sort -z | xargs -0 sha256sum .config
    find target -type l -printf '%p -> %l\n' | sort
}
if ! test -e installed; then
    inventory > "$here/../services.receipt"
    mv "$here/../services.receipt" installed
fi
inventory | cmp - installed
echo "$out"
