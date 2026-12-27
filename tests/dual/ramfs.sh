#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# New sparse regular file in a fresh private directory. No phone inputs.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
gen=$(realpath "${1:?gen_init_cpio}")
guest=$(realpath "${2:?ARM64 static dual_lab}")
out=$(realpath -m "${3:?new output.cpio.gz}")
test ! -e "$out" && test ! -L "$out"
scratch=$(mktemp -d)
trap 'rm -r -- "$scratch"' EXIT
cd "$scratch"
cp "$guest" init
truncate -s 1004885045248 seed.img
test -f seed.img && test ! -b seed.img
"${MKFS_F2FS:-make_f2fs}" -g android -b 4096 -w 4096 -t 0 \
    -O encrypt,extra_attr,project_quota,verity,compression -l CANOPY_SYNTH seed.img >format.log 2>&1 || { tail -15 format.log;exit 1; }
python3 - <<'PY'
import errno,os,struct
with open("seed.img","rb") as f,open("blocks","xb") as o:
    size=os.fstat(f.fileno()).st_size
    assert size==1004885045248
    pos=0
    while pos<size:
        try:
            pos=os.lseek(f.fileno(), pos, os.SEEK_DATA)
        except OSError as e:
            if e.errno==errno.ENXIO:break
            raise
        end=os.lseek(f.fileno(),pos,os.SEEK_HOLE)
        assert end>pos and end%4096==pos%4096==0
        while pos<end:
            b=os.pread(f.fileno(),4096,pos)
            if pos<8192:
                sb=struct.unpack_from("<24I",b,1024)
                assert sb[0]==0xf2f52010 and sb[4:9]==(12,9,1,1,0)
                assert sb[9:13]==(245333263,0,478107,479165) and sb[17:19]==(478107,512) and sb[23]==542208
                # The regular-file formatter reports 512-byte sectors. The
                # guest LOOP_CONFIGURE is 4K. Match its two geometry words
                # only in this newly generated test seed without SB checksum.
                assert sb[2:4] in ((9,3),(12,0))
                b=b[:1032]+struct.pack("<II",12,0)+b[1040:]
            if b.strip(bytes(1)):
                o.write(struct.pack("<Q",pos))
                o.write(b)
            pos+=4096
    assert 0<o.tell()<8<<20
PY
cat >manifest <<'LIST'
dir /dev 0755 0 0
nod /dev/console 0600 0 0 c 5 1
nod /dev/null 0666 0 0 c 1 3
dir /proc 0555 0 0
dir /sys 0555 0 0
dir /lab 0700 0 0
dir /data 0700 0 0
file /init init 0755 0 0
file /lab/canopy-synthetic-only blocks 0400 0 0
LIST
if [[ "${CANOPY_PAIRED:-0}" = 1 ]];then
  if [[ -n "${CANOPY_MKFS_RUNTIME:-}" ]];then
    echo 'dir /local 0700 0 0' >>manifest
    for n in ld.so mkfs.btrfs libuuid.so.1 libblkid.so.1 libudev.so.1 libz.so.1 liblzo2.so.2 libzstd.so.1 libeconf.so.0;do
       cp "$CANOPY_MKFS_RUNTIME/$n" "$n"
       printf 'file /local/%s %s 0700 0 0\n' "$n" "$n" >> manifest
    done
    touch blank-btrfs
  else
    "$here/seed.sh" "$scratch/blank-btrfs"
  fi
  echo 'file /lab/paired blank-btrfs 0400 0 0' >>manifest
  echo 'dir /pool 0700 0 0' >>manifest
fi
if [[ -n "${CANOPY_F2FS_RUNTIME:-}" ]];then
  runtime=$(realpath "$CANOPY_F2FS_RUNTIME")
  # Only attach the explicitly supplied, minimal owner-local runtime.
  for dir in system system/bin system/bin/bootstrap system/lib64 system/lib64/bootstrap;do
    printf 'dir /%s 0755 0 0\n' "$dir" >>manifest
  done
  for f in system/bin/bootstrap/linker64 system/bin/fsck.f2fs system/lib64/{libbase,libext2_uuid,libsparse,libcutils,liblog,libc++,libz,ld-android}.so system/lib64/bootstrap/{libc,libm,libdl}.so; do
    test -f "$runtime/$f"
    cp "$runtime/$f" "${f##*/}"
    printf 'file /%s %s 0755 0 0\n' "$f" "${f##*/}" >>manifest
  done
  echo 'slink /system/bin/resize.f2fs fsck.f2fs 0777 0 0' >>manifest
  if [[ "${CANOPY_GROW:-safe}" = regular ]];then
    touch regular
    echo 'file /lab/regular-grow regular 0400 0 0' >>manifest
  fi
fi
"$gen" manifest |gzip -1n >initrd
ln -T initrd "$out" 2>/dev/null || (set -C; cat initrd >"$out")
