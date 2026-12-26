#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build the recovery companion APK and RMX3701 module. No device operations.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo"
sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Android/Sdk}}
ndk=${ANDROID_NDK_HOME:-$sdk/ndk/28.2.13676358}
work=$(realpath -m "${1:-build/power}")
umask 077
mkdir -p "$work"
for f in app kernel-lab.zip app.sparse module.sparse;do test ! -e "$work/$f" && test ! -L "$work/$f" || exit 1;done
export LKL_SRC=${LKL_SRC:-$work/linux-lkl}
export LKL_OUT=${LKL_OUT:-$work/lkl}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$work/target}
export CANOPY_LKL_LIB="$work/lkl-android"
# Create independent blank templates with fresh filesystem identities.
# Compile the host helper before supplying Android-only rustflags.
cargo build --locked --example ram_image
for name in app module;do
    lab/mkimage.sh "$work/$name.raw" rmx3701-lab
    "$CARGO_TARGET_DIR/debug/examples/ram_image" pack "$work/$name.raw" "$work/$name.sparse"
    rm -- "$work/$name.raw"
done
# Remap both the application and third-party crate paths in Rust diagnostics.
# Encode flags separately so a directory with spaces is one argument.
if [[ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]];then
    flags=$CARGO_ENCODED_RUSTFLAGS
else
    flags=${CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS:-${RUSTFLAGS:-}}
    flags=${flags// /$'\x1f'}
fi
for remap in "$HOME=/build-home" "${CARGO_HOME:-$HOME/.cargo}=/cargo" "$repo=/src" "$work=/build";do
    flags="${flags:+$flags$'\x1f'}--remap-path-prefix=$remap"
done
# Use the same diagnostic paths as the released crates.io build even
# when dependencies come from a fully offline, versioned vendor directory.
for tree in "${CARGO_HOME:-$HOME/.cargo}"/registry/src/* "$repo/dependencies/vendor";do
    if [[ -d "$tree" ]];then
        flags="${flags:+$flags$'\x1f'}--remap-path-prefix=$tree=/cargo/registry/src/index.crates.io-1949cf8c6b5b557f"
    fi
done
export CARGO_ENCODED_RUSTFLAGS="$flags"
mkdir -p "$work/arm64"
case "$(uname -m)" in
  aarch64|arm64) host=linux-arm64;;
  x86_64) host=linux-x86_64;export CROSS_COMPILE=${CROSS_COMPILE:-aarch64-linux-gnu-};;
  *) echo 'Use a Linux AArch64 or x86_64 machine' >&2; exit 2;;
esac
bin=${NDK_BIN:-$ndk/toolchains/llvm/prebuilt/$host/bin}
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$bin/aarch64-linux-android29-clang"
test -x "$CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER" || { echo "Missing NDK at $bin" >&2; exit 1; }
if [[ ! -f "$LKL_SRC/Makefile" ]];then lab/fetch-lkl.sh "$LKL_SRC";fi
lab/build-lkl.sh "$LKL_SRC" "$LKL_OUT"
CC="$CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER" OBJCOPY="${CROSS_COMPILE:-}objcopy" AR="$bin/llvm-ar" \
    lab/host.sh "$LKL_SRC" "$LKL_OUT" "$CANOPY_LKL_LIB"
for variant in local-recovery ufs-lab;do
    cargo build --locked --target aarch64-linux-android --features "$variant" --release --bin canopy
    cp "$CARGO_TARGET_DIR/aarch64-linux-android/release/canopy" "$work/arm64/$variant"
done
power/package.sh "$work/app" "$work/arm64/local-recovery" "$work/app.sparse"
power/build-module.sh "$work/kernel-lab.zip" "$work/arm64/ufs-lab" "$work/module.sparse"
