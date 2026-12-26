#!/bin/bash
# Generate a variable, synthetic text workload and a gzip control. No phone needed.
set -euo pipefail
cli=$(realpath "${1:?path to LKL CLI}")
repo=$(cd "$(dirname "$0")/.." && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
rustc --edition 2024 -O "$repo/examples/corpus.rs" -o "$scratch/corpus"
cd "$scratch"
./corpus > corpus.txt
gzip -9n -c corpus.txt >corpus.gz
"$repo/lab/mkimage.sh" "$scratch/volume.img" 512
vault(){ timeout 30 "$cli" vault "$scratch/volume.img" "$@"; }
vault init >/dev/null
for method in none lzo zlib zstd;do
    vault policy "$method" >/dev/null
    for f in corpus.txt corpus.gz;do
        vault put "$f" < "$f" >status.json
        vault export current "$f" |cmp - "$f"
        jq -c --arg p "$method" '.files[0] | {name,policy:$p,bytes,stored,encoded,methods,extents}' status.json
        vault remove "$f" >/dev/null
    done
done
btrfs check --readonly volume.img >check.log 2>&1
grep 'no error found' check.log >&2
