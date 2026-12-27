#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build a standalone, opt-in module with no bundled formatter, credential,
# device image or enrollment. Does not contact ADB or install anything.
set -euo pipefail
out=$(realpath -m "${1:?new output directory}")
repo=$(realpath "$(dirname "$0")/..")
mkdir -p "$out"
cd "$repo"
test ! -e "$out/canopy-dual.zip" && test ! -e "$out/module"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$out/target}
if [[ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]];then
  flags=$CARGO_ENCODED_RUSTFLAGS
else
  flags=${CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS:-${RUSTFLAGS:-}}
  flags=${flags// /$'\x1f'}
fi
for remap in "$HOME=/build-home" "$repo=/src" "${CARGO_HOME:-$HOME/.cargo}=/cargo";do
  flags="${flags:+$flags$'\x1f'}--remap-path-prefix=$remap"
done
export CARGO_ENCODED_RUSTFLAGS=$flags
cargo build --locked --release --target aarch64-linux-android --features dual-controller
mkdir "$out/module"
cp dual/module/* "$out/module/"
install -m700 "$CARGO_TARGET_DIR/aarch64-linux-android/release/canopy" "$out/module/controller"
cd "$out/module"
zip -q -X ../canopy-dual.zip controller module.prop customize.sh service.sh post-fs-data.sh skip_mount
sha256sum controller ../canopy-dual.zip
