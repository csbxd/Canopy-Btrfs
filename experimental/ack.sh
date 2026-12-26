#!/bin/bash
# Fetch public sources into a NEW tree, integrate a fixed patch stack,
# verify every affected source file and optionally boot a diskless QEMU VM.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
profile=${1:?choose ack17 or next}
dir=$(realpath -m "${2:?supply a new output directory}")
case "$profile" in
 ack17) ack=48a0ac47d03ce38abba8ab9322d634389ab8a71c
        base=5d6919055dec134de3c40167a490f33c74c12581
        head=e85358ef9fba88592cc92fd64e63e372decf6afc;;
 next)  ack=2b61eb911346e930d0453e4b405b52f6c17df1f1
        base=aebb7274476403040d582c61478df8f4a7bf9cd3
        head=aa4702c499b90b6efd7ba6095a9fc54be54634ec;;
 *) echo 'Expected ack17 or next' >&2; exit 2;;
esac
[[ ! -e "$dir" ]] || { echo 'Choose a new directory' >&2;exit 1; }
mkdir -p "$dir/common"
# Optional local inputs are for offline rebuilds of the exact same public trees.
if [[ -n "${ACK_ARCHIVE:-}" ]];then
  archive=$(realpath "$ACK_ARCHIVE")
else
  archive="$dir/ack.tar.gz"
  curl -fLsS --retry 4 "https://android.googlesource.com/kernel/common/+archive/$ack.tar.gz" -o "$archive"
fi
tar xzf "$archive" -C "$dir/common"
if [[ -n "${FSCRYPT_SERIES_REPO:-}" ]];then
  upstream=$(realpath "$FSCRYPT_SERIES_REPO")
else
  upstream="$dir/linux-btrfs"
  git init -q "$upstream"
  git -C "$upstream" remote add origin https://github.com/dvacek/linux-btrfs.git
  git -C "$upstream" config remote.origin.promisor true
  git -C "$upstream" config remote.origin.partialclonefilter blob:none
  git -C "$upstream" fetch --no-tags --filter=blob:none --depth=45 origin "$head"
fi
# Fetch both sides of the changed files in a batch, before running merge-file.
git -C "$upstream" diff --no-ext-diff --no-textconv --binary "$base" "$head" >/dev/null
rustc --edition=2024 "$here/prepare.rs" -o "$dir/prepare"
"$dir/prepare" "$profile" "$dir/common" "$upstream" "$dir/overlay"
patch --batch -F 0 -d "$dir/overlay" -p1 < "$here/$profile.patch"
(cd "$dir/overlay" && sha256sum --quiet -c "$here/$profile.sha256")
cp -R "$dir/overlay/." "$dir/common/"
(cd "$dir/common" && sha256sum --quiet -c "$here/$profile.sha256")
echo "Verified $profile source overlay"
if [[ "${3:-}" == prepare-only ]];then exit 0;fi
CANOPY_EXPERIMENT="$profile" "$here/../kernel/build-ack.sh" "$dir/common" "$dir/out" 4
"$here/test.sh" "$dir/out" "$dir/test"
