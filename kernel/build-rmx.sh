#!/bin/bash
# Build out of tree from the local, already ported 5.10.276 source. No device access.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
base=$(realpath "${1:?supply an existing ported 5.10.276 build tree}")
out=$(realpath -m "${2:?supply a new build output directory}")
common="$base/kernel_platform/common"
[[ "$out" != "$base/out" && ! -e "$out/.config" ]] || { echo "Use a fresh output directory" >&2; exit 2; }
mkdir -p "$out"/tmp
export TMPDIR="$out/tmp"
export ARCH=arm64 LLVM=1 LLVM_IAS=1 CROSS_COMPILE=aarch64-linux-gnu-
export KBUILD_BUILD_USER=${KBUILD_BUILD_USER:-canopy} KBUILD_BUILD_HOST=rmx3701 KBUILD_BUILD_VERSION=2
export PATH="$base/native/usr/lib/llvm-12/bin:$PATH"
export LD_LIBRARY_PATH="$base/native/usr/lib/aarch64-linux-gnu:$base/native/lib/aarch64-linux-gnu"
export KCFLAGS=-D__ANDROID_COMMON_KERNEL__ LOCALVERSION=-android12-9-o-ds
test "$(cat "$base/out/include/config/kernel.release")" = "5.10.276-android12-9-o-ds"
test "$(cat "$base/ack.commit")" = d5c0b800f887a6b039cdd63a165cfc1806b872fa
clang --version
cp "$base/out/.config" "$out/.config"
"$common/scripts/config" --file "$out/.config" --set-str UNUSED_KSYMS_WHITELIST "$base/stock.exports" -e BTRFS_FS -e BTRFS_FS_POSIX_ACL
makeargs=(-C "$common" O="$out" -j"${JOBS:-7}" HOSTCC=gcc HOSTCXX=g++)
make "${makeargs[@]}" olddefconfig
"$common/scripts/diffconfig" "$base/out/.config" "$out/.config" | tee "$out/changes.txt"
grep -qx CONFIG_BTRFS_FS=y "$out/.config"
grep -qx CONFIG_BTRFS_FS_POSIX_ACL=y "$out/.config"
make "${makeargs[@]}" Image
python3 "$here/compare.py" "$base/out/vmlinux.symvers" "$out/vmlinux.symvers"
sha256sum "$out/arch/arm64/boot/Image"
