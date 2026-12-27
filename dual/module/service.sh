#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# One retry after Android services are ready, only when the pre-zygote
# attestation was missing. boot() rejects stale identities and duplicate mkfs.
MODDIR=${0%/*}
STATE=/data/adb/canopy-dual
[ -d "$STATE" ] && [ ! -L "$STATE" ] && [ -r /proc/canopy_capacity ] || exit 0
[ -f "$STATE/current.json" ] || [ -f "$STATE/pending.json" ] || exit 0
[ "$(getprop ro.product.model)" = RMX3701 ] || exit 0
umask 077
n=0
while [ "$n" -lt 120 ] && [ "$(getprop sys.boot_completed)" != 1 ];do
    sleep 1
    n=$((n+1))
done
[ "$(getprop sys.boot_completed)" = 1 ] || exit 0
id=$(cat /proc/sys/kernel/random/boot_id)
[ -n "$id" ] || exit 0
if [ -f "$STATE/last-boot.json" ] && grep -Fq "$id" "$STATE/last-boot.json" &&
   [ ! -f "$STATE/pending.json" ]; then exit 0;fi
"$MODDIR/controller" boot >"$STATE/retry.log" 2>&1
exit 0
