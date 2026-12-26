# Android 15 · ACK 6.6

将 [6.6.165 固定提交](https://android.googlesource.com/kernel/common/+/c0a5051a72853684b8d1badb447b68bed00a3f92/) 与 [Android 16 SDK 36 虚拟产品](../README.md)配对。分支名描述内核世代，桌面和用户空间仍为 Android 16。仅限隔离的 QEMU 实验，不是手机刷机包。

## F2FS 整盘快照对照

```bash
experimental/android/ack15/build.sh build/ack15-control control
export CANOPY_CVD_VENDOR="$PWD/build/cvd/vendor"
cargo run --locked --example avd -- --desktop f2fs SDK.zip build/avd66-f2fs build/ack15-control/obj
```

[五轮记录](../../../evidence/android/ack15-f2fs.json)验证 Android 挂载 F2FS、用户 0 的 DE 策略为 0x0a、Launcher3 和 CE 就绪、SELinux Enforcing 及正常卸载。宿主 Btrfs 在关机后创建整盘快照并由克隆启动，再次启动原盘仍能读回新版数据。软件 KeyMint 不能代表硬件封装密钥。

可用 `ACK15_ARCHIVE` 指定 Gitiles 源码归档。传入 `control-source` 仅核对并准备源码。6.6 使用 C 版 Ashmem 以及传统 genksyms。虚拟板没有对应的物理互连测试硬件。此配置移除源码中选择可写互连测试客户端的一条宏定义，不关闭普通 debugfs、ICC 或内核的警告检查。未涉及 Btrfs 和 F2FS 生产代码。两个变体的原始 6.6 内核启动警告保留在[基线核对记录](../../../evidence/volume-health.json)中，分别于 4 KiB 页和 16 KiB 页观察到。

## 实验原生路径

[完整 Android 16 用户空间与 6.6.165 的实测](../../../evidence/android/ack15-app.json)中，同一份 userdata 内有原卷 256、只读快照 257、从快照创建的可写子卷 258。原卷和克隆均能冷启动到 Launcher3 和解锁的用户 0。原卷的应用压缩策略从 Zstd 改到 LZO。克隆启动时恢复 Zstd，切到 Zlib 后再启动原卷仍为 LZO。应用私有镜像的 512 MiB 内容在各次启动前按 SHA-256 核对。未在设备上切换分区。

6.6 中的区段映射使用 block_start、orig_start 和位索引，直接 I/O 与缓冲路径在同一组较早的文件内实现，回写还使用页面接口。实验基于[已核对的 6.12 变更](../ack16/README.md)，还原其中 61 个文件的对应差异，单独处理 6.6 的映射引用计数、缓存分割、文件偏移、校验和、写回和目录接口。加密文件使用 COW，直接 I/O 请求走缓冲回退。不使用多设备、无数据校验和或真实硬件密钥。此磁盘格式只能作为开发试验。

```bash
experimental/android/ack15/build.sh build/ack15-native native
CANOPY_KVM_FOUR=1 experimental/android/edits.sh build/ack15-native/obj build/ack15-edits
experimental/android/repeat-writes.sh build/ack15-native/obj build/ack15-edits build/ack15-repeat 32
cargo run --locked --example avd -- --app branch SDK.zip build/avd66 \
  build/ack15-native/obj Canopy-0.3.0-arm64-v8a.apk \
  build/ack15-edits/target/aarch64-unknown-linux-musl/release/canopy
```

使用 `native-source` 可以只生成核验过的源树。可复用 `ACK15_ARCHIVE`、`ACK16_ARCHIVE`、`ACK_ARCHIVE`、`FSCRYPT_SERIES_REPO`，最后两项与 6.18 实验相同。整个流程会展开 6.6、6.12 与 6.18 三棵源树，需要额外磁盘空间。

### 接口与验证范围

- [九组文件操作](../../../evidence/android/ack15-edits.json)和[四核独立回归](../../../evidence/android/ack15-repeated.json)验证了截断、局部覆盖、散布写入、重挂载、快照和克隆。Android 优化标志仍不支持。
- [genksyms 结果](../../../evidence/android/ack15-symbols.json)列出对照的 16,868 个导出，16,830 项非零记录一致，38 项不同，新增 8 项，无缺失。将源码 android 目录下名为 abi_gki_aarch64 和以 abi_gki_aarch64_ 开头的列表放入单独目录进行核对，排除 .stg 类型模型。对照里匹配列表的 9,409 项中有 **22 项改变**。不能假定厂商模块能加载，不能与 6.12 的版本生成工具跨行比较。
- [五个结构](../../../evidence/android/ack15-layout.json)的大小与 52 个已有字段的偏移和位宽相同。这个有限的检查不能排除其他类型和行为上的兼容性问题。

```bash
mkdir build/ack15-lists
cp build/ack15-control/common/android/abi_gki_aarch64{,_*} build/ack15-lists/
cargo run --locked --example kmi -- build/ack15-control/obj/vmlinux.symvers \
  build/ack15-native/obj/vmlinux.symvers build/ack15-lists
python3 experimental/layout.py build/ack15-control/obj/fs/crypto/inline_crypt.o \
  build/ack15-native/obj/fs/crypto/inline_crypt.o
```
