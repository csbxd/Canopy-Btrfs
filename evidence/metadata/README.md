# 在合成的 dm-default-key 上验证

这里的结果是 ARM64 QEMU 内核实验，使用新建的内存文件和内核提供的标准 dm-default-key。与此前直接使用空白 loop 卷的对照独立，绝不使用手机中的密钥或数据分区。

- `rmx3701-layer` 使用与 RMX3701 临时启动相同的内核文件。外层 Btrfs 位于元数据加密映射上，客体的 /data 为内层 F2FS。内层两个目录使用独立临时密钥和 v2 优化标志。卸载后建立外层只读快照、移除并重建映射，再依次检查原始和克隆文件系统的内容。
- `ack17-native`、`next-native` 使用实验移植后的 Btrfs，直接挂在客体 /data。先创建只读快照和可写克隆，再完全卸载、移除并重建映射。内层 fscrypt 密钥由测试进程分次重装。核对活动版本、快照、克隆、Zstd 区段和加密标记。
- 其余 `*-layer` 是对应的 ACK 基线分层试验。结果必须包含 `dm_default_key_tested=true`。此标志只在移除并重新装载映射后完整通过了内容复核才会记录。

Rust 测试仅在带有指定标记且 PID 为 1 的全新测试客体中编译执行，使用固定目标名称。映射介质只能来自测试进程刚创建的普通文件，测试进程没有接受设备路径或密钥的参数。使用与内层不同的随机测试密钥和 4096 字节数据单元，按 Android 的 [dm-default-key 接口](https://android.googlesource.com/kernel/common/+/48a0ac47d03ce38abba8ab9322d634389ab8a71c/drivers/md/dm-default-key.c)装载。调用后清理临时密钥缓冲区，不在结果中输出密钥。

复现时，将 `tests/initrd.sh` 的第四个参数设为 `dm-layer`、`dm-layer16` 或 `dm-native-v7`。对应的内核必须具备 DM_DEFAULT_KEY、BLK_INLINE_ENCRYPTION 和软件支持，最后一个仅用于带开发移植的 ACK。此实验不包含真实 UFS 设备、硬件封装密钥、KeyMint、锁屏、生产 Android 框架或断电试验。成功无法消除这些限制。
