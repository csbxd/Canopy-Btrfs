#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
[ "$(getprop ro.product.model)" = RMX3701 ] || abort "Unsupported model"
[ "$(getprop ro.build.display.id)" = 'RMX3701_16.0.5.1310(EX01)' ] || abort "Unsupported ROM"
[ "$(uname -r)" = 5.10.276-android12-9-o-ds ] || abort "Unsupported kernel"
grep -qw btrfs /proc/filesystems || abort "Missing native driver"
set_perm "$MODPATH/controller" 0 0 0700
set_perm "$MODPATH/service.sh" 0 0 0700
set_perm "$MODPATH/post-fs-data.sh" 0 0 0700
ui_print "Canopy dual volume. Dormant without an enrolled layout."
