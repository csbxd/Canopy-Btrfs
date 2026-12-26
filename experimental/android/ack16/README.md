# Android 16 · ACK 6.12

此实验把 6.12.122 与 Android 16 SDK 36 用户空间配对。只构建一次性 QEMU 产品，不使用 ADB 或物理磁盘。[上级目录](../README.md)介绍系统镜像、桌面图形组件和验收标准。

## 同分支对照

从仓库根目录执行。此配置以 [android16-6.12 固定提交](https://android.googlesource.com/kernel/common/+/e7bfa0cef142bfc8d0d7da32134301e3d6f80098/) 的 GKI 配置为起点，内建测试驱动和 Btrfs，使用原有 F2FS、文件加密和元数据加密路径，未添加实验性 Btrfs 加密功能。宿主 Btrfs 在虚拟机关机后保存整个内层磁盘的快照。它没有把 Android 系统自身的 /data 挂为 Btrfs。

```bash
experimental/android/ack16/build.sh build/ack16-control control
export CANOPY_CVD_VENDOR="$PWD/build/cvd/vendor"
cargo run --locked --example avd -- --desktop f2fs SDK.zip build/ack16-avd-f2fs build/ack16-control/obj
```

[五次冷启动](../../../evidence/android/ack16-f2fs.json)均观察到 Launcher3、用户 0 解锁、CE 存储可用、vold 策略 0x0a 及正常卸载。复用了同一份元数据盘。硬件封装密钥和真实锁屏凭据没有覆盖。不能把测试用构建刷到真机。

可用 `ACK16_ARCHIVE` 指定该 ACK 的本地 Gitiles 源码归档。模式 `control-source` 仅解压并核对源码。`source.sha256` 校验将要比较的文件及构建配置入口。6.12 没有 6.18 的全局 BTRFS_EXPERIMENTAL 配置项，产品打包按实际文件系统和构建产物判断组件是否齐备。

## 直接挂载与可写克隆

[应用的五次实测启动](../../../evidence/android/ack16-app.json)使用同一份虚拟 userdata、独立的 metadata 盘、软件 KeyMint 和 Canopy 0.3.0。Android 16 在 6.12.122 上直接挂载 Btrfs。每轮都要求观察到 Launcher3、CE、用户 0 解锁、SELinux Enforcing 和正常卸载。初始子卷 256 建立只读快照 257，切换到从该快照产生的可写子卷 258，再切回 256。运行应用前读回的 512 MiB 私有镜像摘要与预期版本逐一匹配。恢复分支读到 Zstd，改为 Zlib 后不影响原卷的 LZO。

此移植的原始来源是[已注明出处的开发系列与 ACK 6.18 适配](../../README.md)。[Rust 工具](merge.rs)把带有文件区段修复的 6.18 变更与 6.12 三方合并。与 6.12 冲突的代码由[适配补丁](adapt.patch)显式处理，包括块层的请求生命周期、bio_vec 校验、extent_map 管理、文件名和符号链接、inode 内的原生 fscrypt 接口。对原始树、中间结果及最终的 62 份文件分别验证摘要。只有全部通过才复制到工作树。

最初的构建缺少实验性 ioctl 入口，策略调用返回 ENOTTY。增加该入口后，6.12 的超级块验证又拒绝了尚未声明支持的格式，测试失败。这两个构建均未使用。最终配置由默认关闭的 BTRFS_EXPERIMENTAL 开关把新接口和对应的 ENCRYPT 磁盘格式支持一起启用，保留其他不兼容标志的检查。它只用于一次性单设备实验，不能用未移植的内核打开这种磁盘。

```bash
experimental/android/ack16/build.sh build/ack16-native native
CANOPY_KVM_FOUR=1 experimental/android/edits.sh build/ack16-native/obj build/ack16-edits
experimental/android/repeat-writes.sh build/ack16-native/obj build/ack16-edits build/ack16-repeat 32
cargo run --locked --example avd -- --app branch SDK.zip build/ack16-avd \
  build/ack16-native/obj Canopy-0.3.0-arm64-v8a.apk \
  build/ack16-edits/target/aarch64-unknown-linux-musl/release/canopy
```

`native-source` 模式可只准备源码。除 `ACK16_ARCHIVE` 外，可用 `ACK_ARCHIVE` 指定 6.18 原始归档，`FSCRYPT_SERIES_REPO` 指定包含固定开发系列的 Git 仓库。源码包还原需要两版公开源码及上游补丁。没有提供可直接刷写的引导镜像。

### 文件系统与接口结果

- [九组编辑与卸载重挂](../../../evidence/android/ack16-edits.json)和[32 轮四核写回](../../../evidence/android/ack16-repeated.json)完成。标准策略的加密 Zstd 数据在重挂后可用。设备优化标志依然返回 EINVAL，未使用硬件封装密钥。
- [导出记录](../../../evidence/android/ack16-symbols.json)中的对照内核有 18,357 个导出。18,300 个非零版本记录保持一致，原有导出没有消失，新增 8 项。另有 57 项 Rust 命名的导出记录变化。对照中属于 ARM64 符号清单并集的 10,345 项没有发生变化或缺失。
- [五个公共结构](../../../evidence/android/ack16-layout.json)的大小及 53 个原有字段的偏移和位宽一致。比较使用稳定 DWARF 版本工具，两个配置的区别是新增的 Btrfs 实验选项。没有完成全部类型、Kleaf ABI、厂商模块、升级、性能或可靠性认证。

```bash
cargo run --locked --example kmi -- build/ack16-control/obj/vmlinux.symvers \
  build/ack16-native/obj/vmlinux.symvers build/ack16-control/common/gki/aarch64/symbols
python3 experimental/layout.py build/ack16-control/obj/fs/crypto/inline_crypt.o \
  build/ack16-native/obj/fs/crypto/inline_crypt.o
```

[第二用户测试](../../../evidence/android/ack16-users.json)把命令中的 `--app` 换成 `--users`，另起一份新的虚拟盘。五轮都在用户 0 保持前台的情况下启动、停止、再次启动用户 10。原卷和快照克隆中的用户 10 都达到 RUNNING_UNLOCKED，并通过四个 DE / CE 目录的策略核对。没有测试前台切换、真实凭据或工作资料。
