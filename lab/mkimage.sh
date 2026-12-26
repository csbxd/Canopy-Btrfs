#!/bin/bash
# This helper accepts only a brand new regular file. Never accepts a block device.
set -euo pipefail
path=${1:?output file required}
size=${2:-512}
sector=${3:-4096}
[[ "$sector" = 4096 || "$sector" = 16384 ]]
case "$size" in
  256|512|1024) length="${size}M" ;;
  rmx3701-lab) [[ "$sector" = 4096 ]]; length=1004885045248 ;;
  *) exit 1 ;;
esac
dir=$(dirname "$path")
test -d "$dir"
if [[ -e "$path" || -L "$path" ]]; then echo "Refusing to overwrite $path" >&2; exit 1; fi
scratch=$(mktemp -d "$dir/.canopy.XXXXXX")
trap 'rm -f "$scratch/filesystem"; rmdir "$scratch"' EXIT
umask 077
truncate -s "$length" "$scratch/filesystem"
features=free-space-tree,no-holes
# Newer btrfs-progs enables block-group-tree by default. Older ACK kernels do not support it.
# Read the whole capability listing. grep -q in a pipe can leave the producer
# with SIGPIPE under pipefail, making the feature test intermittently false.
available=$(mkfs.btrfs -O list-all 2>&1 || :)
if [[ "$available" == *block-group-tree* ]];then features="^block-group-tree,$features";fi
mkfs.btrfs -q --nodiscard -s "$sector" -n 16384 -m single -d single -O "$features" -L CANOPY_LAB "$scratch/filesystem"
# Fail closed before publishing an image. Check the primary superblock,
# including any newer default incompatible features not supported by older ACK.
read -r compat compat_ro incompat < <(od --endian=little -An -tu8 -w24 -N24 -j65708 "$scratch/filesystem")
if (( compat != 0 || (compat_ro & ~3) != 0 || (incompat & ~0x361) != 0 ));then
    printf 'Incompatible template flags: 0x%x 0x%x 0x%x\n' "$compat" "$compat_ro" "$incompat" >&2
    exit 1
fi
read -r actual < <(od --endian=little -An -tu4 -N4 -j65680 "$scratch/filesystem")
[[ "$actual" = "$sector" ]] || { echo 'Unexpected sectorsize' >&2; exit 1; }
ln -T "$scratch/filesystem" "$path"
