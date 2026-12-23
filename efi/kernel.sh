#!/bin/bash
# Only isolated sources, an unprivileged toolchain and regular staging files.
set -euo pipefail
test "$(id -un)" = builder
here=$(cd "$(dirname "$0")" && pwd)
work=/workspace/homestead-dev/efi
output=/workspace/homestead-dev/core/buildroot-2025.02.20/output
linux=/workspace/downloads/linux/linux-6.12.27.tar.xz
seed=$output/build/linux-6.12.27/.config
export PATH=$output/host/bin:$output/host/sbin:/usr/bin:/bin
export SOURCE_DATE_EPOCH=1794939800 KBUILD_BUILD_USER=homestead KBUILD_BUILD_HOST=buildroot
export KBUILD_BUILD_TIMESTAMP=@$SOURCE_DATE_EPOCH KBUILD_BUILD_VERSION=1 LC_ALL=C
export ARCH=x86_64 CROSS_COMPILE=$output/host/bin/x86_64-homestead-linux-gnu-
exec 9>>/workspace/homestead-dev/build.lock
flock -n 9 || { echo "Builder is busy" >&2; exit 1; }
fragments=("$here/generic.config")
patches=/dev/null
case "$1" in
    generic) ;;
    apple-t2-compat) patches=$here/$1/patches.sha256; fragments+=("$here/$1/kernel.config") ;;
    *) exit 2 ;;
esac
echo "1dea5921ea6341c0e4b19dc24c88ca2a1afbe86f0cc16d6b4b05c9259a4b8d34  $seed" | sha256sum -c -
echo "8f4655a4cc7f93d72f515bbca54756de26ddaf5949790da6a17f766e3c33dc79  $linux" | sha256sum -c -
key=$(cat "${fragments[@]}" "$patches" | sha256sum | cut -c1-16)
build=$work/$1-$key
mkdir -p "$build"
cd "$build"
if ! test -e configured; then
    mkdir src
    tar -xf "$linux" -C src --strip-components=1
    if test -s "$patches"; then
        (cd "$work/downloads" && sha256sum -c "$patches")
        while read -r _ name; do
            patch -d src --batch --fuzz=0 -p1 < "$work/downloads/$name"
        done < "$patches"
    fi
    cd src
    scripts/kconfig/merge_config.sh -m "$seed" "${fragments[@]}"
    make -s olddefconfig
    cd ..
    touch configured
fi
# Require every requested driver to survive Kconfig dependency resolution.
awk '/^CONFIG_/ {split($0, a, "="); w[a[1]]=$0} END {for(i in w) print w[i]}' "${fragments[@]}" |
    while read -r line; do
        grep -Fxq "$line" src/.config || { echo "Unresolved: $line"; exit 1; }
    done
inventory() {
    find kit -type f -print0 | sort -z | xargs -0 sha256sum bzImage src/.config
}
if ! test -e installed; then
    make -s -C src -j8 HOSTPKG_CONFIG=/usr/bin/pkg-config bzImage modules
    make -s -C src DEPMOD="$output/host/bin/depmod" INSTALL_MOD_PATH="$build/kit" \
        INSTALL_MOD_STRIP=1 modules_install
    release=$(cat src/include/config/kernel.release)
    unlink "kit/lib/modules/$release/build"
    cp src/arch/x86/boot/bzImage .
    inventory > installed
fi
inventory | cmp - installed
echo "$build"
