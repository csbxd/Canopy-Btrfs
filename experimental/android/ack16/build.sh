#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build a QEMU kernel from the same ACK generation as the AOSP 16 guest.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(realpath "$here/../../..")
out=$(realpath -m "${1:?new output path required}")
mode=${2:-control}
case "$mode" in control|control-source|native|native-source) ;; *) exit 2;; esac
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
if [[ "$mode" = native* ]];then
    # ACK_ARCHIVE and FSCRYPT_SERIES_REPO belong to the 6.18 preparer.
    if [[ -n "${ACK_ARCHIVE:-}" ]];then
        export ACK_ARCHIVE=$(realpath "$ACK_ARCHIVE")
    else
        export ACK_ARCHIVE="$out/ack17.tar.gz"
        parent=48a0ac47d03ce38abba8ab9322d634389ab8a71c
        curl --proto '=https' --proto-redir '=https' -fsSL --retry 4 \
          "https://android.googlesource.com/kernel/common/+archive/$parent.tar.gz" -o "$ACK_ARCHIVE"
    fi
    mkdir "$out/parent"
    cut -c67- "$here/parent.sha256" >"$out/parents.list"
    tar xzf "$ACK_ARCHIVE" -C "$out/parent" --verbatim-files-from -T "$out/parents.list"
    (cd "$out/parent" && sha256sum --quiet -c "$here/parent.sha256")
    "$here/../kernel.sh" "$out/reference" prepare-only
    rustc --edition=2024 "$here/merge.rs" -o "$out/merge"
    "$out/merge" "$here" "$out/common" "$out/parent" "$out/reference/common" "$out/stage"
    (
        cd "$out/stage"
        sha256sum --quiet -c "$here/merge.sha256"
        patch -p1 --batch -F0 < "$here/adapt.patch"
        sha256sum --quiet -c "$here/result.sha256"
    )
    cp -R "$out/stage/." "$out/common/"
    (cd "$out/common" && sha256sum --quiet -c "$here/result.sha256")
    export CANOPY_EXPERIMENT=dw-android
fi
if [[ "$mode" = *-source ]];then exit 0;fi
"$repo/kernel/build-ack.sh" "$out/common" "$out/obj" 4
