#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# ARM64 QEMU / AOSP SDK product only. No boot images, devices or ADB.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(realpath -m "${1:?choose a new output directory}")
mode=${2:-build}
case "$mode" in build|prepare-only) ;; *) exit 2;; esac
[[ ! -e "$out" ]] || { echo 'Use a new output directory' >&2;exit 1; }
"$here/../ack.sh" ack17 "$out" prepare-only
(
  cd "$out/common"
  for series in "$here/../ack17-api" "$here/extent-items"; do
    patch --batch -F0 -p1 <"$series.patch"
    sha256sum --quiet -c "$series.sha256"
  done
)
if [[ "$mode" = prepare-only ]]; then exit 0;fi
CANOPY_EXPERIMENT=dw-android "$here/../../kernel/build-ack.sh" "$out/common" "$out/obj" 4
