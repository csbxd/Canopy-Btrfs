#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
[ "$(getprop ro.product.model)" = RMX3701 ] || abort "Only for the tested RMX3701"
[ "$(getprop ro.build.display.id)" = 'RMX3701_16.0.5.1310(EX01)' ] || abort "Different ROM"
[ "$(uname -r)" = 5.10.276-android12-9-o-ds ] || abort "Different kernel"
grep -wq btrfs /proc/filesystems || abort "Native Btrfs is unavailable"
set_perm "$MODPATH/controller" 0 0 0700
set_perm "$MODPATH/seed.sparse" 0 0 0600
set_perm "$MODPATH/action.sh" 0 0 0755
set_perm "$MODPATH/post-fs-data.sh" 0 0 0755
ui_print "Canopy native recovery lab. Initial state is idle."
