#!/bin/bash
# ARM64 QEMU kernel based on an ACK gki_defconfig. This is not a certified GKI.
set -euo pipefail
src=$(realpath "${1:?pass an extracted kernel/common tree}")
out=$(realpath -m "${2:?pass a new build directory}")
pages=${3:-4}
case "$pages" in 4|16) ;; *) exit 2;; esac
mkdir -p "$out"
export ARCH=arm64 LLVM=1 LLVM_IAS=1 CROSS_COMPILE=aarch64-linux-gnu-
export KBUILD_BUILD_USER=canopy KBUILD_BUILD_HOST=qemu
export KCFLAGS="-D__ANDROID_COMMON_KERNEL__ ${EXTRA_KCFLAGS:-}"
export LOCALVERSION=-canopy
case "${CANOPY_EXPERIMENT:-}" in
    "") ;;
    ack17) export LOCALVERSION=-canopy-fscrypt-lab;;
    next) export LOCALVERSION=-canopy-fscrypt-next;;
    gk-android|gk-android-control)
        export LOCALVERSION="-canopy-lab-genksyms-android"
        ;;
    dw-android-control)
        export LOCALVERSION="-canopy-lab-dwarf-android" KBUILD_GENDWARFKSYMS_STABLE=1
        ;;
    dw-base|dw-api|dw-android)
        export LOCALVERSION="-canopy-lab-dwarf-${CANOPY_EXPERIMENT#dw-}"
        export KBUILD_GENDWARFKSYMS_STABLE=1
        ;;
    *) exit 2;;
esac
opts=(-C "$src" O="$out" HOSTCC=gcc HOSTCXX=g++ -j"${JOBS:-6}")
if [[ ! -e "$out/.config" ]]; then
    make "${opts[@]}" gki_defconfig
    cp "$out/.config" "$out/base.config"
    conf=("$src/scripts/config" --file "$out/.config")
    # Retain the branch's storage stack. Omit debug data, Rust and LTO in the QEMU lab.
    "${conf[@]}" -d WERROR -d RUST -d DEBUG_INFO -d DEBUG_INFO_DWARF5 -d DEBUG_INFO_DWARF4 \
      -d DEBUG_INFO_BTF -d DEBUG_INFO_DWARF_TOOLCHAIN_DEFAULT -e DEBUG_INFO_NONE \
      -e LTO_NONE -d LTO_CLANG -d LTO_CLANG_FULL -d LTO_CLANG_THIN -d CFI_CLANG \
      -d TRIM_UNUSED_KSYMS -d LOCALVERSION_AUTO --set-str LOCALVERSION "-${pages}k" \
      -e BTRFS_FS -e BTRFS_FS_POSIX_ACL -e BLK_DEV_INITRD -e RD_GZIP -e BLK_DEV_LOOP \
      -e DEVTMPFS -e PROC_FS -e SYSFS -e TMPFS -e SERIAL_AMBA_PL011 -e SERIAL_AMBA_PL011_CONSOLE \
      -e FS_ENCRYPTION -e FS_VERITY -e IKCONFIG -e IKCONFIG_PROC \
      --set-str CMDLINE "" -d CMDLINE_FORCE -d CMDLINE_EXTEND -d ARM64_64K_PAGES
    if [[ "$pages" = 16 ]]; then
        "${conf[@]}" -d ARM64_4K_PAGES -e ARM64_16K_PAGES
    else
        "${conf[@]}" -d ARM64_16K_PAGES -e ARM64_4K_PAGES
    fi
    if [[ ${CANOPY_DATA_DISK:-0} == 1 ]];then
        # One ordinary Btrfs image carried across multiple cold boots.
        "${conf[@]}" -e VIRTIO_MMIO -e VIRTIO_BLK
    fi
    if [[ -n "${CANOPY_EXPERIMENT:-}" ]];then
        case "$CANOPY_EXPERIMENT" in
            dw-base|dw-android-control|gk-android-control) test ! -e "$src/fs/btrfs/fscrypt.c";;
            *) test -f "$src/fs/btrfs/fscrypt.c";;
        esac
        "${conf[@]}" -e BTRFS_EXPERIMENTAL
        if [[ "$CANOPY_EXPERIMENT" = dw-* || "$CANOPY_EXPERIMENT" = gk-* ]];then
            "${conf[@]}" -d DEBUG_INFO_NONE -d DEBUG_INFO_REDUCED -d DEBUG_INFO_SPLIT \
              -e DEBUG_INFO_DWARF5 -d DEBUG_INFO_BTF -d DEBUG_INFO_COMPRESSED_ZSTD -d DEBUG_INFO_COMPRESSED_ZLIB -e DEBUG_INFO_COMPRESSED_NONE
            if [[ "$CANOPY_EXPERIMENT" = dw-* ]];then
                "${conf[@]}" -d GENKSYMS -e GENDWARFKSYMS
            else
                "${conf[@]}" -e GENKSYMS -d GENDWARFKSYMS
            fi
        fi
        if [[ "$CANOPY_EXPERIMENT" == *-android* ]]; then
            # AOSP virtual test product. Its SDK ramdisk modules target a
            # different kernel, so bring up the actual devices as built-ins.
            [[ "$pages" == 4 ]]
            "${conf[@]}" -e VIRTIO_MMIO -e VIRTIO_BLK -e VIRTIO_CONSOLE -e VIRTIO_INPUT \
              -e VIRTIO_DMA_SHARED_BUFFER -e HW_RANDOM_VIRTIO -e VIRTIO_PCI \
              -e DMABUF_HEAPS_SYSTEM -e DRM_VIRTIO_GPU -e DRM_VIRTIO_GPU_KMS -e VIRTIO_VSOCKETS \
              -e ZRAM -e ZSMALLOC -e VIRTIO_NET -e BOOT_CONFIG -e RD_LZ4 \
              -e DEBUG_INFO_BTF -e EXT4_FS_SECURITY -e EROFS_FS -e FUSE_FS
            if [[ ${CANOPY_FULL_ANDROID:-0} == 1 ]];then
                if [[ "$CANOPY_EXPERIMENT" == dw-* ]]; then
                    "${conf[@]}" -e RUST
                fi
                "${conf[@]}" -e ASHMEM -d AUTOFDO_CLANG -d ANDROID_BINDER_IPC_RUST \
                    -d ANDROID_WRAPFD -d RUST_FW_LOADER_ABSTRACTIONS
            fi
        fi
    fi
    make "${opts[@]}" olddefconfig
fi
"$src/scripts/diffconfig" "$out/base.config" "$out/.config" | tee "$out/delta.txt"
for k in BTRFS_FS BTRFS_FS_POSIX_ACL BLK_DEV_LOOP RD_GZIP DEVTMPFS FS_ENCRYPTION FS_VERITY "ARM64_${pages}K_PAGES"; do
    grep -qx "CONFIG_$k=y" "$out/.config" || { echo "Missing CONFIG_$k"; exit 1; }
done
if [[ "${CANOPY_EXPERIMENT:-}" = dw-* ]];then
    grep -qx CONFIG_GENDWARFKSYMS=y "$out/.config"
    grep -qx CONFIG_ANDROID_KABI_RESERVE=y "$out/.config"
fi
if [[ "${CANOPY_EXPERIMENT:-}" == *-android* ]]; then
    grep -qx CONFIG_MODVERSIONS=y "$out/.config"
    for k in VIRTIO_MMIO VIRTIO_BLK VIRTIO_CONSOLE HW_RANDOM_VIRTIO BOOT_CONFIG RD_LZ4 \
        SECURITY_SELINUX DM_DEFAULT_KEY ANDROID_BINDER_IPC BLK_INLINE_ENCRYPTION_FALLBACK;do
        grep -qx "CONFIG_$k=y" "$out/.config" || { echo "Missing CONFIG_$k"; exit 1; }
    done
fi
if [[ "${CANOPY_EXPERIMENT:-}" == *-android* && ${CANOPY_FULL_ANDROID:-0} == 1 ]];then
    if [[ "$CANOPY_EXPERIMENT" == dw-* ]];then grep -qx CONFIG_RUST=y "$out/.config";fi
    grep -qx CONFIG_ASHMEM=y "$out/.config"
fi
if [[ ${CANOPY_DATA_DISK:-0} == 1 ]];then
    grep -qx CONFIG_VIRTIO_MMIO=y "$out/.config"
    grep -qx CONFIG_VIRTIO_BLK=y "$out/.config"
fi
make "${opts[@]}" Image
if [[ "${CANOPY_EXPERIMENT:-}" = dw-* || "${CANOPY_EXPERIMENT:-}" = gk-* ]];then
    test -s "$out/vmlinux.symvers"
    if grep -q '^0x00000000[[:space:]]' "$out/vmlinux.symvers";then
        echo "Zero export CRC in the comparison build. Check the build log and rebuild before comparing." >&2
        exit 1
    fi
fi
sha256sum "$out/arch/arm64/boot/Image"
