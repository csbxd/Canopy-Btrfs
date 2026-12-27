# RMX3701 对齐与往返演练

测试只给 ARM64 QEMU 的 PID 1 一份新生成的稀疏内存盘。没有接入手机、主机硬盘、网络、厂商密钥或用户文件。使用 4 KiB 扇区、2 MiB 段和与测量一致的 F2FS 主区几何。允许在合成文件系统上使用原生内核缩容 ioctl。工具不会在 Android App 中启动。

在主机上准备 AArch64 musl 工具链、Android 兼容的 make_f2fs、Python、jq、gzip、QEMU 和内核生成的 usr/gen_init_cpio。使用带 loop 和 F2FS 的 5.10.276 内核，所有输出路径需为空。

```bash
cargo build --locked --release --target aarch64-unknown-linux-musl --example dual_lab
tests/dual/ramfs.sh "$GEN_INIT_CPIO" target/aarch64-unknown-linux-musl/release/examples/dual_lab "$PWD/guest.cpio.gz"
tests/dual/qemu.sh "$KERNEL_IMAGE" guest.cpio.gz guest.log
```

默认验证缩容和重挂载。本机为 ARM64 且具备 KVM 时可在运行前设置 CANOPY_KVM=1。要复测扩容与再次缩回，请在制包和运行前同时设置环境变量 CANOPY_F2FS_RUNTIME，指向有权使用的本地 Android 根目录。脚本只复制制包清单中列出的 fsck.f2fs、bootstrap 链接器与运行库。归档仅留在本机。默认增长走厂商提供的 `resize.f2fs -s`，CANOPY_GROW=regular 可比较普通模式。不要将两者直接照搬到真实设备。

[本机工具往返记录](../../evidence/dual/guest-rmx3701-256.json)覆盖为 Btrfs 预留 256 GiB、还回 1 GiB、重新预留 256 GiB。合成 F2FS 未加密。首次请求比实际块数少 271 块。原厂检查命令并未自动扩容。扩容后第一时间只有一份检查点通过头尾校验，必须完成同步、卸载和重新读取才能确认冗余。第二次缩容比第一次多保留 5 块，仍位于映射内。数据检查包含最初的 256 条记录和两次新增内容。此实验不能证明真实卷能抗中途掉电。
