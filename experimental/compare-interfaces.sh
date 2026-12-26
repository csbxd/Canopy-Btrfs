#!/bin/bash
# Build an all-software, single-device experiment and its matched ACK control.
# Requires additional debug info, libdw/libelf development headers and disk.
# This script never loads a module or writes to a device.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(dirname "$here")
root=$(realpath -m "${1:?choose a new output directory}")
[[ ! -e "$root" ]] || { echo 'Use a new directory' >&2; exit 1; }
mkdir -p "$root/control"
if [[ -n "${ACK_ARCHIVE:-}" ]];then
  export ACK_ARCHIVE=$(realpath "$ACK_ARCHIVE")
else
  export ACK_ARCHIVE="$root/common.tar.gz"
  curl -fLsS --retry 4 'https://android.googlesource.com/kernel/common/+archive/48a0ac47d03ce38abba8ab9322d634389ab8a71c.tar.gz' -o "$ACK_ARCHIVE"
fi
tar xzf "$ACK_ARCHIVE" -C "$root/control"
"$here/ack.sh" ack17 "$root/working" prepare-only
tree="$root/working/common"
patch --batch -F0 -p1 -d "$tree" < "$here/ack17-api.patch"
(cd "$tree" && sha256sum -c --quiet "$here/ack17-api.sha256")
if [[ "${2:-}" == prepare-only ]]; then exit 0;fi
for profile in base api; do
  src="$root/control"
  if [[ "$profile" == api ]];then src="$tree";fi
  CANOPY_EXPERIMENT="dw-$profile" "$repo/kernel/build-ack.sh" "$src" "$root/$profile" 4
done
cmp "$root/base/.config" "$root/api/.config"
python3 "$here/layout.py" "$root/base/fs/crypto/inline_crypt.o" "$root/api/fs/crypto/inline_crypt.o" > "$root/layout.json"
cargo run --locked --manifest-path "$repo/Cargo.toml" --example kmi -- \
  "$root/base/vmlinux.symvers" "$root/api/vmlinux.symvers" \
  "$root/control/gki/aarch64/symbols" > "$root/compare.json"
jq '{baseline_exports,candidate_exports,changed_count,added_count,missing_count,arm64_lists_union}' "$root/compare.json"
jq -e '(.matching_nonzero_records == .baseline_exports) and (.missing_count == 0)
       and (.changed_count == 0) and (.candidate_zero_crc == [])' "$root/compare.json" >/dev/null
"$here/test.sh" "$root/api" "$root/native"
"$here/test.sh" "$root/api" "$root/mapped" dm-native-v7
guest="$root/native/target/aarch64-unknown-linux-musl/release/canopy"
for mode in direct dm-layer;do
  "$repo/tests/initrd.sh" "$root/base/usr/gen_init_cpio" "$guest" "$root/$mode.gz" "$mode"
  for profile in base api; do
    dst="$root/$profile/$mode"
    "$repo/tests/qemu.sh" "$root/$profile/arch/arm64/boot/Image" "$root/$mode.gz" "$dst.log" > "$dst.json"
    if [[ "$mode" == direct ]]; then
      errno=25
      if [[ "$profile" == api ]];then errno=61;fi
      jq -e --argjson errno "$errno" '.offline_switch_and_rollback and (.capabilities.fscrypt_policy_errno == $errno)' "$dst.json" >/dev/null
    else
      jq -e '.dm_default_key_tested and .new_and_old_versions_verified' "$dst.json" >/dev/null
    fi
  done
done
