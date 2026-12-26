# 不依赖手机内核的 Btrfs 私有卷

使用 [Linux Kernel Library 6.18](https://github.com/lkl/linux/tree/0c39b6fbf482c26421a8c5b5fa2a51e5a316110d) 的 `arch/lkl` 端口。每个命令启动一个本地进程，为一个普通文件建立 virtio 块设备，运行内核的 Btrfs 实现，再同步、卸载并退出。网络栈没有编入该内核。Android 宿主仍在使用自己的文件系统，镜像内部的挂载不会出现在宿主挂载表中。

## 在 Linux ARM64 上复现

需要 Linux 内核构建依赖、GNU Make、GCC、binutils、flex、bison、bc、Python 3、curl、Rust ≥1.89、btrfs-progs、jq。测试使用 ARM64 Gentoo，GCC 16 与 Rust 1.99。运行测试无需 root，不能用不可信的第三方镜像。

```sh
mkdir -p build
lab/fetch-lkl.sh build/linux-lkl
lab/build-lkl.sh build/linux-lkl build/lkl
lab/host.sh build/linux-lkl build/lkl build/host
export CANOPY_LKL_LIB="$PWD/build/host"
RUSTFLAGS="-C link-arg=-fuse-ld=lld" cargo build --locked --features lkl
tests/vault.sh target/debug/canopy
```

内核对象用 `-ffixed-x18 -mno-outline-atomics` 构建以兼容 Android arm64。交叉构建时，需要可用的 AArch64 GNU 工具链并设置 `CROSS_COMPILE`。Android 主机适配层另用 NDK 编译。对 Linux 和 Android 的库请分别设定输出目录。

## 手动试用

```sh
lab/mkimage.sh build/experiment.btrfs 512
cli=target/debug/canopy
img=build/experiment.btrfs
"$cli" vault "$img" init
"$cli" vault "$img" policy zstd
"$cli" vault "$img" sample 测试.txt
"$cli" vault "$img" snapshot 第一版
"$cli" vault "$img" status | jq
```

- `put 文件名` 从 stdin 导入，重名拒绝。明确使用 `replace` 才会替换。独立文件不超过 96 MiB，私有卷最多 256 个文件与 128 个快照。
- `export current 文件名` 从当前视图输出原始字节。传入快照 name 可从指定只读快照导出。`status [快照名]` 可列出其中的文件。
- `restore 快照名 UUID` 保留当前状态的只读快照，再创建可写克隆并用 RENAME_EXCHANGE 交换根。仅用于私有卷。使用 status 返回的 name 与 uuid，不能直接传入显示标签。
- `drop 快照名 UUID` 仅允许删除符合命名规则、UUID 匹配的只读快照。`remove 文件名` 只删当前视图中的文件。
- `policy zstd|lzo|zlib|none` 修改根目录的 compression 属性。none 清除显式属性，继承文件系统默认值。私有卷没有全局 compress 挂载选项。更改只影响后续写入的新文件。
- `stored` 按当前视图引用的文件区段求和，对内联数据计算有效载荷。这个数字不含树、元数据和外层镜像开销，不能当作删除快照可回收的空间。多个视图会共享区段。

私有卷文件没有额外的应用层加密。实际保护取决于宿主存储。请勿把同一镜像同时交给内核 loop、LKL 或其他读写者。宿主锁仅约束配合的进程。断电与卸载应用可能导致文件丢失，保留独立备份。

## 文件级操作与扩容

- `clone-file 源名 新名` 使用 FICLONE 创建共享区段的独立副本，拒绝覆盖。
- `recover-file 快照名 UUID 文件名` 只恢复一个文件。若当前已有同名文件，先保存恢复前的只读快照。
- `recompress 文件名` 在当前目录策略下重写内容。先创建安全快照并检查可用空间，写入新文件后逐字节比较，成功才原子替换。此操作需要额外空间，不对系统卷开放。
- 开启 `embedded` 特性时，`grow 1024|2048|4096` 将以 MiB 为单位的私有卷容量提高到指定目标。拒绝缩小。先扩大稀疏文件，再让单设备 Btrfs 使用新的上限。若中途失败，不截短外层文件，可重试同一目标。稀疏容量不代表宿主有足够的真实空间。
- `tests/embedded.sh` 需要 `cargo build --locked --features embedded,lkl` 生成的可执行文件。测试脚本只操作自己生成的临时目录。

## 跨版本磁盘格式

开发主机上 btrfs-progs 7.3 可能默认启用 block-group-tree。一次 Android 13 / 5.10 客体拒绝读写挂载，日志报告不支持的只读兼容位 0x8。对照超级块得到 compat_ro_flags=0xb，正常旧格式为 0x3。模板生成工具会显式排除这个特性，读取超级块验证兼容位，再发布新文件。修正后，连续 32 份 256 MiB 模板的 compat、compat_ro、incompat 依次为 0、0x3、0x361，5.10 正常挂载。这里的白名单只用于全新模板，不可用于判定长期使用的卷是否损坏。实际使用 Zstd 和 LZO 后会出现相应的其他合法特性位。

## 进程中断与低空间回归

在完成 ARM64 LKL 构建并设置 CANOPY_LKL_LIB 后，从仓库根目录运行

```sh
cargo test --locked --features fault-tests --test interruption -- --test-threads=1
```

这组测试只对新建的 Linux 宿主私有镜像生效。测试子进程在临时文件同步、文件改名、安全快照提交、候选子卷创建、根目录交换和交换持久化这六个时点分别退出，不运行正常卸载处理。重新打开镜像后检查数据完整性、快照版本、再次恢复以及 btrfs check。另测竞争锁和预留空间不足时能否保留旧文件。它模拟用户空间进程中断，不能代替电源故障或闪存断电试验。测试钩子不进入 Android 构建。

此外，分支历史测试依次改变四种压缩策略，创建 16 个历史快照、5 次恢复前的安全快照，再删除隔项历史，逐一核对保留版本。低空间测试在独立的 256 MiB 实验卷上逐步填充，以实际可用空间作为判断依据。Btrfs 的数据块组与元数据块组分配会影响剩余空间，因此不能假定每个新卷都可以装入固定数量的大文件。

## 快照对比和校验

在独立卷上，`compare <快照名称字段> <快照 UUID>` 验证只读身份后返回快照视图及 `comparison`。名称字段用 JSON 中实际的 name，界面标题在 label 内。同长度文件通过分块读取来比对，读错误会终止操作。旧版和当前版本各自的引用总量均可能重复计算 reflink 共享数据。`scrub` 请求只校验、不修复，将扫描数据量及错误分类放在 `scrub` 字段中。状态中的 `health` 提供文件系统几何、直接嵌套子卷数和单设备累计错误。
