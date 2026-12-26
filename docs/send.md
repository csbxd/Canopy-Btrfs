# 从 Canopy 导出原生 Btrfs 快照

在**应用私有卷**或**内核实验卷**中打开“快照”，点按一份快照，选择“导出 Btrfs 流”。系统卷不提供该功能。Canopy 将 [Btrfs Send](https://btrfs.readthedocs.io/en/latest/btrfs-send.html) 的输出写到你选择的文档中，应用本身不连接网络。

- **完整导出**适合首次迁移。它包含一份只读快照的全部文件。
- **增量导出**需要先选择旧快照。接收端必须已有对应的只读基线，名称相同的另一份快照不能替代它。建议标记保留基线，确认异地备份可用后再考虑清理。
- **兼容 v1**适合较旧的接收端。**压缩流 v2**可直接传输已压缩的区段，需要发送内核和接收工具支持。V2 不保证每种负载都更小。
- 目标文档可能由不同存储供应商提供。大文件请留意空间并保持应用在前台。写入出错或中断时目标文档可能不完整，请勿使用半成品。仅导出当前的一份快照，不包含其他历史、保留标记、卷容量设置或手机引导镜像。

## 在 Linux 上还原

安装 btrfs-progs，准备一个挂载好的 Btrfs 文件系统、其中的新空目录以及你自己产生的完整流。以下路径是示例，操作应在有权管理的目标卷上执行。先用 [receive 的检查模式](https://btrfs.readthedocs.io/en/latest/btrfs-receive.html)查看指令，再接收。只接收来源可信的文件。

```bash
btrfs receive --dump -f Canopy-257-v2.btrfs
btrfs receive -f Canopy-257-v2.btrfs /mnt/backup/canopy/
btrfs receive -f Canopy-258-from-257-v2.btrfs /mnt/backup/canopy/
ls -1 /mnt/backup/canopy/
```

没有增量文件时省略第三行。每个接收结果是单独的 `cp-…` 只读子卷。库内文件以 `f-` 加上原文件名的 UTF-8 字节十六进制表示。保留接收结果原样，如需普通文件可用仓库中的 Rust 工具复制到**不存在**的新目录。将下方第一个参数替换成上一步列出的具体子卷路径。

```bash
cargo run --locked --example unpack -- /mnt/backup/canopy/cp-... ./restored-files
```

读取接收的文件需要相应的本地权限。文件副本恢复内容和原文件名，不继承子卷、共享区段或元数据。读取失败时保留已完成的副本供检查，再次执行要换一个新目标。APK 内没有接收任意流、导入裸镜像或替换系统分区的入口。

## 端到端记录

[RMX3701 测试包](../evidence/device/rmx3701-app-v4.json)创建了一份 4 MiB 重复文本的快照，再用 reflink 复制文件并创建第二份快照。通过测试包自己的文档提供方写入四份流，随后在[两份空白 QEMU 磁盘](../evidence/device/send-v4.json)上分别用 btrfs-progs v7.3 实际接收。先完整接收，再接收该协议的增量。四份接收结果都保持只读，基线仍为一个文件，增量后为两个。Rust 工具恢复了两个中文名，逐字节比较共 8 MiB 通过。关机后两个目标文件系统的只读检查均通过。

| 传输格式 | 首次完整导出 | 新增一份 reflink 的增量 |
|---|---:|---:|
| v1 | 4,201,135 字节 | 5,534 字节 |
| v2 | 135,439 字节 | 5,566 字节 |

该样本重复率高，增量只增加了一个共享区段的副本。媒体、数据库和大量改写的文件会有不同结果。实际手机文档选择器的交互未自动操作。测试时直接通过 `content://` 调用了相同的写入方法。

在 ARM64 Linux/KVM 主机上，使用[九分支测试](continuity.md)中的 6.18 普通测试内核、主机 LKL 可执行文件、Rust musl 客体和本地安装的 btrfs-progs 复验。测试脚本只创建新文件，不要求为主机挂载测试卷。

```bash
cargo build --locked --release --features guest --target aarch64-unknown-linux-musl
tests/streams.sh build/vault target/aarch64-unknown-linux-musl/release/canopy \
  build/q17 build/send-roundtrip
```

最后可选的第五个参数是本项目测试包生成的四个固定流所在的目录。省略该参数时，脚本自己创建相同内容的合成快照，另行验证错误 UUID 和反向增量请求被拒绝。

### 旧内核接收

随后在[与离线切换试验相同的九份内核](../evidence/continuity/receive.json)上，用同一套 ARM64 KVM 主机、同一版本的 btrfs-progs 和相同的手机导出文件重跑。每条分支有两块独立空盘，分别接收 v1、v2 的完整和增量流。九条分支均读回两个中文名和对应内容，原始只读快照仍为一个文件。合计 18 次离线检查通过。

该结果验证的是接收链路。不能据此断言每个旧内核都能自行生成 v2 压缩流，也不能从接收后区段占用一致推断它们的写入路径相同。5.4 的普通启动试验使用 TCG，接收试验则和其他八个内核一样使用 KVM。最初在几个 TCG CPU 型号上运行本机编译的接收工具时出现 SIGILL，收发结果未纳入通过记录。用 KVM 宿主 CPU 复跑后完成验证。
