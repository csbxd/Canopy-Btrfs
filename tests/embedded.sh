#!/bin/bash
# Verify sparse-image initialization, failure without truncation and growth.
set -euo pipefail
cli=$(realpath "${1:?path to --features embedded,lkl executable}")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
img=$tmp/volume.img
operate(){ timeout 35 "$cli" vault "$img" "$@"; }
refuse(){ if operate "$@" >/dev/null 2>&1;then echo "Unexpected success: $*" >&2;exit 1;fi; }
printf 'not a filesystem' > "$img"
refuse init
[[ "$(cat "$img")" = 'not a filesystem' ]]
mv "$img" "$tmp/regular"
ln -s regular "$img"
refuse init
[[ "$(cat "$tmp/regular")" = 'not a filesystem' ]]
unlink "$img"
operate init | jq -e '.total==536870912 and .files==[]' >/dev/null
operate sample text >/dev/null
operate snapshot initial >"$tmp/s"
key=$(jq -r '.snapshots[0].name' "$tmp/s")
operate export current text >"$tmp/data"
# Request declares more bytes than supplied. The current file must survive.
printf 'short' | refuse replace text 9999
operate export current text | cmp - "$tmp/data"
for mib in 1024 2048 4096;do
    operate grow "$mib" | jq -e --argjson n "$mib" '.total==$n*1048576' >/dev/null
    operate init | jq -e --argjson n "$mib" '.total==$n*1048576' >/dev/null
    operate export "$key" text | cmp - "$tmp/data"
done
refuse grow 1024
refuse grow 999901
[[ $(stat -c %s "$img") = 4294967296 ]]
btrfs check --readonly "$img" >"$tmp/checked" 2>&1
grep 'no error found' "$tmp/checked"
echo 'PASS: sparse seed, no overwrite, short writes, growth, snapshot persistence'
