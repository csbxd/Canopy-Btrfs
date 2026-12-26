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
