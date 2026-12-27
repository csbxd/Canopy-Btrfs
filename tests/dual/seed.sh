#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# QEMU-only sparse bootstrap, made on a private, newly created regular file.
set -euo pipefail
out=$(realpath -m "${1:?new packed file}")
test ! -e "$out" && test ! -L "$out"
d=$(mktemp -d)
trap 'rm -r -- "$d"' EXIT
cd "$d"
truncate -s 274877906944 blank
test -f blank && test ! -b blank
features=free-space-tree,no-holes
options=$(mkfs.btrfs -O list-all 2>&1||:)
if [[ "$options" == *block-group-tree* ]];then features="^block-group-tree,$features";fi
mkfs.btrfs -q --nodiscard -s 4096 -n 16384 -d single -m single -O "$features" -L CANOPY_GUEST blank
python3 - "$out" <<'PY'
import errno,os,struct,sys
with open("blank","rb") as f,open(sys.argv[1],"xb") as o:
    size=os.fstat(f.fileno()).st_size
    assert size==256<<30
    superblock=os.pread(f.fileno(),4096,65536)
    assert superblock[64:72]==b'_BHRfS_M'
    compat,ro,incompat=struct.unpack_from('<QQQ',superblock,172)
    assert not compat and not ro&~3 and not incompat&~0x361
    pos=0
    while pos<size:
        try: pos=os.lseek(f.fileno(),pos,os.SEEK_DATA)
        except OSError as e:
            if e.errno==errno.ENXIO: break
            raise
        end=os.lseek(f.fileno(),pos,os.SEEK_HOLE)
        assert end>pos and pos%4096==end%4096==0
        while pos<end:
            b=os.pread(f.fileno(),4096,pos)
            if b.strip(bytes(1)):o.write(struct.pack("<Q",pos)+b)
            pos+=4096
    assert 0<o.tell()<8<<20
PY
