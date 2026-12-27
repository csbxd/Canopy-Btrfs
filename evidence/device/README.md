# RMX3701 原生测试记录

## 当前双卷实测

[五次启动、实际滑块调整及非正常重启](rmx3701-dual.json) · [只读块设备演练](rmx3701-raw-map.json) · [只读内核前置测量](../dual/rmx3701-early-readonly.json) · [使用边界](../../docs/rmx3701-dual.md)

## 早期容量规划版本

[0.5.0 原位升级和规划页](rmx3701-app-v5.json) · [F2FS 映射与尾段计数](rmx3701-split.json) · [双卷实现条件](../../docs/rmx3701-split.md)

两组记录分别对应应用回归与只读采样。既未调整物理分区，也没有运行新的独立卷实验。下文为较早的内核测试。

## 历史测试环境

- Android 16，API 36，厂商 API 32，SM7475，4 KiB 页。原内核 `5.10.276-android12-9-o-ds` 未启用 CONFIG_BTRFS_FS。活动 `/data` 是 F2FS，含 FBE v2、inlinecrypt_optimized、wrappedkey_v0、元数据加密、quota、checkpoint=fs 和 fscompress。
- 以设备对应的 5.10.276 本地构建树重新构建内建 Btrfs 与 POSIX ACL。对比 7,297 个内核导出符号，缺失、改变和新增均为零。对 838 个厂商模块的 3,027 个不同内核依赖执行静态版本核对，不匹配为零。
- 先测试 QEMU，再一次性从 RAM 启动，保留原有 ramdisk。Android 完成启动，用户 0 CE 可用，SELinux 为 Enforcing。启动后 517 个模块名称集合一致。重新读取的内核配置与编译结果相同。活动引导分区前后的 SHA-256 相同。手机上的屏幕修复服务在启动后正常运行。
- 宿主 `/data` 始终是原来的 F2FS。测试使用私有挂载命名空间里的 256 MiB 空白镜像，测试挂载路径见 [JSON](rmx3701.json)。未修改 fstab 或清空分区。

## 一次失败和修正

本机默认 512 B 循环设备设置下，连只读探测超级块的请求也返回 EIO。使用独立空镜像复测，同样失败。在支持 LOOP_CONFIGURE 的 Android 内核上，改为一次配置 4096 B 逻辑块、直接 I/O 和自动释放，测试通过。Android [libdm 的实现](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/fs_mgr/libdm/loop_control.cpp) 也使用 4096 B 块与直接 I/O。该对照同时改变了几个设置，无法单独归因于其中一个。未放宽 SELinux。

## 结果解读

- 只读快照写入返回 EROFS，修改活动文件后仍能读取旧内容。可写克隆、快照删除、卸载再挂载均通过。嵌套子卷中的文件未进入父快照。
- 对每种策略单独新建 4 MiB 重复文本。未压缩时引用 4 MiB 数据区段，Zstd、LZO、Zlib 各为 128 KiB。另一组循环 251 个字节值的输入即使指定 Zstd 也占 4 MiB。Btrfs 可能跳过压缩，不能把测试文本的结果当作整机预期收益。
- fscrypt 策略查询和启用 fs-verity 均返回 ENOTTY。设置项目配额 ID 及 casefold 位返回 EOPNOTSUPP。证据限于这台测试机和这份镜像。
- 卸载后将测试镜像复制回主机，两端摘要一致。btrfs-progs 7.3 的只读检查报告 `found 8994816 bytes used, no error found`。原始镜像不公开。

## 重复只读检查

项目根目录运行 `cargo run --locked --example device -- "$SERIAL"`。参数必须是已经授权、明确指定的唯一 ADB 目标。Rust 工具读取内核版本、/data 的文件系统类型、少量公开属性、可见配置项和经筛选的挂载标志，不调用 su，不读取裸分区，不输出序列号或密钥。它不会重启、修改设备或申请新权限。运行前确认正确的设备和授权来源。

[临时内核上的真实输出](temporary-kernel.json)同时显示 Btrfs 驱动已加载和系统卷为 F2FS。未授权环境可能读不到 fstab 或 config，工具会保留缺失状态。可见的备选 fstab 行不一定都处于活动状态。报告中的待核对项不能当作自动迁移许可。

## 挂载前恢复的后续测试

[真机 12 次临时启动的完整记录](rmx3701-startup.json)与上面的 Android 运行时小镜像实验分开。新的入口使用独立附加 CPIO，原始 ramdisk 文件仍然逐字节保留。详见[时序、交接方式和适用范围](../../docs/rmx3701-startup.md)。

## 后续机内恢复试验

[四次非正常重启与五次机内自动恢复记录](rmx3701-autonomous.json)覆盖一次临时内核写入后由 App 读取，以及安装已测 boot_a 以后的三次原生驱动恢复。全部测试使用独立文件。[使用说明](../../power/README.md)区分测试卷与系统 F2FS。
