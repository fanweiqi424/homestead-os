#!/bin/bash
# Reuse the accepted toolchain and exact in-tree Core crate builds offline.
set -euo pipefail
test "$(id -un)" = builder
code=$(cd "$(dirname "$0")" && pwd)
core=/workspace/homestead-dev/core/buildroot-2025.02.20/output
export PATH="$core/host/bin:/usr/bin:/bin"
target="$core/build/homestead-core-0.1.0/target"
lib="$target/x86_64-unknown-linux-gnu/release/deps"
deps=("$lib"/libserde_json-*.rlib "$lib"/liblibc-*.rlib)
test "${#deps[@]}" = 2
key=$(sha256sum "$code/settings.rs" "$code/settings-v1.json" "$code/settings.sh" "${deps[@]}" | cut -d' ' -f1 | sha256sum | cut -c1-24)
dest=/workspace/homestead-dev/efi/settings-$key
mkdir -p "$dest"
cd "$dest"
if ! test -e installed; then
    rustc --edition 2021 --target x86_64-unknown-linux-gnu -C linker=x86_64-homestead-linux-gnu-gcc \
        -C opt-level=s -C lto=thin -C codegen-units=1 -C panic=abort -C strip=symbols \
        -L dependency="$lib" -L dependency="$target/release/deps" \
        --extern serde_json="${deps[0]}" --extern libc="${deps[1]}" \
        "$code/settings.rs" -o homestead-settings
    sha256sum homestead-settings > installed
fi
sha256sum --quiet -c installed
echo "$dest/homestead-settings"
