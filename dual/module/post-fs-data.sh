#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Device range selection already happened before Android's first /data mount.
# Never issue commands to an unenrolled phone, or create a new enrollment.
MODDIR=${0%/*}
STATE=/data/adb/canopy-dual
[ -d "$STATE" ] && [ ! -L "$STATE" ] && [ -r /proc/canopy_capacity ] || exit 0
[ -f "$STATE/current.json" ] || [ -f "$STATE/pending.json" ] || exit 0
[ "$(getprop ro.product.model)" = RMX3701 ] || exit 0
umask 077
"$MODDIR/controller" boot >"$STATE/early.log" 2>&1
exit 0
