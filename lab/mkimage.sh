#!/bin/bash
# This helper accepts only a brand new regular file. Never accepts a block device.
set -euo pipefail
path=${1:?output file required}
size=${2:-512}
[[ "$size" = 256 || "$size" = 512 || "$size" = 1024 ]]
dir=$(dirname "$path")
test -d "$dir"
if [[ -e "$path" || -L "$path" ]]; then echo "Refusing to overwrite $path" >&2; exit 1; fi
scratch=$(mktemp -d "$dir/.canopy.XXXXXX")
trap 'rm -f "$scratch/filesystem"; rmdir "$scratch"' EXIT
umask 077
truncate -s "${size}M" "$scratch/filesystem"
features=free-space-tree,no-holes
# Newer btrfs-progs enables block-group-tree by default. Older ACK kernels do not support it.
if mkfs.btrfs -O list-all 2>&1 | grep -q 'block-group-tree'; then features="^block-group-tree,$features"; fi
mkfs.btrfs -q --nodiscard -s 4096 -n 16384 -m single -d single -O "$features" -L CANOPY_LAB "$scratch/filesystem"
ln -T "$scratch/filesystem" "$path"
