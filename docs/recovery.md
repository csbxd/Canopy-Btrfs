# Btrfs 接管虚拟 userdata 后的异常中断恢复

## 先保证已提交的数据能够重新打开

实验环境把整个 Android 16 的 `/data` 挂载在 Btrfs 上。这里只调整存储同步策略。继续沿用三套原有实验内核、平台的其他选项和已有文件系统检查。安装 APK 本身不会改变手机的挂载方式。

这是两种不同的日志。SQLite 使用 WAL 和 FULL 同步级别来提交数据库记录。Btrfs 默认可以把 fsync 所需的变更先写入 tree log，在下次挂载时恢复。早期虚拟产品在这一恢复步骤之后出现过 [SQLite 打不开文件](../evidence/android/sqlite-restart-failed.json) 的情况，虽然正常关机验证曾通过。

新建的原生虚拟产品从首次挂载开始就使用 [notreelog](https://btrfs.readthedocs.io/en/latest/ch-mount-options.html)，让 fsync 走完整事务提交。继续使用正常的写入屏障和挂载恢复流程。该策略旨在避免依赖这套实验移植中有问题的快速日志路径。它不会修复已经损坏的旧卷，也不会跳过重放旧盘中可能存在的日志。没有采用 `nologreplay`、`norecovery`、`nobarrier`、自动格式化或强制修复。代价是频繁 fsync 可能增加延迟和写入量。

## 如何判定成功

1. 在 Android 系统里创建有 256 行的 SQLite 数据库。提交版本一。再发起一笔把所有行改成 99 的事务，等写缓存溢出到 WAL。在事务尚未提交时创建整份 /data 的只读快照。
2. 再启动原卷，提交版本二，再写入未提交的 99。确认独立连接只能看到版本二，写连接仍然打开。结束一次性 QEMU 子进程，不请求正常关机。
3. 在原卷重启后、写入下一份测试标记前执行数据库完整性检查。256 个主键和每一条 4096 字节内容都必须匹配第二版。继续检查桌面、读写挂载、内核错误和正常卸载。
4. 从旧快照的克隆启动。校验打开前的 WAL 内容，读回版本一，写入第三版。最后切回原卷，必须保有版本二，快照仍然只读且内容未改变。

| 测试产品 | 正常关机 | 未正常关机 | 数据库和分支恢复 |
|---|---:|---:|---|
| [6.6.165](../evidence/recovery/ack-66.json) | 5 | 1 | 通过 |
| [6.12.122](../evidence/recovery/ack-612.json) | 5 | 1 | 通过 |
| [6.18.39](../evidence/recovery/ack-618.json) | 5 | 1 | 通过 |

上述记录使用发布 APK 0.4.0 中的卷管理程序创建系统快照。SQLite 负载来自虚拟 Android 的命令行程序。host_snapshot 为 false。重启时没有替换整盘，也没有复原元数据盘。这组测试只结束虚拟机进程，宿主页面缓存和存储设备仍在运行，不能视作真实断电。

按[实验产品构建说明](../experimental/android/README.md)准备对应的虚拟内核、图形文件、SDK 镜像和 Rust 测试程序。每次使用一个全新目录。

```bash
cargo run --locked --example avd -- --wal-restart branch SDK.zip build/restart \
  build/desktop/obj Canopy-0.4.0-arm64-v8a.apk \
  target/aarch64-unknown-linux-musl/release/canopy
```

要复查旧的快速日志路径，显式将首个选项换成 `--wal-treelog-control`。这是故障对照，可能无法完成启动。该工具不接受已有 userdata 盘、不连接手机。普通 Linux 下的[离线试用、回退和提交](continuity.md)另有独立验证。
