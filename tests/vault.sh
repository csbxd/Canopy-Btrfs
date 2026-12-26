#!/bin/bash
# Destructive only to this test's own mktemp file. Test through independent processes.
set -euo pipefail
cli=$(realpath "${1:?path to the arm64 LKL executable}")
root=$(cd "$(dirname "$0")/.." && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
img=$scratch/data
"$root/lab/mkimage.sh" "$img"
vault_op(){ timeout 25 "$cli" vault "$img" "$@"; }
reject(){ if vault_op "$@" >/dev/null 2>&1; then echo "unexpected success: $*" >&2; exit 1; fi; }
reject status
vault_op init | jq -e '.engine=="lkl" and .fs=="btrfs" and .policy=="zstd" and .source>=256' >/dev/null
reject policy 'zstd;exit'
reject put ../escape
reject snapshot $'x\ny'
reject status ../../etc
for algo in none zstd lzo zlib;do
  vault_op policy "$algo" >/dev/null
  vault_op sample "$algo" >"$scratch/sample"
  jq -ce --arg a "$algo" '.files[]|select(.name==$a)|{name,bytes,stored,encoded,methods}' "$scratch/sample"
  jq -e --arg a "$algo" '.files[]|select(.name==$a) | .bytes==4194304 and
      if $a=="none" then .encoded==0 else .encoded>0 and .stored<.bytes end' "$scratch/sample" >/dev/null
  reject sample "$algo"
done
vault_op policy zstd >/dev/null
printf '版本甲' | vault_op put 工作.txt >/dev/null
vault_op snapshot 存档 >"$scratch/s"
key=$(jq -er '.snapshots[0]|select(.readOnly).name' "$scratch/s")
uuid=$(jq -er '.snapshots[0].uuid' "$scratch/s")
reject drop "$key" wrong-uuid
reject restore "$key" wrong-uuid
printf '版本乙' | vault_op replace 工作.txt >/dev/null
test "$(vault_op export "$key" 工作.txt)" = 版本甲
test "$(vault_op export current 工作.txt)" = 版本乙
vault_op restore "$key" "$uuid" >"$scratch/restored"
before=$(jq -er '.snapshots[0]|select(.label=="恢复前自动快照").name' "$scratch/restored")
test "$(vault_op export "$before" 工作.txt)" = 版本乙
test "$(vault_op export current 工作.txt)" = 版本甲
vault_op remove 工作.txt >/dev/null
reject export current 工作.txt
test "$(vault_op export "$key" 工作.txt)" = 版本甲
vault_op drop "$key" "$uuid" | jq -e '(.snapshots|length)==1' >/dev/null
reject drop "$key" "$uuid"
btrfs check --readonly "$img" >"$scratch/check" 2>&1
grep 'no error found' "$scratch/check"
echo 'PASS: persistence, compression, read-only snapshots, guarded restore, delete and offline check'
