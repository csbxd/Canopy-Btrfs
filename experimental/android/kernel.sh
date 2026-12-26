#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# ARM64 QEMU / AOSP SDK product only. No boot images, devices or ADB.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(realpath -m "${1:?choose a new output directory}")
mode=${2:-build}
case "$mode" in build|prepare-only|desktop|desktop-source) ;; *) exit 2;; esac
[[ ! -e "$out" ]] || { echo 'Use a new output directory' >&2;exit 1; }
"$here/../ack.sh" ack17 "$out" prepare-only
(
  cd "$out/common"
  for series in "$here/../ack17-api" "$here/extent-items" "$here/paired-items"; do
    patch --batch -F0 -p1 <"$series.patch"
    sha256sum --quiet -c "$series.sha256"
  done
)
if [[ "$mode" = desktop* ]];then
    # The SDK expects ashmem. Standard upstream rustc lacks two Android
    # symbol mangling flags. This changes Rust symbol names in this QEMU
    # build and is unsuitable for devices with external driver modules.
    for flag in crate impl;do
        grep -Fq -- "-Zomit-$flag-disambiguators=y" "$out/common/Makefile"
        sed -i "/-Zomit-$flag-disambiguators=y/d" "$out/common/Makefile"
    done
    export CANOPY_FULL_ANDROID=1
fi
if [[ "$mode" = prepare-only || "$mode" = desktop-source ]]; then exit 0;fi
CANOPY_EXPERIMENT=dw-android "$here/../../kernel/build-ack.sh" "$out/common" "$out/obj" 4
