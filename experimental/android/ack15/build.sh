#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# AOSP SDK userspace paired with a 6.6 QEMU kernel.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(realpath "$here/../../..")
out=$(realpath -m "${1:?new output path}")
mode=${2:-control}
case "$mode" in control|control-source) ;; *) exit 2;; esac
[[ ! -e "$out" ]] || exit 1
pin=c0a5051a72853684b8d1badb447b68bed00a3f92
test "$(jq -er '.["android15-6.6"]' "$repo/tools/refs.json")" = "$pin"
mkdir -p "$out/common"
if [[ -n "${ACK15_ARCHIVE:-}" ]]; then
    archive=$(realpath "$ACK15_ARCHIVE")
else
    archive="$out/ack15.tar.gz"
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 4 \
        "https://android.googlesource.com/kernel/common/+archive/$pin.tar.gz" -o "$archive"
fi
tar xzf "$archive" -C "$out/common"
(
    cd "$out/common"
    sha256sum --quiet -c "$here/source.sha256"
    # No physical interconnect test hardware on virt. Do not build its
    # optional writable debugfs test client. Keep normal debugfs and ICC.
    sed -i '/^#define INTERCONNECT_ALLOW_WRITE_DEBUGFS$/d' drivers/interconnect/debugfs-client.c
    sha256sum --quiet -c "$here/board.sha256"
)
export CANOPY_FULL_ANDROID=1 CANOPY_EXPERIMENT=gk-android-control
if [[ "$mode" = *-source ]];then exit 0;fi
"$repo/kernel/build-ack.sh" "$out/common" "$out/obj" 4
