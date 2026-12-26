#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Source from virtual-product.sh in its private "parts" directory only.
# AOSP Cuttlefish arm64 userdebug build 17174557. No downloaded code is
# executed. Extract and relink the user-space graphics drivers for QEMU.
function prepare_virtual_graphics() {
    local vendor_dir
    vendor_dir=$(realpath "${CANOPY_CVD_VENDOR:?set the extracted Cuttlefish vendor path}")
    (cd "$vendor_dir" && sha256sum -c "$here/graphics.sha256")
    mkdir gfx
    for name in gralloc vulkan.pastel; do
        unzip -p "$vendor_dir/apex/com.google.cf.$name.apex" apex_payload.img > "gfx/$name.img"
    done
    local hal=android.hardware.graphics.allocator-service
    local gralloc_xml=/etc/vintf/manifest/android.hardware.graphics.gralloc.ranchu.xml
    local configs=/etc/init/$hal.ranchu.rc
    local mapper=mapper.minigbm.so
    local -a libraries=(android.hardware.graphics.allocator-V3-ndk.so
        android.hardware.graphics.common-V7-ndk.so
        libminigbm_gralloc.so libminigbm_gralloc4_utils.so)
    local -a deps=(libc++.so libdmabufheap.so libgralloctypes.so)
    local -a private_deps=(libpastel_cpp.so libcvd_dmabufheap.so libcvd_gralloctypes.so)
    debugfs -R 'dump lib64/hw/vulkan.pastel.so vulkan.pastel.so' gfx/vulkan.pastel.img
    debugfs -R "dump bin/hw/$hal.minigbm $hal.minigbm" gfx/gralloc.img
    for lib in "${libraries[@]}" "${deps[@]}";do
        debugfs -R "dump lib64/$lib $lib" gfx/gralloc.img
    done
    cp "$vendor_dir/lib64/hw/$mapper" .
    # Use a private soname for dependencies newer than the SDK's vendor
    # ABI. No edits to SDK system libraries or the signed system partitions.
    for i in "${!deps[@]}"; do
        mv "${deps[i]}" "${private_deps[i]}"
        patchelf --set-soname "${private_deps[i]}" "${private_deps[i]}"
    done
    for lib in "${libraries[@]}" "${private_deps[@]}" "$mapper" "$hal.minigbm" vulkan.pastel.so; do
        patchelf --print-needed "$lib" >"gfx/$lib.needed"
        for i in "${!deps[@]}";do
            if grep -Fxq "${deps[i]}" "gfx/$lib.needed"; then
                patchelf --replace-needed "${deps[i]}" "${private_deps[i]}" "$lib"
            fi
        done
    done
    e2fsck -pf vendor.img
    local blocks=32768
    # The stock one-group image has no free inodes after graphics setup.
    # The extra group accommodates the second, read-only fstab.
    if [[ -f "$out/oneshot.enabled" ]];then blocks=33792;fi
    # A regular file in the verified, disposable virtual vendor image.
    # The test package is installed by PackageManager on first boot only.
    if [[ "$profile" = f2fs && -f "$out/app.enabled" ]];then
        cp -- "$out/seed/Canopy.apk" Canopy.apk
        blocks=33792
    fi
    resize2fs -f vendor.img "$blocks"
    debugfs -R "ea_get -f alloc.label /bin/hw/$hal.ranchu security.selinux" vendor.img
    debugfs -R 'ea_get -f vendor.label /build.prop security.selinux' vendor.img
    debugfs -R 'ea_get -f hal.label /lib64/hw/mapper.ranchu.so security.selinux' vendor.img
    debugfs -R 'cat build.prop' vendor.img |sed 's/^ro.hardware.gralloc=ranchu/ro.hardware.gralloc=minigbm/' >gfx.prop
    printf '\nro.vendor.hwcomposer.mode=client\nro.vendor.hwcomposer.display_finder_mode=drm\nro.sf.lcd_density=320\n' >>gfx.prop
    debugfs -R "cat $configs" vendor.img |sed 's/allocator-service.ranchu/allocator-service.minigbm/g' >allocator.rc
    debugfs -R "cat $gralloc_xml" vendor.img |sed 's|@5.0/ranchu|@5.0/minigbm|g;s|<version>2</version>|<version>3</version>|g' >mapper.xml
    # The virt board has no goldfish/qemud sensor pipe.
    printf '# No sensor provider on QEMU virt\n' >hals.conf
    : >gfx/verify
    function add_guest_file() {
        local src=$1 path=$2 mode=$3 label_file=$4
        test -s "$src" && test -s "$label_file" || return 1
        if [[ "${5:-}" = replace ]];then echo "rm $path";fi
        printf 'write %s %s\nsif %s mode 010%s\nsif %s uid 0\nsif %s gid 0\nea_set -f %s %s security.selinux\n' \
            "$src" "$path" "$path" "$mode" "$path" "$path" "$label_file" "$path"
        echo "$src $path $label_file" >>gfx/verify
    }
    {
        if [[ "$profile" = f2fs && -f "$out/app.enabled" ]];then
            add_guest_file Canopy.apk /etc/Canopy.apk 0644 label
        fi
        add_guest_file gfx.prop /build.prop 0600 vendor.label replace
        add_guest_file allocator.rc "$configs" 0644 label replace
        add_guest_file mapper.xml "$gralloc_xml" 0644 label replace
        add_guest_file hals.conf /etc/sensors/hals.conf 0644 label replace
        add_guest_file "$hal.minigbm" "/bin/hw/$hal.minigbm" 0755 alloc.label
        for lib in "${libraries[@]}" "${private_deps[@]}"; do
            add_guest_file "$lib" "/lib64/$lib" 0644 hal.label
        done
        for lib in "$mapper" vulkan.pastel.so; do
            add_guest_file "$lib" "/lib64/hw/$lib" 0644 hal.label
        done
    } >gfx/debugfs.txt
    debugfs -w -f gfx/debugfs.txt vendor.img >gfx/debugfs.log 2>&1
    while read -r src path source_label; do
        debugfs -R "cat $path" vendor.img 2>/dev/null |cmp - "$src"
        debugfs -R "ea_get -f gfx/label-$src $path security.selinux" vendor.img
        cmp "gfx/label-$src" "$source_label"
    done <gfx/verify
}

function pack_virtual_super() {
    local part
    local -a parts=()
    for part in system system_dlkm system_ext product vendor;do
        parts+=(-p "$part:readonly:$(stat -c %s "$part.img"):emulator_dynamic_partitions" -i "$part=$part.img")
    done
    lpmake --device-size 1895825408 -m 65536 -s 2 -g emulator_dynamic_partitions:1887436800 \
        "${parts[@]}" -o super-gfx.raw
    test "$(stat -c %s super-gfx.raw)" = 1895825408
    lpdump super-gfx.raw >gfx/layout.txt
    grep -qE '0 \.\. 278527 linear super 2904064$' gfx/layout.txt
    # Check every partition at its actual byte offset before packaging.
    local i
    local -a names=(system system_dlkm system_ext product vendor) sectors=(2048 1839104 1855488 2281472 2904064)
    for i in "${!names[@]}";do
        part=${names[i]}.img
        cmp -n "$(stat -c %s "$part")" -i "0:$((sectors[i]*512))" "$part" super-gfx.raw
    done
    dd if=super-gfx.raw of=system-virtual.img bs=1M seek=2 conv=notrunc status=none
}
