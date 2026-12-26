#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# No guest storage embedded here. The host driver creates exactly one lab disk.
set -euo pipefail
gen=$(realpath "${1:?gen_init_cpio}")
guest=$(realpath "${2:?Rust guest executable}")
dest=$(realpath -m "${3:?new output file}")
test ! -e "$dest" && test ! -L "$dest" || exit 1
controller=""
if [[ -n "${4:-}" ]];then controller=$(realpath "$4");fi
startup=""
if [[ -n "${5:-}" ]];then
    test -n "$controller"
    startup=$(realpath "$5")
fi
tmp=$(mktemp -d)
trap 'rm -r -- "$tmp"' EXIT
cd "$tmp"
cp -- "$guest" init
: > marker
cat >list <<'LIST'
dir /dev 0755 0 0
nod /dev/console 0600 0 0 c 5 1
nod /dev/null 0666 0 0 c 1 3
dir /proc 0555 0 0
dir /sys 0555 0 0
dir /lab 0700 0 0
file /canopy-guest marker 0400 0 0
file /lab/continuity marker 0400 0 0
file /init init 0755 0 0
LIST
if [[ -n "$controller" ]];then
    cp -- "$controller" canopy-recover
    echo 'file /canopy-recover canopy-recover 0755 0 0' >>list
fi
if [[ -n "$startup" ]];then
    cp -- "$startup" canopy-startup
    echo 'file /canopy-startup canopy-startup 0755 0 0' >>list
fi
"$gen" list | gzip -1n >initrd.gz
set -o noclobber
cat initrd.gz >"$dest"
