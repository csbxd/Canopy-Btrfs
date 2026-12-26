#!/bin/bash
# Build and run one of the pinned ACKs. No phone, no privileged commands.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
ref=${1:?choose an ACK branch, for example android17-6.18}
pages=${2:?specify 4 or 16}
dest=$(realpath -m "${3:?new result directory}")
[[ "$ref" =~ ^android([0-9]+-[0-9]+\.[0-9]+|\-mainline)$ ]] || exit 2
commit=$(jq -er --arg r "$ref" '.[$r]' "$repo/tools/refs.json")
case "$pages" in
    4) layer=layer;;
    16) layer=layer16;;
    *) exit 2;;
esac
[[ ! -e "$dest" ]] || { echo 'Choose a new result directory' >&2;exit 1; }
mkdir -p "$dest/common"
if [[ -n "${ACK_ARCHIVE:-}" ]];then
    archive=$(realpath "$ACK_ARCHIVE")
else
    archive="$dest/common.tar.gz"
    curl -fsSL --retry 4 "https://android.googlesource.com/kernel/common/+archive/$commit.tar.gz" -o "$archive"
fi
tar xzf "$archive" -C "$dest/common"
# Check the config and directory digest using the same rule as the source audit.
python3 - "$repo/evidence/ack-audit.json" "$ref" "$dest/common" <<'PY'
import json,sys,hashlib,pathlib
path,ref,tree=sys.argv[1:]
meta=next(x for x in json.load(open(path)) if x["branch"]==ref)
t=pathlib.Path(tree)
b=t/"fs/btrfs"
files=sorted((str(p.relative_to(b)),p) for p in b.rglob("*") if p.is_file() and
              (p.suffix in (".h",".c") or str(p.relative_to(b)) in ("Makefile","Kconfig")))
h=hashlib.sha256()
for f,p in files:
    h.update(f.encode()+b"\0"+p.read_bytes()+b"\0")
if h.hexdigest()!=meta["source_sha256"]:raise SystemExit("Btrfs tree differs from pinned audit")
if hashlib.sha256((t/"arch/arm64/configs/gki_defconfig").read_bytes()).hexdigest()!=meta["config_sha256"]:
    raise SystemExit("gki_defconfig differs from pinned audit")
PY
unset CANOPY_EXPERIMENT
"$repo/kernel/build-ack.sh" "$dest/common" "$dest/out" "$pages"
cargo build --manifest-path "$repo/Cargo.toml" --target-dir "$dest/target" --locked --release \
    --features guest --target aarch64-unknown-linux-musl
gen="$dest/out/usr/gen_init_cpio"
if [[ ! -x "$gen" ]];then gen="$dest/out/scripts/gen_init_cpio";fi
for mode in direct "$layer";do
    "$repo/tests/initrd.sh" "$gen" "$dest/target/aarch64-unknown-linux-musl/release/canopy" \
        "$dest/$mode.cpio.gz" "$mode"
    "$repo/tests/qemu.sh" "$dest/out/arch/arm64/boot/Image" "$dest/$mode.cpio.gz" "$dest/$mode.log" \
        |tee "$dest/$mode.json"
    jq -e --argjson k "$pages" '.page_size==($k*1024)' "$dest/$mode.json"
done
jq -e '.live_command_gate and .offline_switch_and_rollback and .nested_excluded' "$dest/direct.json"
