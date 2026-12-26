#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build the standalone controller, with neither APK IPC nor guest fixtures.
set -euo pipefail
repo=$(realpath "$(dirname "$0")/..")
out=$(realpath -m "${1:?new output directory}")
[[ ! -e "$out" && ! -L "$out" ]]
mkdir -m700 -p "$out"
cd "$repo"
target=aarch64-unknown-linux-musl
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$out/target"}
if [[ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]];then
    flags=$CARGO_ENCODED_RUSTFLAGS
else
    flags=${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS:-${RUSTFLAGS:-}}
    flags=${flags// /$'\x1f'}
fi
for entry in "$repo=/src" "${CARGO_HOME:-$HOME/.cargo}=/cargo" "$HOME=/home/build" "$out=/build";do
    flags="${flags:+$flags$'\x1f'}--remap-path-prefix=$entry"
done
export CARGO_ENCODED_RUSTFLAGS="$flags"
cargo build --locked --release --target "$target" --no-default-features --features recovery --bin canopy
install -m755 "$CARGO_TARGET_DIR/$target/release/canopy" "$out/canopy-recover"
cd "$out"
LC_ALL=C readelf -h canopy-recover >elf-header.txt
grep -q 'Machine:.*AArch64' elf-header.txt
LC_ALL=C readelf -l canopy-recover >segments.txt
if grep -q INTERP segments.txt;then echo 'Expected a static binary' >&2;exit 1;fi
sha256sum canopy-recover
