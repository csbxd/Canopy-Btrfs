# Canopy · Android 上的 Btrfs 实验室

Canopy 是面向 ARM64 Android 10 及以上设备的开源 Btrfs 管理应用，支持快照、逐字节对比、恢复、透明压缩、reflink、Scrub 和快照流导出。普通手机可用无需 Root 的内置 Linux 私有卷。

**0.6.1 · [RMX3701 真机双卷](docs/rmx3701-dual.md)**　已将同一 userdata 的闪存分给约 679.87 GiB 原厂加密 F2FS 和 256 GiB 独立 Btrfs，GPT 保持不变。在正式 App 上完成 256 → 255 → 256 GiB，每次调整都由手机重启一次。真实非正常重启后，机内核验读回全部 256 条同步记录，内核记录了 Btrfs 树日志回放。[五次启动的脱敏记录](evidence/device/rmx3701-dual.json)

> **仅适配已登记的测试机及专用内核。** Android 系统 /data 继续使用 F2FS。部署后直接更换内核、原厂 Recovery、刷机或 OTA 可能覆盖第二个卷。Btrfs 卷没有继承 Android 文件级加密。只安装 APK 或模块不会分卷。

[下载 0.6.1 APK](https://github.com/csbxd/Canopy-Btrfs/releases/download/v0.6.1/Canopy-0.6.1-arm64-v8a.apk) · [完整源码与校验](https://github.com/csbxd/Canopy-Btrfs/releases/tag/v0.6.1) · [交互报告](https://github.com/csbxd/Canopy-Btrfs/releases/download/v0.6.1/Canopy-Dual.html) · [使用与构建](app/README.md) · [机内控制器](dual/README.md) · [旧版容量预览](docs/rmx3701-split.md)

[整卷接管研究](docs/userdata.md) · [GKI 实测报告](https://github.com/csbxd/Canopy-Btrfs/releases/download/v0.4.0/Canopy-GKI.html) · [Android 设备测试](evidence/device/app.md) · [内核实验](kernel/README.md) · [Btrfs Send 完整与增量导出](docs/send.md) · [0.4.0 升级记录](evidence/device/rmx3701-app-v4.json)

### RMX3701 系统 /data 直挂评估

[工作量与决策条件](docs/rmx3701-direct.md) · [实际系统挂载记录](evidence/direct/rmx3701.json) · [23 条 ACK 分支的文件系统接口](evidence/direct/ack-interfaces.json) · [逐文件适配检查](evidence/direct/port-surface.json)

当前手机已具备 Btrfs 驱动。四个系统进程看到的真实 /data 均为 F2FS。保留现有 Android 保护要求时，没有在本次核对的 GKI 源码里找到能直接满足此机型的现成 Btrfs 实现。请勿将下方独立卷成绩当成系统分区已经接管。

### RMX3701 机内自动恢复

[恢复实验 App 与原生模块](https://github.com/csbxd/Canopy-Btrfs/releases/tag/power-v0.1.0) · [使用与复现](power/README.md) · [四次非正常重启的记录](evidence/device/rmx3701-autonomous.json)

**此前的独立卷测试**　已经机主授权将验证过的 Btrfs 内核写入 boot_a。四次非正常重启共触发五次机内自动恢复，均读回全部 256 条已同步记录。原生模块在系统 F2FS 挂好后、Zygote 启动前运行。电脑没有中转卷数据。两份独立测试卷均通过只读 Scrub，屏幕修复服务正常。Android 系统 /data 保持 F2FS，尚未完成真实分区的直接替换，没有切断电池供电。

### 此前的 RMX3701 挂载前临时实测

[启动工具和离线报告](https://github.com/csbxd/Canopy-Btrfs/releases/tag/startup-v0.1.0) · [12 次真机启动和一次恢复原入口](docs/rmx3701-startup.md) · [真机时序与卷身份](evidence/device/rmx3701-startup.json) · [九套 ACK 内核的 260 次启动](evidence/recovery/startup-ack.json)

恢复控制器已通过临时 ramdisk 在原 Android init 之前运行。等容量独立 Btrfs 测试卷验证了试用失败回退、回退过程中再次中断以及确认落盘的边界。闪存对照保住了全部 256 条已同步记录。现场由电脑跨启动转交，**手机真正的 Android /data 仍为 F2FS**，未刷写、清空或强制断电。新工具 `canopy-startup` 供已适配 Btrfs 的 ROM 在挂载前选择、挂载后核验，重复调用不会消耗第二次试用机会。

### 整卷异常中断与恢复

[下载独立恢复工具和报告](https://github.com/csbxd/Canopy-Btrfs/releases/tag/recovery-v0.1.0) · [Android 中断恢复实测](docs/recovery.md) · [挂载前控制器和复现步骤](docs/offline-recovery.md)

- **连续中断 12 次**。Android 16 的同一份虚拟 Btrfs /data 在 6.6、6.12、6.18 内核间轮换。每次在 FLUSH 应答前丢弃全部或部分未刷盘写入。重启后，SQLite 始终读回上次已提交的 256 行，从版本二到版本十三。[完整记录](evidence/recovery/consecutive.json)
- **试用中断自动切回**。三代内核分别在进入桌面之前和之后中断快照克隆。六次都重新从原卷启动，失败克隆仍然保留。单次选择由主机模拟引导器。
- **RMX3701 交叉验证**。手机驱动在独立 loop 镜像上重新检查了八个中断点。七种未提交状态回到原卷，已确认的版本继续使用。系统 /data 保持 F2FS。[手机记录](evidence/device/rmx3701-recovery.json)
- **Canopy Recovery 0.1.0** 面向独占的 ARM64 离线环境。Rust 程序只管理已部署的 Btrfs 布局，不能装进 App 在线切换 /data。另有备用超级块的副本救援实验。测试不涵盖真实设备掉电、存储介质损坏的全部情况或 OTA。

在仓库目录执行 `cargo run --locked --example recovery_report -- Canopy-Recovery.html` 可生成自包含的交互报告，输出文件必须尚未创建。

<p align="center">
  <img src="docs/screens/overview.png" width="31%" alt="卷概览与透明压缩">
  <img src="docs/screens/snapshots.png" width="31%" alt="只读快照与时间">
  <img src="docs/screens/pair.png" width="31%" alt="历史快照对比和交换">
</p>

**手机快照跨内核接收**　在 RMX3701 的独立测试包上导出 v1 和 v2 完整流及增量流，用 [九个内核](evidence/continuity/receive.json) 分别在两份新盘中接收。18 个目标文件系统均通过只读检查。另有 [Rust 文件还原工具](examples/unpack.rs)，可从接收子卷复制出带原有文件名的普通文件。

## 整卷研究的进度与边界

**虚拟整卷进展**　[Android 16 虚拟产品](experimental/android/README.md)已在 [Android 15 ACK 6.6.165](experimental/android/ack15/README.md)、[Android 16 ACK 6.12.122](experimental/android/ack16/README.md) 和 Android 17 ACK 6.18.39 三个定制内核上把 Btrfs 直接挂到 `/data`。[五次完整冷启动](evidence/android/desktop-app-v3.json)使用同一份 userdata，从原生快照的可写克隆启动后切回原卷。每次都进入桌面，用户 0 的凭据加密存储可用，关机时正常卸载。[F2FS 分层对照](evidence/android/desktop-f2fs-v2.json)也通过五轮。测试用户无锁屏密码。后台第二用户完成了解锁和启停，[前台切换](evidence/android/foreground.json)在两种配置上均触发图形服务故障。未验证手机硬件封装密钥、凭据变更或 OTA。

**离线切换和中断回退**　[一份测试盘跨九条 ACK 分支](docs/continuity.md)，覆盖 5.4 到 6.18。12 轮启动含四次受控中断，未提交时切回旧卷，提交后 5.4 和 6.18 均读到新版。另有两组单内核对照。该项使用独立 Linux 测试环境，不含 Android 框架。

**跨内核恢复**　[同一份加密 userdata 的五次启动](evidence/android/roundtrip.json)依次使用 6.6、6.12、6.18、6.6、6.18。在 6.18 从快照建立克隆后，6.6 用它读回了旧的 Zstd 设置。克隆改为 Zlib 后，切回原卷仍是 LZO。每次启动应用前都核对了对应的 512 MiB 镜像摘要。详见[步骤和范围](experimental/android/README.md#同一份-userdata-在三个内核间往返)。

**5.10 至 6.18 的分层方案**　[六代内核的八条 ACK 分支](experimental/android/README.md#旧版-ack-上的-android-16-分层对照)都完成了五轮 Android 16 桌面启动。Android 在虚拟机中挂载加密 F2FS，主机在关机后用 Btrfs 创建整份磁盘文件的快照。与 RMX3701 版本号相同的 [5.10.276 还通过了正式 APK 和应用数据恢复测试](evidence/android/android12-5.10-f2fs-app.json)。真机有额外的硬件封装要求。

**带未提交事务的数据库**　[SQLite 日志实验](evidence/android/sqlite-wal.json)在写连接保持打开、未提交页面已进入日志时，对整个 Btrfs 子卷拍快照。从克隆启动时，完整性检查通过，256 行均为已提交版本。主数据库、日志和相关文件位于同一子卷。

**整卷中断恢复**　新建的 Android Btrfs 实验产品默认采用完整事务提交。用 0.4.0 的卷管理程序在 [6.6、6.12 和 6.18](docs/recovery.md) 上分别验证了写入中断、重启、SQLite 已提交记录、快照启动和返回原卷。该策略会增加部分同步操作的成本。目前只在虚拟产品中使用。

**异常中断限制**　[旧实验内核的日志重放](evidence/android/sqlite-restart-failed.json)曾在虚拟机中断后遗漏一个文件的加密上下文，导致数据库无法打开。[同一内核的完整事务提交对照](evidence/android/sqlite-full-commit.json)通过了重启和快照恢复。正常关机的结果不能证明中断安全。

[真机 0.3.0 回归](evidence/device/rmx3701-app-v3.json)和[四核并发写入测试](evidence/android/repeated-writes.json)分开记录。并发写回曾使第一版实验内核中止事务，加入文件级同步后复测了 32 轮。请使用当前的完整实验补丁。系统卷移植仍处于研究阶段。

## 管理范围

| 入口 | 适用条件 | 范围 |
|---|---|---|
| 应用私有卷 | Android 10+、ARM64，无需 Root | 只管理主动导入的文件。卸载前请导出重要内容 |
| 内核实验卷 | 内核支持 Btrfs 且经用户授权 Root | 用 Android 内核挂载独立镜像，与私有卷分开 |
| 系统 /data | 系统已完成 Btrfs 移植并按要求提供管理挂载点 | 为活动子卷创建和保留只读快照，管理新建文件的目录压缩策略，不开放在线整卷回滚 |

**目前没有可用于生产设备的整卷迁移工具。** 真实 RMX3701 临时启动过内建 Btrfs 的定制 5.10.276，设备原来的加密 F2FS 没有改变。普通 APK 无法补齐 fscrypt、硬件封装密钥、升级检查点及项目配额支持。请勿用本项目格式化手机分区。

## 可以复查的证据

- [分支对照表](evidence/ACK.md) 覆盖 Android 11 到 Android 17 的九条 ACK 分支，另列 android-mainline。每个源码链接固定到提交。
- [内核核对结果](evidence/ack-audit.json) 包含 arm64 配置项、源码摘要和匹配位置。6.1 起出现的文件名辅助代码不能证明 Btrfs 已注册 fscrypt 加密操作。
- [Android 16 用户空间索引](evidence/aosp-index.json) 指向 init、fs_mgr、vold、installd、recovery 和 SELinux 对应的源文件与行号。
- [真机原生实测](evidence/device/README.md) 与 [QEMU 测试](evidence/qemu) 区分 Android 原生挂载、模拟的 /data、独立镜像和实际整机迁移。
- [Android 16 真实用户空间冷启动](experimental/android/README.md) 使用独立的虚拟设备，验证 Btrfs 原生分支、已安装应用数据恢复和 F2FS 整盘对照。
- [实验性原生 fscrypt 验证](experimental/README.md) 仅面向一次性客体，不包含在 APK 或手机测试内核中。
- [实验配置](kernel/btrfs.config) 仅供自建测试内核使用。系统可挂载 Btrfs 并不意味着 Android 可以安全地把它用作 `/data`。

## 实测报告

九条版本化分支和独立的 [android-mainline 7.3.0 对照](evidence/qemu/android-mainline.json)均已完成 4 KiB 页的 ARM64 QEMU 挂载、只读快照、离线选卷回退、F2FS 分层以及合成 dm-default-key 验证。Android 15、16、17 另有 [16 KiB 页和磁盘扇区大小对照](evidence/geometry)。[元数据加密对照](evidence/metadata)只使用一次性测试密钥。设备实际要求的硬件封装和 IV 策略未被实验移植支持。请勿将任何开发内核当作量产 ROM 的替换镜像。

使用 Python 3 和 markdown-it-py 运行 `python3 tools/report.py build/Canopy-GKI.html` 生成离线报告。可切换内核，核对每次启动、快照接收、压缩统计和应用镜像摘要。报告将 Linux 存储测试、0.3.0 的 Android 虚拟桌面和 0.4.0 真机测试分别展示。

## 复跑源码核对

依赖 Python 3、curl 和访问 android.googlesource.com 的网络。下载内容存入本地缓存。工具只读取公开源码，不连接手机。

```sh
python3 tools/ack_audit.py audit-cache/ack audit-results
python3 tools/aosp_audit.py audit-cache/android16 audit-results
diff -u evidence/ACK.md audit-results/ACK.md
```

[refs.json](tools/refs.json) 固定本次研究的源码版本。核对工具检查指定的 gki_defconfig 和 fs/btrfs 目录，不能代表所有厂商内核或所有构建变体。变更版本时请使用新缓存目录。

## 许可与数据

项目原创代码按 [GPL-2.0-only](LICENSE) 发布。第三方源码遵循各自许可证。仓库不收录个人分区镜像、设备序列号、应用数据、签名私钥或手机上的第三方模块。快照与源数据共享介质，重要文件请另外备份。

## 针对一台手机做只读检查

连接已授权的 ADB 设备后，执行 `cargo run --locked --example device -- "$SERIAL"`，将环境变量设为目标设备序列号。工具不会自行挑选手机，不会执行 su 或读取裸分区。可对照 [RMX3701 的实际输出](evidence/device/temporary-kernel.json)检查“驱动存在”和“系统分区已经是 Btrfs”的区别。配置或挂载信息不可读时，结论只能是未知。
