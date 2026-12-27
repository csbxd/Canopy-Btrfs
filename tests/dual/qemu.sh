#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Run the ARM64 QEMU guest with no attached drives, NICs or shared directories.
set -euo pipefail
image=$(realpath "${1:?kernel Image}")
initrd=$(realpath "${2:?test cpio.gz}")
log=${3:?new log path}
set -C
ram=4096
[[ -z "${CANOPY_F2FS_RUNTIME:-}" ]] || ram=10240
opts=(-machine virt,gic-version=3,virtualization=on -cpu max -m "$ram" -accel tcg -smp 4)
if [[ "${CANOPY_KVM:-0}" = 1 ]];then
  test "$(uname -m)" = aarch64 && test -c /dev/kvm
  opts=(-machine virt,gic-version=3 -cpu host -m "$ram" -accel kvm -smp 4)
fi
timeout 210 qemu-system-aarch64 "${opts[@]}" -nodefaults -display none -nic none \
  -serial stdio -no-reboot -kernel "$image" -initrd "$initrd" \
  -append 'console=ttyAMA0 earlycon=pl011,0x9000000 rdinit=/init canopy_lab=synthetic loglevel=6 panic=1' > "$log" 2>&1
if grep -qE 'CANOPY_FAIL|WARNING: CPU:|BUG:|Kernel panic|Oops:|KASAN:|I/O error|Write error|Cannot recover|invalid crc value|\[ASSERT\]' "$log";then
  tail -20 "$log" >&2
  exit 1
fi
sed -n 's/^CANOPY_RESULT //p' "$log" |tr -d '\r' |jq -se --arg test "${CANOPY_F2FS_RUNTIME:+yes}" '
  select(length==1) | .[0] |select(.kind=="synthetic-unencrypted-f2fs" and
      .originalBlocks==245333263 and .observedBlocks==178223887 and
      .requestedBlocks==178223616 and .mappedBytes==730005061632 and
      .verifiedRecords==256 and .afterRemountWrite==true and
      (if $test=="yes" then
        .growth.extended and .growth.returnedDataVerified and .growth.immediatePacks>=1 and
        .growth.returnedPacks==2 and .growth.afterRemountPacks==2 and
        .growth.returnedBlocks*4096<=.mappedBytes and
        .growth.newBlocks*4096<=.growth.newBytes
       else .growth==null end))'
