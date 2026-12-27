# Android 应用 UID 回归测试

## 双卷容量页复测

仅使用已匹配的 RMX3701 和独立的测试包名。先按 [App 构建说明](../../app/README.md)编译正式应用，再单独构建测试包。这个测试包没有主应用入口，只运行容量页，既不访问正式版数据，也不创建镜像。需要一个事先未安装该测试包的设备。只移除本次安装的测试包。

```bash
tests/android/build-capacity.sh build/capacity-qa build/arm64
adb -s "$SERIAL" install -t build/capacity-qa/Canopy.apk
adb -s "$SERIAL" shell am instrument -w io.github.csbxd.canopy.splitqa/io.github.csbxd.canopy.CapacityProbe
```

本次回归在可预览 512 GiB 以上的设备进行。测试会派发触摸事件，检查端点、四个预设、加减、整数输入、空值和越界，保存并重新打开 256 GiB 草案，再检查清除和超限保护。测试图只绘制该测试包的界面，保存在其应用目录内。详见[核验摘要](../../evidence/device/rmx3701-app-v5.json)。正式包另外检查覆盖升级、冷启动和容量页视图树。

## 原有卷管理功能复测

`build-fixture.sh` 从应用源码另建可调试的测试包 `io.github.csbxd.canopy.fixture`，测试代码不会进入发布版。测试使用新的私有卷、固定样本和程序自己的视图树。它不调用 su，不读取发布版数据，不拍摄通知栏或其他窗口。需要已按 [App 构建说明](../../app/README.md) 配置签名变量并生成两个 ARM64 辅助程序。

```bash
tests/android/build-fixture.sh build/fixture build/arm64
adb -s "$SERIAL" install build/fixture/Canopy.apk
adb -s "$SERIAL" shell am instrument -w io.github.csbxd.canopy.fixture/io.github.csbxd.canopy.Probe
```

成功时输出 `canopy=PASS` 及 instrumentation code -1。样本覆盖 Zstd、LZO、reflink、重写压缩、快照、单文件恢复、整卷恢复、扩容、逐字节对比、设备计数、Scrub 以及四个页面。脚本只接受全新的 fixture 数据目录，拒绝在发布包中运行。生成的六张界面图可在卸载测试包前提取。

```bash
for page in overview files snapshots compare pair device; do
  adb -s "$SERIAL" exec-out run-as io.github.csbxd.canopy.fixture cat "files/qa/$page.png" > "build/$page.png"
done
adb -s "$SERIAL" uninstall io.github.csbxd.canopy.fixture
```

0.4.0 增加了拒绝删除已保留快照、双快照顺序交换、批量压缩和四种 Btrfs 流导出。程序在测试包自己的非导出内容提供方内使用真实文档 URI 写入，不操作系统选择器。屏幕未进行显示布局时，测试可按设备可用尺寸显式布局测试视图，再绘制到位图。该模式在记录中标为 measured app view。

将四个文件传给 [接收测试](../../docs/send.md) 时，先在卸载测试包前执行以下命令。

```bash
mkdir build/fixture-streams
for name in v1-full v1-delta v2-full v2-delta; do
  adb -s "$SERIAL" exec-out run-as io.github.csbxd.canopy.fixture \
    cat "files/streams/$name.btrfs" > "build/fixture-streams/$name.btrfs"
done
```
