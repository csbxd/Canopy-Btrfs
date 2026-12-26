#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Reuse one read-only test initrd. Every boot starts with a fresh RAM disk.
set -euo pipefail
repo=$(realpath "$(dirname "$0")/../..")
kernel=$(realpath "${1:?path to the SDK test kernel output}")
testdir=$(realpath "${2:?path to a successful edits.sh run}")
out=$(realpath -m "${3:?new output directory}")
rounds=${4:-32}
[[ $rounds =~ ^[1-9][0-9]?$ && ! -e "$out" ]]
image="$kernel/arch/arm64/boot/Image"
initrd="$testdir/stripes.gz"
grep -Eq -- '-canopy-lab-(dwarf|genksyms)-android$' "$kernel/include/config/kernel.release"
test "$(sha256sum "$image"|cut -c1-64)" = "$(jq -er .kernel_image_sha256 "$testdir/summary.json")"
mkdir -m 700 -p "$out"
for ((i=1;i<=rounds;i++));do
    CANOPY_KVM_FOUR=1 "$repo/tests/qemu.sh" "$image" "$initrd" "$out/$i.log" >"$out/$i.json"
    grep -qF 'CANOPY_EDIT verified remounted active, snapshot and clone' "$out/$i.log"
    grep -qF 'reboot: Power down' "$out/$i.log"
    [[ $(grep -cF 'CANOPY_EDIT scattered update ' "$out/$i.log") == 4 ]]
    jq -e '.edit_case=="stripes" and .dm_default_key_tested and .snapshot_after_remount
        and .writable_clone and .read_only_errno==30 and .key_lifecycle_verified' "$out/$i.json" >/dev/null
    echo "Four-vCPU RAM disk $i of $rounds passed"
done
jq -s --arg image "$(sha256sum "$image" | cut -c1-64)" --arg initrd "$(sha256sum "$initrd"|cut -c1-64)" \
  '{kernel_image_sha256:$image,initrd_sha256:$initrd,vcpus:4,accel:"KVM",boots:length,
    batches_per_boot:4,blocks_per_batch:256,block_size:4096,scenario:.[0]}' \
  "$out"/*.json >"$out/summary.json.tmp"
mv "$out/summary.json.tmp" "$out/summary.json"
