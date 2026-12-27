#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# QEMU only. All disk content is synthesized inside the guest on a new RAM file.
set -euo pipefail
image=$(realpath "${1:?Image}")
initrd=$(realpath "${2:?paired initrd}")
log=${3:?new output log}
set -C
opts=(-machine virt,gic-version=3 -cpu max -accel tcg -smp 4)
if [[ "${CANOPY_KVM:-0}" = 1 ]];then
  test "$(uname -m)" = aarch64 && test -c /dev/kvm
  opts=(-machine virt,gic-version=3 -cpu host -accel kvm -smp 4)
fi
timeout 240 qemu-system-aarch64 "${opts[@]}" -m 6144 -nodefaults -display none -nic none \
  -serial stdio -no-reboot -kernel "$image" -initrd "$initrd" \
  -append 'console=ttyAMA0 earlycon=pl011,0x9000000 rdinit=/init canopy_lab=synthetic loop.max_part=31 loglevel=7 panic=1' >"$log" 2>&1
if grep -qE 'CANOPY_FAIL|WARNING: CPU:|BUG:|Kernel panic|Oops:|KASAN:|I/O error|Write error|Cannot recover|invalid crc|BTRFS.* (error|critical)|F2FS.*corrupted' "$log";then
  tail -25 "$log" >&2
  exit 1
fi
sed -n 's/^CANOPY_RESULT //p' "$log"|tr -d '\r' |jq -se '
 select(length==1) | .[0] |select(.kind=="paired-virtual-ufs" and
 .retainedBoth and .mixedStopped and .damagedStopped and .steps==[256,255,256])'
