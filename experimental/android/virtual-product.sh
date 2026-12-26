#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Called in a freshly created private directory by examples/avd.rs.
# The only outputs are new files for a disposable QEMU product. No fastboot or ADB.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
obj=$(realpath "${1:?pass a Canopy Android test kernel build directory}")
profile=${2:-btrfs}
case "$profile" in btrfs|branch|f2fs) ;; *) exit 2;; esac
out=$(pwd)
vendor_size=97169408
if [[ ${CANOPY_FULL_ANDROID:-0} == 1 ]];then
    source "$here/graphics.sh"
    for k in ASHMEM DMABUF_HEAPS_SYSTEM; do grep -qx "CONFIG_$k=y" "$obj/.config"; done
    # In 6.6 Ashmem is C. Later virtual products build the Rust driver.
    if grep -q -- '-canopy-lab-dwarf-android' "$obj/include/config/kernel.release"; then
        grep -qx CONFIG_RUST=y "$obj/.config"
    fi
    vendor_size=142606336
fi
[[ -f arm64-v8a/ramdisk.img && -f system.img && ! -L system.img && ! -e kernel && ! -e product ]]
[[ $(stat -c %s system.img) = 1898971136 ]]
sha256sum -c "$here/sdk-files.sha256"
# Stock ACK 6.12 has no CONFIG_BTRFS_EXPERIMENTAL option. Require
# the explicit opt-in and built-in fscrypt implementation for native trials.
if [[ "$profile" = f2fs ]];then
    grep -qx CONFIG_F2FS_FS=y "$obj/.config"
else
    test -s "$obj/fs/btrfs/fscrypt.o"
    grep -qx CONFIG_BTRFS_EXPERIMENTAL=y "$obj/.config"
fi
for symbol in BTRFS_FS FS_ENCRYPTION VIRTIO_MMIO VIRTIO_CONSOLE VIRTIO_BLK HW_RANDOM_VIRTIO DRM_VIRTIO_GPU VIRTIO_INPUT ZRAM SECURITY_SELINUX DM_DEFAULT_KEY;do
    grep -qx "CONFIG_$symbol=y" "$obj/.config"
done
grep -Eq -- '-canopy-lab-(dwarf|genksyms)-android$' "$obj/include/config/kernel.release"
mkdir -m700 product && cd product
mkdir -p bin/gki parts
if [[ -n "${CANOPY_AVB_TOOLS:-}" ]];then
    for file in avbtool.py mkbootimg.py gki/generate_gki_certificate.py;do
        cp -- "$CANOPY_AVB_TOOLS/$file" "bin/$file"
    done
else
    function fetch_android_tool() {
        curl --proto '=https' --proto-redir '=https' --retry 4 -fsSL "https://android.googlesource.com/platform/$1/+/refs/tags/android-16.0.0_r1/$2?format=TEXT" | base64 -d > "bin/$2"
    }
    fetch_android_tool external/avb avbtool.py
    fetch_android_tool system/tools/mkbootimg mkbootimg.py
    fetch_android_tool system/tools/mkbootimg gki/generate_gki_certificate.py
fi
sha256sum -c "$here/tools.sha256"
avb=(python3 "$PWD/bin/avbtool.py")
boot=(python3 "$PWD/bin/mkbootimg.py" --header_version 4)
# Static geometry is valid only for the exact SDK archive verified by the caller.
# The GPT has vbmeta at LBA 2048 and super at 4096. Verify the logical vendor
# extent and the bytes at its target offset before creating the test product.
dd if=../system.img of=super.raw bs=1M skip=2 count=1808 status=none
lpdump super.raw >layout.txt
grep -qE '0 \.\. 189783 linear super 2904064$' layout.txt
lpunpack super.raw parts
cd parts
dd if="$out/system.img" of=base.img bs=1M skip=1 count=1 status=none
cmp -n 97169408 -i "0:$(((4096+2904064)*512))" vendor.img "$out/system.img"
# Write a new vendor image. No new SELinux permissions or changes to keys,
# encryption options, existing system images or their signed system chain.
debugfs -R 'cat etc/fstab.ranchu' vendor.img 2>/dev/null >original.fstab
# Commit the whole filesystem on fsync in this lab profile. Keep normal
# barriers and recovery enabled. This is a policy for newly created disks.
commit_option=",notreelog"
if [[ -e "$out/treelog-control.enabled" ]];then
    [[ "$profile" = branch && -f "$out/interrupt.enabled" && -f "$out/wal.enabled" ]]
    commit_option=""
fi
if [[ -f "$out/oneshot.enabled" ]];then
    [[ "$profile" = branch && "$commit_option" = ",notreelog" ]]
    # Pin the normal fstab to the original, independent of the default ID.
    commit_option+=",subvol=@userdata"
fi
awk -v profile="$profile" -v commit_option="$commit_option" 'BEGIN{replaced=0}
    $2=="/data" {
        if ($1!="/dev/block/vdc" || $3!="ext4" || $5!~/fileencryption=aes-256-xts:aes-256-cts,/ ||
            $5!~/keydirectory=\/metadata\/vold\/metadata_encryption,/) exit 1
        if (profile=="f2fs")
            print "/dev/block/vdc /data f2fs noatime,nosuid,nodev,inlinecrypt wait,check,quota,fileencryption=aes-256-xts:aes-256-cts:v2+inlinecrypt_optimized,fsverity,keydirectory=/metadata/vold/metadata_encryption,latemount,checkpoint=fs"
        else {
            subvolume=(profile=="branch" ? "" : ",subvol=@userdata")
            print "/dev/block/vdc /data btrfs noatime,nosuid,nodev,compress=zstd:3" commit_option subvolume " wait,fileencryption=aes-256-xts:aes-256-cts,fsverity,keydirectory=/metadata/vold/metadata_encryption,latemount"
        }
        replaced++;next
    }
    {print}
    END{if(replaced!=1) exit 1}' original.fstab >fstab.ranchu
# The AVD's dlkm_loader and explicit ZRAM startup are specific to its 6.6
# modules. This product already provides the required 6.18 drivers built-in.
debugfs -R 'cat etc/init/hw/init.ranchu.rc' vendor.img 2>/dev/null >original.rc
awk '
    $1=="start" && $2=="vendor.dlkm_loader" {loader++;next}
    $1=="exec" && $NF=="zram.ko" {zram++;next}
    {print}
    END{if(loader!=1 || zram!=1) exit 1}' original.rc >init.ranchu.rc
printf 'u:object_r:vendor_configs_file:s0\0' >label
"${avb[@]}" erase_footer --image vendor.img
if [[ ${CANOPY_FULL_ANDROID:-0} == 1 ]]; then prepare_virtual_graphics; fi
cat >debugfs.txt <<'COMMANDS'
rm /etc/init/hw/init.ranchu.rc
write init.ranchu.rc /etc/init/hw/init.ranchu.rc
sif /etc/init/hw/init.ranchu.rc mode 0100644
sif /etc/init/hw/init.ranchu.rc uid 0
sif /etc/init/hw/init.ranchu.rc gid 0
ea_set -f label /etc/init/hw/init.ranchu.rc security.selinux
rm /etc/fstab.ranchu
write fstab.ranchu /etc/fstab.ranchu
sif /etc/fstab.ranchu mode 0100644
sif /etc/fstab.ranchu uid 0
sif /etc/fstab.ranchu gid 0
ea_set -f label /etc/fstab.ranchu security.selinux
COMMANDS
if [[ -f "$out/oneshot.enabled" ]];then
    # Unmodified fs_mgr selects the matching fstab by the boot suffix.
    # Both descriptions are part of the same immutable test product.
    [[ $(grep -c 'mount_all /vendor/etc/fstab.ranchu --' init.ranchu.rc) == 2 ]]
    sed -i 's|mount_all /vendor/etc/fstab.ranchu --|mount_all /vendor/etc/fstab.${ro.boot.fstab_suffix} --|' init.ranchu.rc
    [[ $(grep -c 'subvol=@userdata ' fstab.ranchu) == 1 ]]
    sed 's/subvol=@userdata /subvol=@canopy-trial /' fstab.ranchu >fstab.canopytrial
    sed 's/subvol=@canopy-trial /subvol=@userdata /' fstab.canopytrial |cmp - fstab.ranchu
    cat >>debugfs.txt <<'TRIAL'
write fstab.canopytrial /etc/fstab.canopytrial
sif /etc/fstab.canopytrial mode 0100644
sif /etc/fstab.canopytrial uid 0
sif /etc/fstab.canopytrial gid 0
ea_set -f label /etc/fstab.canopytrial security.selinux
TRIAL
fi
debugfs -w -f debugfs.txt vendor.img >debugfs.log 2>&1
if [[ -f "$out/oneshot.enabled" ]];then
    debugfs -R 'cat etc/fstab.canopytrial' vendor.img 2>/dev/null |cmp - fstab.canopytrial
    debugfs -R 'ea_list etc/fstab.canopytrial' vendor.img 2>/dev/null |grep 'vendor_configs_file'
fi
debugfs -R 'cat etc/init/hw/init.ranchu.rc' vendor.img 2>/dev/null |cmp - init.ranchu.rc
debugfs -R 'ea_list etc/init/hw/init.ranchu.rc' vendor.img 2>/dev/null |grep 'vendor_configs_file'
debugfs -R 'cat etc/fstab.ranchu' vendor.img 2>/dev/null |cmp - fstab.ranchu
debugfs -R 'ea_list etc/fstab.ranchu' vendor.img 2>/dev/null |grep 'vendor_configs_file'
e2fsck -fn vendor.img >fsck.log 2>&1
# Fresh SHA-256 tree. Optional FEC is omitted on the virtual test disk.
"${avb[@]}" add_hashtree_footer --image vendor.img --partition_name vendor \
    --partition_size "$vendor_size" --hash_algorithm sha256 --do_not_generate_fec
# Keep the first legacy LZ4 frame with the actual Android init. The new
# vendor ramdisk contains the first-stage fstab. Virtio is built in.
head -c 1991378 "$out/arm64-v8a/ramdisk.img" >ramdisk.lz4
cat >ramfs <<'CPIO'
dir /first_stage_ramdisk 0755 0 0
file /first_stage_ramdisk/fstab.ranchu fstab.ranchu 0644 0 0
CPIO
if [[ -f "$out/oneshot.enabled" ]];then
    echo 'file /first_stage_ramdisk/fstab.canopytrial fstab.canopytrial 0644 0 0' >>ramfs
fi
"$obj/usr/gen_init_cpio" ramfs | lz4 -q -l -c >vendor.cpio.lz4
cp "$obj/arch/arm64/boot/Image" "$out/kernel"
"${boot[@]}" --kernel "$out/kernel" --output boot.img
"${boot[@]}" --ramdisk ramdisk.lz4 --output init_boot.img
"${boot[@]}" --vendor_ramdisk vendor.cpio.lz4 --vendor_boot vendor_boot.img
for n in boot init_boot vendor_boot; do
    "${avb[@]}" add_hash_footer --image "$n.img" --partition_name "$n" --dynamic_partition_size --hash_algorithm sha256
done
# New, throwaway signing identity for the test product only.
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:4096 -out virtual-test.pem 2>signature.log
"${avb[@]}" make_vbmeta_image --output vbmeta.img --key virtual-test.pem --algorithm SHA256_RSA4096 \
    --include_descriptors_from_image base.img --include_descriptors_from_image vendor.img \
    --include_descriptors_from_image boot.img --include_descriptors_from_image init_boot.img \
    --include_descriptors_from_image vendor_boot.img
PYTHONPATH="$out/product/bin" python3 "$here/verify-sdk-chain.py"
"${avb[@]}" verify_image --image system.img
"${avb[@]}" verify_image --image vbmeta.img --key virtual-test.pem --expected_chain_partition system:1:system.avbpubkey
digest=$("${avb[@]}" calculate_vbmeta_digest --hash_algorithm sha256 --image vbmeta.img)
len=$(stat -c %s vbmeta.img)
addition=$("${avb[@]}" info_image --image system.img |awk '/^VBMeta size:/ {print $3}')
[[ "$len" -le 1048576 && "$addition" = 1728 && "${#digest}" = 64 ]]
cat ramdisk.lz4 vendor.cpio.lz4 > "$out/ramdisk"
printf 'androidboot.vbmeta.size = "%s"\nandroidboot.vbmeta.hash_alg = "sha256"\nandroidboot.vbmeta.digest = "%s"\n' "$((len+addition))" "$digest" > "$out/verified.cfg"
cp --reflink=auto "$out/system.img" system-virtual.img
if [[ ${CANOPY_FULL_ANDROID:-0} == 1 ]];then
    pack_virtual_super
else
    dd if=vendor.img of=system-virtual.img bs=1M seek="$(((4096+2904064)/2048))" conv=notrunc status=none
fi
dd if=vbmeta.img of=system-virtual.img bs=1M seek=1 conv=notrunc,sync status=none
cmp -n "$vendor_size" -i "0:$(((4096+2904064)*512))" vendor.img system-virtual.img
cmp -n "$len" -i 0:1048576 vbmeta.img system-virtual.img
# Keep the SDK package pristine. Replace only the newly extracted working copy.
mv system-virtual.img "$out/system.img"

# Optional three-kernel interoperability exercise. All choices use the same
# disposable AVB signer and the same system/vendor/ramdisk. Only the kernel
# descriptor, its signed verification data and boot configuration change.
if [[ $# != 2 && $# != 1 ]];then
    [[ $# = 4 && $profile = branch && ${CANOPY_FULL_ANDROID:-0} == 1 ]]
    mv boot.img boot-0.img
    mv vbmeta.img vbmeta-0.img
    i=0
    for alt in "$3" "$4"; do
        i=$((i+1))
        directory="$out/image-$i"
        mkdir -m 700 "$directory"
        [[ "$alt" = /* && -s "$alt/fs/btrfs/fscrypt.o" ]]
        for symbol in BTRFS_EXPERIMENTAL BTRFS_FS FS_ENCRYPTION ASHMEM VIRTIO_BLK BOOT_CONFIG DM_DEFAULT_KEY SECURITY_SELINUX;do
            grep -qx "CONFIG_$symbol=y" "$alt/.config"
        done
        cp "$alt/arch/arm64/boot/Image" "$directory/kernel"
        "${boot[@]}" --kernel "$directory/kernel" --output boot.img
        "${avb[@]}" add_hash_footer --image boot.img --partition_name boot --dynamic_partition_size --hash_algorithm sha256
        "${avb[@]}" make_vbmeta_image --output vbmeta.img --key virtual-test.pem --algorithm SHA256_RSA4096 \
            --include_descriptors_from_image base.img --include_descriptors_from_image vendor.img \
            --include_descriptors_from_image boot.img --include_descriptors_from_image init_boot.img \
            --include_descriptors_from_image vendor_boot.img
        "${avb[@]}" verify_image --image vbmeta.img --key virtual-test.pem --expected_chain_partition system:1:system.avbpubkey
        digest=$("${avb[@]}" calculate_vbmeta_digest --hash_algorithm sha256 --image vbmeta.img)
        len=$(stat -c %s vbmeta.img)
        [[ "$len" -le 1048576 && "${#digest}" = 64 ]]
        printf 'androidboot.vbmeta.size = "%s"\nandroidboot.vbmeta.hash_alg = "sha256"\nandroidboot.vbmeta.digest = "%s"\n' "$((len+addition))" "$digest" > "$directory/verified.cfg"
        cp --reflink=auto "$out/system.img" "$directory/system.img"
        dd if=vbmeta.img of="$directory/system.img" bs=1M seek=1 conv=notrunc,sync status=none
        cmp -n "$len" -i 0:1048576 vbmeta.img "$directory/system.img"
        cmp -n 1048576 "$out/system.img" "$directory/system.img"
        cmp -i 2097152 "$out/system.img" "$directory/system.img"
        mv boot.img "boot-$i.img"
        mv vbmeta.img "vbmeta-$i.img"
    done
fi
