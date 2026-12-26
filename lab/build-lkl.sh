#!/bin/bash
# Build an isolated Btrfs implementation. Compile on Linux arm64, or set CROSS_COMPILE.
set -euo pipefail
src=$(realpath "${1:?path to lkl/linux}")
out=$(realpath -m "${2:?output directory}")
mkdir -p "$out"
export ARCH=lkl
# Keep uname metadata independent of the build account and machine.
export KBUILD_BUILD_USER=canopy KBUILD_BUILD_HOST=android
makeargs=(-C "$src" O="$out" -j"${LKL_JOBS:-4}" KCFLAGS="-ffixed-x18 -mno-outline-atomics")
if [ ! -e "$out/.config" ]; then
    make "${makeargs[@]}" defconfig
    "$src/scripts/config" --file "$out/.config" --set-str OUTPUT_FORMAT elf64-littleaarch64 \
        -e 64BIT -d MMU -d PCI -d NET -d MD -d XFS_FS -d EXT4_FS -d VFAT_FS -d FAT_FS -d NLS \
        -e BTRFS_FS -e BTRFS_FS_POSIX_ACL -e VIRTIO_MMIO -e VIRTIO_BLK -e VIRTIO_MMIO_CMDLINE_DEVICES \
        -d DEBUG_INFO_DWARF4 -e DEBUG_INFO_NONE -d KALLSYMS -d KALLSYMS_ALL -d KALLSYMS_USE_DATA_SECTION \
        -d RAID6_PQ_BENCHMARK -e PROC_FS -e SYSFS -d WERROR -e FILE_LOCKING
    make "${makeargs[@]}" olddefconfig
fi
grep -E '^CONFIG_(64BIT|BTRFS_FS|VIRTIO_BLK|VIRTIO_MMIO|OUTPUT_FORMAT|DEBUG_INFO|PCI|NET)=' "$out/.config"
for k in BTRFS_FS 64BIT VIRTIO_BLK VIRTIO_MMIO; do grep -qx "CONFIG_$k=y" "$out/.config"; done
make "${makeargs[@]}"
make "${makeargs[@]}" install INSTALL_PATH="$out/export"
cat > "$out/export/include/lkl_autoconf.h" <<'H'
#define LKL_HOST_CONFIG_POSIX y
#define LKL_HOST_CONFIG_AARCH64 y
#ifdef __ANDROID__
#define LKL_HOST_CONFIG_ANDROID y
#endif
H
# The default public header emits unused send/recv wrappers even on a NET=n kernel.
sed -e 's/^#ifdef __lkl__NR_sendto$/#if 0/' -e 's/^#ifdef __lkl__NR_recvfrom$/#if 0/' "$src/tools/lkl/include/lkl.h" > "$out/export/include/lkl.h"
