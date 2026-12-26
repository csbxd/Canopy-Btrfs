#!/bin/bash
# QEMU has no physical block device, network interface or user-data attachment.
set -euo pipefail
image=$(realpath "$1")
initrd=$(realpath "$2")
log=$3
machine=(-machine virt,gic-version=3,virtualization=on -cpu max -m 3072)
# The legacy ACK 5.4 image may stop before earlycon on QEMU's max CPU.
if LC_ALL=C grep -aqF 'Linux version 5.4.' "$image";then
    machine=(-machine virt,gic-version=3,highmem=off -cpu cortex-a72 -m 2048)
fi
engine=(-accel tcg -smp 2)
if [[ ${CANOPY_KVM_FOUR:-0} = 1 ]];then
    test "$(uname -m)" = aarch64
    test -c /dev/kvm
    LC_ALL=C grep -aqE -- '-canopy-lab-(dwarf|genksyms)-android' "$image"
    machine=(-machine virt,gic-version=3,highmem=off -cpu host -m 3072)
    engine=(-accel kvm -smp 4)
fi
timeout "${CANOPY_TIMEOUT:-180}" qemu-system-aarch64 "${machine[@]}" \
  "${engine[@]}" -nodefaults -display none -nic none -serial stdio \
  -no-reboot -kernel "$image" -initrd "$initrd" \
  -append 'console=ttyAMA0 earlycon=pl011,0x9000000 rdinit=/init loglevel=6 panic=1' > "$log" 2>&1 || { tail -30 "$log"; exit 1; }
if grep -qE 'Kernel panic|BUG:|CANOPY_FAIL|Oops:|KASAN:|BTRFS:? (error|critical|Transaction aborted)|WARNING: CPU:|csum failed|Unable to handle kernel' "$log" || ! grep -q 'CANOPY_PASS ' "$log";then tail -35 "$log";exit 1;fi
# QEMU can append a power-down message before the final newline.
# Isolate the JSON object. An incomplete document must still fail jq.
sed -n 's/^.*CANOPY_PASS \({.*}\).*$/\1/p' "$log" | tr -d '\r' | jq -ec 'select(.mount=="/data" and ((.old_content_preserved and .writable_clone and .readonly_errno==30 and .remount_and_delete and .nested_excluded) or (.offline_snapshot and .new_and_old_versions_verified and .synthetic_fscrypt_v2_domains==2) or (.standard_v2_roundtrip and .snapshot_after_remount and .read_only_errno==30)))'
