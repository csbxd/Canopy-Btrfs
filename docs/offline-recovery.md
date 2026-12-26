# Canopy 离线恢复控制器

用于已经集成 Btrfs 的测试系统，在挂载 /data 之前试用只读快照的克隆。代码在 [recovery.rs](../native/src/recovery.rs)，只有显式选择 `recovery` 功能才会编入。它不包含任何清空、格式化或修复原分区的操作，不进入管理 App。不能直接部署到使用 F2FS 的原厂 RMX3701 上。

## 中断后的选择顺序

日常异常重启时，优先让 Btrfs 恢复原卷，确认最新已提交的数据。没有明确发起试用请求时，工具不会选取旧快照替换当前卷。对于要求用旧版启动的情况，执行以下流程。

1. 在独占的离线环境里确认顶层 ID 为 5，活动根为 `@userdata`，`.canopy` 是已有的管理目录，并且源快照确实来自当前根。只允许单设备、无嵌套子卷的布局发起试用。工具标记保留该快照，为试用创建一份独立的可写克隆。
2. 记录文件系统、原卷、快照和试用卷的标识及当前阶段。每次更新先写临时文件，同步，重命名，再同步文件系统并读回。交换前先记录 switching，交换本身使用一次 RENAME_EXCHANGE。记录 testing 之后才允许把选中的根交给系统。
3. 试用未确认且再次启动时，先通过文件系统标识、子卷 UUID 和快照父子关系判断交换是否已经落盘。需要切回就交换一次，已切回就只完成状态更新。回退中又中断时仍然按当前身份判断，不能盲目地再次交换。
4. 正常验证完试用卷后，在专门的离线确认阶段明确接受。此后默认保留试用卷，原卷在备用名称下仍然可读。也可以用同一试用 UUID 指定返回原卷。两个分支、失败卷和快照都不会自动清理。

| 磁盘记录 | 下一次 pre-mount 行为 |
|---|---|
| 无试用记录 | 使用当前根 |
| armed | 消耗一次试用机会，启动可写克隆 |
| switching | 若交换已生效则切回，否则保留原卷 |
| testing | 上次未确认，恢复原卷 |
| reverting | 继续未完成的回退，检查当前实际子卷身份 |
| returned | 保持已恢复的原卷 |
| accepted | 保持明确接受的版本 |
| 无法解析、UUID 不符或根目录有歧义 | 报错并停止，交给离线诊断 |

## 接入条件

需要在同一次启动内重试时，使用[新启动协调器的 prepare 和 verify](rmx3701-startup.md)。原有离线工具的 pre-mount 仍要求每次启动只调用一次。

必须由独占的恢复环境或挂载前组件准备好目标。工具只查看固定的 `/mnt/canopy`，不接受任意块设备或镜像路径。只有 status 可用于只读检查。写操作需要顶层以 `subvolid=5,notreelog` 读写挂载、使用正常屏障，并在调用时确保 /data 完全未挂载。测试控制器会检查当前挂载命名空间和管理锁，无法验证所有其他命名空间。因此不能在运行中的 Android 隔离一个视图后用于真实系统卷。

系统集成方应按固定名称 `subvol=@userdata` 挂载，不能缓存子卷编号。控制器不会改 Btrfs 默认子卷。每次系统真正启动前调用一次 pre-mount，返回错误必须停止后续挂载。不能把重试 pre-mount 当作同一次启动内的状态查询，第二次调用会按试用失败回退。需要查看状态时请使用 status。

以下为已有独立测试系统的操作接口。使用 Rust 的 ARM64 musl 目标构建，构建过程不连接手机。

```bash
tools/build-recovery.sh build/recovery
build/recovery/canopy-recover --help
```

| 操作 | 命令 |
|---|---|
| 查询当前根、管理快照和记录 | `canopy-recover status` |
| 准备试用 | `canopy-recover arm ACTIVE_UUID SNAPSHOT_UUID` |
| 挂载前选择 | `canopy-recover pre-mount` |
| 接受本次试用 | `canopy-recover accept TRIAL_UUID` |
| 明确返回原卷 | `canopy-recover return TRIAL_UUID` |

UUID 以程序返回的 32 个小写十六进制字符为准。用 status 中的 active_uuid 和 snapshots 内的 uuid 准备试用，之后使用 decision.trial 确认或取消。接受或返回时不能有任何数据子卷仍挂载。若要接受，必须在完成这次试用、正常停写并卸载后、再次执行 pre-mount 之前调用 accept。是否允许恢复特定版本、用户资料和系统升级状态是否匹配，由平台决定。未核实这些条件时不应在生产设备选用旧快照。

## 可复现实验

[单个 5.10 内核](../evidence/recovery/offline-510.json)和[九个内核轮换](../evidence/recovery/offline-nine.json)各自使用一份 512 MiB 新盘。每组连续启动 17 次，八次中断，所有轮次都在无挂载状态下执行只读文件系统检查。中断点覆盖交换前、交换后未显式同步、交换后已同步、回退前和回退后、已消耗试用但尚未挂载、试用卷活动中及持久化接受记录以后。最后模拟操作者显式退回原卷。原卷为版本二，初始快照仍为版本一。试用成功提交后可读到版本三。最终有六个备用根，供诊断或人工备份。

沿用[普通测试磁盘的依赖和内核目录顺序](continuity.md)，使用启用恢复功能的测试程序。

```bash
cargo build --release --locked --features guest,recovery --target aarch64-unknown-linux-musl
tests/continuity-initrd.sh build/q11/usr/gen_init_cpio \
  target/aarch64-unknown-linux-musl/release/canopy build/guard.gz build/recovery/canopy-recover
cargo run --locked --example continuity -- --offline-test build/guard-run build/guard.gz \
  build/q11 build/android12-5.10/obj build/android13-5.10/obj \
  build/android13-5.15/obj build/android14-5.15/obj build/android14-6.1/obj \
  build/ack15-control/obj build/ack16-control/obj build/q17
```

试验中断时生成的 `NN-fault.img` 只供独立复测。后续轮次始终使用同一个 userdata.img。没有 Android 框架，也未模拟真实控制器断电。

## RMX3701 的独立复测

[八份实测记录](../evidence/device/rmx3701-recovery.json)分别对应上述跨版本试验的八个中断点。使用临时启动的 5.10.276 内建 Btrfs 驱动，以 Android 目标构建专用测试程序，在私有命名空间挂载独立的 loop 镜像。首个通用 Linux 测试程序在读取 loop 文件时返回 EIO，复核发现文件未变化。改用已有的 Android 4 KiB loop 配置后八份均通过。测试入口只在 Android 的 `recovery-lab` 构建中提供。

对每份副本，在手机上运行两次挂载前判断，核对选择结果，再挂载模拟数据目录检查 system、user、media 三棵普通目录及实际压缩数据。系统还需拒绝在该测试卷仍挂载时切换。七份未提交状态返回原卷，一份已接受状态保留新版。所有备用卷和只读快照均可读。回传后再次执行 `btrfs check --readonly`。没有把镜像挂到手机的 /data，没有重启或格式化手机。测试文件已经清理。

如果文件系统本身无法挂载、设备发生 I/O 错误或元数据已损坏，该工具无法替代介质备份或文件系统修复。遇到这些情形应停止写入，保留原件，在副本上做只读诊断。不要把自动格式化作为挂载失败的处理路径。


## 恢复记录自身中断及拒绝测试

[单内核](../evidence/recovery/negative-510.json)和[九分支](../evidence/recovery/negative-nine.json)各增加了 9 次启动。复跑时把上文的 `--offline-test` 换成 `--offline-failures`，同时选择新的输出目录。两种测试都在 initramfs 放入与发布件相同的独立 ARM64 程序。常规命令通过子进程调用，精确中断步骤在客体内对同一份 Rust 代码使用测试钩子。钩子不会暴露在独立发布件的命令行中。

- 第一次生成试用决定前就被打断，下一轮仍能确认原卷身份，未发布的文件没有被当成切换请求。记录已接受之前的中断同样不能触发确认。归档旧决定时保持有效记录在原位，直到新记录原子替换完成。
- 测试模拟了截断的记录、未知阶段、错误的文件系统 ID、非预期的试用 UUID、超长记录以及试用中主记录消失。这些输入都没有被当成成功试用。
- 有重复挂载、存在嵌套子卷或可用空间不大于 24 MiB 时拒绝新试用。只读视图允许查询状态，拒绝切换。这个最小余量不是对后续元数据分配的保证。
- 已修订的版本又对八个中断点生成了新副本，RMX3701 的第二次独立复测结果相同。实机使用专用 Android 测试入口，未将独立 Linux 恢复程序加入手机启动链。

**保留空间**　新试用不删除旧的备用根，未发布的临时克隆也可能继续占用空间。确认已做独立备份，且没有正在试用或需要回退的决定之前，不应删除备用根、初始标识或恢复记录。此工具不提供自动清理。恢复记录所在的 Btrfs 本身若损坏，需要另行离线处理。

## 主超级块不可读时的独立演练

上面的控制器要求文件系统可以挂载。为检查此条件不成立时还能保留哪些内容，另做了[副本救援试验](../evidence/recovery/mirror.json)。这是一次额外的人工损坏测试，并非之前某次中断自然造成的结果。

1. 选取第 14 轮在提交后中断形成的测试盘，保留原件。只在一个新文件副本中清空偏移 64 KiB 处的 4096 字节。确认主超级块不能用于检查，位于 64 MiB 处的第二份超级块可以完成只读检查。
2. 用 [btrfs restore](https://btrfs.readthedocs.io/en/latest/btrfs-restore.html) 指定备用超级块，分别向独立目录提取子卷 256、257、263。每个目录均核对三个版本标记和 851,968 字节样本。实际得到版本二、版本一、版本三。仅看命令退出状态无法证明恢复出了正确内容。
3. 再新建第三个文件，只有它接受 [super-recover](https://btrfs.readthedocs.io/en/latest/btrfs-rescue.html) 写入。对修复文件的两个超级块分别运行 [只读检查](https://btrfs.readthedocs.io/en/latest/btrfs-check.html)，再用 6.18.39 启动修复副本。离线程序确认仍采用已提交的 263，读到版本三，原卷版本二和初始快照版本一都在。最初的测试盘和受损副本摘要均保持不变。

将上文的 `--offline-test` 换成 `--mirror-test` 可在全新目录中运行此测试。程序只处理本次 QEMU 试验自己生成的三份文件，不接受外部磁盘参数。它使用 btrfs-progs 7.3。该项测试代码不编入独立发布程序。多个超级块都损坏、树节点丢失、介质不可靠等情形无法用此次结果推断。不能把自动修复放进手机正常启动路径。
