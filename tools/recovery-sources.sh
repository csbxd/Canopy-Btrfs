#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Package the standalone ARM64 recovery or startup tools for offline use.
set -euo pipefail
repo=$(realpath "$(dirname "$0")/..")
out=$(realpath -m "${1:?output directory}")
pin=$(git -C "$repo" rev-parse --verify "${2:-HEAD}^{commit}")
case "${3:-recovery}" in
    recovery) name=Canopy-Recovery-0.1.0 ;;
    startup) name=Canopy-Startup-0.1.0 ;;
    *) echo 'Expected recovery or startup' >&2;exit 2;;
esac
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
if [[ "$name" == Canopy-Startup-* ]];then
cat >SOURCE.md <<'DOC'
# Canopy Startup 0.1.0 对应源码

源提交 `@@COMMIT@@`。项目采用 GPL-2.0-only，见 LICENSE。Cargo 依赖和各自许可证在 dependencies/vendor 下，版本见 Cargo.lock。使用 Rust 1.89 或更新版本，提前准备 ARM64 musl 标准库、链接器、Linux、Bash、GNU coreutils 和 readelf。

```bash
export CARGO_NET_OFFLINE=true
tools/build-recovery.sh build/startup startup
tools/build-recovery.sh build/ram preboot-lab
cargo run --locked --example startup_report -- build/Canopy-RMX3701.html
cargo test --locked --features startup --all-targets
cargo test --locked --features preboot-lab --all-targets
```

[使用范围、真机记录与 QEMU 复现](docs/rmx3701-startup.md)。canopy-startup 是面向已适配 Btrfs 的 ROM 的挂载协调器，canopy-preboot 是特定测试内核的临时实验程序。两者均不能直接刷写。源码包没有设备引导镜像、专有模块、Android SDK、内核、工具链或 LKL。应用请使用 v0.4.0 的构建包，原独占离线工具请使用 recovery-v0.1.0。
DOC
else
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
fi
sed -i "s/@@COMMIT@@/$pin/" SOURCE.md
grep -Fq "$pin" SOURCE.md
[[ ! -e build && ! -e target ]]
cd "$tmp"
epoch=$(git -C "$repo" log -1 --format=%ct "$pin")
tar --sort=name --mtime="@$epoch" --numeric-owner --owner=0 --group=0 -cf - "$name" |gzip -n >sources.tar.gz
mv sources.tar.gz "$dest"
sha256sum "$dest"
