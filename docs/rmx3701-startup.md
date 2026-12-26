# RMX3701 挂载前恢复实测

本文记录早期 RAM 实验。后续已按机主授权写入验证过的 boot_a，并在手机闪存上完成[无需电脑中转的自动恢复](../power/README.md)。以下设备状态仅对应早期阶段。

**控制器已经在手机上先于 Android 第一阶段 init 运行。** 12 次临时启动都使用独立 Btrfs 测试卷。进入数据挂载阶段的轮次把 `@userdata` 直接挂到测试进程自己的 `/data`。Android 随后使用原来的 F2FS 分区开机。手机没有格式化或刷写，测试后另做了一次不带实验入口的启动，恢复到实验前的临时内核。

本次能验证早期调度、整卷选择、提交边界和丢弃未落盘写入后的读回。**尚未验证 Android 框架在这台手机上以 Btrfs 承载实际系统数据，也未给手机强制断电。** 这里的每个测试盘都是合成数据，跨启动的磁盘现场经过电脑转交。拔掉电脑后，当前 ROM 不会自动从这些现场恢复。

[真机逐次记录](../evidence/device/rmx3701-startup.json) · [九套内核的逐次记录](../evidence/recovery/startup-ack.json) · [恢复状态机](offline-recovery.md) · [此前的 Android 16 虚拟系统整卷试验](recovery.md)

## ROM 中实际发生的顺序

测试机是 `RMX3701_16.0.5.1310(EX01)`，Android 16，内核 `5.10.276-android12-9-o-ds`，4 KiB 页。临时内核内建 Btrfs，已核对过厂商模块和接口，见[设备内核记录](../evidence/device/README.md)。使用设备已有的授权调试环境和一次性的 RAM 启动。在适配内核的基础上保留原始 ramdisk 中全部 15 个条目，独立追加测试 CPIO，通过 Linux [rdinit 参数](https://docs.kernel.org/admin-guide/kernel-parameters.html) 启动静态 ARM64 程序。没有替换原来的 `/init` 或改写厂商 fstab。

第 12 次记录选取自同一个内核启动日志时钟，是各事件相对于启动的时间。

| 时刻 | 事件 |
|---:|---|
| 1.407454 秒 | 内核启动 `/canopy-preboot`，PID 为 1 |
| 1.423844 秒 | 子进程扫描独立的 CANOPY_LAB Btrfs 设备 |
| 1.729155 秒 | 原 Android 第一阶段 init 开始 |
| 2.571921 秒 | Android 第二阶段 init 开始 |
| 5.204680 秒 | 厂商 `init.target.rc` 进入 late-fs |
| 6.312733 秒 | 原映射设备的 F2FS 挂载完成 |
| 6.321113 秒 | Android 开始 post-fs-data |

手机上的 `/vendor/etc/init/hw/init.target.rc` 第 92 行进入 early-fs，第 103 行执行早期挂载，第 130 行进入 late-fs，第 136 行执行 `mount_all /vendor/etc/fstab.qcom --late`。这份 ROM 的晚挂载顺序可对照 [AOSP init 触发器](https://android.googlesource.com/platform/system/core/+/refs/heads/main/init/README.md#trigger-sequence)。测试运行在更早的内核到 init 交接处。控制器子进程另用 CLOCK_BOOTTIME 计量，从开始处理到完成采样、卸载与释放 loop，12 次用时 115 至 217 毫秒。两种时钟的绝对时间不混用。这个耗时包含测试操作，未测净开机开销。

厂商 fstab 给 `userdata` 指定了 F2FS、晚挂载和现有的硬件加密要求。已测的 5.10 Btrfs 无法满足原 ROM 的整套文件系统接口，详见[整卷接管限制](userdata.md)。清空数据不能补齐这些接口。保持原有安全与加密配置，未改分区、引导槽、启动验证或 SELinux 设置。不能把存储测试通过当成可直接改格式的依据。

## 中断时如何保存现场

1. 新建逻辑长度 1,004,885,045,248 字节的稀疏文件，与本机 userdata 的 1,962,666,104 个 512 字节计量扇区等长。实际逻辑块为 4,096 字节，Btrfs 节点为 16,384 字节。只写少量样本，未进行近满盘或全容量写入测试。
2. [临时入口](../native/src/preboot/mod.rs)核对 PID 1 的挂载表，确认系统尚未挂载 `/data`。子进程使用独立挂载命名空间、临时根和私有 loop。管理挂载为 `/mnt/canopy` 的 ID 5，使用 `notreelog` 和正常写屏障。活动子卷按名称挂载到测试根的 `/data`，校验 UUID、版本及压缩数据。只读基线使用 Zstd，原卷用 LZO，改写过的试用卷用 Zlib。
3. 到达指定边界时，写入进程自行停下，父进程只对这个测试进程发送 SIGKILL 并确认退出原因。父进程在卸载前连续读取两次底层非零块，两次必须完全相同。只把此时可读的块交给下一次启动。随后正常卸载产生的写入不带入下一轮。该模型不能模拟 UFS 控制器掉电、扇区撕裂或所有重排序。
4. 固定 8 MiB 的虚拟内存盘 ram15 只传输 JSON 和 Android sparse 数据，真正的手机分区不参与写入。原 Android 启动后，用 ADB 读取本轮内存盘，核对手机端和电脑端摘要，用 `btrfs check --readonly --check-data-csum` 检查还原出的新普通文件。在下一次 RAM 启动时原样送回。每次先用相同内核和相同附加 CPIO 在 QEMU 演练。
5. 各轮的输入和输出有独立摘要。第 1 至 11 次连续使用同一份卷。第 12 次改用下面单独生成的闪存样本。数据转交、强制终止、双读、启动时序和分支选择均可在[测试断言](../tests/startup.rs)中核对。

启动程序只为临时试验而设。实验失败或超过六秒，监护进程仍会交还原始 `/init`，因为原 ROM 使用的分区与测试卷完全独立。真正接管系统数据的产品必须在选卷失败时停止挂载与后续启动，不能沿用测试程序的失败处理方式。

## 真机逐次结果

| 次数 | 注入位置或请求 | 在下一次启动观察到的结果 |
|---:|---|---|
| 1 | 创建版本 1 的只读快照，活动根写入版本 2，准备一次试用 | 原卷 256、快照 257、初次克隆 258 |
| 2 → 3 | 试用卷已挂载，版本 3 已写入，尚未确认 | 从 testing 返回原卷版本 2，保留版本 3 |
| 4 → 5 → 6 | 交换已同步后中断，重新启动后又在回退交换前中断 | 依次读到 switching、reverting，最终挂回 256，保留 259 |
| 7 → 8 | 接受记录临时文件已同步，尚未发布 | 仍按未确认处理，回到版本 2，保留版本 3 |
| 9 → 10 | 接受记录已持久化 | 继续使用版本 3，原版 2 在备用名称下 |
| 11 | 明确请求返回 | 切回版本 2，保留已接受的版本 3 |
| 12 | 日常写入中断，无试用记录 | 保留最新已同步的 256 条记录，未回滚到版本 1 |

前 11 次来自第一版挂载前入口。第 12 次采用包含同次启动重试保护的发布构建，确认新进程第二次请求仍取得同一个选择，挂载后复核通过。**全部 12 次**都进入原 ROM，检查了启动分区摘要、屏幕修复模块 v1.3 的 13 个文件和服务执行结果。另一次回到原始 ramdisk 后，内核在 1.420767 秒直接执行原 `/init`，未留试验挂载点，Canopy 0.4.0 安装包摘要一致，启动请求成功。正常重启后使用设备原本安装的内核，临时内核不会永久保留。

### 闪存写入对照

[Android 端生成器](../native/src/preboot/ufs.rs)使用手机 F2FS 中新建的匿名稀疏文件，通过开启直接 I/O 的 4 KiB loop 承载完整 Btrfs 文件系统，在隔离根内写入。测试时 Android 系统仍挂载 F2FS。本机 `max_part=7`，loop 号和次设备号不同。程序按实际设备号解析 sysfs，核对物理存储之外的虚拟 loop 和直接 I/O 标志。

先写 256 条、每条 4 KiB 的记录，执行文件 fsync、原子改名和目录 fsync。随后用另一个可见的 257 条版本替换，不同步，立即终止写入进程。采样确认工作中的卷可见 257 条，落盘现场只保留已提交的 256 条。测试文件实际分配约 1.8 MiB，现场占 1,032,480 字节，存到单独的普通文件中同步并跨重启校验。电脑把同一份现场送入第 12 次挂载前启动，115 毫秒内核对了全部 1 MiB 记录、原卷身份和只读快照。手机上的临时普通文件已清理。

这个对照说明本轮已同步的数据存在。未同步的改名可能保留，也可能丢失。测试允许完整的 256 或 257 条结果，拒绝混合或缺失的版本。它未证明电池突然断开时存储缓存一定可靠。

## 面向已适配 Btrfs 的 ROM

[启动协调器](../native/src/startup.rs)和[离线控制器](offline-recovery.md)是不同的入口。适配方提供已准备好的独占 Btrfs 顶层、原有的存储策略和失败处置。本项目不接受设备路径，不提供格式化命令。当前 RMX3701 缺少该顶层时，实测独立程序的两种操作均报错退出，没有创建启动记录。

| 顺序 | ROM 的工作 | 启动协调器的动作 |
|---:|---|---|
| 1 | 保证用户数据树未挂载，完成平台既有的前置步骤，将目标 Btrfs 顶层挂到 `/mnt/canopy` | 顶层需为 `rw,subvolid=5,notreelog`，使用正常屏障和预先配置的 `@userdata` 布局 |
| 2 | 同步等待 `canopy-startup prepare` 成功，任何错误都停止 | 在本次启动的 tmpfs `/dev/canopy-startup` 中串行化选择。进程重试时重读并核对当前持久记录，返回原选择 |
| 3 | 通过平台正常挂载流程按 `subvol=@userdata` 挂载目标卷 | 不缓存子卷编号，不改变默认子卷，不走其他文件系统或自动格式化兜底 |
| 4 | 在建立子挂载或放行使用者之前，同步调用 `canopy-startup verify` | 确认顶层和数据挂载唯一、可写，检查挂载根、文件系统标识、活动 UUID 与 ID。失败时保持隔离 |
| 5 | 按产品策略验证系统，用独占离线流程决定是否接受 | 通过 verify 不会自动接受试用。接受或返回仍由 `canopy-recover` 显式处理 |

平台层存在同一次挂载内的重试，可参考 [AOSP fs_mgr](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/fs_mgr/fs_mgr.cpp)。选择结果已发布时允许复用。若本次选择被打断、临时记录不完整、身份变化或已经挂载，则拒绝重复选择。下一次真实启动有新的 tmpfs，用 Btrfs 上的持久记录恢复。平台必须保证这段时间的 /dev 为同一份 tmpfs 且无并行管理进程，不能丢弃临时记录后直接重调。只依靠两个不检查返回值的 init 命令无法保证这一点。

## 构建和复现

普通用户需要 64 位 Linux、Rust 1.89 或以上、ARM64 musl 目标和链接器。启动程序本身不需要 Android SDK。使用新的输出目录。

```bash
tools/build-recovery.sh build/startup startup
tools/build-recovery.sh build/ram preboot-lab
cargo test --locked --features startup --all-targets
cargo run --locked --example startup_report -- build/Canopy-RMX3701.html
```

`canopy-startup` 只提供 prepare 和 verify。`canopy-preboot` 只用于受控的临时实验 ramdisk，要求 PID 1、固定入口名和匹配的特定内核。两个文件都不是 APK 或可刷入镜像。源码不含设备 ramdisk、OEM 模块、屏幕修复文件或手机数据。

复现启动顺序测试需要 [RMX3701 测试内核的输出目录](../kernel/README.md)、QEMU ARM64、lz4、jq、gzip、btrfs-progs。下列脚本不连接手机，不打开宿主机块设备。QEMU 使用单独的核对程序作为后续 init。它检查实验挂载没有传播到原命名空间，然后从内存盘读回测试现场。

```bash
tests/ram-boot.sh build/rmx-kernel build/ram-trials
tests/ram-boot.sh build/rmx-kernel build/ram-dirty cut-dirty reopen
```

`tools/ram-overlay.sh` 仅生成附加 CPIO。已保存的专用 8 MiB RAM 记录可以交给 `cargo run --locked --example ram_image -- report REPORT_FILE NEW_DIR`，该工具仅接受普通输入文件。还原文件为稀疏文件，复制时应保留空洞。不要在不支持稀疏文件的存储上展开。

九个 ACK 输出目录依次对应 Android 11 的 5.4、12 的 5.10、13 的 5.10 与 5.15、14 的 5.15 与 6.1、15 的 6.6、16 的 6.12、17 的 6.18。可用[独立控制器 0.1.0](https://github.com/csbxd/Canopy-Btrfs/releases/tag/recovery-v0.1.0) 配合本版协调器。

```bash
JOBS=3 tests/startup-kernels.sh build/check-matrix build/canopy-recover \
  build/startup/canopy-startup build/q11 build/q12 build/q13-510 build/q13 \
  build/q14-515 build/q14 build/q15 build/q16 build/q17
```

每个内核独立执行 17 次中断与恢复、9 次异常输入和拒绝检查，再轮换内核执行同两组，共 260 次启动。170 次实际进入外部协调器的完整挂载核对，包括新进程重试、拒绝错误顶层、核验正确根和拒绝对活动卷再次选卷。剩余轮次在挂载之前中断或按预期停止。所有轮次均执行只读文件系统检查。使用普通 ACK 4 KiB 测试内核和合成盘，未运行 Android 框架。

## 在宿主机复核临时启动镜像

[开源的离线组装工具](../examples/rmx_ram.rs)随主分支提供，晚于 startup-v0.1.0 的源码归档。使用本地已有且通过设备兼容性验证的实验内核、原始 legacy LZ4 格式的 ramdisk 和受限的附加 CPIO。它只生成一个新文件，不连接手机。工具针对上述测试配置，检查内核与已测摘要是否一致，不适合其他 ROM、内核或者其他手机。它不判断所提供的原始 ramdisk 是否适配设备。

12 轮中每轮先重建额外的 CPIO，再用 AOSP mkbootimg 生成开发镜像，跟当轮实际启动文件逐字节比较。[两次比较全部一致](../evidence/device/rmx3701-assembly.json)。版本头沿用实验输入的 v4、12.0.0 和 2026-11 字段，运行时系统为 Android 16。两者来源不同。原始 ramdisk 解压后的全部字节作为前缀保留，不向引导镜像中写入自定义脚本或任意命令行参数。

使用最新主分支、已发布的 `canopy-preboot`、AOSP 的 mkbootimg、Python 3、GNU coreutils 和 lz4。在本地已有上述实验输入的前提下，以下示例只创建测试文件。

```bash
mkdir -p -m700 build/ram-example
lab/mkimage.sh build/ram-example/seed.raw rmx3701-lab
cargo run --locked --example ram_image -- pack \
  build/ram-example/seed.raw build/ram-example/seed.sparse
SOURCE_DATE_EPOCH=0 tools/ram-overlay.sh "$KERNEL_OUT/usr/gen_init_cpio" \
  "$CANOPY_PREBOOT" seed build/ram-example/seed.sparse build/ram-example/lab.cpio
MKBOOTIMG="$AOSP_MKBOOTIMG" cargo run --locked --example rmx_ram -- \
  "$TESTED_KERNEL_IMAGE" "$ORIGINAL_RAMDISK_LZ4" \
  build/ram-example/lab.cpio build/ram-example/developer.img
```

`KERNEL_OUT` 指测试内核构建目录，`CANOPY_PREBOOT` 指本版临时入口，`AOSP_MKBOOTIMG` 可以是 AOSP 的 mkbootimg.py 文件或已安装的可执行程序。其余两个变量分别指本地已经测试过的内核 Image 和原始压缩 ramdisk，均为普通文件。不要将生成的镜像公开或写入分区。

`gen_init_cpio -t` 不控制普通文件的时间戳。脚本只在临时目录中统一三个副本的时间，默认用 0。复核较早的镜像时需使用对应原始时间戳、同一份卷现场、相同的程序和工具版本。新建 Btrfs 卷会产生另一套标识，不能以相同逻辑容量替代相同输入。
