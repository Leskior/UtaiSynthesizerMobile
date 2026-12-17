# Android 当前交接（2026-11-03）

当前本地开发版本为 **0.12.4.3 / 12009**。本轮更改了「更多」的导航，修复空编曲页与「更多」页的多余滚动，并改善画笔试听与工程播放。每项修复的实现和验证见 [0.12.4.3 开发记录](ANDROID_DEVLOG_0.12.4.3.md)，GitHub 发布文案见 [0.12.4.3 发布草稿](releases/v0.12.4.3.md)。后续每项修复完成时同步更新这两份记录。

2026-12-01 本地修复：帮助与社区/更新下载的外部链接已改用 Android `ACTION_VIEW`，失败显示提示并记录日志。源码修订为 0.12.4.2 / 12008，全前端 381 项通过、4 跳过，ARM64 独立 ReleaseCheck 构建与静态检查通过。当前无连接设备，跳转待真机验证；原发布私钥已从 Windows 应用包重定向目录找回、验证并恢复，另有 D 盘备份，正式构建已加历史证书检查。见 [链接修复记录](ANDROID_EXTERNAL_LINKS_2026-12-01.md) 与 [签名恢复记录](ANDROID_SIGNING_RECOVERY_2026-12-01.md)。以下 0.12.4.1 为已发布版本历史。

恢复后已用原证书构建正式包 `releases/UtaiSynthesizer-0.12.4.2-arm64-v8a-release.apk`（26,972,109 字节；SHA-256 `31c46f29006a86bbc9837b74655294f86b02253b126089f380febd47588c5eba`）。包名 `com.utaisynthesizer.app`、原证书与 versionCode 12008 核对通过，可供旧正式版覆盖更新；未发布到 GitHub、未真机安装。

0.12.4.1 发布内容：图标安全区、启动更新检查、下载状态、推理修复和触摸审计，并新增 [人声渲染进度](ANDROID_RENDER_PROGRESS.md)。正式包 versionCode 12007，SHA-256 `9acd477fc2b5b7c6510128b87419603d999140ab7fcfe9d5dc7b2927e492ce53`，见 [版本说明](releases/v0.12.4.1.md) 与 [Release 记录](ANDROID_RELEASE.md)。以下旧包测试保留原版本、散列与设备身份。

## 产品决策

本轮下载进度、逐文件状态、慢速日志分析、XNNPACK 线程配置和自动音高错误复现见 [性能与下载记录](ANDROID_PERFORMANCE_2026-11-03.md)。此前未发布的 0.12.5 为历史验证检查点；当前统一为 0.12.4.1，构建与真机交互结果见 [触摸审计](ANDROID_TOUCH_AUDIT_2026-11-03.md)。原生 ARM64 手机四轮短谱 RVC、CPU 遥测及 WAV/日志导出已实测，见 [真机渲染记录](ANDROID_PHONE_PERFORMANCE_2026-11-03.md)；没有旧版同机对照，整曲提速仍未量化。

本 fork **只开发 Android**，不维护桌面产品兼容。主目标 `arm64-v8a`；Android x86_64 产物待 ARM64 完成验收后清理，Windows 工具链继续用于交叉编译。

用户明确舍弃 Python、手机本地训练，以及必须依赖 Python 的功能。优先保留 ONNX、完整 UTAI ZIP 和预提取 NPY；原始 PyTorch 权重与 FAISS 索引转换不在手机执行。

## 本轮结果

- 已新增并构建正式签名 Release（25.67 MiB），优化 Rust/R8、关闭调试，配套签名保管与备份工具；独立包名设备检查通过，原 Debug 数据保留。正式产物、hash、证书和具体边界见 [Release 构建记录](ANDROID_RELEASE.md)。下方“当前安装包”保留此前 UI Debug 身份，仍是用户当前安装版本。

- 手机界面已重做：竖屏底部导航/全屏编辑器，横屏侧栏，平板与宽屏分屏；资源、设置和日志为整页，参数与菜单使用可滚动弹层。新增触摸浏览/编辑、轨道设置、节点点按添加及键盘缩小视口保护，详见 [手机 UI 与验证](ANDROID_MOBILE_UI.md)。APK 使用根目录音符图标，UTAI 标识右下方显示真实版本号。

- 新 Kotlin 系统文档桥接：打开、多选、另存为、目录选择、真实文件名、实际授予权限的长期授权；取消返回空选择。
- 工程保留原 URI；普通保存写回原文档，丢失授权/只读/文件删除后另存为，取消不清 dirty。后端 URI 存在检查也改为查询真实文档。
- ONNX/JSON/NPY 同次选择放在同组缓存目录，保留 basename，拒绝重名。分离导入先解析配置，复制失败回滚本次创建文件，用户自定义名称的模型从 JSON 读取架构。
- FFmpeg 补 WAV muxer、常用输入容器和解码器。私有、按 ABI 与二进制 hash 隔离的诊断执行真实编码→解码→48 kHz 重采样，仅全成功写 passed。
- 两款已有 ONNX 的 MDX-Net Karaoke 模型改为 Rust 按上游 tail-MD5 生成配置，无 Python。没有按文件名猜未知模型参数，也未把这称作 ONNX 图转换。
- 移除训练前端源码、Python 精度转换、旧转换按钮、桌面更新和托盘前端流程，移除相应 IPC 注册；删除桌面更新 Rust 模块及 updater 依赖，资源打包清单移除 Python/训练文件和 NSIS 配置。
- 后端训练资产下载拒绝执行；保留的内部 Python converter 入口明确返回不支持，嵌入训练 Python 表为空。
- 社区文件集导出使用纯文件复制；SoVITS 保留 config，RVC 不构建 FAISS 索引。保留 NPY 使用 UTAI ZIP。
- 设置按 Android 范围重写；日志面板可通过系统另存为导出 ZIP。自动保存增加后台/页面离开时尝试 flush。
- 日志默认持续记录界面、工程编辑、撤销重做、后端命令阶段/耗时及前端异常，连续编辑合并；面板新增明确的“导出日志 ZIP”按钮及反馈，ZIP 含近期事件与 Android 退出信息，补充大小轮转、单调增量游标及队列边界。实现和前次日志包设备证据见 [日志说明](ANDROID_LOGGING.md)。
- 启动模型同步和合成/FFmpeg 自测改为显式诊断标记控制。正常启动不从应用宝共享目录导入模型、不运行合成自测。
- Android 打包配置不再携带桌面更新设置，release 资源检查不再把 Android ORT 误判为桌面回退。

没有完成上游 Rust 训练模块、所有桌面 cfg 代码和历史脚本的物理删除；部分内部类型仍有依赖。它们不代表 Android 产品继续提供这些能力。暂未实现任意数据根目录迁移、前台播放服务和应用商店提交流程；已能构建正式签名 APK。

## 当前安装包身份

路径：`src-tauri/gen/android/app/build/outputs/apk/arm64/debug/app-arm64-debug.apk`。

- 版本：0.12.4 / versionCode 12004，minSdk 24、targetSdk 36。
- 大小：42,621,056 字节（40.65 MiB）。
- SHA-256：`8d532be0f9453026f2ad7700db99e1f1cf7a4b5bbfa1a8dfd26ad3003a6950f9`。
- 唯一 ABI：arm64-v8a；调试签名 v2 验证通过。

| native library | 字节数 |
| --- | ---: |
| libc++_shared.so | 1,794,776 |
| libffmpeg.so | 4,978,000 |
| libonnxruntime.so | 25,831,632 |
| libutai_lib.so | 66,284,152 |

## 本轮验证及边界

- `npx vitest run`：**349 通过、4 跳过**，含 12 项布局断点与 10 项日志回归。训练专用测试随弃用功能删除，不能与旧总数直接比较。
- 界面预览 10 组尺寸、70 页面组合无越界/运行异常；CDP 触摸、重开同一编辑器、旋转保留音符、键盘缩小视口、弹层关闭后重命名撤销通过。布局预览使用模拟后端，真实 APK 测试另记。
- 前端单元回归覆盖原 URI 保存、中文/数字 provider ID、配套文件组、重名、四类取消、只读/丢失权限及另存为取消；设备覆盖范围另见下文。
- `scripts/android/test-native-metadata.ps1`：**6 项 Rust 模块测试通过**，覆盖 MDX 元数据及转译环境 EP 策略；在开发机 GNU Rust 上测试生产模块，不是整个 Rust crate 或 Android 设备测试。
- `scripts/android/test-logging.ps1`：**6 项日志模块测试通过**，覆盖游标、时区、保留与大小轮转；同样仅为主机模块测试。
- `scripts/android/build-arm64.ps1 -CleanApk`：前端类型/生产构建、Rust ARM64、Kotlin、Gradle 全部通过；仍有已有 Rust/Gradle 警告。
- APK 静态核对：当前前端与本地 native 一致、仅 AArch64、16 KB ELF 对齐、动态库依赖闭合、ORT 1.24.3 与 XNNPACK/NNAPI、DEX 文档桥接类、新命令标记、FFmpeg 生成组件配置通过；包中无独立 Python 文件。
- `apksigner verify --verbose` 与 `aapt dump badging` 已执行；`git diff --check` 通过。

当前界面构建证据：`../_rt/android-adaptive-build.log`、`../_rt/android-adaptive-tests.log`、`../_rt/adaptive-layout-20261102/`；安装包记录为 `../_rt/android-build-verification.json`。前次日志与移植回归保留原文件名和 APK 身份。

**当前界面包已安装启动，设备 APK 与上述 SHA-256 一致。** 真实 WebView 触摸写音符、平移/缩放、歌手参数、网格、资源/更多/日志页无运行异常；Android 原生截图确认画布和音符，UTAI 旁显示 v0.12.4。设备显示约束恢复默认。15 张品牌图标 PNG 与源文件逐字节一致，自适应资源及 v2 签名核对通过；未将启动器图标缓存的刷新列为已测。

前次日志包 `9d7c17d9…` 于 22:15 安装，验证过编辑/撤销重做日志、工程保存关联 ID、三种受控异常、导出取消、真实面板按钮到系统保存、ZIP CRC/内容和 Android 退出信息，见 [日志验收](ANDROID_LOGGING.md#2026-11-02-设备验收)。本轮界面开发中亦实际打开系统日志 ZIP 保存界面并取消，未在最终界面包重跑 ZIP 内容全套检查。

前次 21:34 修复包 `a354fa82…` 已通过默认五音符合成、中文工程原 URI 保存/另存为/取消、重启后旧 URI 读取、中文 WAV 导入、前端混音→系统保存、六格式编码 IPC 和 SoVITS ZIP 导出/导入；合成 2.05 秒、105,984 样本、无 NaN。该包修复转译环境 NNAPI 堆损坏与 TMPDIR 被清理问题。详细证据与未测项见 [前次设备回归](ANDROID_DEVICE_REGRESSION_2026-11-02.md)，这些项目未在当前界面包全部重跑。

**ADB 已连通。** 用户在应用宝设置左侧“性能”快速连点 7 次（间隔 <500 ms），显示开发者模式并勾选 adb 调试后，`AndroidAdbMode` 变为 1。应用宝自带 ADB 使用独立 server 5038，断开旧 offline transport 后连接 `127.0.0.1:5555`，状态为 `device`。shell、包路径、设备内 APK hash、`primaryCpuAbi=arm64-v8a` 与 `run-as` 均核对成功；复用脚本为 `scripts/android/connect-myapp.ps1`。用户后来授权助手通过需 UAC 确认的 [桌面控制脚本](ANDROID_DESKTOP_CONTROL.md) 操作界面，UAC 仍由用户亲自确认。此前五音符合成的 [历史运行核验](ANDROID_ARM64_RUNTIME_VERIFICATION.md) 对应旧 APK，不能作为上述新 hash 的验收。

## 诊断入口与后续验收

需要启动时诊断时，在应用私有数据根创建 `android_diagnostics` 文件；应用宝也可在宿主 `D:\Program Files\Tencent\AndrowsData\app\utai-data\android_diagnostics` 创建空文件，映射到 `/data/share/utai-data/android_diagnostics`。移除标记后正常启动不执行这些诊断。旧 `selftest_ab` 只在启用诊断时参与 A/B 合成。

本轮结束已移除诊断标记及强制 EP 模式，恢复正常启动。接下来优先验收授权撤销/只读/删除、模型多选配套 UI、社区目录导出、乐谱与播放；再验证其它推理模式、六架构分离、GAME、长工程内存、触控、后台/锁屏和真机性能。完整表见 [功能核对](ANDROID_PORT_AUDIT.md)。

应用宝底层为 x86_64 Android 13，但用户旧包的同进程证据已证明 Houdini 可执行 ARM64。可继续作为功能测试环境，无需仅因其 ABI 另装模拟器；本轮另完成一部原生 ARM64 手机的短谱 RVC 测速，不能将两种环境的性能混用。

## 先读与历史材料

[构建说明](../scripts/android/README.md) · [Android 用户指南](user-guide.zh-CN.md) · [功能核对](ANDROID_PORT_AUDIT.md)。

`ANDROID_PORT_HANDOFF_2026-11-02_1815.md` 和旧 devlog 仅供追溯，当前决策以本文为准。每份后续设备记录应注明执行者、ABI、APK hash、输入、日志与真实输出。


本轮触摸遗漏修复与验证范围见 [Android 触摸审计](ANDROID_TOUCH_AUDIT_2026-11-03.md)。版本规则见 [更新说明](ANDROID_UPDATES.md)。
