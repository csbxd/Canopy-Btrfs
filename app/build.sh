#!/bin/bash
# Package SDK views + two self-contained ARM64 Rust executables with AAPT2/D8.
set -euo pipefail
base=$(cd "$(dirname "$0")" && pwd)
out=$(realpath -m "${1:?build directory}")
lib=$(realpath "${2:?directory containing libcanopy_*.so}")
sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Android/Sdk}}
tools=$sdk/build-tools/${BUILD_TOOLS:-36.0.0}
jar=$sdk/platforms/android-36/android.jar
[[ -f "$jar" && -x "$tools/aapt2" ]] || { echo 'Android SDK 36 required' >&2; exit 1; }
[[ -n "${CANOPY_KEYSTORE:-}" && -f "${CANOPY_PASSWORD_FILE:-}" ]] || { echo 'Supply CANOPY_KEYSTORE and CANOPY_PASSWORD_FILE' >&2; exit 1; }
mkdir -p "$out"
tmp=$(mktemp -d "$out/.pack.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
mkdir -p "$tmp"/{gen,classes,dex/lib/arm64-v8a}
"$tools/aapt2" compile --dir "$base/res" -o "$tmp/res.zip"
"$tools/aapt2" link -o "$tmp/package.apk" -I "$jar" --manifest "$base/AndroidManifest.xml" \
  --java "$tmp/gen" --min-sdk-version 29 --target-sdk-version 36 "$tmp/res.zip"
mapfile -t sources < <(find "$base/java" "$tmp/gen" -name '*.java' -type f)
javac -encoding UTF-8 --release 11 -classpath "$jar" -d "$tmp/classes" "${sources[@]}"
jar cf "$tmp/code.jar" -C "$tmp/classes" .
"$tools/d8" --release --min-api 29 --lib "$jar" --output "$tmp/dex" "$tmp/code.jar"
for name in kernel vault;do
  cp "$lib/libcanopy_$name.so" "$tmp/dex/lib/arm64-v8a/"
done
(cd "$tmp/dex" && zip -q -X -0 "$tmp/package.apk" classes.dex lib/arm64-v8a/*.so)
"$tools/zipalign" -P 16 -f 4 "$tmp/package.apk" "$tmp/aligned.apk"
"$tools/apksigner" sign --ks "$CANOPY_KEYSTORE" --ks-key-alias "${CANOPY_ALIAS:-canopy}" \
   --ks-pass "file:$CANOPY_PASSWORD_FILE" --v4-signing-enabled false --out "$tmp/Canopy.apk" "$tmp/aligned.apk"
"$tools/apksigner" verify --verbose --print-certs "$tmp/Canopy.apk"
"$tools/zipalign" -c -P 16 4 "$tmp/Canopy.apk"
python3 "$base/check-package.py" "$tmp/Canopy.apk"
mv "$tmp/Canopy.apk" "$out/Canopy.apk"
sha256sum "$out/Canopy.apk"
