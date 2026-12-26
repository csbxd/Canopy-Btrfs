#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# AOSP SDK userspace paired with a 6.6 QEMU kernel.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(realpath "$here/../../..")
out=$(realpath -m "${1:?new output path}")
mode=${2:-control}
case "$mode" in control|control-source|native|native-source) ;; *) exit 2;; esac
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
if [[ "$mode" = native* ]];then
    # The older release has no standalone direct-io.c. Its equivalent
    # call sites live in file.c and inode.c and are adapted together.
    if [[ -n "${ACK16_ARCHIVE:-}" ]];then
        export ACK16_ARCHIVE=$(realpath "$ACK16_ARCHIVE")
    else
        export ACK16_ARCHIVE="$out/ack16.tar.gz"
        parent=$(jq -er '.["android16-6.12"]' "$repo/tools/refs.json")
        curl --proto '=https' --proto-redir '=https' -fsSL --retry 4 \
            "https://android.googlesource.com/kernel/common/+archive/$parent.tar.gz" -o "$ACK16_ARCHIVE"
    fi
    mkdir "$out/parent"
    cut -c67- "$here/parent.sha256" >"$out/parents.list"
    tar xzf "$ACK16_ARCHIVE" -C "$out/parent" --verbatim-files-from -T "$out/parents.list"
    (cd "$out/parent" && sha256sum --quiet -c "$here/parent.sha256")
    "$here/../ack16/build.sh" "$out/reference" native-source
    "$out/reference/merge" "$here" "$out/common" "$out/parent" "$out/reference/common" "$out/stage"
    (
        cd "$out/stage"
        sha256sum --quiet -c "$here/merge.sha256"
        patch -p1 --batch -F0 < "$here/adapt.patch"
        sha256sum --quiet -c "$here/result.sha256"
    )
    cp -R "$out/stage/." "$out/common/"
    (cd "$out/common" && sha256sum --quiet -c "$here/result.sha256")
    export CANOPY_EXPERIMENT=gk-android
fi
if [[ "$mode" = *-source ]];then exit 0;fi
"$repo/kernel/build-ack.sh" "$out/common" "$out/obj" 4
