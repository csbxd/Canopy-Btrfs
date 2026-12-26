#!/bin/bash
# Usage: tests/initrd.sh path-to-gen_init_cpio path-to-static-rust-guest output.cpio.gz
set -euo pipefail
gen=$(realpath "$1")
guest=$(realpath "$2")
out=$(realpath -m "$3")
repo=$(cd "$(dirname "$0")/.." && pwd)
d=$(mktemp -d)
trap 'rm -rf -- "$d"' EXIT
"$repo/lab/mkimage.sh" "$d/volume" 256 "${CANOPY_BTRFS_SECTOR:-4096}"
cp "$guest" "$d/init"
cd "$d"
touch marker
cat > list <<'LIST'
dir /dev 0755 0 0
nod /dev/console 0600 0 0 c 5 1
nod /dev/null 0666 0 0 c 1 3
dir /proc 0555 0 0
dir /sys 0555 0 0
dir /lab 0700 0 0
file /canopy-guest marker 0400 0 0
file /init init 0755 0 0
file /lab/volume.img volume 0600 0 0
LIST
mode=${4:-direct}
case "$mode" in direct|guests|layer|layer16|dm-layer|dm-layer16|native-v7|dm-native-v7) ;; *) echo "Unknown test variant" >&2;exit 2;;esac
if [[ "$mode" == dm-* ]];then
    echo 'file /lab/use-dm marker 0400 0 0' >>list
    mode=${mode#dm-}
fi
if [[ "$mode" == layer || "$mode" == layer16 ]];then
    size=144M
    block=4096
    if [[ "$mode" == layer16 ]];then size=512M; block=16384;fi
    truncate -s "$size" f2fs.raw
    "${MKFS_F2FS:-make_f2fs}" -g android -b "$block" -w "$block" -t 0 -O encrypt,extra_attr,project_quota,verity,casefold -C utf8 -l SYNTHETIC f2fs.raw >&2
    echo 'file /lab/f2fs.raw f2fs.raw 0600 0 0' >>list
fi
if [[ "$mode" == native-v7 ]];then
    echo 'file /lab/experimental-v7 marker 0400 0 0' >>list
    case "${CANOPY_EDITS:-}" in
       all|truncate|middle|start|append|full|bulk|direct|stripes) echo "file /lab/edits-$CANOPY_EDITS marker 0400 0 0" >>list;;
       '') ;;
       *) exit 2;;
    esac
fi
"$gen" list | gzip -1n > "$out"
