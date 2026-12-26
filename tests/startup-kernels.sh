#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Optional full matrix for the external startup binary. Uses a single
# initramfs, no Android/physical devices. One new disk for each sequence.
set -euo pipefail
umask 077
repo=$(realpath "$(dirname "$0")/..")
out=$(realpath -m "${1:?new directory}")
recover=$(realpath "${2:?canopy-recover}")
startup=$(realpath "${3:?canopy-startup}")
shift 3
[[ $# == 1 || $# == 9 ]] || { echo "One or nine ordered kernel directories required" >&2;exit 1; }
jobs=${JOBS:-1}
[[ "$jobs" =~ ^[1-4]$ ]]
kernel=()
for k in "$@";do kernel+=("$(realpath "$k")");done
test ! -e "$out" && test ! -L "$out" || exit 1
mkdir -m700 "$out"
cd "$repo"
target=aarch64-unknown-linux-musl
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$out/target"}
CARGO_TARGET_DIR=$(realpath -m "$CARGO_TARGET_DIR")
cargo build --locked --example continuity
cargo build --locked --release --features guest,recovery --target "$target" --bin canopy
gen=""
for k in "${kernel[@]}";do
    if [[ -x "$k/usr/gen_init_cpio" ]];then gen="$k/usr/gen_init_cpio";break;fi
done
tests/continuity-initrd.sh "${gen:?missing gen_init_cpio}" "$CARGO_TARGET_DIR/$target/release/canopy" "$out/all.gz" "$recover" "$startup"
test -x "$CARGO_TARGET_DIR/debug/examples/continuity"
sha256sum "$startup" "$recover" "$out/all.gz" |sed 's|  .*/|  |' >"$out/hashes"
function startup_pair() {
    local label=$1
    shift
    local mode d n
    for mode in test failures;do
        d="$out/$label-$mode"
        "$CARGO_TARGET_DIR/debug/examples/continuity" "--offline-$mode" "$d" "$out/all.gz" "$@" >"$d.log" 2>&1 || { tail -10 "$d.log";return 1; }
        n=11
        if [[ $mode = failures ]];then n=6;fi
        jq -e --argjson n "$n" '(.runs|all(.external_controller and .offline_check)) and ([.runs[]|select(.startup_verified)]|length)==$n' "$d/result.json" >/dev/null || return 1
        echo "$label / $mode / $n verified mount choices"
    done
}
if [[ ${#kernel[@]} == 9 ]];then startup_pair rotating "${kernel[@]}";fi
pids=()
function wait_for_set() {
    local failure=0
    for pid in "${pids[@]}";do wait "$pid" || failure=1;done
    pids=()
    return "$failure"
}
for idx in "${!kernel[@]}";do
    startup_pair "kernel-$idx" "${kernel[idx]}" &
    pids+=("$!")
    if [[ ${#pids[@]} == "$jobs" ]];then wait_for_set;fi
done
wait_for_set
