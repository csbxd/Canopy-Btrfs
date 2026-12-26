# 仅供 QEMU 验证的 Btrfs fscrypt 实验

**严禁在真实用户卷上试用。** 这里的实验使用未合入本次核对的 ACK 基线的外部补丁，引入实验性磁盘格式与内核接口。它与默认 App 的私有卷、手机上测试的 5.10 内核完全独立。禁止将这些 Image 当成手机固件。此目录没有刷写工具。

[上游第七版系列](https://patchew.org/linux/20260513085340.3673127-1-neelx%40suse.com/) 由 Daniel Vacek 等提交，基于 Linux 7.1-rc3。源树锁定在 [fscrypt-v7 提交](https://github.com/dvacek/linux-btrfs/tree/e85358ef9fba88592cc92fd64e63e372decf6afc)。第一次运行压缩文件的快照读回时，客体报告数据校验错误，测试失败。参考树的适配补丁让缓冲压缩写入和已经编码的写入使用相同的标准 fscrypt 接口。没有关闭校验。修改后的结果见[原始状态字段](../evidence/experimental/upstream-v7.json)，不能当作未修改上游版本的测试结果。

## 如何复现

需要与 [内核实验](../kernel/README.md) 相同的环境，另需 patch、GNU tar 和 Rust 的 aarch64-unknown-linux-musl 目标。运行 `experimental/reference.sh build/reference`。该脚本要求指定目录不存在，会校验上游源码的 SHA-256，编译最小 ARM64 客体并启动完全隔离的 QEMU 测试。实验只生成一次性测试密钥，所有内容和输出均为合成数据。

## 判据

1. 真实 Btrfs 子卷挂在客体 `/data`。两组独立的测试目录使用 fscrypt v2，密钥仅在该次运行中存在。
2. 给新文件启用 Zstd，写入 4 MiB 重复样本。通过 Btrfs 区段字段确认所有区段同时带有加密和压缩标记。
3. 创建只读快照、修改活动版本、创建可写克隆。完全卸载再挂载，检查两个测试密钥均处于缺席状态，再分次装载，确认各自状态。
4. 比对活动文件、快照、克隆的内容，并断言向只读快照写入返回 EROFS。
5. 在另一份空目录独立测试手机所用的 IV_INO_LBLK_64 标志。该标志被此开发系列拒绝，结果是 EINVAL。标准策略成功不意味着手机策略可用。硬件封装密钥、实际 UFS 加密硬件及 KeyMint 未在此验证。

该方案仍不能直接替换 RMX3701 的 `userdata`。不要改掉现有加密参数来迁就实验分支。实验代码应只用于存储兼容性研究，禁止和手机当前挂载点或真实密钥混用。

## 两个 Android 实验树

| 参数 | 固定的 Android 内核基线 | 外部开发树 | 范围 |
|---|---|---|---|
| ack17 | [android17-6.18，6.18.39](https://android.googlesource.com/kernel/common/+/48a0ac47d03ce38abba8ab9322d634389ab8a71c/) | [v7，基于 Linux 7.1-rc3](https://github.com/dvacek/linux-btrfs/tree/e85358ef9fba88592cc92fd64e63e372decf6afc) | 回移到 ACK 6.18。适配单块读修复、写入校验位置、设备枚举与原有 DM 调用接口 |
| next | [android-mainline，7.3.0](https://android.googlesource.com/kernel/common/+/2b61eb911346e930d0453e4b405b52f6c17df1f1/) | [fscrypt-v8-wip，基于 Linux 7.4-rc3](https://github.com/dvacek/linux-btrfs/tree/aa4702c499b90b6efd7ba6095a9fc54be54634ec) | 前瞻对照。WIP 表示开发者正在修改的版本，不属于正式 GKI |

```bash
experimental/ack.sh ack17 build/ack17-crypt
experimental/ack.sh next build/next-crypt
```

为了便于核对，也可以指定第三个参数 `prepare-only`，只产生经哈希检查的源树。若已有源码压缩包和 Git 仓库，可以通过 `ACK_ARCHIVE` 和 `FSCRYPT_SERIES_REPO` 指向对应的固定版本。Rust 合并工具对上游 43 个提交的起止版本进行核对，生成临时合并结果，再应用本仓库的适配差异。每一份变更文件都必须匹配目标 SHA-256，验证通过之后才能应用和编译。不要把中间合并结果拿去构建。两个小补丁文件分别以合并后的中间树为基准，不能单独打到 ACK。

这些移植修改跨越文件系统、fscrypt 和块层接口，包含不稳定的磁盘格式，与任何量产机的 KMI 兼容性均未承诺。仅允许对可信的单设备合成卷作实验。不要用于 RAID、真实备份、量产镜像、真实用户密钥或实际 OTA 数据。可复现源码不等于测试已通过。运行结果以 [experimental 证据目录](../evidence/experimental) 中对应的 JSON 为准。

开发树的补丁归原作者所有并沿用 Linux 内核的许可。此处引用并锁定原始提交，仓库内维护差异和复现工具，未复制整个 Linux 仓库。应用使用的常规 LKL 代码与上述实验移植互相独立。

## Android 17 首轮实测

对 6.18.39 的实验移植已经在 QEMU 的 Btrfs /data 运行了 [双密钥、Zstd 和快照试验](../evidence/experimental/ack17.json)。32 个区段均带有 fscrypt 标记，总逻辑字节为 4,194,304，引用区段 131,072 字节。重挂载后检查密钥缺席和分步装载，再验证活动版本、只读快照和可写克隆。IV_INO_LBLK_64 策略设置返回 EINVAL。没有测试硬件封装密钥。

这个初始移植改变了跨子系统接口。与同一 ACK 提交的普通 Btrfs 实验内核对比，[导出符号核对](../evidence/experimental/ack17-symbols.json)显示 17,341 个基线导出中有 783 个的版本或元数据改变，另有 8 个新增。与该分支 ARM64 符号清单的并集相交，已有导出中 465 个改变。这个数字不是厂商模块失败数。比较使用同一编译环境与 QEMU 配置，额外开启 BTRFS_EXPERIMENTAL。不能直接拿这份实验内核替换任何设备的原有 GKI。

```sh
cargo run --locked --example kmi -- baseline/vmlinux.symvers experiment/vmlinux.symvers common/gki/aarch64/symbols
```

此工具只检查符号版本、类型和命名空间以及清单的重合度。仍应按 [Android 的 ABI 监测流程](https://source.android.com/docs/core/architecture/kernel/abi-monitor)验证结构、允许的变化和目标设备模块。

## 主线开发树对照

7.3.0 的 android-mainline 与 fscrypt-v8-wip 适配已通过同样的 [QEMU 测试](../evidence/experimental/next.json)，包括重挂载后独立装载两个临时密钥、确认 32 个加密 Zstd 区段、只读校验和克隆。设备所需的 IV_INO_LBLK_64 仍返回 EINVAL。另对 [6.18](../evidence/experimental/ack17-regression.json) 和 [7.3](../evidence/experimental/next-regression.json) 两份开发内核执行普通子卷和 F2FS 镜像回归，均通过。带补丁内核的空目录策略查询为 ENODATA，未移植基线的同一个查询为 ENOTTY。这是测试不同内核接口的重要对照。

## 保留原有接口的第二套实验

首轮移植改变了块层的公共配置结构和初始化函数。第二套仅用于合成单设备客体，保留原函数签名、块层配置结构和 DM 调用点。通过 [ACK 预留字段机制](https://android.googlesource.com/kernel/common/+/48a0ac47d03ce38abba8ab9322d634389ab8a71c/include/linux/android_kabi.h)存放按区段处理所需的状态。遇到未支持的加密硬件、硬件封装或多设备配置时，不把它们当成已验证的软件路径。方案没有改变原有设备的加密策略或降低检查要求。

这一版的第一次合成映射试验在读完成阶段发生客体错误，未采用该构建。将文件系统回调与原始请求的完成状态绑定后，重新编译并在全新映射上[重复三次通过](../evidence/experimental/ack17-api-mapped.json)，另有[不带映射的原生测试](../evidence/experimental/ack17-api.json)。仓库仅提供修正后的适配。它没有进入手机测试内核或 APK。

仍然要分别比较两种版本工具的结果。旧式 genksyms 根据预处理源码计算版本，预留字段展开的联合体也可能产生差异。对第一套使用的相同基线文件，这个版本的 [genksyms 对照](../evidence/experimental/ack17-api-genksyms.json)仍有 7,161 个已有导出的记录差异。不能因为使用了预留空间，就宣称模块二进制兼容。不要改写符号校验值、跳过版本检查或强行装载模块。

`experimental/compare-interfaces.sh build/dwarf-check` 将分别构建使用 DWARF、标准稳定模式和相同实验配置的 ACK 对照与改动内核，执行符号核对及两种客体试验。需要 libdw、libelf 开发头文件与充足的构建空间。传入第二个参数 `prepare-only` 可只生成两份源树并检查最终摘要。可参考 [Linux 模块 DWARF 版本机制](https://docs.kernel.org/kbuild/gendwarfksyms.html)。两个工具产生的版本值不能相互混比，必须比较各自同配置下的成对结果。

补充试验在同一加密目录内执行了 reflink，并对独立文件请求启用、读取和重挂载后复核 fs-verity 度量。当前各组结果的 additional_controls 字段分别记录这两项。7.1 与 7.3 对加密文件明确返回 EOPNOTSUPP，保留该限制。6.18 客体的成功不等于 APK 签名链已经验证。

DWARF 结构对照另需 Python 包 pyelftools。layout.py 读取两份真实的 inline_crypt.o，对比 bio、bio_crypt_ctx、blk_crypto_config、blk_crypto_key 和 fscrypt_operations 的大小、已有成员偏移及位域宽度，并单列新增成员。这项检查只覆盖五种结构。
