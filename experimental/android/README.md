# Android 16 用户空间与整份虚拟 userdata

本实验在原生 ARM64 Linux 主机上用 QEMU/KVM 冷启动公开的 Android 16 AOSP SDK 测试镜像。Android 客体运行它自己的 init、fs_mgr、vold、软件 KeyMint 和 SELinux 策略。测试只使用现场创建的虚拟磁盘。整个过程没有接入真机或网络。

**当前恢复策略**　新建的 Btrfs 实验产品默认使用 `notreelog`。脚本逐次核对实际挂载选项，并拒绝缺少预期选项、跳过日志恢复、关闭写入屏障或只读降级的启动。历史记录中的默认值可能不同。见[整卷异常中断试验](../../docs/recovery.md)。

## 先跑原始 ext4 对照

这是一个完整虚拟块设备的快照实验。QEMU 将 Btrfs 子卷中的一个普通文件作为 userdata 块设备交给 Android。Android 内层看到的仍是 ext4。虚拟系统盘只读。元数据盘与快照分开放在两个不同的目录中，后续启动沿用原来的元数据盘。实际测试中没有导出密钥、关闭加密、修改安全策略或回退元数据盘。

1. 在 ARM64 Linux 主机上准备 QEMU 的 aarch64 系统模拟器、可用的 KVM、Btrfs 可写目录、btrfs-progs、e2fsprogs、unzip、GNU coreutils 和 Rust 工具链。建议留出 12 GiB 空间和 4 GiB 可用内存。QEMU 11.1 及当前测试配置按指定 MMIO 总线顺序识别 vda、vdb 和 vdc。
2. 从 [Android SDK 系统映像目录](https://dl.google.com/android/repository/sys-img/android/sys-img2-3.xml)取得默认 AOSP 版本的 [arm64-v8a-36_r02.zip](https://dl.google.com/android/repository/sys-img/android/arm64-v8a-36_r02.zip)。遵守相应 SDK 许可。程序验证整个 ZIP 的 SHA-256，仅接受这份固定版本。仓库不托管 SDK 镜像。
3. 在仓库根目录运行以下命令。第三个参数是需要新建的目录，必须位于 Btrfs 上。程序拒绝复用已有目录。

```sh
cargo run --locked --example avd -- ext4 /path/to/arm64-v8a-36_r02.zip build-android-test
```

启动虚拟设备后，通过 userdebug 系统的本地虚拟串口验证 shell UID、设备标记、文件加密、元数据加密、/data 实际挂载类型、文件的 SELinux 上下文和用户 0 初始化状态。测试文件在 /data/local/tmp 下。每轮均要求正常卸载 /data、关机并等待虚拟机退出。所有控制台和本地磁盘仅保存在 0700 的测试目录。请勿公开目录内容。测试结束后，可用 btrfs subvolume delete 先删除该测试目录内的 clone、checkpoint、active 三个合成子卷，再清理其余测试文件。

| 启动 | 磁盘 | 核验 |
|---|---|---|
| 首次 | 活动盘 | 初始化文件加密，写入版本一。关机后建立只读快照 |
| 更新 | 活动盘 | 读回版本一，写入版本二 |
| 复核 | 活动盘 | 读回版本二。关机后用只读快照创建可写分支 |
| 恢复 | 克隆盘 | 在同一份元数据盘下读回版本一 |
| 切回 | 活动盘 | 仍然读回版本二 |

[五轮实测](../../evidence/android/avd36-ext4.json)使用 SDK 提供的 6.6.66-android15 内核、Android 16 API 36 及普通测试目录。选择的是 Android 早期存储初始化作为验收点，未断言首解锁、工作资料或完整图形系统启动。通用 QEMU 没有 SDK Emulator 的全部图形与传感器服务，延长基线运行时观察到 SurfaceFlinger 无法获得 EGL 配置。记录里的 boot_completed_observed 和 ce_available_observed 只表示取样时的状态。

此处的虚拟密钥服务没有手机的 UFS 硬件封装及防回滚能力。镜像的原生 KeyMint 还会报告不支持 rollback-resistant key。不能将合成数据的旧版本读回外推到使用锁屏凭据、用户删除、密钥版本变化或 OTA 的生产场景。这个外层快照也没有消除密文的低可压缩性。

## 内层 F2FS 对照

[同一套五轮测试](../../evidence/android/avd36-f2fs.json)也在 Android 16 的 6.18.39 虚拟产品上通过。外层 Btrfs 子卷保存整个 userdata 磁盘文件。内层保留文件加密、元数据加密、项目配额特性、fs-verity 和 F2FS 检查点挂载配置。测试核对了用户 0 的 `system_de` 和 `user_de` 两个目录。vold 报告的是 v2、模式 1/4、标志 0x0a，和 RMX3701 所用的 `inlinecrypt_optimized` 匹配。原始 ext4 对照为 0x02。此处只读取策略的公开参数，没有导出密钥或标识符。

```sh
cargo run --locked --example avd -- f2fs SDK.zip NEW_DIRECTORY KERNEL_OUT
```

此处需要 `make_f2fs`、`lpdump`、`lpunpack`、`lz4`、OpenSSL 和下面介绍的测试产品内核。对照只核验文件系统和用户 0 初始化。没有验证硬件封装、真实 OTA、凭据解锁、配额记账正确性或整机性能。外层快照在彻底关机后创建。写入外层的主要是密文，建议在加密前的上层考虑透明压缩。

## 失败对照与实验产品

`cargo run --locked --example avd -- reject SDK.zip NEW_DIRECTORY` 只把空白的 userdata 替换为预建的 Btrfs 测试卷。SDK 的原有内核、用户空间、fstab 及新建的元数据盘保持不变。预期会出现 ext4 超级块不符，vold 找不到既有元数据密钥，用户 0 初始化失败。只有观察到这三个条件、确认测试盘摘要没有变化并通过只读检查，程序才接受该次结果。见[失败对照](../../evidence/android/avd36-rejected.json)。这个结果不能推断手机的 formattable 路径也会保留旧数据。

另有专供 QEMU 的实验产品。它把 6.18 的实验代码与内建 virtio 驱动组合。从固定的 SDK 模板新建测试 vendor，保留 fileencryption、fsverity、keydirectory 和原 SELinux 文件上下文，以预建的 @userdata 子卷替换 ext4。省略了 ext4 专用选项、e2fsck、保留块和 quota 标志。没有实现 Android 的项目配额替代。此处测试预格式化实验盘，不给 vold 新增自动清空功能。[vold 的整盘路径](https://android.googlesource.com/platform/system/vold/+/11760521a2e86389c56620ec50e780e8b17e40ca/EncryptInplace.cpp#249)在不能识别 ext4 和 F2FS 时可以尝试按整个虚拟块设备做首次加密。

只使用测试产品独立生成的临时 AVB 签名。保留 SDK 的 system 公钥链和已有只读系统分区，重建测试 vendor 的 SHA-256 校验树。虚拟盘省略可选的 FEC 冗余。打包工具分别验证两条签名、逻辑分区校验树和新引导文件摘要。QEMU 使用直接内核引导，这不能验证设备 bootloader、硬件信任根、回滚计数器或手机密钥。测试脚本不连接 ADB，不包含刷写命令，不应将虚拟产品用于任何真机。

该路径使用一次性 AOSP userdebug 虚拟机内的调试权限建立管理挂载，确认在该客体中运行的程序来自公开 APK 的校验版本。它不会对手机授予权限。实验程序和配置是否足以启动 Android、创建快照与重复读写，需以对应的运行记录为准。工具就绪本身不能当作通过证据。

## 直接挂载 Btrfs 的第一组通过记录

在 [6.18.39 虚拟产品的五轮结果](../../evidence/android/avd36-btrfs.json)中，Android 自己的 `vold` 建立了元数据映射，`/data` 是读写的 `@userdata`，挂载参数含 `compress=zstd:3`。每轮均观察到文件加密、元数据加密、SELinux Enforcing、用户 0 的两个 DE 目录策略、实际挂载类型、测试文件标签及正常卸载。v2 策略标志为 0x02。对应的 [F2FS 对照](../../evidence/android/avd36-f2fs.json)为 0x0a。此处没有使用或模拟真机的硬件封装能力。

这里有两类独立的快照。

- **客体内的原生快照**由 0.2.0 签名 APK 内的 Rust 管理程序创建。在 Android 的 `/data/local/tmp` 写入版本一和一个 4 MiB 全零文件，再给整个活动子卷打只读快照。更新活动文件后，在后续开机中读取快照里的旧版及测试文件并核对摘要。最后在活动盘上按名称和 UUID 删除快照并核对列表。4 MiB 全零文件的 32 个区段均标记为加密和 Zstd，引用 128 KiB。这个高重复率样本只验证功能。
- **客体外的整盘检查点**由主机在关机后建立。后来用于启动旧版本的是这份虚拟磁盘的可写克隆，元数据盘保持不变。此实验没有对在线系统做回滚，也没有证明快照能跨锁屏凭据或密钥变更恢复。

这组试验的验收点仍是用户 0 设备加密存储就绪，未要求桌面或凭据加密存储就绪。结果中两个相应字段为 false。虚拟产品与未修改的 ACK、认证 GKI 和真机内核有显著差异。

### 文件改写与直接 I/O

初次运行时，截断至零后写回、覆盖文件头及覆盖中间 4 KiB 均未通过。开发树给文件区段另存一条以逻辑偏移为索引的元数据。截断和拆分时该记录应与原区段同时删除、移动或复制。[测试补丁](extent-items.patch)按实际删除的区段批次处理附属记录，保留仍被引用的左右片段。旧数据和新数据不会因为偏移相同而复用同一条过期记录。没有改变加密算法、策略或密钥管理。

修复后首次启动又在挂载 APEX 的 loop 读取上出现校验错误，整轮作废。本实验对加密文件的直接读写请求使用 Btrfs 原有的缓冲路径，NOWAIT 返回 EAGAIN。数据校验仍开启。不能据此宣称支持零拷贝直接 I/O。多盘、日志回放、非正常断电、极限空间、长期随机负载及生产升级均未由这一组测试覆盖。

### 复跑

除上面的 SDK 和工具外，需要 [内核构建依赖](../../kernel/README.md)、libdw、libelf、`gendwarfksyms` 所需的主机工具、`btrfs-progs` 的 `mkfs.btrfs -u` 和 ARM64 musl Rust 目标。配置只用于 ARM64 虚拟机。以下命令从仓库根目录执行，输出应放在新的 Btrfs 工作目录中。初次构建可能需要几十 GiB。请先准备 [0.2.0 APK](https://github.com/csbxd/Canopy-Btrfs/releases/download/v0.2.0/Canopy-0.2.0-arm64-v8a.apk)。程序检查 APK 及其中的管理程序摘要，仓库不随附系统镜像或测试签名密钥。

```bash
experimental/android/kernel.sh build/android
experimental/android/edits.sh build/android/obj build/edits
cargo run --locked --example avd -- btrfs SDK.zip build/avd-btrfs \
  build/android/obj Canopy-0.2.0-arm64-v8a.apk \
  build/edits/target/aarch64-unknown-linux-musl/release/canopy
cargo run --locked --example avd -- f2fs SDK.zip build/avd-f2fs build/android/obj
```

`experimental/android/kernel.sh build/source-review prepare-only` 可只核对源码。沿用[首轮和保留接口移植](../README.md)的固定提交，在其上额外校验文件系统变更的摘要。新增测试路径没有重新认证 Android KMI。

[八组独立测试记录](../../evidence/android/extent-edits.json)分别覆盖截断后重写、开头覆盖、中间覆盖、追加、整文件重写、组合操作、超过 300 个区段的缩短以及不压缩的对齐 O_DIRECT 请求。每次都重新生成空白卷，核对写入后以及卸载重挂后的字节。重挂后还要从只读快照和可写克隆读回同一份数据。

## 同一块磁盘上的原生分支启动

[第二组直挂实验](../../evidence/android/avd36-branch.json)完全在同一份 userdata 内完成恢复。五轮均复用相同的元数据盘和 userdata 文件，不创建主机快照，不交换虚拟磁盘。前述构建命令执行后可用下列命令复跑。

```bash
cargo run --locked --example avd -- branch SDK.zip build/avd-branch \
  build/android/obj Canopy-0.2.0-arm64-v8a.apk \
  build/edits/target/aarch64-unknown-linux-musl/release/canopy
```

| 启动 | /data 实际子卷 | 文件验证和选择 |
|---|---|---|
| 初次 | 256，原卷 | 写入版本一，管理程序建立只读快照 257 |
| 更新 | 256 | 读回版本一，写入版本二 |
| 准备 | 256 | 读回版本二。用 257 创建可写克隆 258，选为下次启动的默认卷 |
| 试用 | 258，恢复分支 | 读回版本一，写入版本三。核实原卷和快照未变，再选回 256 |
| 复核 | 256 | 原卷仍为版本二，快照为版本一，可写分支为版本三 |

子卷号是本次观测值。程序按实际 ID、文件系统标识和父子 UUID 关系核验。测试产品的 fstab 在本模式不写死 subvol 参数，初次格式化预设 `@userdata` 为默认子卷。修改默认子卷不会换掉运行中的挂载，生效点是下次挂载。试用阶段还会核对 APK 管理程序是否拒绝把临时克隆当作正常的活动根。

[选卷逻辑](../../native/src/avd_branch.rs)仅编入未启用 embedded 的 guest 构建。它限定测试内核、虚拟机启动标记、2 GiB 虚拟盘映射、预置测试文件和快照关系。没有从用户接收任意路径、设备名或子卷 ID 的接口。它保留三个子卷，未实现生产所需的开机失败自动回退、元数据版本协调或系统更新联动。使用此模式时，测试目录的 active 是唯一需要删除的主机子卷。

## 完整 Android 桌面与凭据加密存储

在相同的 Android 16 SDK 系统分区和 6.18.39 内核上又完成了两组完整冷启动。使用可显示桌面的独立产品配置，验收延长至 Android 报告启动完成、用户 0 已解锁、用户 0 的 CE 存储可用、SurfaceFlinger 与 Zygote 在运行、前台是 Launcher3。每次随后都要求正常卸载 /data 和关机。两组证据都保存了内核镜像摘要。

| 用户数据 | 恢复方式 | 达到桌面 | 用户 0 CE | 正常卸载 |
|---|---|---:|---:|---:|
| [直接挂载 Btrfs](../../evidence/android/desktop-branch.json) | 同一 userdata 内的可写快照分支，选回原卷 | 5/5 | 5/5 | 5/5 |
| [内层 F2FS](../../evidence/android/desktop-f2fs.json) | 关机后由宿主 Btrfs 创建整盘快照 | 5/5 | 5/5 | 5/5 |

Btrfs 试用分支的第三版文件、原活动卷的第二版文件、只读快照的第一版文件分别通过字节验证。这组实验使用没有锁屏凭据的单一用户。它验证了同一组密钥下的解锁时序，没有验证 PIN、更换凭据、删除用户、工作资料、恢复出厂、硬件防回滚、掉电或 OTA。快照也没有包住独立的 metadata 分区。

### 复现桌面测试

在前述依赖外，还需包含 Rust 源码组件的编译器、bindgen、`lpmake`、`simg2img`、patchelf 以及支持 EROFS 的 `fsck.erofs`。本次使用原生 Linux ARM64、LLVM 22、Rust 1.99.0、bindgen 0.73.2、patchelf 0.19.3。桌面内核开启 Rust 版 Ashmem、系统 DMA 堆和 virtio-gpu。只在构建专用树时关闭样本引导优化，移除标准 Rust 编译器不接受的两项 Android 专用符号命名选项。不能给真实厂商模块配套使用。独立重建的配置与测试配置的 SHA-256 均为 `21b1cc73df75065e0752759e4cc6263c765ae05b3fd812c2f4af56412b56c4ef`。

准备 [AOSP Cuttlefish](https://source.android.com/docs/devices/cuttlefish/get-started) 的 `aosp_cf_arm64_only_phone-userdebug` 构建 17174557 保留的原始镜像包。以下命令从仓库根目录执行。工作目录必须是新目录。

```bash
experimental/android/graphics-inputs.sh /path/to/aosp_cf_arm64_only_phone-img-17174557.zip build/cvd
export CANOPY_CVD_VENDOR="$PWD/build/cvd/vendor"
experimental/android/kernel.sh build/desktop desktop
cargo build --locked --release --features guest --target aarch64-unknown-linux-musl
cargo run --locked --example avd -- --desktop branch SDK.zip build/desktop-native \
  build/desktop/obj Canopy-0.2.0-arm64-v8a.apk \
  target/aarch64-unknown-linux-musl/release/canopy
cargo run --locked --example avd -- --desktop f2fs SDK.zip build/desktop-f2fs build/desktop/obj
```

如使用 `cvd fetch`，可指定 `--default_build=17174557/aosp_cf_arm64_only_phone-userdebug --keep_downloaded_archives`。输入脚本校验 ZIP、vendor 分区、两个图形 APEX 和 mapper 的摘要。只把需要的客体组件用于本地测试。仓库和 APK 不含 SDK 或 Cuttlefish 文件。工具会为适配新图形组件而增加测试 vendor 的容量，检查每个逻辑分区的内容，重新验证虚拟机的 AVB 描述符与签名。SDK 系统分区保持原样。

虚拟机用 [SwiftShader 软件渲染](https://source.android.com/docs/devices/cuttlefish/gpu)和 minigbm 分配显示缓冲区。QEMU virt 缺少金鱼模拟器的传感器通道，测试产品配置为无传感器。未连接网络，缺少蜂窝和蓝牙设备，相关 HAL 有重启记录。没有为此放宽 SELinux。达到桌面不代表所有外设服务健康，也未执行 CTS、VTS 或 GKI 认证。

## 并发写入回归

早期通过桌面测试的构建随后在一份新建虚拟盘的初始设置中发生过事务中止，错误为 EUCLEAN。该轮未计入成功结果。分散写入同一个文件时，不同写回任务即使锁住各自互不重叠的范围，仍可能拆分同一条旧区段。一次操作从旧区段中保留下来的右半段，可能立即成为另一次写入的目标。文件区段和附属记录分布在两处，原有叶节点锁无法覆盖两次查找。

[后续补丁](paired-items.patch)为同一加密文件的元数据改写加入读写锁，覆盖有序写回、截断和未命中缓存的映射查询。更新完成后再让其他任务查找这项记录。它仅修改实验树内 Btrfs 私有结构和文件操作，未改变密码算法、密钥或校验策略。原有自旋锁和文件范围锁仍然保留。额外的同步可能降低并行写入性能，目前未量化这部分代价。

- 同一份四核 ARM64 KVM 测试初始盘在旧构建 5 轮均未完成，加入同步后连续 10 轮完成。每轮把 4 MiB 文件分成 256 处相隔 16 KiB 的 4 KiB 写入，分四批进行。写后、卸载重挂后、只读快照和可写克隆都需比对字节。
- 在[重建的九组初始化盘](../../evidence/android/extent-edits-v2.json)上复核全部用例，再以同一份新测试程序[重复 32 轮](../../evidence/android/repeated-writes.json)。每次全新虚拟机、独立内存盘，校验完整关机与内核警告。这个回归不能证明所有写入序列都正确。
- 第一轮的桌面报告保留原内核摘要，用来区分不同构建。请使用当前脚本的完整补丁序列，不能用早期观察结果为真实数据迁移背书。

在 ARM64 Linux/KVM 主机上，以下命令接在 desktop 内核构建之后。默认的单次 edits.sh 使用软件模拟，设置环境变量以覆盖并发调度。

```bash
CANOPY_KVM_FOUR=1 experimental/android/edits.sh build/desktop/obj build/edits-v2
experimental/android/repeat-writes.sh build/desktop/obj build/edits-v2 build/repeat 32
```

## 整卷快照能否恢复 Android 应用状态

在加入并发写入修复的内核中，另做了[含真实发布 APK 的五次桌面启动](../../evidence/android/desktop-app.json)。虚拟产品内部实际安装 Canopy 0.2.0，核对已安装 APK 摘要。测试在前台确认包名和窗口数，使用系统输入服务操作界面。普通应用不申请 Root，管理测试子卷、读取测试应用镜像摘要的是独立的 userdebug 实验环境。

| 时点 | 私有卷观察 | 验证 |
|---|---|---|
| 初次启动 | Zstd，写入 4 MiB 压缩样本 | 停止应用并同步，读取其 512 MiB 私有镜像摘要，然后创建系统子卷快照 |
| 原卷更新 | 从 Zstd 改为 LZO | 启动应用之前，摘要与初次完全相同 |
| 准备恢复 | LZO | 摘要与更新后相同，克隆只读快照 |
| 试用分支 | 恢复为 Zstd，再改为 Zlib | 打开前摘要等于最初版本。改动不会写回原卷 |
| 切回原卷 | LZO | 打开前摘要等于准备恢复时的原卷，和试用分支不同 |

在前述 `--desktop branch` 命令里把 `--desktop` 改为 `--app` 即可复跑。需要新的输出目录和当前 guest 构建。界面检查只适用于固定的 720 × 1280、320 dpi 虚拟显示屏。测试限定为新建虚拟盘和这一个应用的合成样本，不会向任何 ADB 设备发送输入。每次读取应用私有镜像摘要均在界面启动前或停止后进行。它验证了应用安装、首次初始化、跨启动保持和系统卷分支切换，不保证任意应用在写入时拍摄的快照都具有事务一致性。

## 0.3.0 与多用户验证

用 [0.3.0 发布 APK](https://github.com/csbxd/Canopy-Btrfs/releases/download/v0.3.0/Canopy-0.3.0-arm64-v8a.apk) 替换上文的 0.2.0 APK，可以重新验证[新版本的五次启动与界面操作](../../evidence/android/desktop-app-v3.json)。实际使用的是同一份签名文件和其中的管理程序。对应的 [F2FS 对照](../../evidence/android/desktop-f2fs-v2.json)使用相同内核构建。

另用两份新盘运行以下试验。每组首次开机时通过 Android 用户管理服务创建测试用户 10。在每一次冷启动中都启动这个后台用户，核实 RUNNING_UNLOCKED，停止并重新启动，再核对 vold 对 system_de、user_de、system_ce 和 user 四个目录的策略验证。用户 0 始终在前台，用户 10 操作前后 system_server 进程相同。没有为这两个虚拟用户设置锁屏密码。

```bash
cargo run --locked --example avd -- --users branch SDK.zip build/users-native \
  build/desktop/obj Canopy-0.3.0-arm64-v8a.apk \
  target/aarch64-unknown-linux-musl/release/canopy
cargo run --locked --example avd -- --users f2fs SDK.zip build/users-layer build/desktop/obj
```

| 测试路径 | 后台用户 10 完成停止和再解锁 | DE 与 CE 的 v2 标志 | 前台切换 |
|---|---:|---|---|
| [原生 Btrfs 快照分支](../../evidence/android/users-btrfs.json) | 5/5 | 0x02 | 未通过 |
| [外层 Btrfs + F2FS](../../evidence/android/users-f2fs.json) | 5/5 | 0x0a | 未通过 |

[前台切换是另一组人工对照](../../evidence/android/foreground.json)。在已有一次成功桌面启动的虚拟盘副本上创建并启动用户 10，尝试切换到该用户的桌面。Btrfs 和 F2FS 两种配置都观察到 system_server 在 SwiftShader 客体图形库 vulkan.pastel.so 的调用路径上异常退出，Zygote 重启后回到用户 0。两次均未观察到文件系统 I/O 报错，随后正常卸载。相同现象出现在两个文件系统上，目前证据指向测试产品的显示路径。不能由后台解锁推出前台切换可用。工作资料、跨用户隔离认证与凭据变更仍需单独验证。

## 同一份 userdata 在三个内核间往返

[本次记录](../../evidence/android/roundtrip.json)用的三个内核分别与 [6.6 单独验证](../../evidence/android/ack15-app.json)、[6.12 单独验证](../../evidence/android/ack16-app.json)和 [6.18 单独验证](../../evidence/android/desktop-app-v3.json)的 Image 摘要一致。这一轮使用一份新建的 2 GiB userdata 和一份独立的 metadata。主机没有复制或切换这两块虚拟盘。所有操作使用 API 36、4 KiB 页和 0.3.0 签名 APK。

| 轮次 | 内核 | 实际挂载的子卷 | 打开应用前核对的 512 MiB 镜像 | 操作与实测 |
|---|---|---:|---|---|
| 1 | 6.6.165 | 256 | 首次安装 | 生成 Zstd 样本，停应用后创建只读快照 257 |
| 2 | 6.12.122 | 256 | 与第 1 轮一致 | 改为 LZO |
| 3 | 6.18.39 | 256 | 与第 2 轮一致 | 读到 LZO，由快照 257 创建可写克隆 258 |
| 4 | 6.6.165 | 258 | 与第 1 轮一致 | 读到 Zstd，再改成 Zlib，选定下次启动原卷 |
| 5 | 6.18.39 | 256 | 与第 3 轮一致 | 读到 LZO，另行核对克隆保有第三版标记文件 |

测试产品给每个内核生成对应的 boot 描述符和虚拟签名，使用同一个临时签名身份和相同的 ramdisk。打包时比较了 vbmeta 所在 1 MiB 区域以外的整个只读磁盘，包括 system 和 vendor。五次均达到 Launcher3，用户 0 解锁，SELinux 为 Enforcing，文件和元数据加密均开启，关机时卸载成功。它只验证这三份实验构建之间的磁盘读写，未运行 OTA、硬件回滚检查、厂商模块或真实锁屏凭据流程。

首次尝试时，第 4 轮已读回旧镜像，但界面未显示期望的 Zlib，因而整轮作废。另用该盘的副本手工完成了相同选择。界面测试现要求目标窗口获得焦点、绘制完成且可见才发送操作，不重放点击。上述通过记录来自从头开始的新盘。

准备好 [6.6](ack15/README.md)、[6.12](ack16/README.md)、6.18 的原生实验构建和前文图形组件后，从仓库根目录运行以下命令。请使用全新目录。若主机文件系统不支持 reflink，需为另外两份只读磁盘预留空间。

```bash
cargo build --locked --release --features guest --target aarch64-unknown-linux-musl
cargo run --locked --example avd -- --roundtrip branch SDK.zip build/cross-ack \
  build/ack15-native/obj Canopy-0.3.0-arm64-v8a.apk \
  target/aarch64-unknown-linux-musl/release/canopy \
  build/ack16-native/obj build/desktop/obj
```

## 旧版 ACK 上的 Android 16 分层对照

内核分支的 Android 版本表示 ACK 世代。所有行都运行同一份 Android 16 SDK 用户空间，4 KiB 页，内层为 F2FS。内核从对应 ACK 的 gki_defconfig 和本项目的虚拟设备配置构建，未对其 Btrfs 加入实验性 fscrypt。外层的 Btrfs 在主机上，整个 userdata 是一个虚拟块设备文件。关机后做只读快照，启动克隆读回第一版，最后再从原盘读回第二版。每轮都核对 vold 设置的 DE 策略标志 0x0a、文件与元数据加密、SELinux Enforcing、Launcher3、用户 0 CE 和正常卸载。

| ACK | 版本 | 对照实测 |
|---|---|---|
| Android 12 | 5.10.276 | [五次桌面启动](../../evidence/android/android12-5.10-f2fs.json) |
| Android 13 | 5.10.276 | [五次桌面启动](../../evidence/android/android13-5.10-f2fs.json) |
| Android 13 | 5.15.227 | [五次桌面启动](../../evidence/android/android13-5.15-f2fs.json) |
| Android 14 | 5.15.227 | [五次桌面启动](../../evidence/android/android14-5.15-f2fs.json) |
| Android 14 | 6.1.195 | [五次桌面启动](../../evidence/android/android14-6.1-f2fs.json) |
| Android 15 | 6.6.165 | [五次桌面启动](../../evidence/android/ack15-f2fs.json) |
| Android 16 | 6.12.122 | [五次桌面启动](../../evidence/android/ack16-f2fs.json) |
| Android 17 | 6.18.39 | [五次桌面启动](../../evidence/android/desktop-f2fs-v2.json) |

5.10.276 与 RMX3701 版本号相同，但该机还依赖厂商硬件封装。测试没有使用其内核、驱动、存储或加密材料。6.6、6.12、6.18 还独立运行了 Btrfs 原生挂载下的后台用户实验，见 [6.6](../../evidence/android/ack15-users.json)、[6.12](../../evidence/android/ack16-users.json)和 [6.18](../../evidence/android/users-btrfs.json)。原先的前台切换失败记录仍单列。

在前述 SDK、图形组件和构建工具就绪后，以下命令可复跑 5.10、5.15 和 6.1。5.10 使用 LLVM 12，另两代使用 LLVM 22。可用 LAYERED_ARCHIVE 指定从固定提交取得的可信内核源码归档。脚本只核对已登记的 gki_defconfig 摘要，不能验证任意第三方归档。

```bash
ref=android12-5.10
experimental/android/layered.sh "$ref" "build/$ref"
cargo run --locked --example avd -- --desktop f2fs SDK.zip "build/$ref-f2fs" "build/$ref/obj"
jq -s '.[0]+{build:.[1]}' "build/$ref-f2fs/result.json" "build/$ref/build.json"
```

### 在 5.10 对照盘上恢复签名应用

[第二组 5.10.276 记录](../../evidence/android/android12-5.10-f2fs-app.json)使用与前表中 Android 12 对照相同的内核。为便于离线安装，将核对过摘要的 0.3.0 APK 作为普通文件加入只读虚拟 vendor。只在首次开机调用一次包管理器。其余四次开机核对安装包、打开应用之前的私有卷摘要、实际界面设置和关机状态。测试使用以下命令。

```bash
cargo run --locked --example avd -- --app f2fs SDK.zip build/f2fs-app \
  build/android12-5.10/obj Canopy-0.3.0-arm64-v8a.apk
```

五次都进了桌面。恢复的克隆读回 Zstd 和初次的应用镜像，随后改为 Zlib。再次启动原盘仍读到 LZO，打开前的 512 MiB 镜像与第三次关机前一致。快照覆盖的是完整的加密 F2FS 虚拟盘，由主机在关机后创建。Canopy 只在自己的私有卷上运行。

## 数据库仍在写入时创建原生快照

[SQLite 实测](../../evidence/android/sqlite-wal.json)在 6.18.39 的 Android 16 客体中运行系统自带的 SQLite 3.44.3 命令行程序，数据库只包含本测试生成的记录。这一组使用 0.3.0 APK 里的管理程序，不通过已安装应用的界面操作。它和前面停止应用、确认私有镜像摘要的测试各自独立。

1. 第一条连接把 256 行数据提交为版本 1，每行包含一个可核对的 4096 字节文本值。检查 WAL 模式、同步级别 FULL 和自动检查点关闭。此时主数据库仅 4096 字节，提交日志为 1,198,952 字节。
2. 写连接保持打开。第二个写事务将 256 行全部改为版本 99，暂不提交。限制缓存使部分脏页实际写入 WAL，日志增至 2,364,912 字节。写连接读到版本 99，独立读连接仍读到版本 1。
3. 此时用 Rust 管理程序为活动的整个 /data 子卷建立只读快照。核对快照内日志的 SHA-256 和写连接仍然活动之后，原卷才回滚未提交事务并完成数据库检查点。后续把原卷数据库更新至版本 2。
4. 从只读快照创建可写克隆。启动克隆之后、第一次打开数据库之前，确认日志摘要仍与拍摄快照时一致。数据库打开后使用完整性检查和全部主键、逐行内容验证，读到版本 1。写入版本 3 后切回原卷，原卷仍是版本 2。

```bash
cargo run --locked --example avd -- --wal branch SDK.zip build/sqlite-wal \
  build/desktop/obj Canopy-0.3.0-arm64-v8a.apk \
  target/aarch64-unknown-linux-musl/release/canopy
```

[SQLite 的 WAL 说明](https://sqlite.org/wal.html)解释了主文件和日志的关系。[缓存写回设置](https://sqlite.org/pragma.html#pragma_cache_spill)使本试验能够观察未提交时的文件变化。本例只证明同一子卷里的这一个数据库在上述时序下可恢复。多个数据库、外部附件以及其他应用的事务可能有不同的同步要求。五次都是正常关机，这组记录不用于推断断电恢复能力。

## 在未提交事务期间中断虚拟机

参照上面的 SQLite 命令，将 `--wal` 改为 `--wal-restart` 即可测试中断恢复。当前分支默认使用完整事务提交，`--wal-full-commit` 也会选择该路径。旧版快速日志失败对照只通过 `--wal-treelog-control` 启用，限可丢弃的试验盘。每次都要使用新测试目录，主机只结束本次通过 Rust Child 创建的 QEMU 子进程。

这一组在第一次快照和第二次正常启动之间另加一次启动。首先在原盘上把版本 2 写入 SQLite，使用 FULL 同步提交。随后在同一连接中把整表改为版本 99，不提交，确认有未提交的页面写到了日志里。另一条连接仍能读出版本 2。在此时结束 QEMU 进程，测试工具不额外请求客体 sync 或关机。重启时应在写入下一版本的测试标记之前重开数据库，检查全部 256 行为版本 2。最后还需验证快照克隆仍恢复版本 1、可独立写入版本 3、切回原卷仍是版本 2。

这里有两种用途不同的日志。SQLite WAL 跟踪数据库的提交。Btrfs 的 tree log 让文件 fsync 可以在完整文件系统事务提交之前持久化变更。下文的 [notreelog 挂载选项](https://btrfs.readthedocs.io/en/latest/ch-mount-options.html)让 fsync 走完整提交路径，不使用跳过恢复的 nologreplay 选项。两路均保留 SHA-256 内容核对、文件系统校验、文件和元数据加密以及 SELinux Enforcing。

| 6.18.39 初始实验内核 | 结果 |
|---|---|
| [正常 tree log](../../evidence/android/sqlite-restart-failed.json) | 重启时执行日志重放，SQLite 无法打开数据库，错误 14。另取测试盘副本，主文件和 WAL 可读，目录中列出了共享内存文件，打开它却返回 ENOENT，内核报告缺少对应的加密上下文 |
| [完整提交对照](../../evidence/android/sqlite-full-commit.json) | 使用同一个内核镜像，新盘从一开始就采用 notreelog，重启后 256 行匹配，完整性检查通过，快照和原卷的恢复序列完成 |

结果的 interrupted_boot 单列那一次非正常停止，runs 只记录其余五次正常启动。主机继续供电，QEMU 退出时宿主页面缓存仍在，因此只能称为客体突然中断。尚未验证真实断电、UFS 缓存、控制器写入顺序或 Android OTA 崩溃恢复。这是对实验性虚拟产品的测试，禁止用这些内核承载真实数据。
