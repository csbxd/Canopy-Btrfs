# Canopy Power · RMX3701 机内自动恢复

**同一台 RMX3701 完成了四次非正常重启。** 最后一次同时运行两条独立的恢复路径，合计五次自动核验。每次都读回 256 条已同步记录，单条 4 KiB。电脑用于登记实验、请求一次重启和读取结果，未代存、中转、重放或重新注入任何一轮的卷数据，未在重启后手动启动恢复程序。

**真实 Android `/data` 仍为 F2FS。** 两份独立 Btrfs 测试卷保存在手机内部闪存的普通文件中。各自的逻辑容量与本机 userdata 相同，为 1,004,885,045,248 字节，实际分配约 2 MiB。没有验证整机切断电源、近满盘或损坏 UFS。清空数据不能补齐原 ROM 所需的接口，实测未清空 userdata 或修改加密策略。

[下载应用和模块](https://github.com/csbxd/Canopy-Btrfs/releases/tag/power-v0.1.0) · [交互报告](https://github.com/csbxd/Canopy-Btrfs/releases/download/power-v0.1.0/Canopy-Power.html) · [真机结果](../evidence/device/rmx3701-autonomous.json) · [结果断言](../tests/autonomous.rs) · [整卷接管限制](../docs/userdata.md) · [此前的挂载前临时实验](../docs/rmx3701-startup.md)

## 手机上的两个入口

### Canopy 恢复实验 APK

独立包名 `io.github.csbxd.canopy.power`，不覆盖 Canopy 管理 App。支持 Android 10 及以上 ARM64 设备。只声明接收开机广播的权限，无需 Root，不联网。使用应用内置的 Linux Kernel Library 读取自己的合成卷，手机内核没有 Btrfs 时也可使用。

1. 打开应用，第一次选择“建立实验卷”。已经有实验记录时可直接查看。空白模板中的样本和快照由手机创建。
2. 选择“测试写入中断”或“测试试用中断”。确认后，只让操作实验卷的子进程异常退出。测试 App 不重启手机。
3. 页面显示已登记后，可自行正常重启，等待系统开机广播再查看结果。正常重启可验证自动选择，不能代替非正常重启实验。
4. 若系统未投递广播，可点“立即手动恢复”。此类记录单独标为手动。强行停止应用或禁止自启动会影响接收。清除应用数据或卸载应用会删除应用自己的实验卷。

[接收器](java/io/github/csbxd/canopy/power/ResumeReceiver.java)监听 LOCKED_BOOT_COMPLETED 和 BOOT_COMPLETED，用启动计数和状态记录避免重复处理。本机两次实际收到前一种广播，回调时系统均已报告用户可用，不能据此宣称应用在用户解锁前完成了恢复。参见 [Android Direct Boot](https://developer.android.com/privacy-and-security/direct-boot)。

### Canopy 原生恢复实验模块

独立模块面向本轮测试的 `RMX3701_16.0.5.1310(EX01)`、5.10.276-android12-9-o-ds、原生 Btrfs 和已有的 KernelSU 环境。安装前检查型号、ROM、内核和驱动。公开 ZIP 不含设备引导镜像、内核、厂商组件或手机私有数据。**勿把模块 ZIP 写入分区。**

在 KernelSU 管理器内打开“Canopy · Btrfs 原生恢复实验”的 WebUI。首次初始化独立测试卷后，选择“准备普通写入”或“准备未确认试用”。确认后有约 15 秒的测试挂载窗口。若没有中断，控制器正常卸载，已登记的选择请求保留到下一次开机。可自行正常重启复核。界面只提供固定本地操作，不接收外部路径。模块操作按钮也能查看状态。

[开机入口](module/post-fs-data.sh)在系统 F2FS 已挂载后、Zygote 之前运行。仅当存在待处理记录时尝试恢复，设六秒超时。它不覆盖系统文件，不改厂商 fstab，不触发重启。原生程序创建独立挂载命名空间和临时根，在该根的 `/data` 直接挂载 Btrfs 的 `@userdata`，核验后卸载并释放 loop。接口依据 [KernelSU 模块启动脚本](https://kernelsu.org/guide/module.html)和[模块界面](https://kernelsu.org/guide/module-webui.html)。

模块专属目录 `/data/adb/canopy-native-lab` 保存合成卷、状态文件、临时挂载目录与最近一次开机回执。它与 App 的私有卷分开。禁用模块可停止启动处理，卸载模块不会自动清空额外保存的实验卷。原机的屏幕修复模块与它相互独立。

## 真机结果

| 重启 | 恢复执行者 | 初始状态 | 机内恢复结果 | 核验用时 |
|---|---|---|---|---:|
| 1 | 广播与 App 内置 Linux | 已切到 258，试用未确认 | 返回 256，保留版本 3 和原生写入标记 | 1,890 ms |
| 2 | 原生内核 | 普通写入 | 保持 256，未触发回退 | 38 ms |
| 3 | 原生内核 | 已切到 258，试用未确认 | 返回 256，保留 258 | 37 ms |
| 4 | 原生内核 | 已切到 259，试用未确认 | 返回 256，保留 259 | 33 ms |
| 4 | 广播与 App 内置 Linux | 上次已回到原卷，普通写入 | 保持 256，未重复回退 | 1,127 ms |

末两行来自同一次重启。时间是各自执行者的工作区间，包含的步骤不同，不能用作两种实现的性能对比或系统开机耗时。

| 同一内核日志内的时间戳 | 系统 F2FS 挂好 | Btrfs 扫描 | Zygote 启动 |
|---|---:|---:|---:|
| 第 2 次 | 6.182 s | 7.372 s | 7.838 s |
| 第 3 次 | 6.588 s | 7.869 s | 8.340 s |
| 第 4 次 | 6.326 s | 7.523 s | 7.970 s |

首轮在临时内核中直接写入应用的测试文件。非正常重启后，原已安装的内核缺少 Btrfs，App 在本机完成回退。此后在机主明确授权下，只将已临时验证的镜像写到 A 槽的 boot 分区。完整回读的 192 MiB 与原测试镜像逐字节一致，原 ramdisk 保留，内核配置匹配，槽位启动成功。没有修改 B 槽、vbmeta 或厂商 fstab。无需电脑再给内核送镜像。

另有三次启动对照，用于核对安装后启动、未初始化时不建卷，以及更新界面后不重复处理已完成请求。每次都核对屏幕修复模块 v1.3 的文件和服务状态。测试驱动与单次重启工具已移除。原生三轮使用相同控制器和开机脚本，最后一轮使用发布版 APK 和带界面的模块。

两个实测文件最初来自同一份空模板，文件系统标识相同，文件节点与原始子卷 UUID 不同。这两个文件从未在同一个内核中同时挂载。判断是否为同一份数据时会同时检查多个标识。新构建脚本为两个入口分别创建空模板。

## 中断模型和数据边界

每次先同步主系统，再在隔离环境持久化 256 条记录、写入标记和目录。随后用未同步的 257 条版本替换文件，确认替换版可读。在原生 Btrfs 测试卷仍挂载时，通过机主授权的一次性本地测试程序直接请求 [Linux 内核重启](https://man7.org/linux/man-pages/man2/reboot.2.html)，没有走 Android 的正常关机卸载流程。内核仍可能执行设备关停回调，不能由此推断物理断电时的缓存行为。最后一轮 App 子进程在重启前已异常退出，原生测试卷在发出重启请求时保持挂载。

控制器依据文件节点、文件系统、原卷、快照和试用卷的身份选卷。只读基线是版本 1，原卷为版本 2，可写克隆为版本 3。恢复时逐字节检查记录和样本。每轮都读到了已同步的 256 条数据，未同步的整次替换没有保留。其他时间点的未同步写入也可能已持久化。

机内写入标记使用与活动子卷绑定的重复样本，只用于识别本轮写入。试用未确认时保留克隆供检查。候选写到一半时，允许返回经过核验的原卷并单独标记有问题的备用卷。若原卷或快照身份不符，不格式化、不猜测性修复。

[独立 Scrub 程序](../examples/power_scrub.rs)只接受两个已完成实验的固定目录。检查使用只读文件、只读 loop 和只读 Btrfs 挂载，禁止日志重放，不请求修复。两份卷的读取、校验、超级块和不可纠正错误均为零。它只检查已分配的数据和元数据。

## 构建与复核

参照 [Android 构建说明](../app/README.md)准备签名环境、Rust、ARM64 交叉工具、SDK 36、NDK、btrfs-progs 和支持大稀疏文件的工作目录。使用发布源码包时先按 SOURCE.md 准备离线依赖。

```bash
power/all.sh build/power
cargo test --locked --test autonomous
cargo run --locked --example power_report -- build/Canopy-Power.html
```

应用位于 `build/power/app/CanopyPower.apk`，模块位于 `build/power/kernel-lab.zip`。构建不连接设备。[单独的测试驱动](qa/)只用于前台操作及本应用视图验证，不能发出开机广播，不随 APK 安装。

在 ARM64 Linux 上可用下面的命令运行八个中断场景。它们只操作新建的测试文件。

```bash
export LKL_SRC="$PWD/build/power/linux-lkl"
export LKL_OUT="$PWD/build/power/lkl"
export CANOPY_LKL_LIB="$PWD/build/power/lib-linux"
lab/host.sh "$LKL_SRC" "$LKL_OUT" "$CANOPY_LKL_LIB"
cargo build --locked --release --features local-recovery
tests/local-recovery.sh target/release/canopy
```

包括普通写入和未确认试用各两次，以及刚登记、已选卷、部分写入和保存回执前的四个额外中断点。真实手机的非正常重启不在自动化脚本内，发布物无强制重启程序。
