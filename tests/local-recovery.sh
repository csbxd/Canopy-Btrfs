#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Two interruption classes against one *ordinary file*. No emulator or phone.
set -euo pipefail
umask 077
repo=$(realpath "$(dirname "$0")/..")
tool=$(realpath "${1:?local-recovery executable}")
temp=$(mktemp -d)
trap 'rm -r -- "$temp"' EXIT
cd "$repo"
"$repo/lab/mkimage.sh" "$temp/blank" rmx3701-lab
cargo run --locked --quiet --example ram_image -- pack "$temp/blank" "$temp/seed.sparse"
cd "$temp"
reject() { if "$tool" "$@" >/dev/null 2>&1;then echo "Unexpected success with $1" >&2;exit 1;fi; }
reject recover
"$tool" init >first
reject init
reject request
reject status
reject inspect unknown
jq -e '.version==2 and .rows==256 and .phase=="normal" and .disk_bytes==1004885045248 and .host_data_replaced==false' first >/dev/null
original=$(jq -r .original first)
id=$(jq -r .fsid first)
inode=$(stat -c%i volume.raw)
ln volume.raw extra-link
reject inspect
rm -- extra-link
for round in ordinary trial ordinary trial;do
    rc=0
    "$tool" "$round" >cut || rc=$?
    test "$rc" = 77
    jq -e '.visible==257 and .committed==256' cut >/dev/null
    reject recover "$original" "$id"
    reject recover "$id" "$id"
    "$tool" recover "$id" "$original" >result
    test "$inode" = "$(stat -c%i volume.raw)"
    jq -e --arg name "$round" --arg origin "$original" --arg id "$id" '
      .fsid==$id and .uuid==$origin and .bytes_checked==1048576 and .rows==256 and .snapshot_checked and .version==2 and
      (if $name=="trial" then .action=="auto-return" and .alternate.version==3 and .interrupted_root==.alternate.id else .action!="auto-return" end)
    ' result >/dev/null
    "$tool" recover "$id" "$original" >repeat
    jq -e '.active==256 and .rows==256 and .action!="auto-return"' repeat >/dev/null
    btrfs check --readonly --check-data-csum volume.raw >check 2>&1
    grep -q 'no error found' check
    jq -r '[.before,.action,.active,.rows,.alternate.id]|@tsv' result
done
# Power can also be lost during preparation or while publishing the result.
for point in armed selected partial receipt;do
    rc=0
    if [[ "$point" == receipt ]];then
        "$tool" trial >/dev/null || rc=$?
        test "$rc" = 77;rc=0
        CANOPY_LOCAL_TEST_CUT=receipt "$tool" recover "$id" "$original" >/dev/null || rc=$?
    else
        CANOPY_LOCAL_TEST_CUT="$point" "$tool" trial >/dev/null || rc=$?
    fi
    test "$rc" = 78
    "$tool" recover "$id" "$original" >result
    jq -e --arg point "$point" '
        .version==2 and .active==256 and .phase=="returned" and .rows==256 and
        (if $point=="partial" then .alternate.needs_review and (.alternate.verified==false)
        else .alternate.verified end) and
        (if $point=="armed" then .before=="armed" and .action=="original"
        elif $point=="receipt" then .before=="returned" and .action=="original"
        else .before=="testing" and .action=="auto-return" end)
    ' result >/dev/null
    test "$inode" = "$(stat -c%i volume.raw)"
    btrfs check --readonly --check-data-csum volume.raw >check 2>&1
    grep -q 'no error found' check
    echo "$point interrupted, verified original and retained alternate"
done
