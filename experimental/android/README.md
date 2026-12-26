# Android 16 用户空间与整份虚拟 userdata

本实验在原生 ARM64 Linux 主机上用 QEMU/KVM 冷启动公开的 Android 16 AOSP SDK 测试镜像。Android 客体运行它自己的 init、fs_mgr、vold、软件 KeyMint 和 SELinux 策略。测试只使用现场创建的虚拟磁盘。整个过程没有接入真机或网络。

## 先跑原始 ext4 对照

这是一个完整虚拟块设备的快照实验。QEMU 将 Btrfs 子卷中的一个普通文件作为 userdata 块设备交给 Android。Android 内层看到的仍是 ext4。虚拟系统盘只读。元数据盘与快照分开放在两个不同的目录中，后续启动沿用原来的元数据盘。实际测试中没有导出密钥、关闭加密、修改安全策略或回退元数据盘。

1. 在 ARM64 Linux 主机上准备 QEMU 的 aarch64 系统模拟器、可用的 KVM、Btrfs 可写目录、btrfs-progs、e2fsprogs、unzip、GNU coreutils 和 Rust 工具链。建议留出 12 GiB 空间和 4 GiB 可用内存。QEMU 11.1 及当前测试配置按指定 MMIO 总线顺序识别 vda、vdb 和 vdc。
2. 从 [Android SDK 系统映像目录](https://dl.google.com/android/repository/sys-img/android/sys-img2-3.xml)取得默认 AOSP 版本的 [arm64-v8a-36_r02.zip](https://dl.google.com/android/repository/sys-img/android/arm64-v8a-36_r02.zip)。遵守相应 SDK 许可。程序验证整个 ZIP 的 SHA-256，仅接受这份固定版本。仓库不托管 SDK 镜像。
3. 在仓库根目录运行以下命令。第三个参数是需要新建的目录，必须位于 Btrfs 上。程序拒绝复用已有目录。

```sh
cargo run --locked --example avd -- ext4 /path/to/arm64-v8a-36_r02.zip build-android-test
```

启动虚拟设备后，通过 userdebug 系统的本地虚拟串口验证 shell UID、设备标记、文件加密、元数据加密、/data 实际挂载类型、文件的 SELinux 上下文和用户 0 初始化状态。测试文件在 /data/local/tmp 下。每轮均要求正常卸载 /data、关机并等待虚拟机退出。所有控制台和本地磁盘仅保存在 0700 的测试目录。请勿公开目录内容。测试结束后，可用 btrfs subvolume delete 先删除该测试目录内的 clone、checkpoint、active 三个合成子卷，再清理其余测试文件。

| 启动 | 磁盘 | 核验 |
|---|---|---|
| 首次 | 活动盘 | 初始化文件加密，写入版本一。关机后建立只读快照 |
| 更新 | 活动盘 | 读回版本一，写入版本二 |
| 复核 | 活动盘 | 读回版本二。关机后用只读快照创建可写分支 |
| 恢复 | 克隆盘 | 在同一份元数据盘下读回版本一 |
| 切回 | 活动盘 | 仍然读回版本二 |

[五轮实测](../../evidence/android/avd36-ext4.json)使用 SDK 提供的 6.6.66-android15 内核、Android 16 API 36 及普通测试目录。选择的是 Android 早期存储初始化作为验收点，未断言首解锁、工作资料或完整图形系统启动。通用 QEMU 没有 SDK Emulator 的全部图形与传感器服务，延长基线运行时观察到 SurfaceFlinger 无法获得 EGL 配置。记录里的 boot_completed_observed 和 ce_available_observed 只表示取样时的状态。

此处的虚拟密钥服务没有手机的 UFS 硬件封装及防回滚能力。镜像的原生 KeyMint 还会报告不支持 rollback-resistant key。不能将合成数据的旧版本读回外推到使用锁屏凭据、用户删除、密钥版本变化或 OTA 的生产场景。这个外层快照也没有消除密文的低可压缩性。
