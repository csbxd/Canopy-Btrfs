# Android 15 · ACK 6.6

将 [6.6.165 固定提交](https://android.googlesource.com/kernel/common/+/c0a5051a72853684b8d1badb447b68bed00a3f92/) 与 [Android 16 SDK 36 虚拟产品](../README.md)配对。分支名描述内核世代，桌面和用户空间仍为 Android 16。仅限隔离的 QEMU 实验，不是手机刷机包。

## F2FS 整盘快照对照

```bash
experimental/android/ack15/build.sh build/ack15-control control
export CANOPY_CVD_VENDOR="$PWD/build/cvd/vendor"
cargo run --locked --example avd -- --desktop f2fs SDK.zip build/avd66-f2fs build/ack15-control/obj
```

[五轮记录](../../../evidence/android/ack15-f2fs.json)验证 Android 挂载 F2FS、用户 0 的 DE 策略为 0x0a、Launcher3 和 CE 就绪、SELinux Enforcing 及正常卸载。宿主 Btrfs 在关机后创建整盘快照并由克隆启动，再次启动原盘仍能读回新版数据。软件 KeyMint 不能代表硬件封装密钥。

可用 `ACK15_ARCHIVE` 指定 Gitiles 源码归档。传入 `control-source` 仅核对并准备源码。6.6 使用 C 版 Ashmem 以及传统 genksyms。虚拟板没有对应的物理互连测试硬件。此配置移除源码中选择可写互连测试客户端的一条宏定义，不关闭普通 debugfs、ICC 或内核的警告检查。未涉及 Btrfs 和 F2FS 生产代码。两个变体的原始 6.6 内核启动警告保留在[基线核对记录](../../../evidence/volume-health.json)中，分别于 4 KiB 页和 16 KiB 页观察到。
