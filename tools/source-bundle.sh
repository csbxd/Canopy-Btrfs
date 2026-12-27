#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Include corresponding sources for the Android APK, not developer worktrees.
set -euo pipefail
repo=$(realpath "$(dirname "$0")/..")
out=$(realpath -m "${1:?output directory}")
ref=${2:-HEAD}
commit=$(git -C "$repo" rev-parse --verify "$ref^{commit}")
version=$(git -C "$repo" show "$commit:Cargo.toml"|sed -n 's/^version = "\([0-9.]*\)"$/\1/p')
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
mkdir -p "$out"
case "${3:-app}" in
  app) project="Canopy-$version";recipe=app;title="Canopy $version";;
  power) project=Canopy-Power-0.1.0;recipe=power;title="Canopy Power 0.1.0";;
  *) echo 'Expected app or power' >&2;exit 2;;
esac
archive="$out/$project-sources.tar.gz"
test ! -e "$archive"
dir=$(mktemp -d "$out/.bundle-XXXXXXXX")
trap 'rm -rf -- "$dir"' EXIT
git -C "$repo" archive --prefix="$project/" "$commit" |tar xf - -C "$dir"
cd "$dir/$project"
test ! -e .cargo && test ! -e dependencies || exit 1
mkdir .cargo dependencies
pin=$(sed -n 's/^pin=//p' lab/fetch-lkl.sh)
hash=$(sed -n 's/^sha=//p' lab/fetch-lkl.sh)
[[ "$pin" =~ ^[a-f0-9]{40}$ && "$hash" =~ ^[a-f0-9]{64}$ ]]
if [[ -n "${LKL_ARCHIVE:-}" ]];then
    cp --reflink=auto "$LKL_ARCHIVE" dependencies/linux-lkl.tar.gz
else
    curl -fsSL --retry 4 --proto '=https' --proto-redir '=https' \
      "https://codeload.github.com/lkl/linux/tar.gz/$pin" -o dependencies/linux-lkl.tar.gz
fi
echo "$hash  dependencies/linux-lkl.tar.gz" |sha256sum -c -
cargo vendor --locked --versioned-dirs dependencies/vendor >"$dir/vendor.toml"
grep -Fxq 'directory = "dependencies/vendor"' "$dir/vendor.toml"
mv "$dir/vendor.toml" .cargo/config.toml
CARGO_NET_OFFLINE=true CARGO_HOME="$dir/check-home" cargo metadata --locked --offline --format-version=1 >/dev/null
cat > SOURCE.md <<EOF
# $title · Android 对应源码

提交 \`$commit\`，目标 arm64-v8a。项目自有代码按 GPL-2.0-only 发布，见 LICENSE。依赖及内核补丁沿用原许可证。

- dependencies/linux-lkl.tar.gz 为 [Linux Kernel Library 的固定源码版本](https://github.com/lkl/linux/tree/$pin)，参见其中的 COPYING 和 LICENSES。构建配置与主机适配在 lab 目录。
- Cargo.lock 及 dependencies/vendor 包含应用的 Rust 依赖版本和源代码，离线配置在 .cargo/config.toml。
- 此包不附带 JDK、Android SDK、NDK、Rust 工具链或私人签名材料。额外的 ACK 与 Android 虚拟机研究项目另需各自的外部输入。

按 app/README.md 准备构建工具和自己的签名材料，在此目录执行以下命令。

\`\`\`bash
echo '$hash  dependencies/linux-lkl.tar.gz' | sha256sum -c -
mkdir -p build/linux-lkl
tar xzf dependencies/linux-lkl.tar.gz --strip-components=1 -C build/linux-lkl
export CARGO_NET_OFFLINE=true
$recipe/all.sh build
\`\`\`

初始 Btrfs 模板含随机标识与时间戳。构建环境、签名和本机路径会影响二进制摘要。不同证书签名的 APK 无法直接覆盖发布版，请在卸载前导出重要文件。
EOF
if [[ "$recipe" == app && -f dual/build.sh ]];then
    cat >>SOURCE.md <<'DOC'

双卷启动模块的源码位于 dual 和 native/src/dual。准备好 Android NDK 的 AArch64 链接器并设置 CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER 后，执行 `dual/build.sh build/dual` 生成模块。双卷设备需要独立适配的内核与登记，见 docs/rmx3701-dual.md。内核改动位于 kernel/dual 和 kernel/ranges。此包不包含 OEM 固件、引导镜像、手机备份、格式化程序或已部署的身份记录。
DOC
fi
if [[ "$recipe" == power ]];then
    cat >>SOURCE.md <<'DOC'

本版编译独立的恢复测试应用与 KernelSU 原生测试模块。输出为 build/app/CanopyPower.apk 和 build/kernel-lab.zip。两者配合使用时各有独立的合成卷，不能替换真实手机分区。实验条件、作用范围和自测见 [power/README.md](power/README.md)。源码包不包含设备引导镜像、厂商模块、屏幕修复文件或控制设备重启的程序。
DOC
fi
epoch=$(git -C "$repo" log -1 --format=%ct "$commit")
cd "$dir"
tar --sort=name --mtime="@$epoch" --owner=0 --group=0 --numeric-owner -cf - "$project" | gzip -n -1 >source.tgz
mv source.tgz "$archive"
sha256sum "$archive"
