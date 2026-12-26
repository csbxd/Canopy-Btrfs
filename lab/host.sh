#!/bin/bash
# Link only LKL's POSIX/virtio block support. No host network adapters.
set -euo pipefail
src=$(realpath "${1:?path to LKL tree}")/tools/lkl
out=$(realpath "${2:?path to LKL output}")
obj=$(realpath -m "${3:?output directory}")
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$obj"
for f in "$src"/lib/{fs,iomem,jmp_buf,posix-host,utils,virtio_blk,virtio}.c "$here"/host.c; do
  # Include Bionic declarations before the LKL UAPI header undefines __unused.
  # posix-host.c sets feature macros in its own first lines before system headers.
  flags=()
  case "$f" in */virtio_blk.c|*/host.c) flags=(-include sys/cdefs.h);;esac
  "${CC:-cc}" "-ffile-prefix-map=$src=/src/linux/tools/lkl" "-ffile-prefix-map=$here=/src/lab" \
    -D_FILE_OFFSET_BITS=64 -fPIC -fno-strict-aliasing -fvisibility=hidden -pthread -O2 \
    -std=gnu11 "${flags[@]}" -I"$out/export/include" -I"$src/include" -c "$f" -o "$obj/$(basename "${f%.c}").o"
done
# LKL emits two .notes sections with different permissions. With 16K
# maximum alignment LLD can otherwise put the Android ELF note and the
# guest note on opposite sides of an unmapped range (Bionic startup crash).
# Retain the guest metadata as ordinary, read-only data, not process notes.
# LKL also has a writable .rodata. Keep it apart from the host read-only segment.
"${OBJCOPY:-objcopy}" --rename-section .rodata=.data.canopy_guest --rename-section .notes=.canopy_guest_notes,alloc,readonly,contents \
   "$out/export/lib/lkl.o" "$obj/lkl.o"
"${AR:-ar}" rcs "$obj/libcanopy_lkl.a" "$obj"/{fs,iomem,jmp_buf,posix-host,utils,virtio_blk,virtio,host,lkl}.o
