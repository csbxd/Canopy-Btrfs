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
