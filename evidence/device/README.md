# RMX3701 原生测试记录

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
