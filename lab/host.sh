#!/bin/bash
# Link only LKL's POSIX/virtio block support. No host network adapters.
set -euo pipefail
src=$(realpath "${1:?path to LKL tree}")/tools/lkl
out=$(realpath "${2:?path to LKL output}")
obj=$(realpath -m "${3:?output directory}")
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$obj"
for f in "$src"/lib/{fs,iomem,jmp_buf,posix-host,utils,virtio_blk,virtio}.c "$here"/host.c; do
  "${CC:-cc}" -D_FILE_OFFSET_BITS=64 -fPIC -fno-strict-aliasing -fvisibility=hidden -pthread -O2 \
    -std=gnu11 -I"$out/export/include" -I"$src/include" -c "$f" -o "$obj/$(basename "${f%.c}").o"
done
# LKL emits two .notes sections with different permissions. With 16K
# maximum alignment LLD can otherwise put the Android ELF note and the
# guest note on opposite sides of an unmapped range (Bionic startup crash).
# Retain the guest metadata as ordinary, read-only data, not process notes.
# LKL also has a writable .rodata. Keep it apart from the host read-only segment.
"${OBJCOPY:-objcopy}" --rename-section .rodata=.data.canopy_guest --rename-section .notes=.canopy_guest_notes,alloc,readonly,contents \
   "$out/export/lib/lkl.o" "$obj/lkl.o"
"${AR:-ar}" rcs "$obj/libcanopy_lkl.a" "$obj"/{fs,iomem,jmp_buf,posix-host,utils,virtio_blk,virtio,host,lkl}.o
