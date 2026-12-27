#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Isolated, test-only UI. No production package entry point or volume operation.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
out=$(realpath -m "${1:?output directory}")
lib=$(realpath "${2:?directory of Android binaries}")
mkdir -p "$out"
scratch=$(mktemp -d "$out/.capacity.XXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
mkdir -p "$scratch/app/java"
cp "$repo"/app/{build.sh,check-package.py} "$scratch/app/"
cp -r "$repo"/app/res "$scratch/app/"
rm "$scratch/app/res/xml/shortcuts.xml"
cp "$repo"/app/java/io/github/csbxd/canopy/{CapacityActivity,Storage}.java "$scratch/app/java/"
cp "$repo"/tests/android/CapacityProbe.java "$scratch/app/java/"
cat >"$scratch/app/AndroidManifest.xml" <<'XML'
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="io.github.csbxd.canopy.splitqa" android:versionCode="1" android:versionName="1">
    <uses-sdk android:minSdkVersion="29" android:targetSdkVersion="36" />
    <application android:label="Canopy Capacity QA" android:theme="@style/CanopyTheme"
        android:allowBackup="false" android:debuggable="true" android:testOnly="true"
        android:extractNativeLibs="true">
        <activity android:name="io.github.csbxd.canopy.CapacityActivity" android:exported="false" />
    </application>
    <instrumentation android:name="io.github.csbxd.canopy.CapacityProbe"
                     android:targetPackage="io.github.csbxd.canopy.splitqa" />
</manifest>
XML
bash "$scratch/app/build.sh" "$out" "$lib"
