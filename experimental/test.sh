#!/bin/bash
# Boot only private, synthetic, freshly generated images. No device interaction.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
kernel=$(realpath "${1:?kernel output tree}")
dest=$(realpath -m "${2:?test output directory}")
mkdir -p "$dest"
cargo build --manifest-path "$repo/Cargo.toml" --target-dir "$dest/target" --locked \
    --release --features guest --target aarch64-unknown-linux-musl
gen="$kernel/usr/gen_init_cpio"
if [[ ! -x "$gen" ]];then gen="$kernel/scripts/gen_init_cpio";fi
"$repo/tests/initrd.sh" "$gen" \
    "$dest/target/aarch64-unknown-linux-musl/release/canopy" "$dest/initrd.gz" native-v7
"$repo/tests/qemu.sh" "$kernel/arch/arm64/boot/Image" "$dest/initrd.gz" "$dest/boot.log" |tee "$dest/result.json"
jq -e '.standard_v2_roundtrip and .key_lifecycle_verified and .snapshot_after_remount and
       (.encrypted_file.encrypted_extents==.encrypted_file.extents) and
       (.encrypted_file.extents>0) and (.encrypted_file.methods==8) and
       (.encrypted_file.encoded==.encrypted_file.logical) and (.read_only_errno==30)' "$dest/result.json"
