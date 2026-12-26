# Android GKI 上的 Btrfs 整卷 userdata

本报告区分四件事。驱动能否挂载、Android 能否带原有加密策略启动、应用可以管理哪一层、升级失败后能否恢复。每项都有单独的验收条件。

## 结论与选择

**当前 RMX3701 应继续用加密 F2FS 承载系统 /data。** 先临时启动内建 Btrfs 的 5.10.276，后按机主授权安装同一份已验证镜像。已用独立卷验证原生快照、克隆、压缩、卸载重挂载及[四次非正常重启后的机内自动恢复](../power/README.md)。系统和用户数据未迁移。手机上的普通应用可以立即使用 Canopy 的免 Root 私有卷。需要比较设备内核行为时，可以主动选择内核实验卷。

原厂系统要把整个 /data 直接放在 Btrfs 子卷上，最大的困难是保持加密和系统生命周期语义。把驱动编入内核只满足挂载条件。清空数据后，系统仍会要求安装密钥、设置目录策略、配置检查点、初始化各用户和执行存储配额逻辑。这些操作无法通过格式化解决。

| 路径 | Btrfs 实际管理的内容 | 快照边界 | 目前的证据 |
|---|---|---|---|
| 应用私有卷 | 仅主动导入文件的独立镜像，位于应用内部存储 | 卷内活动子卷 | Android 应用 UID 下已验证，不要求 Root |
| 内核实验卷 | 内核通过 loop 挂载的独立文件 | 卷内活动子卷 | 真机在 SELinux Enforcing 下验证了原生管理程序 |
| 整卷直挂 | 目标为 userdata 的加密映射上建一个 Btrfs，活动子卷挂到 /data | 该子卷内的普通文件和目录 | QEMU 可挂载。未修改 ACK 的 Btrfs 缺少所需 FBE 接口 |
| 外层 Btrfs，内层 F2FS | 外层管理整个内层块镜像，Android 看到 F2FS | 内层完全卸载后给外层子卷打快照 | [Android 16 虚拟盘](../evidence/android/desktop-f2fs.json)完成五次冷启动至桌面，用户 0 CE 可用，硬件封装未验证 |
| 实验性 Btrfs fscrypt | 直接对 Btrfs 内的不同目录应用标准 v2 策略 | 加密子卷中的文件 | [定制 6.6、6.12 和 6.18 虚拟产品](../experimental/android/README.md)从原卷及其快照克隆启动至桌面。实机优化标志仍不兼容 |

[Android 的文件系统支持说明](https://source.android.com/docs/core/architecture/android-kernel-file-system-support)列出了受支持的文件系统和有关 fscrypt、fs-verity、OTA 的限制。Btrfs 不在该列表。设备上市的 Android 版本、运行的框架版本、厂商 API 和内核分支可以不同。[ACK 分支说明](https://source.android.com/docs/core/architecture/kernel/android-common)与 [GKI 发布表](https://source.android.com/docs/core/architecture/kernel/gki-releases)说明了这种关系。

## RMX3701 实测边界

[原 ROM 挂载前的真机试验](rmx3701-startup.md)已覆盖控制器先于 Android init 运行、整卷选择和中断点读回，隔离测试卷不会替代以下系统分区。

| 项目 | 观察 |
|---|---|
| 机型与系统 | RMX3701，SM7475，Android 16，API 36，首发 API 33，厂商 API 32 |
| 固件和内核 | RMX3701_16.0.5.1310(EX01)，5.10.276-android12-9-o-ds，4 KiB 页 |
| 原始内核 | CONFIG_BTRFS_FS 未开启，F2FS、FS_ENCRYPTION、FS_VERITY、DM_DEFAULT_KEY、DM_BOW、loop 已开启 |
| 活动系统卷 | by-name/userdata 对应的设备经名为 userdata 的 device-mapper 设备挂载。文件系统为 F2FS。动态 dm 编号不能写死 |
| 文件内容与名称 | AES-256-XTS、AES-256-CTS，v2、inlinecrypt_optimized、wrappedkey_v0 |
| 元数据 | keydirectory 指向 /metadata 下的 vold 目录，metadata_encryption 请求 AES-256-XTS 与 wrappedkey_v0 |
| 文件系统相关行为 | 配额、项目 ID、内联加密、fs-verity、F2FS 压缩、checkpoint=fs、resize、check、formattable。当前 F2FS 挂载使用 LZ4 和用户控制的压缩模式 |
| 引导与显示 | 实验只临时启动。原 ramdisk 完整保留，启动分区前后摘要一致。517 个内核模块名称集合相同，屏幕修复功能在启动完成后正常 |

数据来自定向 ADB 只读诊断、运行配置、厂商 fstab、挂载表及独立的功能测试。未导出或读取加密密钥。系统属性与 fastboot 报告的解锁状态曾不一致，临时启动时核对的是 bootloader 的实时返回值。仓库不保存序列号、真实镜像、签名私钥或厂商模块。详见[真机记录](../evidence/device/README.md)与[应用验证](../evidence/device/app.md)。

## 目标挂载布局

下面是待移植 ROM 的设计边界。设备实际采用的加密映射必须由平台按其密钥生命周期建立。普通应用不负责打开裸分区。

```text
userdata 的块设备
  └─ Android 管理的元数据加密映射及必要的升级检查点
      └─ Btrfs 顶层，ID 5        /mnt/canopy   仅管理域可访问
          ├─ @userdata           /data         活动可写子卷
          │   ├─ system、app、misc 等普通目录
          │   ├─ user_de、system_de、misc_de 等 DE 目录
          │   ├─ user、system_ce、misc_ce 等 CE 目录
          │   └─ media           由平台处理用户隔离和共享存储
          └─ .canopy             root 私有，0700
              ├─ cp-…           只读快照
              └─ cp-…           只读快照
```

将快照和活动子卷放在同一文件系统、不同目录下，避免快照出现在应用可见的数据树中。若希望单次快照覆盖整个 /data，就不能顺手把 media 或每个用户目录拆成独立子卷。快照不会递归穿过子卷边界，挂载在目录上的其他文件系统也不会随它保留。客体测试刻意建立一个嵌套子卷并核对其内容没有进入父快照。参见 [Btrfs 子卷语义](https://btrfs.readthedocs.io/en/latest/Subvolumes.html)。

挂载选项中与文件系统全局行为有关的部分由同一 Btrfs 的各个挂载共享。卷级压缩应在首次挂载时决定，不能靠第二次挂载子卷来创造另一个独立的全局策略。Canopy 在目录上设置 `btrfs.compression`，设置后会读回属性。清除显式属性后继承原有默认设置，不保证强制关闭全局压缩。已有的下级目录也未必继承后来才改变的根属性。详见 [Btrfs 压缩说明](https://btrfs.readthedocs.io/en/latest/Compression.html)和[挂载选项](https://btrfs.readthedocs.io/en/latest/ch-mount-options.html)。

## 不依赖 Android 框架的整卷恢复验证

[九条 ACK 分支](../docs/continuity.md)按顺序使用同一份 512 MiB Btrfs 测试盘。独立的 Rust initramfs 在挂载 /data 之前核对原卷和候选卷。只读快照始终是版本一，原卷更新到版本二，克隆独立写入版本三。四个中断点覆盖交换前后、尚未确认的试用、已经提交的试用。12 轮离线检查均通过，两次自动回退恢复了版本二。明确提交后，5.4 和 6.18 都读到版本三。这是一个可复现的离线状态机，不包含 Android 服务和物理介质断电。

另外，[0.4.0 的原生发送功能](../docs/send.md)可以把独立卷的快照转移到 Linux。使用同样的九个接收内核和 btrfs-progs 7.3，v1、v2 两组完整和增量流的内容与原中文文件名均验证通过。实验只读回主动放入测试卷的合成数据。

## 内核范围与可复现证据

[固定提交核对表](../evidence/ACK.md)包含九条版本化分支与一个独立的 android-mainline 对照。构建与运行应对照[实验说明](../kernel/README.md)和[每次客体输出](../evidence/qemu)。本项目从 gki_defconfig 生成带内建 Btrfs 的测试内核。为了 QEMU 引导和控制构建资源，测试配置与认证 GKI 有差异。RMX3701 的定制构建保留设备工具链、CFI、Full LTO 和符号约束，单列结果。

1. 每个抽样的 arm64 gki_defconfig 都没有显式选择 CONFIG_BTRFS_FS。它是配置证据。不能据此断言所有 OEM 固件均不含驱动。对具体手机还要核对运行配置、已加载文件系统及真实挂载。
2. 这些分支的 fs/btrfs 都含有快照与 Zstd 代码。5.4 具有 SNAP_CREATE_V2 和 GET_SUBVOL_INFO，但缺少本工具用来按 ID 删除的 SNAP_DESTROY_V2。隔离卷允许在受控目录中使用旧的名称接口，系统卷拒绝名称回退。
3. [fs-verity 从 5.15 起在 Btrfs 中受支持](https://docs.kernel.org/filesystems/fsverity.html)。检查 CONFIG_FS_VERITY=y 只能说明内核具备通用能力，不能证明某个文件系统已接入。5.10 实机就是反例。启用 fs-verity 成功只证明这份文件可启用，未证明平台签名链或所有 APK 工作流。
4. 6.1 及以后可以搜到 fscrypt 的文件名处理函数。静态核对单列文件名辅助函数和实际加密操作注册。运行时在新目录查询 FS_IOC_GET_ENCRYPTION_POLICY_EX。支持该接口但尚未设置策略的目录常返回 ENODATA。本次基线 Btrfs 返回 ENOTTY。另见 [Linux fscrypt 的支持范围](https://docs.kernel.org/filesystems/fscrypt.html)。
5. 单独把 Btrfs 编成模块还受 KMI、导出符号、版本校验、签名、依赖及装载时机约束。早期数据挂载更适合内建驱动和恢复环境同步提供支持。设备实验对比了 7,297 个导出符号和 838 个厂商模块。CRC 一致不能替代结构布局、行为兼容性及外设实测。

### 4 KiB 页实测小结

九条版本化分支和一条未移植 fscrypt 的主线对照全部编译并启动。每一行的只读快照、三种压缩、重挂载、可写克隆、离线选择候选根并切回原根都通过。每一行的 Btrfs 查询 fscrypt 策略都返回 ENOTTY，设置项目 ID 和 casefold 标志没有通过。对照用的内层 F2FS 则通过两个临时密钥和离线快照恢复。每个链接都指向该分支的逐项测量值。

| ACK 系列 | 实际测试 | Btrfs fs-verity | 管理程序按 ID 删除 |
|---|---|---|---|
| Android 11 | [5.4.302](../evidence/qemu/android11-5.4.json) | 不支持 | 不支持 |
| Android 12、13 | [12 · 5.10.276](../evidence/qemu/android12-5.10.json)、[13 · 5.10.276](../evidence/qemu/android13-5.10.json) | 不支持 | 通过 |
| Android 13、14 | [13 · 5.15.227](../evidence/qemu/android13-5.15.json)、[14 · 5.15.227](../evidence/qemu/android14-5.15.json) | 通过 | 通过 |
| Android 14 | [6.1.195](../evidence/qemu/android14-6.1.json) | 通过 | 通过 |
| Android 15 | [6.6.165](../evidence/qemu/android15-6.6.json) | 通过 | 通过 |
| Android 16 | [6.12.122](../evidence/qemu/android16-6.12.json) | 通过 | 通过 |
| Android 17 | [6.18.39](../evidence/qemu/android17-6.18.json) | 通过 | 通过 |

另测 [android-mainline 7.3.0](../evidence/qemu/android-mainline.json)，作为独立的开发分支对照。未引入实验补丁时普通文件的 fs-verity、按 ID 删除快照及[分层重挂载](../evidence/metadata/android-mainline-layer.json)均通过，直接在 Btrfs 查询加密策略仍返回 ENOTTY。它不计入九条版本化分支。

在 RMX3701 真机用 4 MiB 变化日志作对照，默认无显式压缩时引用 4 MiB 数据区段，Zstd 为 512 KiB，Zlib 为 640 KiB，LZO 为 1 MiB。对已压缩的 gzip 对照，三种策略均未生成二次压缩区段。[数据与复现说明](../evidence/device/app.md)列出各后端结果。真实媒体、数据库和加密数据的收益需要单独测量。

### 页大小不等于磁盘扇区

RMX3701 使用 4 KiB 内存页。镜像的 Btrfs sectorsize、Btrfs nodesize、设备逻辑块大小以及内层 F2FS 块大小是不同参数。默认实验镜像为 4 KiB 扇区、16 KiB 节点，另用相同的 16 KiB 页内核测试 16 KiB 扇区。

在 [6.6.165](../evidence/geometry/android15-6.6-16k.json)、[6.12.122](../evidence/geometry/android16-6.12-16k.json) 和 [6.18.39](../evidence/geometry/android17-6.18-16k.json) 的 16 KiB 页构建上，两种 Btrfs 扇区都通过了读写、离线选择及回退。6.6 和 6.12 对 4 KiB 扇区的读写仍发出实验性警告。三条分支均另以 16 KiB 的 F2FS 块大小和 4096 B 的 dm-default-key 数据单元完成分层验证。4 MiB 重复文本压成 32 个区段后，使用 4 KiB 扇区时引用 128 KiB，改用 16 KiB 扇区时引用 512 KiB。该差异来自实际分配粒度，不能直接推算普通文件的收益。

[反向挂载](../evidence/geometry/negative.json)则失败。同一个 16 KiB 扇区模板在 4 KiB 页的 5.10.276 及 6.18.39 客体都返回 EINVAL。不要把兼容性错误当成空盘或损坏。规划格式时应包括回退槽、恢复环境和离线工具在内，逐一核对页大小与特性。不能仅凭两个设备都支持 Btrfs 就任意互换镜像。

另外，已完成的 [16 KiB 页 Android 桌面记录](../evidence/geometry/desktop-16k.json)中，定制 6.18.39 使用 4 KiB 文件系统扇区和 16 KiB 节点，0.3.0 通过五轮启动和分支恢复。这次使用单独的 47 位虚拟地址测试构建。改用 16 KiB 扇区的完整桌面试验没有取得完整客体响应，未计作通过。基础 Linux 读写和完整 Android 引导的验收范围不同，不能据此判断未完成的具体原因。

## 加密兼容性

[Android FBE](https://source.android.com/docs/security/features/encryption/file-based)将设备加密存储 DE、凭据加密存储 CE 和不同用户的可用时点分开。目录策略在创建时应用，挂载旧文件树之后不能通过一个开关完成转换。[元数据加密](https://source.android.com/docs/security/features/encryption/metadata)保护 FBE 未覆盖的内容及布局，并不能单独提供每位用户的独立解锁边界。即使底层 dm-default-key 可以工作，上层仍需完整的 fscrypt 行为。

该机的 `inlinecrypt_optimized` 由 [libfscrypt 的参数解析](https://android.googlesource.com/platform/system/extras/+/5578b78e335df1e6d19ddb5bdb26639d383cfdfb/libfscrypt/fscrypt.cpp#223)映射为 IV_INO_LBLK_64。实验性 Btrfs 采用按区段处理加密的方式，现有实验系列拒绝这个标志。独立目录使用标准 v2 策略成功，不能证明原机策略可用。项目不会把改写用户的策略或关闭 FBE 当作移植步骤。

[硬件封装密钥](https://source.android.com/docs/security/features/encryption/hw-wrapped-keys)依赖 KeyMint、实际存储控制器和内联加密支持。[Linux 内联加密](https://docs.kernel.org/block/inline-encryption.html)的软件路径不能替硬件解封这些密钥。套一层普通 loop 并不会自动把内层的密钥槽操作和数据单元语义透传至底层 UFS。实验只使用客体内新生成的测试密钥，保留真实手机原有加密设置。

### 两个加密实验分别回答了什么

- **Btrfs 内直接加密**。单独引入上游开发系列。测试标准 v2、分次安装两把临时密钥、Zstd、只读快照、可写克隆和完全重挂后的读回。统计加密区段标志，并独立测试设备要求的优化标志。详见[开发补丁与复现](../experimental/README.md)。该实验依赖不稳定磁盘格式，不能写入生产卷。
- **Btrfs 承载 F2FS**。外层保存内层整份块镜像，待 F2FS 彻底卸载后再打快照。内层为两组目录设置独立的 v2 策略。改写活动镜像后再从只读快照建立可写克隆。按顺序重新挂载两份镜像、重新安装测试密钥、核对新旧内容。详见[分层记录](../evidence/layer)。既要考虑双层空间耗尽、丢弃、写放大与断电一致性，也要考虑加密后的内容通常没有明显压缩收益。

用重复文本验证内层 FBE 时，写入两份各 4 MiB 的内容。RMX3701 对应的 QEMU 内核在外层看到约 8.1 MiB 的引用区段，不能把整个 144 MiB 稀疏镜像与此数字相除当作压缩率。稀疏空洞没有数据区段，元数据也可能被压缩。该实验没有做整机吞吐、续航或闪存寿命承诺。

### 加密文件的额外限制

普通文件能启用 fs-verity，并不保证加密文件也可以。另在两个测试目录中的一个创建同策略 reflink 副本与独立的 192 KiB 校验样本，完成卸载重挂后再核对活动版本、快照和克隆。6.18 的两种实验移植可以启用并再次读取一致的 fs-verity 度量值。7.1 参考树与 7.3 对照在加密文件上返回 EOPNOTSUPP。[7.3 的 Btrfs 源码](https://android.googlesource.com/kernel/common/+/2b61eb911346e930d0453e4b405b52f6c17df1f1/fs/btrfs/verity.c#586)明确拒绝该组合。这个限制保持不变。6.18 的一次兼容性验证不代表它具备完整的安全保证。所有实验树的同策略 reflink 均通过逐字节读回。

### 加上元数据加密后再试

另做了有 dm-default-key 的[独立验证](../evidence/metadata/README.md)。在纯内存文件上按内核标准接口创建 AES-XTS 映射，数据单元为 4096 B。在九条版本化分支、主线对照和使用 RMX3701 同一内核镜像的分层客体，以及 Android 17 6.18 与 android-mainline 7.3 的实验直挂客体中，快照后完整卸载，移除并重建外层映射，再确认活动版本和克隆都能读回。三把密钥都是一次性测试材料。没有把真实设备密钥或任何已存用户数据带入虚拟机。

这些内存盘测试没有验证真实 UFS 硬件封装密钥、锁屏凭据释放或升级时的密钥兼容性。下文单独记录 Android 用户空间的冷启动。

### 在 Android 16 用户空间验证跨启动恢复

另用独立的 Android 16 AOSP SDK 虚拟设备，执行真正的 init、fs_mgr、vold 和软件 KeyMint。虚拟设备使用 SDK 原有内核和 ext4，主机用 Btrfs 子卷保存完整的虚拟 userdata 磁盘。元数据盘在子卷外，五次冷启动始终使用同一份。所有测试数据均为新建样本。

[五次冷启动记录](../evidence/android/avd36-ext4.json)依次验证首次写入、修改、重启复核、从只读快照克隆并启动、重新切回活动盘。每次均检查用户 0 初始化、加密相关属性、映射挂载、SELinux 标签、合成文件哈希和正常关机。克隆保留第一版，活动盘继续保留第二版。此周期开机到早期存储就绪为止，没有把它算作完整桌面启动或 CE 解锁。

[失败对照](../evidence/android/avd36-rejected.json)保留 SDK 的 ext4 fstab，只预建 Btrfs @userdata。文件系统探测失败，新的元数据盘也没有可加载的旧密钥，系统因 init_user0_failed 请求进入恢复环境。该次测试盘未改变，不能推断其他厂商配置也会保留数据。

[Android 16 的文件系统标签配置](https://android.googlesource.com/platform/system/sepolicy/+/d4a7f392598cee96d9479a8ac0f84259c19b043a/private/fs_use#8)已将 Btrfs 列为使用扩展属性的文件系统。[vold 在首次加密时的实现](https://android.googlesource.com/platform/system/vold/+/11760521a2e86389c56620ec50e780e8b17e40ca/EncryptInplace.cpp#249)对识别不了的文件系统可以走全设备处理路径。这两点都需要与建卷、密钥、初始化和恢复流程分别验证。参见[虚拟测试产品的边界与复现](../experimental/android/README.md)。

### 整个 Btrfs 子卷直接作为 /data

[桌面实验](../evidence/android/desktop-app-v3.json)把 Android 16 的 SDK 用户空间与定制 ACK 6.18.39 组合。测试产品的 init、vold 和软件 KeyMint 负责原有启动流程。把 Btrfs 根子卷作为 /data 的默认子卷，独立顶层仅供实验管理。实验盘使用标准 v2 策略，不能代替要求硬件封装密钥的 RMX3701。

五次完整冷启动全程使用同一份虚拟 userdata。第一轮安装并打开 0.3.0 APK，写入 4 MiB 样本。停止应用并同步后创建原生只读快照。第二轮将应用内的透明压缩策略从 Zstd 切换到 LZO，第三轮复核并准备可写克隆。第四轮由克隆启动，原有的 Zstd 恢复，随后改为 Zlib。第五轮切回原活动子卷，LZO 仍在。打开应用之前读取的 512 MiB 私有卷摘要分别等于对应的历史版本。这是在全局子卷快照中保留应用数据的证据。该应用没有自行切换运行中的系统根。

- 每次都检查 Launcher3、用户 0 解锁、CE、两层加密属性、挂载参数、合成文件标签与退出时正常卸载。测试用户无锁屏密码。对照组使用[相同内核和内层 F2FS](../evidence/android/desktop-f2fs-v2.json)。
- [原生分支](../evidence/android/users-btrfs.json)和[F2FS 对照](../evidence/android/users-f2fs.json)另经五轮后台用户 10 启停、解锁和用户目录策略复核。两个虚拟产品的[前台切换](../evidence/android/foreground.json)均发生图形服务相关故障，未通过。
- 文件区段和附属元数据的并发更新曾使早期构建中止事务。绑定更新后重测了[九种写入模式](../evidence/android/extent-edits-v2.json)及[32 轮四核并发写回](../evidence/android/repeated-writes.json)。直接 I/O 请求在加密文件上使用缓冲回退。测试使用软件图形组件，虚拟无线电和蓝牙服务也有重启，当前没有做生产级可靠性或性能评估。
- 真机[卷状态与对比测试](../evidence/device/rmx3701-app-v3.json)仅限两个独立卷。另在 [13 个基线构建](../evidence/volume-health.json)上均识别出一个快照外的直接嵌套子卷。6.6 的两种页配置有启动阶段 debugfs 警告，没有通过严格无警告检查。

### 同代 ACK 6.12.122 复核

沿用相同 Android 16 SDK 36 用户空间，更换为该代的 [ACK 6.12.122 适配](../experimental/android/ack16/README.md)。[原生五轮](../evidence/android/ack16-app.json)与[内层 F2FS 五轮](../evidence/android/ack16-f2fs.json)也都启动至桌面并解锁。换到原生可写克隆后，已安装的 0.3.0 恢复旧压缩属性，切回原卷后仍保留更新状态，私有镜像摘要均匹配。相同的虚拟机和合成数据便于比较内核行为，不能替代真实机型验证。

### 6.6.165 的兼容性对照

[Android 15 代 ACK 6.6.165](../experimental/android/ack15/README.md)还采用旧版页面和区段映射接口。在同一份 Android 16 SDK 用户空间上，[Btrfs 原生启动](../evidence/android/ack15-app.json)和 [F2FS 整盘恢复](../evidence/android/ack15-f2fs.json)各完成五次桌面启动。实验中的普通用户、应用私有卷摘要和文件版本检查通过。不过，6.6 的 ARM64 符号列表中有 22 项导出记录改变，不能直接用于设备。两次原始基线中的 debugfs 警告和另行构建的虚拟产品分开记录。

### 和 RMX3701 同版本的 5.10.276 能做到哪一步

在 Android 12 ACK 5.10.276 和 Android 16 SDK 组合里，先验证关机后由主机 Btrfs 创建和恢复整个 F2FS 磁盘文件的[五次冷启动](../evidence/android/android12-5.10-f2fs.json)。再换一份新盘，用同一个核对过摘要的 Image，安装与真机一致的 [Canopy 0.3.0](../evidence/android/android12-5.10-f2fs-app.json)。试用分支恢复了最初的 Zstd 设置和完全相同的应用镜像，原盘保留后来的 LZO。内层始终为 F2FS，用户目录策略为 0x0a。这个通用虚拟产品没有手机的厂商模块和硬件封装密钥。密文仍占用外层空间，应用的透明压缩发生在私有卷内。

### 旧内核能否使用新内核创建的克隆

[三内核往返](../evidence/android/roundtrip.json)把 Android 16 的 system、vendor、userdata 和 metadata 保持在相同的测试产品内。第一次用 6.6 创建只读快照。6.12 写入新设置后，6.18 从旧快照创建可写克隆。重新用 6.6 启动克隆，应用打开前的整个私有卷摘要与第一次相同。改动克隆后，用 6.18 切回原卷，原来的 LZO 和原卷摘要保持不变。五次都进入桌面并解锁无密码用户 0。该结果覆盖三个修改过的 4 KiB 内核之间的特定读写序列。没有运行 OTA 更新引擎，也没有更换凭据、密钥版本或系统槽。

### 实验移植与厂商模块接口

在 Android 17 的 6.18.39 上，首轮移植会改变公共结构和函数。第二轮使用 ACK 提供的预留字段，并把块加密实现所需的头文件依赖收窄到具体源文件。两种工具对公共类型的处理不同，必须分别比较。

- [genksyms 结果](../evidence/experimental/ack17-api-genksyms.json)显示第二轮仍有 7,160 条原有记录变化。两侧还有相同的 4 个零版本值，未算作有效匹配。
- 在同一配置和稳定模式的 [DWARF 对照](../evidence/experimental/dwarf-symbols.json)中，17,341 个原有导出的非零版本、类型和命名空间均一致，新增 8 个导出。[5 种结构的 54 个原有成员](../evidence/experimental/dwarf-layout.json)位置和位宽一致。两种内核都完成了[直挂和分层回归](../evidence/experimental/dwarf-runs.json)。

这些比较没有覆盖量产模块、全部结构、外设和行为兼容性。两套实验移植都不满足 RMX3701 的加密策略。参见[复现步骤、不同版本工具的边界及曾遇到的失败](../experimental/README.md)。

## 真正的 ROM 移植需要改哪些部分

下表锁定 [Android 16 的 AOSP 源码版本](../tools/refs.json)。厂商 ROM 可能另有修改。这里给出代码入口与验收目标，不提供直接覆盖设备 fstab 的指令。

| 阶段 | 现有实现 | 移植工作和失败处理 |
|---|---|---|
| 内核及恢复环境 | [GKI 分支和 KMI](https://source.android.com/docs/core/architecture/kernel/stable-kmi) | 内建驱动、ACL、依赖和兼容磁盘特性。同步验证 recovery 与旧槽内核能否识别相同格式。禁止任意升级磁盘 incompat 特性 |
| 识别与挂载 | [fstab 标志](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/fs_mgr/libfstab/fstab.cpp#201)和 [fs_mgr 挂载流程](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/fs_mgr/fs_mgr.cpp#1582) | 显式识别 Btrfs、卷 UUID 和活动子卷。移除与 F2FS 绑定的 GC、保留块及压缩选项前先实现等价行为。遇到未知格式或密钥不可用时停止，避免错误地触发清空 |
| 格式化与元数据加密 | [fs_mgr_do_format](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/fs_mgr/fs_mgr_format.cpp#189)、[vold 元数据路径](https://android.googlesource.com/platform/system/vold/+/11760521a2e86389c56620ec50e780e8b17e40ca/MetadataCrypt.cpp#381) | 两处的文件系统创建分支都只处理 ext4、F2FS。新增受控的离线建卷、探测、子卷创建和空间检查。区分未初始化、介质损坏、密钥未就绪与格式不兼容 |
| 安装和恢复策略 | [init.rc](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/rootdir/init.rc#645)、[FsCrypt.cpp](https://android.googlesource.com/platform/system/vold/+/11760521a2e86389c56620ec50e780e8b17e40ca/FsCrypt.cpp#534)、[EnsurePolicy](https://android.googlesource.com/platform/system/extras/+/5578b78e335df1e6d19ddb5bdb26639d383cfdfb/libfscrypt/fscrypt.cpp#362) | 正确处理 installkey、init_user0、用户与工作资料的 DE/CE、每次启动的密钥、删除用户和锁屏后状态。不能忽略失败或把策略标志静默改为较弱方案 |
| 标签与外部存储 | [用户目录与 media](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/rootdir/init.rc#921) | 确保 security.selinux 随文件正确存储，保持 Enforcing。仅让专有管理域访问顶层和快照。测试多用户 FUSE、大小写折叠、文件名兼容性和应用隔离。casefold 是否必需取决于设备设置 |
| 配额与统计 | [installd 写项目属性](https://android.googlesource.com/platform/frameworks/native/+/2827a4a16b0340ecd07c2d5a6c89991799b362bb/cmds/installd/utils.cpp#440)、[项目配额统计](https://android.googlesource.com/platform/frameworks/native/+/2827a4a16b0340ecd07c2d5a6c89991799b362bb/cmds/installd/QuotaUtils.cpp#110) | 核对 project ID 写入继承、quotactl、用户与组配额、缓存清理和存储统计。Btrfs qgroup 的计费对象是子卷，不能直接替代 Android 的项目 ID 和 UID 口径 |
| 文件真实性 | [Linux fs-verity](https://docs.kernel.org/filesystems/fsverity.html) | 实测开启、测量和签名策略。还要验证认证文件、APK、应用更新与安装失败时的清理。5.10 的缺口不能靠选中通用配置消除 |
| 更新与回滚 | [fs_mgr 检查点准备](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/fs_mgr/fs_mgr.cpp#1209)、[vold 检查点提交](https://android.googlesource.com/platform/system/vold/+/11760521a2e86389c56620ec50e780e8b17e40ca/Checkpoint.cpp#221) | 设备的 checkpoint=fs 路径针对 F2FS。要么集成并验证受支持的块检查点路径，要么实现完整的 Btrfs 检查点状态机。需要同步处理空间、掉电、重试、提交与密钥版本，不能只改标记 |
| 恢复出厂与升级助手 | [recovery 格式检查](https://android.googlesource.com/platform/bootable/recovery/+/80fbea7e9af1dd883f2046e9b299d6fe45a0f693/recovery_utils/roots.cpp#228) | recovery 当前拒绝其他类型。同步处理格式化、清除元数据、设定初始子卷、受控只读诊断和失败恢复。必须保留独立的已验证回退介质 |

这里有两种不同的“快照”。[Virtual A/B](https://source.android.com/docs/core/ota/virtual_ab)为系统更新管理动态分区的写时复制镜像和合并。[User Data Checkpoint](https://source.android.com/docs/core/ota/user-data-checkpoint)负责系统更新过程中用户数据的提交与回滚。Canopy 的普通只读快照没有取代其中任何一个协议。

## 系统回滚设计与禁止条件

**应用允许在已部署的 Btrfs 系统卷上创建只读快照，不执行正在运行的 /data 的在线整体恢复。** 同一个 Android 进程持有的文件描述符、挂载命名空间、数据库 WAL、媒体视图和 vold 的密钥状态可能继续指向旧对象。仅更改默认子卷或重新挂载不能使这些状态一致。

设计离线恢复时应先满足以下条件。

1. 由可信的系统组件协调停写，完成应用级检查点与同步。记录内核、ROM、数据布局版本、卷 UUID、子卷 UUID、用户集合和恢复策略版本。不要复制密钥原文。
2. 从已确认的快照产生可写候选子卷。保留原活动子卷和独立备份。保留的元数据必须足以恢复一次中途掉电的切换，明确标记“试用中”和“已提交”。
3. 在 Android 服务访问 /data 之前选择候选。若与当前 KeyMint、Keystore、凭据、用户删除状态、升级检查点或系统槽不兼容，拒绝自动回滚。绝不能通过恢复已删除用户的历史文件来改变访问控制。
4. 验证系统 DE、用户 0、二级用户、工作资料、CE 解锁、媒体、安装、网络及存储统计，再允许提交。若卡在早期挂载或密钥安装，进入受控恢复状态，不执行自动格式化。
5. 提交和清理必须可重复执行。待 OTA 合并、恢复窗口和备份检查都结束后才回收历史子卷。测试 ENOSPC、只读降级、元数据不足、掉电、内核版本回退与失败后再次启动。

私有卷没有 Android 系统的这些跨组件依赖。Canopy 只在独占的独立镜像里用 RENAME_EXCHANGE 切换可写克隆，并先建立只读安全快照。它不会把同一种操作暴露给活动系统卷。快照仍与源数据同盘，不能抵御整盘损坏或清除应用数据。

## 继续验收的顺序

| 验收 | 进入下一阶段前需要看到的证据 |
|---|---|
| 版本与驱动 | 固定源码、编译配置、页大小、磁盘扇区、子卷操作与失败返回码。4 KiB 和 16 KiB 分开记录 |
| 兼容性 | 原机加密策略、硬件封装、元数据映射和密钥生命周期全部按原要求工作。零策略降级 |
| 系统启动 | 有恢复通道的工程设备上验证冷启动、首解锁前后、多用户、工作资料、恢复出厂、SELinux 与配额 |
| 稳定性 | 长时间随机写入、数据库事务、强制中断、低空间、快照保留与实际清理收敛 |
| OTA | 双槽正常更新、故障回退、检查点提交、Virtual A/B 合并及跨版本恢复，满足 [Android 16 兼容性要求](https://source.android.com/docs/compatibility/16/android-16-cdd)中的适用条款 |
| 上线 | 完成 VTS、CTS、vts_kernel_encryption_test、设备外设、功耗与恢复预案验证，并获得受支持的内核及系统更新维护路径 |

**当前停在实验验证阶段。** 在这台手机上保留 F2FS 和独立 Btrfs 卷已经可以使用管理功能。整卷迁移仍缺原机加密兼容性及完整系统改造，数据清理没有收益。
