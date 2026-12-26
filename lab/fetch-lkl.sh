#!/bin/bash
set -euo pipefail
dest=${1:?supply an empty LKL directory}
pin=0c39b6fbf482c26421a8c5b5fa2a51e5a316110d
sha=bfc1299af32cb4fe171a2c05ab0fd4825a3e6d5c00d1933b699dc65488359c48
mkdir -p "$dest"
test -z "$(ls -A "$dest")"
curl -fLSs --retry 3 "https://codeload.github.com/lkl/linux/tar.gz/$pin" -o "$dest/archive.tar.gz"
(cd "$dest" && echo "$sha  archive.tar.gz" | sha256sum -c -)
tar xzf "$dest/archive.tar.gz" --strip-components=1 -C "$dest"
rm "$dest/archive.tar.gz"
