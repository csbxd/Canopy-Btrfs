#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# The original F2FS is already mounted. Never gate Android boot on the lab.
MODDIR=${0%/*}
BASE=/data/adb/canopy-native-lab
[ -d "$BASE" ] && [ ! -L "$BASE" ] || exit 0
[ -f "$BASE/journal.json" ] && [ ! -L "$BASE/journal.json" ] || exit 0
grep -Fq '"status":"pending"' "$BASE/journal.json" || exit 0
[ "$(getprop ro.product.model)" = RMX3701 ] || exit 0
[ "$(getprop ro.build.display.id)" = 'RMX3701_16.0.5.1310(EX01)' ] || exit 0
umask 077
# A fresh, private namespace dies with the process. No permanent mounts.
timeout -s KILL 6 "$MODDIR/controller" native boot >"$BASE/last-boot.log" 2>&1
exit 0
