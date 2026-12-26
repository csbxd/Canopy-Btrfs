# 同一份 userdata 镜像跨九条 ACK 分支启动

## 范围

这个试验只运行 Linux、Btrfs 和 Rust initramfs。QEMU 把一份新建的 512 MiB 文件当作唯一的 virtio 磁盘，在不同内核上重复启动。使用 4 KiB 页和扇区、16 KiB 节点。没有 Android 框架、设备密钥、用户个人数据或真实分区。仅验证文件系统操作，不能用它来判断 ROM 是否已能迁移。

[九分支实测](../evidence/continuity/nine-ack.json)、[仅用 5.4.302](../evidence/continuity/5.4.json)和[仅用 5.10.276](../evidence/continuity/5.10.json)各跑了完整的 12 轮。每组内部只使用一个磁盘文件。每轮结束后，在没有客体使用该盘时用 `btrfs check --readonly` 检查，36 次均未报告错误。每次中断都发生在同步点后，由主机结束对应的 QEMU 子进程。没有模拟硬件断电、写入重排序或半个扇区丢失。

## 如何判断是否回退

`@userdata` 为启动时选择的根目录。`@trial` 是备用位置。首次启动后，原卷为 256，只读快照为 257，快照的可写克隆为 258。测试程序在 Btrfs 顶层写入带格式号、文件系统标识、三个子卷 UUID 和阶段的记录。记录经临时文件、同步和重命名替换。子卷仅在 /data 未挂载时交换。旧卷、克隆和只读快照都保留到试验结束。

| 轮次 | ACK | 动作 | 轮末活动子卷 |
|---|---|---|---|
| 1 | android11-5.4 | 初始化三个普通目录和 Zstd 样本，创建并标记保留快照，删除请求被拒绝 | 256 |
| 2 | android12-5.10 | 验证版本一，改成 LZO 版本二，创建只读快照的可写克隆 | 256 |
| 3 | android13-5.10 | 写入 pending，在名称交换前中断 | 256 |
| 4 | android13-5.15 | 核对原卷和候选身份，交换之后、发布 armed 之前中断 | 258 |
| 5 | android14-5.15 | 检测到未完成的切换，自动切回，挂载并读回版本二 | 256 |
| 6 | android14-6.1 | 再次选择克隆，写入 armed，只允许一次试用 | 258 |
| 7 | android15-6.6 | 挂载前标为 testing，读到快照中的版本一，写入 Zlib 版本三，未提交即中断 | 258 |
| 8 | android16-6.12 | 检测到试用未完成，切回原卷并读到版本二，备用卷仍保有版本三 | 256 |
| 9 | android17-6.18 | 再次选择版本三的候选卷 | 258 |
| 10 | android17-6.18 | 验证数据，在持久化 accepted 之后中断 | 258 |
| 11 | android11-5.4 | 旧内核读到已提交的版本三，确认原卷仍为版本二 | 258 |
| 12 | android17-6.18 | 新内核再次核对三个版本 | 258 |

每一轮都从快照读取版本一的内容，检查它仍为只读、保留标记仍在，并实际尝试写入确认 EROFS。测试文件由确定性的短行组成，刻意便于压缩。样本上的三个算法各引用 28 KiB 数据，不能据此推断真实用户数据的压缩比。没有挂载 /data 的离线步骤以 null 记录该轮的挂载读回版本。

## 复现

使用 ARM64 Linux 主机、KVM、QEMU、Rust musl 工具链和 btrfs-progs。在[分支对照表](../evidence/ACK.md)所列固定提交上准备内核。5.4 与 6.18 使用以下方式增加 virtio 块设备支持，其余七条复用[分层实验的对照内核](../experimental/android/README.md#旧版-ack-上的-android-16-分层对照)。5.4 使用 LLVM 12，6.18 使用 LLVM 22。6.18 的此项普通构建有四条导出符号版本生成警告，不作为厂商模块兼容性证据。5.4 由 QEMU TCG 的 cortex-a72 启动，其余使用 KVM。

```bash
CANOPY_DATA_DISK=1 kernel/build-ack.sh build/ack11-src build/q11 4
CANOPY_DATA_DISK=1 kernel/build-ack.sh build/ack17-src build/q17 4
cargo build --locked --release --features guest --target aarch64-unknown-linux-musl
tests/continuity-initrd.sh build/q11/usr/gen_init_cpio \
  target/aarch64-unknown-linux-musl/release/canopy build/continuity.gz
cargo run --locked --example continuity -- build/run1 build/continuity.gz \
  build/q11 build/android12-5.10/obj build/android13-5.10/obj \
  build/android13-5.15/obj build/android14-5.15/obj build/android14-6.1/obj \
  build/ack15-control/obj build/ack16-control/obj build/q17
```

只给一个内核目录会在同一内核上重复整套流程。程序拒绝使用已有输出目录，磁盘名和虚拟设备标记固定。输出包含每轮串口记录、检查结果和 result.json。阶段序列是测试用例，尚未实现任意现场故障恢复。身份不符时中止，不应把该实验当成手机恢复工具。此部分代码未编入 APK。
