#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build the separate, rootless direct-boot test UI. Never installs or reboots.
set -eu -o pipefail
umask 077
base=$(cd "$(dirname "$0")" && pwd)
repo=$(dirname "$base")
out=$(realpath -m "${1:?new output folder}")
native=$(realpath "${2:?ARM64 local-recovery ELF}")
seed=$(realpath "${3:?sparse seed}")
sdk=${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}
tools=$sdk/build-tools/${BUILD_TOOLS:-36.0.0}
jar=$sdk/platforms/android-36/android.jar
test -n "${CANOPY_KEYSTORE:-}" && test -f "${CANOPY_PASSWORD_FILE:-}" || exit 1
test ! -e "$out" && test ! -L "$out" || exit 1
mkdir -p "$out"
tmp=$(mktemp -d "$out/.build.XXXXXXXX")
trap 'rm -r -- "$tmp"' EXIT
mkdir -p "$tmp"/{gen,classes,dex/lib/arm64-v8a,assets}
cp -- "$seed" "$tmp/assets/seed.sparse"
"$tools/aapt2" compile --dir "$repo/app/res" -o "$tmp/resources.zip"
"$tools/aapt2" link -o "$tmp/package.apk" -I "$jar" --manifest "$base/AndroidManifest.xml" \
  --java "$tmp/gen" --min-sdk-version 29 --target-sdk-version 36 -A "$tmp/assets" "$tmp/resources.zip"
mapfile -t sources < <(find "$base/java" "$tmp/gen" -type f -name '*.java')
javac -encoding UTF-8 --release 11 -classpath "$jar" -d "$tmp/classes" "${sources[@]}"
jar cf "$tmp/code.jar" -C "$tmp/classes" .
"$tools/d8" --release --min-api 29 --lib "$jar" --output "$tmp/dex" "$tmp/code.jar"
cp -- "$native" "$tmp/dex/lib/arm64-v8a/libcanopy_power.so"
(cd "$tmp/dex" && zip -q -X -0 "$tmp/package.apk" classes.dex lib/arm64-v8a/*.so)
"$tools/zipalign" -P 16 -f 4 "$tmp/package.apk" "$tmp/aligned.apk"
"$tools/apksigner" sign --ks "$CANOPY_KEYSTORE" --ks-key-alias "${CANOPY_ALIAS:-canopy}" \
    --ks-pass "file:$CANOPY_PASSWORD_FILE" --v4-signing-enabled false --out "$tmp/power.apk" "$tmp/aligned.apk"
"$tools/apksigner" verify --verbose "$tmp/power.apk"
"$tools/zipalign" -c -P 16 4 "$tmp/power.apk"
python3 "$repo/app/check-package.py" "$tmp/power.apk" power
mv "$tmp/power.apk" "$out/CanopyPower.apk"
sha256sum "$out/CanopyPower.apk"
