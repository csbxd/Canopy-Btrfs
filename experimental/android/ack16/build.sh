#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build a QEMU kernel from the same ACK generation as the AOSP 16 guest.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(realpath "$here/../../..")
out=$(realpath -m "${1:?new output path required}")
mode=${2:-control}
case "$mode" in control|control-source) ;; *) exit 2;; esac
[[ ! -e "$out" ]] || { echo 'Use a new output directory' >&2; exit 1; }
mkdir -p "$out/common"
pin=e7bfa0cef142bfc8d0d7da32134301e3d6f80098
test "$(jq -er '.["android16-6.12"]' "$repo/tools/refs.json")" = "$pin"
if [[ -n "${ACK16_ARCHIVE:-}" ]];then
    archive=$(realpath "$ACK16_ARCHIVE")
else
    archive="$out/ack16.tar.gz"
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 4 \
        "https://android.googlesource.com/kernel/common/+archive/$pin.tar.gz" -o "$archive"
fi
tar xzf "$archive" -C "$out/common"
(cd "$out/common" && sha256sum --quiet -c "$here/source.sha256")
export CANOPY_EXPERIMENT=dw-android-control CANOPY_FULL_ANDROID=1
if [[ "$mode" = *-source ]];then exit 0;fi
"$repo/kernel/build-ack.sh" "$out/common" "$out/obj" 4
