#!/bin/bash
# Deliberately separate from release packaging. No device operations.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
out=$(realpath -m "${1:?new output directory}")
lib=$(realpath "${2:?directory with both native executables}")
mkdir -p "$out"
scratch=$(mktemp -d "$out/.fixture.XXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
cp -R "$repo/app" "$scratch/app"
sed -i 's/targetPackage="io.github.csbxd.canopy"/targetPackage="io.github.csbxd.canopy.fixture"/' "$scratch/app/res/xml/shortcuts.xml"
cp "$repo/tests/android/Probe.java" "$scratch/app/java/io/github/csbxd/canopy/"
sed -i -e 's/package="io.github.csbxd.canopy"/package="io.github.csbxd.canopy.fixture"/' \
    -e 's/android:name=".MainActivity"/android:name="io.github.csbxd.canopy.MainActivity"/' \
    -e 's/android:label="Canopy"/android:label="Canopy QA" android:debuggable="true"/' \
    -e '/<\/application>/i\    <provider android:name="io.github.csbxd.canopy.Probe$ArchiveTarget" android:authorities="io.github.csbxd.canopy.fixture.archive" android:exported="false" />' \
    -e '/<\/manifest>/i\    <instrumentation android:name="io.github.csbxd.canopy.Probe" android:targetPackage="io.github.csbxd.canopy.fixture" />' "$scratch/app/AndroidManifest.xml"
sed -i -e '/--java /s/--java /--custom-package io.github.csbxd.canopy --java /' "$scratch/app/build.sh"
bash "$scratch/app/build.sh" "$out" "$lib"
