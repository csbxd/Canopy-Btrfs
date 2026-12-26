#!/bin/bash
set -eu -o pipefail
umask 077
base=$(cd "$(dirname "$0")" && pwd)
out=$(realpath -m "${1:?new output dir}")
sdk=${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}
tools="$sdk/build-tools/${BUILD_TOOLS:-36.0.0}"
jar="$sdk/platforms/android-36/android.jar"
test ! -e "$out" && test ! -L "$out" || exit 1
mkdir -p "$out"
t=$(mktemp -d "$out/.build.XXXXXXXX")
trap 'rm -r -- "$t"' EXIT
mkdir "$t"/{api,driver}
"$tools/aapt2" link -o "$t/base.apk" -I "$jar" --manifest "$base/AndroidManifest.xml" --min-sdk-version 29 --target-sdk-version 36
javac -encoding UTF-8 --release 11 -classpath "$jar" -d "$t/api" "$base/../java/io/github/csbxd/canopy/power/PowerStore.java"
javac -encoding UTF-8 --release 11 -classpath "$jar:$t/api" -d "$t/driver" "$base/Probe.java"
jar cf "$t/code.jar" -C "$t/driver" .
jar cf "$t/api.jar" -C "$t/api" .
"$tools/d8" --release --min-api 29 --lib "$jar" --classpath "$t/api.jar" --output "$t" "$t/code.jar"
(cd "$t";zip -q -X -0 base.apk classes.dex)
"$tools/zipalign" -f 4 "$t/base.apk" "$t/qa.apk"
"$tools/apksigner" sign --ks "$CANOPY_KEYSTORE" --ks-key-alias "${CANOPY_ALIAS:-canopy}" --ks-pass "file:$CANOPY_PASSWORD_FILE" --v4-signing-enabled false --out "$out/TestDriver.apk" "$t/qa.apk"
"$tools/apksigner" verify "$out/TestDriver.apk"
