#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build an offline tool. Default remains the standalone recovery controller.
set -euo pipefail
repo=$(realpath "$(dirname "$0")/..")
out=$(realpath -m "${1:?new output directory}")
case "${2:-recovery}" in
    recovery) name=canopy-recover; features=recovery ;;
    startup) name=canopy-startup; features=startup ;;
    preboot-lab) name=canopy-preboot; features=preboot-lab ;;
    *) echo 'Expected recovery, startup or preboot-lab' >&2; exit 2;;
esac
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
# rustc applies the last matching map. Prefer package paths to the
# enclosing home directory, and use the same path in the vendored build.
registry=${CARGO_HOME:-$HOME/.cargo}
maps=("$HOME=/home/build" "$registry=/cargo" "$repo=/src" "$out=/build")
for dep in "$registry"/registry/src/* "$repo/dependencies/vendor";do
    if [[ -d "$dep" ]];then maps+=("$dep=/deps");fi
done
for entry in "${maps[@]}";do
    flags="${flags:+$flags$'\x1f'}--remap-path-prefix=$entry"
done
export CARGO_ENCODED_RUSTFLAGS="$flags"
cargo build --locked --release --target "$target" --no-default-features --features "$features" --bin canopy
install -m755 "$CARGO_TARGET_DIR/$target/release/canopy" "$out/$name"
cd "$out"
LC_ALL=C readelf -h "$name" >elf-header.txt
grep -q 'Machine:.*AArch64' elf-header.txt
LC_ALL=C readelf -l "$name" >segments.txt
if grep -q INTERP segments.txt;then echo 'Expected a static binary' >&2;exit 1;fi
sha256sum "$name"
