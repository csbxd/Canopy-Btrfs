# 内核与 ARM64 实验

本目录的脚本只生成 Image，不刷入分区。实验依赖 Linux ARM64、LLVM/Clang、GNU 主机构建工具、bison、flex、bc、libelf、OpenSSL 开发文件、QEMU、Rust musl 目标、btrfs-progs、gzip 和 jq。ACK 源码链接见 [核对表](../evidence/ACK.md)。

## 通用分支复现

以下使用普通用户。先在项目根目录准备空构建目录。磁盘空间有限时可逐个分支构建，保留核心配置、Image、源码哈希和测试结果。

```bash
ref=android17-6.18
commit=$(jq -er --arg r "$ref" '.[$r]' tools/refs.json)
mkdir -p build/common
curl -fLsS "https://android.googlesource.com/kernel/common/+archive/$commit.tar.gz" -o build/kernel.tar.gz
tar xzf build/kernel.tar.gz -C build/common
kernel/build-ack.sh build/common build/obj 4
cargo build --locked --release --target aarch64-unknown-linux-musl --features guest
tests/initrd.sh build/obj/usr/gen_init_cpio target/aarch64-unknown-linux-musl/release/canopy build/lab.cpio.gz
tests/qemu.sh build/obj/arch/arm64/boot/Image build/lab.cpio.gz build/qemu.log
```

脚本从 gki_defconfig 起步，将 Btrfs、loop、devtmpfs 等编入内核。为了缩短实验构建、减少环境依赖，关闭部分调试信息、Rust 内核选项和 LTO。完整差异在构建目录的 delta.txt。需要 16 KiB 页时使用独立的输出目录，第三个参数改为 16。旧分支需要匹配的 LLVM。实验内核不能用来替换 OEM 内核，也不是 GKI 认证构建。

## RMX3701 特定实验

`build-rmx.sh BASE OUT` 依赖已经适配的 5.10.276-android12-9-o-ds OEM 本地工作树。BASE 内需要 kernel_platform/common、native 下的 ARM64 LLVM 12 工具链、ack.commit、stock.exports 和已验证 out 目录。不能用任意 Google 通用内核代替。此脚本保留该工作树的 CFI、Full LTO、MODVERSIONS、厂商改动及符号白名单，增加内建 Btrfs 和 POSIX ACL。仓库不包含本地设备的引导镜像或专有组件。compare.py 只比较导出集合与版本，不能证明运行时完全兼容。

## 测试边界

Rust init 仅在 PID 1 且存在专用标记的虚拟机内把测试盘挂在 `/data`。QEMU 不连接真实硬盘或网络。镜像顶层是 ID 5，子卷 `@userdata` 与仅 root 可读的 `.canopy` 目录平级，快照放在后者中。内核挂载测试包含目录压缩属性、Btrfs 区段检查、读写校验、只读快照、可写克隆、嵌套子卷边界、重挂载和删除。额外测量 fscrypt 策略查询、fs-verity、项目 ID 和 casefold 位的支持情况。测试通过不代表这些 Android 特性全部可用。

手机端的 `device-lab` 只接受固定私有测试目录中的空白 256 MiB 普通文件。它先隔离挂载命名空间，测试挂载点是目录内的 data-test，绝不覆盖手机的 `/data`。该功能要求设备已具备内建 Btrfs 和合法授权的管理员权限，不适用于原厂缺少 Btrfs 的系统。

## 分层试验

将上面构造 initramfs 的命令末尾增加 `layer`。需要支持 Android 配置的 make_f2fs，或者设置 MKFS_F2FS 为对应命令。脚本仅格式化刚创建的临时文件。4 KiB 页客体用 layer 和 144 MiB 内层镜像。16 KiB 页客体改用 layer16，内层镜像为 512 MiB 稀疏文件，块大小也改为 16 KiB。

```bash
tests/initrd.sh build/obj/usr/gen_init_cpio target/aarch64-unknown-linux-musl/release/canopy build/layer.cpio.gz layer
tests/qemu.sh build/obj/arch/arm64/boot/Image build/layer.cpio.gz build/layer.log
```

在全新的 Btrfs 子卷中放置一个稀疏 F2FS 镜像，将内层文件系统挂到虚拟机的 /data。分别给两组测试目录安装一次性生成的 fscrypt v2 策略，写入两份 4 MiB 样本。同步并完全卸载内层之后，给外层打只读快照，改写活动版本，再从快照创建可写克隆。逐个挂载克隆和活动版本，分别重装测试密钥，检查读出的字节与预期相同。

此路径说明可以在完整卸载内层后获得一致的镜像副本。单独对仍被使用的镜像做外层快照不能保证内层应用状态一致。客体中没有 KeyMint、真实锁屏凭据、UFS 硬件封装密钥、dm-default-key 或 Android 用户空间。隔离单元只是模拟的两个目录，不代表真实 Direct Boot 解锁流程。保留相同算法和 IV 标志并不意味着可以复用手机的密钥，或无损迁移正在使用的分区。测试从未读取真实加密材料。

可选的 `native-v7` 客体供单独移植上游实验补丁的内核使用。它检查标准 v2 策略与设备策略标志，执行双密钥写入、快照、重挂载、克隆及逐字节读回。未经移植的 ACK 不具备该功能。所有实验仅在合成卷中执行。

客体还会在合成 /data 已完全卸载后，交换活动子卷与可写候选，重新挂载核对旧版本，再恢复原来的子卷并核对原有数据、子卷 UUID 和嵌套目录。此测试仅编入 Rust 的 guest 目标，要求 PID 1 与专有测试标记。它验证 Linux 层的选择和回退逻辑，没有处理 Android 系统密钥、升级事务或真实跨重启恢复。

## 端到端命令

`kernel/validate-one.sh android17-6.18 4 build/check-17` 组合以上步骤，下载锁定提交，检查 Btrfs 目录和配置摘要，构建并执行两种客体试验。第三个参数必须指向新目录。可将 ACK_ARCHIVE 指向本地已验证归档。16 KiB 页将第二个参数改为 16。Android 11 的 5.4 客体使用 cortex-a72 虚拟 CPU，默认 max 配置在本次环境下没有输出早期控制台信息。5.4、5.10 使用 LLVM 12，5.15 及以后使用 LLVM 22。编译器和对应工具应位于 PATH 的前端。

从 [build](../evidence/build) 可核对本次的 Image 和配置摘要及相对 gki_defconfig 的变化。构建时间、临时模块签名证书和工具链可能让重新构建的 Image 摘要不同。QEMU 的签名列表、虚拟平台固件、时钟等诊断不能作为真实硬件验证。本项目不发布替换 OEM 引导分区的通用镜像。

## 页大小与磁盘扇区

`tests/geometry.sh KERNEL_OUT RUST_GUEST LOG_DIR` 在已构建的 16 KiB 页 ARM64 内核中，分别生成 4 KiB 和 16 KiB Btrfs 扇区，节点都为 16 KiB。第二项参数使用启用 guest 特性的静态 Rust 程序。每组都跑直接挂载及带 dm-default-key 的分层试验，记录运行时 BTRFS_IOC_FS_INFO。个别旧版结果按创建镜像时的固定参数记录扇区。日志和 JSON 的区别也有记录。

反向对照是把同一份 16 KiB 扇区的测试盘放到 4 KiB 页的客体上。选择 5.10.276 和 6.18.39 两个镜像时都应观察到与扇区大小有关的 EINVAL。不要对“superblock contains fatal errors”一类泛化提示做自动修复或重新格式化。先用与磁盘特性匹配的内核和工具只读复核。

## 模块版本的复核

功能基线在不加载外部模块的 QEMU 中运行。对 Android 17 6.18.39 的 16 KiB 页结果，发现中断的构建留下不完整的符号记录后，已在空目录按相同配置重建并复跑两种扇区、直挂、分层与元数据映射。各项功能记录与先前一致，[构建记录](../evidence/build/android17-6.18-16k.json)已更新。该分支使用普通 genksyms 的 4 KiB 与 16 KiB 功能构建都有四个零版本值，分别为 cpufreq_frequency_table_verify、inet_rcv_saddr_equal、inet_sk_get_local_port_range 和 inet_csk_get_port。它们不适合作为厂商模块兼容证据。Android 17 上另有一组保留调试信息并使用[稳定 DWARF 机制的对照](../experimental/README.md)。

## 0.3.0 的根引用与错误计数

在[同一批 13 份内核镜像](../evidence/volume-health.json)上核对镜像摘要，重跑带有只读状态检查的 Rust 客体。使用 4 KiB 磁盘扇区，按照内核配置区分 4 KiB 和 16 KiB 内存页。所有客体均观察到一个刻意创建的直接子卷，父快照中它的内容不在。五项单设备错误计数为零。

两种 Android 15 的 6.6 配置都在进入测试前输出了 `icc_debugfs_client_init` 调用 `debugfs_create_str` 的内核警告，**这两种配置没有通过严格的无警告门槛**。记录中的 strict_pass 为 false。存储结果可在各自串口日志的 CANOPY_PASS 行复核，不能直接把这一行当作整轮无警告。6.6、6.12 的 16 KiB 页配置另有小扇区实验性提示。未为消除警告改写测得的内核镜像。
