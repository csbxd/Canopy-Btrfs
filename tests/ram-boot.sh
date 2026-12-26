#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Test the split CPIO and original init handoff on the actual RMX3701 kernel.
# There is no attached block device, phone, USB forwarding or network.
set -euo pipefail
umask 077
repo=$(realpath "$(dirname "$0")/..")
obj=$(realpath "${1:?ported RMX3701 5.10.276 kernel build directory}")
work=$(realpath -m "${2:?new test directory}")
shift 2
kernel="$obj/arch/arm64/boot/Image"
test "$(cat "$obj/include/config/kernel.release")" = 5.10.276-android12-9-o-ds
test -x "$obj/usr/gen_init_cpio"
test ! -e "$work" && test ! -L "$work" || exit 1
mkdir -m700 "$work"
cd "$repo"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$work/target"}
CARGO_TARGET_DIR=$(realpath -m "$CARGO_TARGET_DIR")
target=aarch64-unknown-linux-musl
cargo build --locked --example ram_image
cargo build --locked --release --target "$target" --example ram_handoff
cargo build --locked --release --target "$target" --features preboot-lab --bin canopy
img="$CARGO_TARGET_DIR/debug/examples/ram_image"
cd "$work"
cp "$CARGO_TARGET_DIR/$target/release/examples/ram_handoff" init
cp "$CARGO_TARGET_DIR/$target/release/canopy" worker
:>marker
cat >list <<'LIST'
dir /dev 0755 0 0
nod /dev/console 0600 0 0 c 5 1
nod /dev/ram15 0600 0 0 b 1 15
dir /proc 0555 0 0
dir /sys 0555 0 0
file /init init 0755 0 0
file /canopy-guest marker 0400 0 0
LIST
"$obj/usr/gen_init_cpio" -t 0 list >base.cpio
"$repo/lab/mkimage.sh" seed.raw rmx3701-lab
"$img" pack seed.raw seed.sparse
current=seed.sparse
rounds=("$@")
if [[ $# -eq 0 ]];then
    rounds=(seed cut-trial recover cut-after cut-revert recover cut-accept recover cut-accepted confirm return final)
fi
i=0
for step in "${rounds[@]}";do
    printf -v d '%02d' "$i"
    "$repo/tools/ram-overlay.sh" "$obj/usr/gen_init_cpio" worker "$step" "$current" "$d.cpio"
    cat base.cpio "$d.cpio" | lz4 -q -l -c >"$d.lz4"
    timeout 90 qemu-system-aarch64 -machine virt,gic-version=3,virtualization=on -cpu max -m 3072 \
      -accel tcg -smp 2 -nodefaults -display none -nic none -serial stdio -no-reboot \
      -kernel "$kernel" -initrd "$d.lz4" \
      -append 'console=ttyAMA0 earlycon=pl011,0x9000000 rdinit=/canopy-preboot loglevel=6 panic=1' \
      >"$d.log" 2>&1
    if grep -Eq 'Kernel panic|BUG:|Oops:|WARNING: CPU:|BTRFS:? (error|critical|Transaction aborted)' "$d.log";then exit 1;fi
    "$img" serial "$d.log" "$d" >"$d.json"
    jq -e --arg s "$step" '.round==$s and .result.loop_released and (.result.interrupted == ($s|startswith("cut-")))' "$d.json" >/dev/null
    btrfs check --readonly --check-data-csum "$d/check.raw" >"$d/check.log" 2>&1
    grep -q 'no error found' "$d/check.log"
    current="$d/handoff.sparse"
    printf '%s %s ' "$d" "$step"
    jq -rc '.result|[.event//.action,.verified_version,.recovered.alternate_version]' "$d.json"
    i=$((i+1))
done
