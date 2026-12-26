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

## 主机明确丢弃未刷盘的写入

常规虚拟机退出时，宿主缓存可能继续把数据写入磁盘。为区分这种情况，另在中断轮给 userdata 加入了 [Rust 块设备缓存](../examples/avd/cache.rs)。它只为当前测试目录新建的普通文件提供一次本地 Unix 套接字连接。没有外部监听端口，不需要系统 NBD 设备。其余轮次直接打开同一个文件，不用主机快照恢复。单独的 metadata 设备不参加故障注入。

缓存使用 [NBD 的固定新式协商和普通请求](https://github.com/NetworkBlockDevice/nbd/blob/master/doc/proto.md)，按 512 字节扇区记录。读请求先读持久副本再叠加脏扇区。已完成的 FLUSH 持久化全部先前的普通写入。FUA 写入只同步它覆盖的范围，不会把此前其他尚未刷盘的数据误判为已提交。语义参考 [Linux 块层缓存说明](https://docs.kernel.org/block/writeback_cache_control.html)。本组虚拟设备的写缓存开启，discard 和 write-zeroes 不参与测试。

SQLite 写连接报告未提交的 99 且其他读连接仍见版本二后，开始等待第一个至少有 16 KiB 待刷盘的 FLUSH。另发起一次独立测试文件的写入和 fsync 来推动 I/O。也可能先遇到并发 Android 写入的 FLUSH。测试不请求全局 sync。这个 FLUSH 不回复成功，在此边界结束客体，下一次挂载只看到持久化结果。

- `--cache-loss` 丢掉全部未刷盘扇区。只有确实丢弃了与持久副本不同的扇区，测试才有效。
- `--cache-partial` 按块地址依次枚举发生变化的 4 KiB 区域，仅持久化偶数序号的区域，丢掉其余。两类都必须非空。它模拟部分写入先落盘，没有模拟单个扇区内部撕裂。

把上文命令中的 `--wal-restart` 换成相应选项即可。每次仍须验证用户 0、桌面、256 行内容、SQLite 完整性、只读子卷及克隆回切。记录中 pending_bytes 是尚未完成同步的缓存扇区总长度。lost_sector_bytes 只统计实际不同且被丢弃的扇区总长度。该计数覆盖整个虚拟 userdata，不能用来推断某个数据库丢失了多少字节。

### 三条内核分支的对照

六块新盘，六次未完成的 FLUSH，全部通过原卷重启、数据库内容和克隆读回。每一行展示一次具体运行。负载和调度会改变被中断的写入数量。

| 内核 | 持久化模型 | 已完成 FLUSH | 待刷盘字节 | 中断时先写入的不同扇区字节 | 丢弃的不同扇区字节 |
|---|---|---:|---:|---:|---:|
| [6.6.165](../evidence/recovery/cache-66-loss.json) | 全部丢失 | 348 | 184,320 | 0 | 115,712 |
| [6.6.165](../evidence/recovery/cache-66-partial.json) | 部分落盘 | 322 | 446,464 | 194,048 | 201,216 |
| [6.12.122](../evidence/recovery/cache-612-loss.json) | 全部丢失 | 320 | 180,224 | 0 | 162,304 |
| [6.12.122](../evidence/recovery/cache-612-partial.json) | 部分落盘 | 335 | 274,432 | 132,608 | 136,704 |
| [6.18.39](../evidence/recovery/cache-618-loss.json) | 全部丢失 | 312 | 163,840 | 0 | 126,976 |
| [6.18.39](../evidence/recovery/cache-618-partial.json) | 部分落盘 | 344 | 278,528 | 97,280 | 103,936 |

未改变内容的扇区不计入最后两列。测试全程以实际挂载的读写子卷和同步选项为准。该验证不包含 UFS 固件、电源管理、控制器故障或物理掉电。

## 让试用卷只启动一次

默认策略先尝试恢复当前卷的最新已提交内容。启动一份旧快照是独立的试用操作，不应无条件用旧版覆盖当前数据。以下是 Android 16 虚拟产品的原生子卷试验。

本模式给测试版虚拟产品同时提供两份 fstab，只有 /data 的 subvol 选项不同。日常启动显式指定 `@userdata`，试启动显式指定 `@canopy-trial`。Android 按 [fstab_suffix 选择挂载描述](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/fs_mgr/libfstab/fstab.cpp#553)。两个描述都在同一只读系统盘中。客体内的工具核对子卷归属、快照只读属性及 UUID，既不改默认子卷，也不在使用中交换 /data。

这次由 QEMU 主机模拟引导器的一次性选择。它先消耗请求并将目录同步到磁盘，再启动虚拟机。因此即使 Android 没有机会发送回调，下一次启动也回到原卷。在真实设备上还需要相应的引导器或挂载前组件，不能指望一款 APK 在系统尚未启动时处理这个请求。

| 启动 | 子卷 | 观察 |
|---|---:|---|
| 第 1 至 3 次 | 256 | 用 0.4.0 发布 APK 生成样本和快照 257，原卷更新到 LZO 与数据库版本二，生成克隆 258 |
| 第 4 次 | 258 | 已挂载且读到旧文件，在桌面完成前中断，无客体回调 |
| 第 5 次 | 256 | 读回原卷 LZO 及版本二。保留上次失败卷为 @failed-boot，从只读快照重新生成 259 |
| 第 6 次 | 259 | 进入桌面，读到 Zstd 和版本一。改为 Zlib 与版本三后中断 |
| 第 7 次 | 256 | 再次读到 LZO 和版本二，两个中断卷都保留，初始快照仍在 |

[6.6.165](../evidence/recovery/trial-66.json)、[6.12.122](../evidence/recovery/trial-612.json) 和 [6.18.39](../evidence/recovery/trial-618.json) 均完成上述七次启动。逐轮记录包含每次真实挂载、应用与数据库状态。没有主机磁盘替换操作。除第 4 次在打开应用前中断，其他启动均检查 Launcher3 和已安装 APK 摘要，并核对打开应用之前与停止应用后的 512 MiB 镜像版本关系。

```bash
cargo build --release --locked --features guest --target aarch64-unknown-linux-musl
cargo run --locked --example avd -- --trial-recovery branch SDK.zip build/one-shot \
  build/desktop/obj Canopy-0.4.0-arm64-v8a.apk \
  target/aarch64-unknown-linux-musl/release/canopy
```

## 同一份 Android userdata 连续中断 12 次

[逐轮结果](../evidence/recovery/consecutive.json)把两种未刷盘故障交替注入同一份数据盘。三个内核使用相同的 Android 16 用户空间，从 6.6 开始，按 6.12 → 6.18 → 6.6 的顺序重复四遍。每个内核都经历两次丢弃全部未刷盘扇区和两次部分落盘。启动时先核对上一次的 SQLite 提交，再允许写入下一版。下一笔操作把所有行改成 99，但在提交前中断。应用本身使用正式的 0.4.0 APK。

- 从版本一开始，实际提交版本二至十三。12 次重启都读到了上次最新提交的版本，每次核对主键、256 行内容和完整性检查结果。没有把 99 当作有效版本。未从主机副本恢复。
- 中断的 12 轮都核对应用 512 MiB 私有卷仍与首次操作后相同。完成第十二次恢复后，用原卷写入 LZO 设置。切到最初的快照克隆可读到数据库版本一和 Zstd，独立改为版本三和 Zlib。切回原卷仍为版本十三和 LZO。
- 共启动 17 次，包括 12 次受控中断和 5 次正常关机。该流程测量已知测试写入的恢复，不保证其他并发服务、任意应用或真实手机断电时都能恢复。

```bash
cargo run --locked --example avd -- --cache-cycle branch SDK.zip build/cache-cycle \
  build/ack15-native/obj Canopy-0.4.0-arm64-v8a.apk \
  target/aarch64-unknown-linux-musl/release/canopy \
  build/ack16-native/obj build/desktop/obj
```
