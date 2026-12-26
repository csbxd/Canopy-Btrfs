#!/bin/bash
# Separate ARM64 page size from Btrfs sectorsize and F2FS block size.
# Arguments are the exact 16K kernel build directory, Rust guest and new log dir.
set -euo pipefail
kernel=$(realpath "$1")
guest=$(realpath "$2")
out=$(realpath -m "$3")
tests=$(cd "$(dirname "$0")" && pwd)
grep -qx CONFIG_ARM64_16K_PAGES=y "$kernel/.config"
mkdir -p "$out"
gen=$kernel/usr/gen_init_cpio
if [[ ! -x "$gen" ]];then gen=$kernel/scripts/gen_init_cpio;fi
for sector in 4096 16384;do
 for mode in direct dm-layer16;do
    prefix="$out/$mode-$sector"
    CANOPY_BTRFS_SECTOR=$sector "$tests/initrd.sh" "$gen" "$guest" "$prefix.gz" "$mode"
    "$tests/qemu.sh" "$kernel/arch/arm64/boot/Image" "$prefix.gz" "$prefix.log" | tee "$prefix.json"
    jq -e --argjson s "$sector" '.page_size==16384 and .btrfs_sector_size==$s and .btrfs_node_size==16384' "$prefix.json"
    if grep -q 'read-write for sector size .* is experimental' "$prefix.log";then
        echo "Kernel labels this configuration experimental" >&2
    fi
 done
done
