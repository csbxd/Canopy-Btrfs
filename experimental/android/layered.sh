#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Older ACK controls for the ARM64 SDK desktop. No native Btrfs fscrypt port.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(realpath "$here/../..")
branch=${1:?pass the ACK branch}
out=$(realpath -m "${2:?new output directory}")
case "$branch" in
    android12-5.10|android13-5.10|android13-5.15|android14-5.15|android14-6.1) ;;
    *) echo "Unknown layered test branch" >&2; exit 2;;
esac
case ${3:-build} in build|source) ;; *) exit 2;; esac
pin=$(jq -er --arg ref "$branch" '.[$ref]' "$repo/tools/refs.json")
config=$(jq -er --arg ref "$branch" --arg sha "$pin" \
    '.[] | select(.branch==$ref and .commit==$sha) | .config_sha256' "$repo/evidence/ack-audit.json")
[[ ! -e "$out" && ! -L "$out" && "$pin" =~ ^[0-9a-f]{40}$ && "$config" =~ ^[0-9a-f]{64}$ ]]
mkdir -p "$(dirname "$out")"
mkdir -m700 "$out"
mkdir "$out/common"
if [[ -n "${LAYERED_ARCHIVE:-}" ]];then
    archive=$(realpath "$LAYERED_ARCHIVE")
else
    archive="$out/$branch.tar.gz"
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 4 \
        "https://android.googlesource.com/kernel/common/+archive/$pin.tar.gz" -o "$archive"
fi
tar xzf "$archive" -C "$out/common"
(
    cd "$out/common"
    printf '%s  arch/arm64/configs/gki_defconfig\n' "$config" | sha256sum --check
    test ! -e fs/btrfs/fscrypt.c
)
if [[ ${3:-build} == source ]];then exit 0;fi
export CANOPY_FULL_ANDROID=1 CANOPY_EXPERIMENT=gk-android-control
"$repo/kernel/build-ack.sh" "$out/common" "$out/obj" 4
for name in F2FS_FS FS_ENCRYPTION_INLINE_CRYPT DM_DEFAULT_KEY;do
    grep -qx "CONFIG_$name=y" "$out/obj/.config"
done
image=$(sha256sum "$out/obj/arch/arm64/boot/Image" |cut -c1-64)
compiler=$(sed -n 's/^CONFIG_CC_VERSION_TEXT="\(.*\)"$/\1/p' "$out/obj/.config")
jq -n --arg ref "$branch" --arg commit "$pin" --arg image "$image" --arg config "$config" \
      --arg cc "$compiler" '{branch:$ref,commit:$commit,kernel_sha256:$image,defconfig_sha256:$config,cc:$cc}' \
      >"$out/build.json"
