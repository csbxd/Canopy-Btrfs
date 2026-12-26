#!/bin/bash
# Upstream fscrypt v7 reference, for a fresh isolated QEMU guest only.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
dir=$(realpath -m "${1:?new experiment directory}")
[[ ! -e "$dir" ]] || { echo 'Choose a new build directory' >&2;exit 1; }
mkdir -p "$dir/linux"
cd "$dir"
rev=e85358ef9fba88592cc92fd64e63e372decf6afc
curl -fLSs --retry 4 "https://codeload.github.com/dvacek/linux-btrfs/tar.gz/$rev" -o source.tar.gz
echo '916e36e5452c5e1bfeacc776c9cd05b590220d0afa3a4461106c8b9d962283e9  source.tar.gz' | sha256sum -c -
tar xzf source.tar.gz --strip-components=1 -C linux
patch -d linux -p1 --fuzz=0 < "$repo/experimental/7.1-rc3-buffered-write.patch"
export ARCH=arm64 LLVM=1 LLVM_IAS=1 CROSS_COMPILE=aarch64-linux-gnu-
export KBUILD_BUILD_USER=canopy KBUILD_BUILD_HOST=qemu LOCALVERSION=-upstream-v7
args=(-C linux O="$dir/out" HOSTCC=gcc HOSTCXX=g++ -j"${JOBS:-4}")
make "${args[@]}" KCONFIG_ALLCONFIG="$repo/experimental/arm64-lab.config" allnoconfig
make "${args[@]}" Image
"$repo/experimental/test.sh" "$dir/out" "$dir/result"
