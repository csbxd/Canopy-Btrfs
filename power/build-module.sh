#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Local packaging only. No phone operations, firmware files or reboot command.
set -euo pipefail
umask 077
out=$(realpath -m "${1:?new zip file}")
bin=$(realpath "${2:?Android ufs-lab executable}")
seed=$(realpath "${3:?private empty sparse seed}")
src=$(realpath "$(dirname "$0")/module")
test ! -e "$out" && test ! -L "$out" || exit 1
test -f "$seed" && test "$(stat -c %s "$seed")" -lt 2097152 || exit 1
LC_ALL=C grep -aqF 'canopy-native-1' "$bin"
LC_ALL=C readelf -h "$bin"|grep -F AArch64 >/dev/null
work=$(mktemp -d)
trap 'rm -r -- "$work"' EXIT
cp "$src"/{action.sh,customize.sh,module.prop,post-fs-data.sh,skip_mount} "$work"
cp -r -- "$src/webroot" "$work/"
cd "$work"
cp "$bin" controller
cp "$seed" seed.sparse
chmod 700 controller *.sh
zip -q -X -9 lab.zip module.prop customize.sh action.sh post-fs-data.sh skip_mount controller seed.sparse webroot/index.html webroot/app.js webroot/style.css
set -C
cat lab.zip >"$out"
sha256sum "$out"
