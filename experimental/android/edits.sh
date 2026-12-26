#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Each run creates a new in-memory image within a diskless VM.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(realpath "$here/../..")
kernel=$(realpath "${1:?kernel output tree}")
dest=$(realpath -m "${2:?new test directory}")
test ! -e "$dest"
mkdir -m 700 -p "$dest"
image="$kernel/arch/arm64/boot/Image"
gen="$kernel/usr/gen_init_cpio"
grep -Eq -- '-canopy-lab-(dwarf|genksyms)-android$' "$kernel/include/config/kernel.release"
cargo build --manifest-path "$repo/Cargo.toml" --locked --target-dir "$dest/target" \
  --release --features guest --target aarch64-unknown-linux-musl
guest="$dest/target/aarch64-unknown-linux-musl/release/canopy"
cases=(direct bulk truncate middle start append full all stripes)
for scenario in "${cases[@]}"; do
  base="$dest/$scenario"
  CANOPY_EDITS="$scenario" "$repo/tests/initrd.sh" "$gen" "$guest" "$base.gz" dm-native-v7
  "$repo/tests/qemu.sh" "$image" "$base.gz" "$base.log" >"$base.json" || {
    tail -26 "$base.log" >&2; exit 1
  }
  jq -e --arg s "$scenario" '.edit_case == $s and .dm_default_key_tested and
      .standard_v2_roundtrip and .snapshot_after_remount and .writable_clone and
      .read_only_errno == 30 and .key_lifecycle_verified and (.wrapped_key_tested == false)' \
      "$base.json" >/dev/null
  grep -qF 'CANOPY_EDIT verified remounted active, snapshot and clone' "$base.log"
  echo "$scenario: PASS"
done
jq -s --arg image "$(sha256sum "$image" | cut -c1-64)" \
  '{kernel_image_sha256:$image, cases:sort_by(.edit_case)}' "$dest"/*.json >"$dest/summary.json.tmp"
mv "$dest/summary.json.tmp" "$dest/summary.json"
