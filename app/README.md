# 构建和使用 Canopy

Android 10 及以上，arm64-v8a。界面只依赖 Android SDK。卷管理、文件读写、Btrfs ioctl、保护检查和内核测试均由 Rust 实现，C 代码限于 LKL 的主机接口。无需联网权限，也无需读取全部文件权限。

## 0.6.1 闪存 Btrfs 卷

[RMX3701 双卷实测及使用限制](../docs/rmx3701-dual.md) · [配套控制器](../dual/README.md) · [核验记录](../evidence/device/rmx3701-dual.json)

在已部署的测试机上，点主图标会先打开设备页。点“连接 Btrfs 卷”可以管理真实的独立 Btrfs 块设备。长按图标选“容量规划”，拖动滑块，点“核对容量并调整”，再明确确认后由机内控制器处理。开机后可查看本次核验和容量。只有正式授权的 Root、匹配的引导和一组完整的边界记录才能调整。模块安装包不自动进行首次分配。

保留原厂加密 F2FS，独立 Btrfs 不提供 Android 文件级加密。请勿直接 OTA 或使用旧内核和原厂 Recovery。首次安装到未经适配的手机不执行任何分卷操作。

## 0.5.0 双卷容量规划（未部署设备）


长按图标打开“容量规划”，或进入“设备 → 容量规划”。在已采集的 RMX3701 固件上，滑块按 1 GiB 调整。点“输入”可以精确填写，保存后可重新打开或清除草案。重新进入和保存都会读取本机可用量。草案只记录一个整数。规划页不使用 Root，不部署卷，不修改分区，不触发重启。桌面快捷入口不会打开私有镜像。

[设计、数据与限制](../docs/rmx3701-split.md) · [真机验证](../evidence/device/rmx3701-app-v5.json) · [在线下载离线容量报告](https://github.com/csbxd/Canopy-Btrfs/releases/download/v0.5.0/Canopy-Split.html)

## 卷管理入口

| 入口 | 前提 | 管理范围 |
|---|---|---|
| 闪存 Btrfs 卷 | 专用内核、登记记录、配套控制器与正式 Root 授权 | 真机独立块设备，文件、快照、压缩、Scrub 和双向容量调节 |
| 应用私有卷 | 默认，无需 Root | 应用私有目录的 512 MiB 稀疏镜像。内置 LKL 6.18，卸载或清数据会删除 |
| 内核实验卷 | 已授权的 Root 和内核 Btrfs 驱动 | 独立的 `/data/adb/canopy-btrfs/volume.img`。仅操作期间挂载，卸载 APK 后保留 |
| 系统 /data | 已完成系统移植，预挂载管理目录，并授权 Root | 活动 `@userdata` 的只读快照、管理本工具创建的快照和压缩属性。禁止在线回滚及文件浏览 |

未部署的手机从主图标启动时首先打开私有卷。内核卷和系统卷都需要在“设备”页手动选择。普通 Android 应用可能因权限限制读不到 `/proc/filesystems`。这种情况下界面将显示不可见。内核实验卷在申请 Root 后仍要检查驱动。没有任何入口会改写 boot、fstab 或在手机上格式化分区。

仅当系统已经将 Btrfs 顶层 ID 5 挂在 `/mnt/canopy`，该目录属于 root，`@userdata` 与当前 `/data` 的文件系统标识、子卷 ID、UUID 全部相符，而且同级目录 `.canopy` 为 root 私有时，系统卷管理才会通过。Android 的挂载命名空间必须让获得授权的进程能看到两处挂载。SELinux 规则仍然适用。

## 体验流程

1. 在“概览”里选择 Zstd，写入测试文本或通过系统选择器导入单个文件。原始文件不会被删除。
2. 新建只读快照，给它起名。随后替换或删除**卷内副本**。
3. 打开“快照”，点选要查看的版本并进入只读浏览。点文件可查看引用区段，也可单独导出它。
4. 要恢复整份私有卷或内核实验卷，可在快照菜单中选择恢复。工具先保存当前状态，再切到目标快照的可写克隆。需要可用空间及至少一个空余的快照名额。
5. 若要移除实验卷，先导出所需文件，确认卷已卸载且无其他进程使用，核对路径后由管理员清理该实验目录。应用没有一键清空系统分区功能。

应用只在命令执行期间启动本地辅助进程。私有卷使用应用的 UID。需要管理员权限的命令通过固定路径调用 su，用户文件名和标签通过有限长度的 JSON 请求传递。不要导入来源不明的裸文件系统镜像。内置空镜像是构建时生成的模版，来自同一构建的副本具有相同的文件系统标识，禁止把多个同标识副本交给同一个内核挂载。两个入口分别构建，使用不同的模版。

## 0.4.0 新增能力

- **比较任意两份快照**。点“快照 → 对比两份”，默认列出最近两份。点任一版本可切换，点中间箭头可交换方向。点变化项可从左侧或右侧单独恢复文件到当前卷。对比不修改两份快照。系统卷不开放文件对比。
- **标记保留**。点选快照后选“标记保留”。应用用快照的 UUID 识别保留项，已保留项不能通过本版 Canopy 删除，取消保留后才可删除。保留标记放在管理目录，不改写快照。它只能防止在本应用中误删，不能代替异地备份。
- **批量优化压缩**。在“概览”选择压缩算法。已有文件使用其他策略时，点“批量优化压缩”查看候选数和逻辑大小。当前卷中没有候选时不显示入口。仅应用私有卷和独立内核实验卷可用。
- **发送快照**。点选快照后选“导出 Btrfs 流”。用系统选择器指定目标文件。支持 v1、v2 及基于先前快照的增量流。接收与恢复中文文件名的步骤见[Linux 接收说明](../docs/send.md)。

批量优化会核对预览对应的子卷、代数及目录策略。在同一独立镜像里先创建只读备份，再用其可写克隆试写候选。只有内容逐字节相同、采用指定算法且引用区段严格变小的文件才替换。保留源文件修改时间。通过检查后，所有改动一次切换。有实际改动时保留一份“批量压缩前”快照，否则移除本次新建的临时版本。

操作需要临时空间和一个空余快照名额。原有快照或 reflink 副本仍可能保留原区段，手机实际空间可能暂时减少。发生错误或中断时重新打开卷，核对文件和自动快照。测试覆盖了五个进程中断时点。这个机制不在运行中的系统 /data 使用。

## 源码构建

在 Linux 上安装 JDK 17、Rust 1.89 或更新版本、Android SDK 36、Build Tools 36.0.0、NDK r28c，以及 [LKL 构建依赖](../lab/README.md)、zip、binutils 和 LLVM。使用 x86_64 Linux 时还需要 AArch64 GNU 交叉工具链。已在 Linux ARM64 上验证。

使用自己的签名密钥，凭据文件不得提交。以下从仓库根目录执行，第一次使用时创建独立的本地测试密钥。

```bash
rustup target add aarch64-linux-android
export ANDROID_SDK_ROOT="$HOME/Android/Sdk"
export ANDROID_NDK_HOME="$ANDROID_SDK_ROOT/ndk/28.2.13676358"
mkdir -p build/local-signing
chmod 700 build/local-signing
export CANOPY_KEYSTORE="$PWD/build/local-signing/canopy.p12"
export CANOPY_PASSWORD_FILE="$PWD/build/local-signing/pass"
if [[ ! -f "$CANOPY_KEYSTORE" && ! -f "$CANOPY_PASSWORD_FILE" ]]; then
  (umask 077 && openssl rand -hex 32 > "$CANOPY_PASSWORD_FILE")
  keytool -genkeypair -storetype PKCS12 -keystore "$CANOPY_KEYSTORE" \
    -storepass:file "$CANOPY_PASSWORD_FILE" -alias canopy -keyalg RSA \
    -keysize 3072 -validity 10000 -dname "CN=Local Canopy"
fi
app/all.sh build
```

输出在 `build/Canopy.apk`，脚本验证签名和 16 KiB 对齐。自行签名版本不能直接覆盖不同签名的发布版。卸载前请导出文件。LKL 使用 [固定提交](https://github.com/lkl/linux/commit/0c39b6fbf482c26421a8c5b5fa2a51e5a316110d)，[下载脚本](../lab/fetch-lkl.sh) 校验下载摘要。若本地已有该版本的完整源码，可设置 LKL_SRC 和 LKL_OUT 为绝对路径复用。

## 0.2 版新增操作

- 在文件详情选“更多操作”可以快速复制，或按当前策略重写已有文件。快速复制通过 reflink 实现。重写先保存快照，临时文件通过逐字节校验后才替换旧文件。
- 浏览快照时点“恢复文件”只取回一个文件，其他目录项保持原样。
- 点“设备”中的“扩容”可选择 1、2 或 4 GiB。仅对独立镜像开放，不能缩小。扩容不会预留对应的宿主空间。

## 发布校验

发布流程应设置通用的 LKL 构建标识，使用 Rust 路径重映射与 C 文件前缀映射，并使用 `app/check-package.py` 检查 APK 中解包后的文件。此检查会拒绝已知的本机路径、意外签名输入和额外原生程序。发布文件应以 [GitHub 上的校验清单](https://github.com/csbxd/Canopy-Btrfs/releases/download/v0.6.1/SHA256SUMS) 为准，签名证书摘要见[发布说明](https://github.com/csbxd/Canopy-Btrfs/releases/tag/v0.6.1)。

## 0.3.0 · 快照对比与卷校验

- **对比**。在“快照”页点快照旁的“对比”。箭头从过去指向现在。新增、删除和内容改动分开统计。同名且相同长度的文件按字节比对，不根据时间戳猜测。内容相同但压缩算法、编码字节、区段数或引用大小变化的文件归为“仅存储变化”。点按条目可以看前后状态，也能恢复快照中的单个文件。只比较应用管理的私有卷和内核实验卷。
- **设备计数**。“设备”页显示 Btrfs 扇区与节点大小、直接嵌套子卷数和单设备的读、写、刷盘、损坏与代数错误。计数累计在 Btrfs 文件系统上。驱动没有返回的值按未知处理。多设备不只读其中一个磁盘来代表整体。
- **校验卷**。点“校验卷 · Scrub”，确认后在独立镜像里执行 `BTRFS_IOC_SCRUB`，设置 `BTRFS_SCRUB_READONLY`。程序不请求自动修复。镜像仍以读写方式挂载，正常元数据写入仍可能发生。检查包含共享数据区段及元数据，不等于整机健康检查。无校验和、读取失败或内存分配错误均不能显示为全部正常。详见 [Btrfs Scrub 文档](https://btrfs.readthedocs.io/en/latest/Scrub.html)。
- **系统卷**。在支持的系统里查看快照前请留意嵌套子卷数。文件对比、系统文件浏览和整卷扫描不会对 `/data` 开放。挂载的其他文件系统也不在本子卷快照中。

快照对比与 Scrub 最长等待 8 分钟。大卷可能需要更长时间。超时后先刷新核对状态。校验通过也请另行备份重要文件。

## 开发者复测

在 Linux ARM64 主机按 [LKL 指南](../lab/README.md)配置宿主库后构建 `cargo build --release --locked --features embedded,lkl`，再执行 `tests/compare.sh target/release/canopy`。此测试使用新的临时卷，覆盖空文件、长度相同但内容不同、仅存储变化、错配 UUID、只读校验与恢复后的离线检查。

用 `tools/source-bundle.sh /path/to/new-output v0.6.1` 可从已提交的版本生成对应源码包。设置 `LKL_ARCHIVE` 为本地源码归档的绝对路径即可复用缓存。脚本核对 LKL 摘要并离线检查 Cargo 依赖。
