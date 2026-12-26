#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Exercise real Btrfs snapshots through independent unprivileged processes.
set -euo pipefail
cli=$(realpath "${1:?embedded LKL executable}")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
img=$tmp/volume.img
function vault_action() { timeout 35 "$cli" vault "$img" "$@"; }
vault_action init > "$tmp/empty"
jq -e '.health|.devices==1 and .sectorSize==4096 and .nodeSize==16384 and
       .nestedSubvolumes==0 and (.deviceErrors|length==5 and all(.==0))' "$tmp/empty" >/dev/null
vault_action sample "数据" >/dev/null
vault_action clone-file "数据" "相同" >/dev/null
printf "abc" | vault_action put "改写" >/dev/null
printf "abc" | vault_action put "移除" >/dev/null
printf '' | vault_action put "空文件" >/dev/null
vault_action snapshot "基线" >"$tmp/start"
key=$(jq -r '.snapshots[0].name' "$tmp/start")
uuid=$(jq -r '.snapshots[0].uuid' "$tmp/start")
if vault_action compare "$key" not-the-uuid >/dev/null 2>&1;then exit 1;fi
vault_action compare "$key" "$uuid" |jq -e '.comparison.counts.same==5 and .comparison.changes==[]' >/dev/null
vault_action policy none >/dev/null
vault_action recompress "数据" >/dev/null
printf "def" | vault_action replace "改写" >/dev/null
vault_action remove "移除" >/dev/null
printf "abc" |vault_action put "新增" >/dev/null
vault_action compare "$key" "$uuid" >"$tmp/diff"
jq -e --arg id "$key" '.view==$id and (.comparison |
   .counts=={added:1,removed:1,modified:1,same:2,storage:1} and
   .beforePolicy=="zstd" and .currentPolicy=="none" and
   .beforeBytes==.currentBytes and .beforeStored<.currentStored and
   any(.changes[]; .name=="改写" and .kind=="modified" and .before.bytes==.current.bytes) and
   any(.changes[]; .name=="移除" and .kind=="removed" and .current==null) and
   any(.changes[]; .name=="新增" and .kind=="added" and .before==null) and
   any(.changes[]; .name=="数据" and .kind=="storage" and .before.encoded>0 and .current.encoded==0))' "$tmp/diff" >/dev/null
vault_action recover-file "$key" "$uuid" "移除" >/dev/null
vault_action compare "$key" "$uuid" |jq -e '.comparison.counts.same==3 and .comparison.counts.removed==0' >/dev/null
test "$(vault_action export current 改写)" = def
test "$(vault_action export "$key" 改写)" = abc
vault_action scrub >"$tmp/scrub"
jq -e '.scrub | .repairRequested==false and .dataBytes>0 and .treeBytes>0 and .clean==true' "$tmp/scrub" >/dev/null
btrfs check --readonly "$img" >"$tmp/check" 2>&1
grep 'no error found' "$tmp/check"
echo "PASS: counters, snapshot identity, equal-length byte changes, empty files, storage-only changes and recovery"
