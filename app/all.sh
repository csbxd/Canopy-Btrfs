#!/bin/bash
# One-shot build from pinned LKL sources, Android NDK and Rust. No ADB access.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo"
sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Android/Sdk}}
ndk=${ANDROID_NDK_HOME:-$sdk/ndk/28.2.13676358}
work=$(realpath -m "${1:-build}")
export LKL_SRC=${LKL_SRC:-$work/linux-lkl}
export LKL_OUT=${LKL_OUT:-$work/lkl}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$work/target}
export CANOPY_LKL_LIB="$work/lkl-android"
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
for variant in kernel vault;do
    features=embedded
    if [[ "$variant" == vault ]];then features=embedded,lkl;fi
    cargo build --locked --target aarch64-linux-android --features "$features" --release
    cp "$CARGO_TARGET_DIR/aarch64-linux-android/release/canopy" "$work/arm64/libcanopy_$variant.so"
done
app/build.sh "$work" "$work/arm64"
