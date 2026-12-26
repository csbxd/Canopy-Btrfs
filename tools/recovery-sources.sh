#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Package the standalone ARM64 recovery tool and report sources for offline use.
set -euo pipefail
repo=$(realpath "$(dirname "$0")/..")
out=$(realpath -m "${1:?output directory}")
pin=$(git -C "$repo" rev-parse --verify "${2:-HEAD}^{commit}")
name=Canopy-Recovery-0.1.0
dest="$out/$name-sources.tar.gz"
mkdir -p "$out"
[[ ! -e "$dest" && ! -L "$dest" ]]
tmp=$(mktemp -d "$out/.recovery-XXXXXXXX")
trap 'rm -r -- "$tmp"' EXIT
git -C "$repo" archive --prefix="$name/" "$pin" |tar xf - -C "$tmp"
cd "$tmp/$name"
[[ ! -e .cargo && ! -e dependencies ]]
mkdir .cargo dependencies
cargo vendor --versioned-dirs --locked dependencies/vendor > "$tmp/offline.toml"
grep -Fxq 'directory = "dependencies/vendor"' "$tmp/offline.toml"
mv "$tmp/offline.toml" .cargo/config.toml
CARGO_HOME="$tmp/empty" cargo metadata --locked --offline --format-version 1 > /dev/null
cat >SOURCE.md <<'DOC'
# Canopy Recovery 0.1.0 对应源码

源提交 `@@COMMIT@@`，项目许可证为 GPL-2.0-only，见 LICENSE。Cargo 依赖和各自许可证在 dependencies/vendor 下，版本见 Cargo.lock。本包用于离线构建独立的 Rust 恢复控制器与报告。

准备 Rust 1.89 或更新版本、ARM64 musl 标准库、链接器、Linux、Bash、GNU coreutils 和 readelf 后，在源码目录执行以下命令。

```bash
export CARGO_NET_OFFLINE=true
tools/build-recovery.sh build/recovery
cargo run --locked --example recovery_report -- build/Canopy-Recovery.html
cargo test --locked --features recovery --all-targets
```

使用说明见 docs/offline-recovery.md。恢复控制器不需要 Android SDK 或 LKL。其他目录中的 Android App、内核和客体测试另有工具及源码依赖，均未作为预编译依赖打包。构建 Android 应用请使用 v0.4.0 发布页的应用源码包。此控制器不是手机安装包，不能刷入分区。
DOC
sed -i "s/@@COMMIT@@/$pin/" SOURCE.md
grep -Fq "$pin" SOURCE.md
[[ ! -e build && ! -e target ]]
cd "$tmp"
epoch=$(git -C "$repo" log -1 --format=%ct "$pin")
tar --sort=name --mtime="@$epoch" --numeric-owner --owner=0 --group=0 -cf - "$name" |gzip -n >sources.tar.gz
mv sources.tar.gz "$dest"
sha256sum "$dest"
