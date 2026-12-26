#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Generate only the extra memory archive. No boot image or device access.
set -euo pipefail
umask 077
gen=$(realpath "${1:?kernel gen_init_cpio}")
binary=$(realpath "${2:?static ARM64 Canopy preboot-lab binary}")
round=${3:?round}
src=$(realpath "${4:?bounded Canopy Android sparse file}")
dest=$(realpath -m "${5:?new output cpio}")
test ! -e "$dest" && test ! -L "$dest" || exit 1
case "$round" in
    cut-dirty|reopen|seed|recover|confirm|return|final|cut-before|cut-rename|cut-after|cut-revert|cut-reverted|cut-mount|cut-receipt|cut-trial|cut-accept|cut-accepted) ;;
    *) echo 'Unknown round' >&2; exit 1;;
esac
test -f "$src" && test "$(stat -c %s "$src")" -le 8384512 || exit 1
test -f "$binary"
LC_ALL=C readelf -h "$binary" | grep 'Machine:.*AArch64' >/dev/null
if LC_ALL=C readelf -l "$binary" |grep 'INTERP' >/dev/null;then exit 1;fi
LC_ALL=C grep -aFq 'canopy-rdinit-1' "$binary"
scratch=$(mktemp -d)
trap 'rm -r -- "$scratch"' EXIT
cd "$scratch"
printf '%s\n' "$round" >round
cp -- "$src" volume
cp -- "$binary" worker
# gen_init_cpio -t only covers directories and special files. Give all
# ordinary inputs a repeatable mtime as well, without touching the sources.
epoch=${SOURCE_DATE_EPOCH:-0}
[[ "$epoch" =~ ^(0|[1-9][0-9]{0,9})$ ]] && (( epoch <= 4294967295 )) || exit 1
touch --date="@$epoch" -- round volume worker
cat >list <<'LIST'
nod /dev/null 0666 0 0 c 1 3
dir /canopy-lab 0700 0 0
file /canopy-lab/round round 0400 0 0
file /canopy-lab/volume.sparse volume 0400 0 0
file /canopy-preboot worker 0700 0 0
LIST
"$gen" -t 0 list >extra.cpio
set -C
cat extra.cpio >"$dest"
