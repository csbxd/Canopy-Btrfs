# Canopy · Android 上的 Btrfs 实验室

研究 Android GKI 上的 Btrfs 快照、透明压缩与整卷 `userdata` 接管。项目保留两条独立的验证路径，一条在应用私有磁盘镜像内运行真正的 Btrfs，另一条用带 Btrfs 的 ARM64 内核验证原生子卷与挂载行为。

**目前没有可用于生产设备的整卷迁移工具。** 现有 Android FBE、硬件封装密钥、升级检查点和存储配额都需要逐项验证。清空数据或只替换 fstab 无法补齐这些接口。请勿用本项目格式化手机分区。

## 可以复查的证据

- [分支对照表](evidence/ACK.md) 覆盖 Android 11 到 Android 17 的九条 ACK 分支，另列 android-mainline。每个源码链接固定到提交。
- [内核核对结果](evidence/ack-audit.json) 包含 arm64 配置项、源码摘要和匹配位置。6.1 起出现的文件名辅助代码不能证明 Btrfs 已注册 fscrypt 加密操作。
- [Android 16 用户空间索引](evidence/aosp-index.json) 指向 init、fs_mgr、vold、installd、recovery 和 SELinux 对应的源文件与行号。
- [实验配置](kernel/btrfs.config) 仅供自建测试内核使用。系统可挂载 Btrfs 并不意味着 Android 可以安全地把它用作 `/data`。

## 复跑源码核对

依赖 Python 3、curl 和访问 android.googlesource.com 的网络。下载内容存入本地缓存。工具只读取公开源码，不连接手机。

```sh
python3 tools/ack_audit.py audit-cache/ack audit-results
python3 tools/aosp_audit.py audit-cache/android16 audit-results
diff -u evidence/ACK.md audit-results/ACK.md
```

[refs.json](tools/refs.json) 固定本次研究的源码版本。核对工具检查指定的 gki_defconfig 和 fs/btrfs 目录，不能代表所有厂商内核或所有构建变体。变更版本时请使用新缓存目录。

## 许可与数据

项目原创代码按 [GPL-2.0-only](LICENSE) 发布。第三方源码遵循各自许可证。仓库不收录个人分区镜像、设备序列号、应用数据、签名私钥或手机上的第三方模块。快照与源数据共享介质，重要文件请另外备份。
