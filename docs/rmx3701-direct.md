# RMX3701 系统 /data 直挂 Btrfs 的成本

**当前不能按要求直接切换。** 目标是让 Android 本身在物理 userdata 的原有平台映射上直接挂载 Btrfs。内层 F2FS、loop 文件、App 私有卷、单独命名空间和电脑转交的镜像均不计入验收。真机本轮只读，未格式化、未改挂载表、未改变安全或加密设置。此前的[机内恢复结果](../power/README.md)不能代替这次验收。

## 建议先决定是否值得继续

以下按一台手机、当前固件、保留原保护、已有测试内核和恢复代码估计。工程师熟悉 Android 存储和 Linux 文件系统，具备可交付的 ROM 构建输入、对应内核源码和回退条件。允许清空手机，故不估算无损搬迁。单价取 2,000 元人民币每人日以演示算法，不是报价、市场调查、模型额度或实际已支出费用。

| 交付条件 | 累计人日 | 示例人工预算 |
|---|---:|---:|
| 找出决定能否立项的技术条件 | 5–10 | 1–2 万元 |
| 真机系统 /data 首次直接挂载并可用 | 80–175 | 16–35 万元 |
| 再做到真实分区非正常重启后机内自动恢复 | 135–295 | 27–59 万元 |

三个数字逐级包含，不能相加。按每人月 20 个工作日，最终约 6.75–14.75 人月。并行人员并不能等比缩短硬件联调时间。未包括设备、实验室、物理断电装置、正式认证、跨机型支持和未来 OTA 的维护费用。当前证据也不足以给出手机实际吞吐、压缩率、续航或写放大的数字。

第一阶段应明确能否在不降低现有要求的前提下完成适配，以及是否有与原机匹配、能构建和回退的 ROM 输入。必须证明现有硬件策略、Btrfs 共享区段、压缩写入和快照可同时满足所需语义。若只能依赖更改原有保护、非兼容的厂商内核或无法交付的系统组件，就停止投入。**5–10 人日是给这一决策的预算，不保证 10 天内给出可开机版本。** 只要必需的兼容工作仍暂缓，后两项就是条件估算，不存在已承诺的交付日期。

可在仓库根目录执行 `cargo run --locked --example direct_report -- Canopy-Direct-Cost.html` 生成离线计算器。它允许修改人日单价、查看每个阶段、逐分支展开三个文件系统的核对结果。输出文件必须尚不存在。

## 增量工作量

| 工作包 | 低至高估算，单位为人日 |
|---|---:|
| 必要条件、ROM 输入和回退评审 | 5–10 |
| 文件级加密与现有硬件接口的兼容 | 45–100 |
| 5.10 上的文件验证及厂商模块兼容 | 10–20 |
| 厂商 fstab、fs_mgr、vold 和 recovery 的存储路径 | 15–30 |
| 实际系统分区首启、用户登录、应用安装与重启 | 5–15 |
| 持久选卷、普通异常重启和未确认试用回退 | 15–35 |
| 配额、文件名、多用户和存储行为收尾 | 15–35 |
| 低空间、反复中断、更新检查点与救援回退 | 25–50 |

[估算输入](direct-effort.json)中给出了每项的完成条件。只问文件级加密兼容一项，估计约 45–100 人日，示例成本 9–20 万元，已包含在首启合计中。低值假定现有代码能复用、厂商组件无阻断、存储策略可以保持。高值考虑多轮内核和 Android 联调。实物硬件不支持时，成本可能超过区间或无法交付。此前完成的内核编译、原生 Btrfs 驱动、App 和试用卷控制器不按从零开发计费。

## 为什么不能换一个 GKI 直接解决

`fscrypt` 是 [Linux 文件系统共享的框架](https://docs.kernel.org/filesystems/fscrypt.html)，由各文件系统接入。Android 对[文件级加密](https://source.android.com/docs/security/features/encryption/file-based)和[硬件封装密钥](https://source.android.com/docs/security/features/encryption/hw-wrapped-keys)有公开约定。不是欧加独有，具体设备是否采用相同的硬件选项则各异。通用框架在内核中开启，不代表 Btrfs 自己已经接入。`fs-verity` 提供文件内容验证，也不能替代目录加密策略。

本次重新读取 [Android 内核官方分支](https://android.googlesource.com/kernel/common/+refs)，固定 Android 11 至 18 共 11 对版本分支及对应 LTS 分支，另含 android-mainline。这里说的是 23 个源码分支，没有把每个分支都称作已上市或已认证的 GKI 镜像。

| 检查项 | ext4 | F2FS | Btrfs |
|---|---:|---:|---:|
| arm64 gki_defconfig 显式启用 | 23 / 23 | 23 / 23 | 0 / 23 |
| 找到 fscrypt 注册 | 23 / 23 | 23 / 23 | 0 / 23 |
| 找到 inlinecrypt 选项 | 23 / 23 | 23 / 23 | 0 / 23 |
| 找到 fs-verity 注册 | 23 / 23 | 23 / 23 | 15 / 23 |

[逐分支结果与源码行号](../evidence/direct/ack-interfaces.json)覆盖 5.4 到 7.3。Btrfs 在这批分支中从 5.15 起可见 fs-verity 注册，7.3 也未见所需的 fscrypt 注册。核对范围为各驱动的 super.c，另扫了 Btrfs 源码树的注册和策略符号。它是源码证据，不证明所有厂商改版都缺失同一接口。Android 的[文件系统支持说明](https://source.android.com/docs/core/architecture/android-kernel-file-system-support)和[模块接口范围](https://source.android.com/docs/core/architecture/kernel/stable-kmi)也说明了生产使用约束。RMX3701 现用 5.10 的厂商模块不能假定与较新的 GKI 直接兼容。

上游[第七版实验系列](https://patchew.org/linux/20260513085340.3673127-1-neelx%40suse.com/)和另一个开发分支分别与本机 5.10.276 源码做了逐文件只读检查。下表表示每套系列从起点到终点的汇总差异，两套不能累加。

| 系列 | 提交 | 变更文件 | 原路径缺失 | 现有文件上下文不符 | 现有文件能直接套用 | 新文件 |
|---|---:|---:|---:|---:|---:|---:|
| v7 | 43 | 57 | 11 | 41 | 3 | 2 |
| v8 开发中 | 43 | 55 | 10 | 40 | 3 | 2 |

[逐文件数据](../evidence/direct/port-surface.json)只计算文本适配难度，不用改动行数推导工时。此前的[6.18 实验结果](../evidence/experimental/ack17.json)与[7.3 实验结果](../evidence/experimental/next.json)都显示手机所用优化标志被拒绝，错误为 EINVAL，且没有真机硬件验证。本轮只评估范围，未应用上述补丁。

## 真实设备的验收

[现场记录](../evidence/direct/rmx3701.json)显示 init、vold、system_server 和 Zygote 均看到可写 F2FS。挂载源为名为 userdata 的映射，其唯一底层设备为 sda14，覆盖 1,004,885,045,248 字节。运行内核已注册 Btrfs。厂商 init.target.rc 第 136 行调用 fstab.qcom 的晚挂载，只有一条有效数据分区记录，类型为 F2FS。系统 init.rc 第 1252 行要求安装目录策略相关的系统能力，第 1653 行初始化用户，另有 30 处目录创建指令标记 Require。上述计数是配置指令数，不代表每次开机都实际执行了全部分支。

还有和加密无关的存储差异。当前 ROM 指定 `checkpoint=fs`、`quota` 和 `fscompress`，打开了外部存储大小写折叠属性。原机对应 Btrfs 源码在 `fs/btrfs/ioctl.c` 第 433 行拒绝非零项目 ID。固定版本 AOSP 的[格式化程序](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/fs_mgr/fs_mgr_format.cpp#193)只分派 ext4 与 F2FS，[文件系统检查点路径](https://android.googlesource.com/platform/system/core/+/68be0c2c0006a0740d0b1809abe4717308f90d15/fs_mgr/fs_mgr.cpp#1209)和[提交操作](https://android.googlesource.com/platform/system/vold/+/11760521a2e86389c56620ec50e780e8b17e40ca/Checkpoint.cpp#223)有 F2FS 专用行为。这些源码是参考实现，不等同于厂商二进制。保留自动格式化兜底时直接改格式，可能把原生卷误认作需要重建的数据分区。

实机检查只读系统公开配置、挂载和设备拓扑，不创建文件系统、不改挂载、不读取密钥或用户文件。需要现有已授权的 ADB 会话能读取各进程的挂载信息。返回 0 表示本机观测到直接挂载，2 代表没有达到要求，1 代表无法完成核验。返回 0 本身不证明崩溃恢复已通过。

```bash
cargo run --locked --example system_data -- "$SERIAL"
cargo run --locked --example ack_interfaces -- --fetch ./audit-cache/direct
cargo run --locked --example port_surface -- "$LOCAL_SERIES_GIT" "$OEM_SOURCE_ROOT"
```

第二条命令复核[固定提交](../tools/direct-refs.json)，只下载公开源码。第三条只读本地已有的开发系列 Git 对象及 OEM 内核源码根，不获取远端分支，不修改工作树。代码见 [system_data.rs](../examples/system_data.rs)、[ack_interfaces.rs](../examples/ack_interfaces.rs) 和 [port_surface.rs](../examples/port_surface.rs)。

在直接挂载成立、屏幕修复模块能恢复、普通用户可以进入系统并正常读写之前，不进行整机异常重启。后续验收必须用同一真实卷，比较重启前后已同步的应用数据、原始子卷与快照，核对开机恢复在放行使用者前完成。电脑不得转交数据或触发恢复，意外中断的保留范围要与正常重启分开记录。
