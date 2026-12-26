#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Extract public Cuttlefish graphics inputs locally. No mounts or root needed.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
zip=$(realpath "${1:?path to AOSP Cuttlefish image zip, build 17174557}")
dest=$(realpath -m "${2:?new working directory}")
[[ -f "$zip" && ! -e "$dest" ]] || exit 1
test "$(sha256sum -- "$zip" |cut -c1-64)" = 2e28335423abb020bba47a8c2f3836e59151e7dd0e56a727b58c4680f0e1c538
mkdir -m700 -p "$dest"
cd "$dest"
mkdir parts vendor
unzip -p "$zip" super.img >super.sparse
simg2img super.sparse super.raw
test "$(stat -c %s super.raw)" = 8589934592
lpunpack -p vendor_a super.raw parts
echo 'f0599eeb6308a43dd2524a3e9075fdfc170779d56ddd796ee134cc30197d4a8e  parts/vendor_a.img' |sha256sum -c -
"${FSCK_EROFS:-fsck.erofs}" --extract="$PWD/vendor" --no-preserve parts/vendor_a.img
(cd vendor && sha256sum -c "$here/graphics.sha256")
# Drop our intermediate copies only after verification.
rm -- super.sparse super.raw parts/vendor_a.img
printf 'Use CANOPY_CVD_VENDOR=%q\n' "$dest/vendor"
