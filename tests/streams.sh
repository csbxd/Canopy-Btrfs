#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Create a pair of streams, then receive them on a new disposable disk in
# an ARM64 KVM guest. The only optional input is a matching test fixture.
set -euo pipefail
umask 077
repo=$(realpath "$(dirname "$0")/..")
vault=$(realpath "${1:?embedded host vault executable}")
guest=$(realpath "${2:?static guest binary}")
obj=$(realpath "${3:?KVM kernel output directory}")
out=$(realpath -m "${4:?new output directory}")
fixture=""
if [[ -n "${5:-}" ]];then fixture=$(realpath "$5");fi
[[ $(uname -m) = aarch64 && -c /dev/kvm && ! -e "$out" && ! -L "$out" ]]
mkdir "$out"
cd "$out"
function vault_action(){
    timeout 60 "$vault" vault "$out/volume.img" "$@"
}
if [[ -z "$fixture" ]];then
    vault_action init >/dev/null
    vault_action sample 构建日志.txt >/dev/null
    vault_action snapshot 编译前 >left
    vault_action clone-file 构建日志.txt 日志副本.txt >/dev/null
    vault_action snapshot 副本 >right
    read -r base id < <(jq -r '.snapshots[0]|[.name,.uuid]|@tsv' left)
    read -r snap uuid < <(jq -r '.snapshots[0]|[.name,.uuid]|@tsv' right)
    if vault_action send v1 "$snap" "$id" >invalid 2>/dev/null;then exit 1;fi
    if vault_action send v2 "$base" "$id" "$snap" "$uuid" >invalid 2>/dev/null;then exit 1;fi
    [[ ! -s invalid ]]
    for version in v1 v2;do
        vault_action send "$version" "$base" "$id" >"$version-full.btrfs"
        vault_action send "$version" "$snap" "$uuid" "$base" "$id" >"$version-delta.btrfs"
    done
    btrfs check --readonly volume.img >source-check.txt 2>&1
else
    # Test-only input. Never feed untrusted streams into a receiving system.
    for part in v{1,2}-{full,delta}.btrfs;do
        test -f "$fixture/$part" && test ! -L "$fixture/$part"
        cp "$fixture/$part" .
    done
fi
for part in v{1,2}-{full,delta}.btrfs;do
    btrfs receive --dump -f "$part" >"$part.dump"
done
grep -q '^encoded_write' v2-full.btrfs.dump
cp "$guest" init
: >marker
btrfs_bin=$(command -v btrfs)
cp -L "$btrfs_bin" btrfs
cat >base.list <<'LIST'
dir /dev 0755 0 0
nod /dev/console 0600 0 0 c 5 1
nod /dev/null 0666 0 0 c 1 3
dir /proc 0555 0 0
dir /sys 0555 0 0
dir /lab 0700 0 0
dir /bin 0755 0 0
dir /lib 0755 0 0
dir /tmp 0700 0 0
file /canopy-guest marker 0400 0 0
file /lab/continuity marker 0400 0 0
file /init init 0755 0 0
file /bin/btrfs btrfs 0755 0 0
LIST
# Only the locally installed btrfs-progs and its link dependencies.
ldd "$btrfs_bin" >libraries.txt
awk '$2=="=>" && $3~/^\// {print $3} $1~/^\// && $2!="=>" {print $1}' libraries.txt |
while IFS= read -r library;do
    file=$(basename "$library")
    cp -L "$library" "$file"
    printf 'file /lib/%s %s 0755 0 0\n' "$file" "$file" >>base.list
done
for version in v1 v2;do
    cp base.list list
    printf 'file /lab/full %s-full.btrfs 0400 0 0\nfile /lab/delta %s-delta.btrfs 0400 0 0\n' "$version" "$version" >>list
    "$obj/usr/gen_init_cpio" list |gzip -n -1 >test.gz
    "$repo/lab/mkimage.sh" "$out/$version.img" 512 4096
    timeout 90 qemu-system-aarch64 -machine virt,gic-version=3,highmem=off -accel kvm -cpu host \
        -m 2048 -smp 2 -nodefaults -display none -nic none -no-reboot -monitor none -serial "file:$version.log" \
        -kernel "$obj/arch/arm64/boot/Image" -initrd test.gz -drive "if=none,id=disk,file=$version.img,format=raw" \
        -device virtio-blk-device,drive=disk,serial=CANOPY-LAB-DISK \
        -append 'console=ttyAMA0 rdinit=/init loglevel=6 panic=1 canopy_boot=receive'
    if grep -qE 'Oops:|WARNING: CPU:|CANOPY_FAIL|Kernel panic|BTRFS:? (error|critical)|BUG:' "$version.log" || ! grep -q 'reboot: Power down' "$version.log";then
        tail -14 "$version.log";exit 1
    fi
    btrfs check --readonly "$version.img" >"$version-check.txt" 2>&1
    grep -q 'no error found' "$version-check.txt"
    sed -n 's/^CANOPY_PASS \({.*}\).*$/\1/p' "$version.log" | jq -e '.+{offline_check:true}' >"$version.json"
done
jq -es --arg sha "$(sha256sum "$obj/arch/arm64/boot/Image"|cut -c1-64)" \
    --arg tools "$(btrfs version|sed -n '1p')" \
    'select((map(.version)==[1,2]) and all(.[]; .contents_verified and .incremental_stream_bytes < .full_stream_bytes))
     |{kernel_sha256:$sha,receiver:$tools,runs:.}' v1.json v2.json >result.json
cat result.json
