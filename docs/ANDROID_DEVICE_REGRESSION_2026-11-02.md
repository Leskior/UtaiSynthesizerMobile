# Android 设备回归：2026-11-02

本轮由助手执行，环境为应用宝 5.10.7600.6676、Android 13。Android 系统首选 ABI 为 x86_64，应用通过 Houdini 执行 arm64-v8a。使用应用宝 ADB 的独立 server 5038、`127.0.0.1:5555`；界面由用户授权的提权桌面控制脚本操作。调试 WebView 的 CDP 用于点击生产 React 控件、读取状态和调用真实 Tauri IPC，没有 mock 文件桥接或编码器。

## 本轮修复及安装包

初始测试包 `b35579ee2714b0c6544b711ebaa9114607a53e4640b2c4708e6ff49442934f69` 暴露两项故障：

1. 默认 XNNPACK → NNAPI → CPU 链虽然生成了合成 WAV，但随后发生 Scudo 堆损坏并退出。纯 CPU、仅 XNNPACK 对照均完成且进程存活。ARM 程序在 x86 系统转译执行时，自动模式现选择 XNNPACK → CPU；原生 ARM 手机仍保留原自动策略。显式诊断模式不变。本轮仅定位到当前转译环境下包含 NNAPI 的路径，未证明所有手机 NNAPI 均有问题。
2. TMPDIR 位于工作流缓存内，启动清理把空暂存目录视为过期并删除，导致工程保存报 `No such file or directory`，音频导出也有相同隐患。现改用 Tauri 平台缓存目录下的 `utai-tmp`，与工作流缓存分离。设备实际路径为 `/storage/emulated/0/Android/data/com.utaisynthesizer.app/cache/utai-tmp`，不是私有根下的 `cache/utai-tmp`。新版验证未依靠手工创建目录。

修复后已重新构建并 `adb install -r` 安装，21:34 启动：

- APK：`src-tauri/gen/android/app/build/outputs/apk/arm64/debug/app-arm64-debug.apk`。
- 版本 0.12.4 / 12004，唯一 ABI arm64-v8a，42,581,394 字节。
- SHA-256：`a354fa8221d8b79a00509037957e778ee64571f8d970dac0f8e4a485e6275aaa`；本地文件和设备 `base.apk` 一致。
- `libutai_lib.so` 66,189,664 字节；FFmpeg、ORT、C++ 运行库与初始测试包相同。
- 前端/Rust/Kotlin/Gradle 构建、静态打包检查、v2 调试签名验证通过。
- 生产 Rust MDX 元数据与推理策略模块共 6 项主机测试通过；此前前端 327 通过、4 跳过，本轮没有再改前端。

## 已实测结果

| 项目 | 操作与结果 |
| --- | --- |
| 默认合成 | 无 `ep_mode.txt` 强制模式，日志确认转译环境跳过 NNAPI；五音符 SoVITS 合成 2.05 秒完成，105,984 样本、44.1 kHz、peak 0.9200、RMS 0.2626、无 NaN。随后继续完成文件与导出测试，进程存活 |
| 中文工程打开与原 URI 保存 | 系统选择器导入 `中文工程.usp`；生产前端改 BPM 为 132、点击保存；后端重新读取原 URI，确认中文名、轨道和 132 已落盘 |
| 工程另存为 | 前端菜单启动 ACTION_CREATE_DOCUMENT，保存为 `安卓中文保存测试.usp`；真实 URI 是数字 ID `/document/8`，界面仍显示中文名称 |
| 取消另存为 | BPM 改为 136，打开另存为后 Android Back 取消；原 URI 保持，dirty=true。随后普通保存成功 |
| 音频导入与自包含工程 | 中文 WAV 经系统选择器/电脑上传导入两次，形成两条音频轨；保存的 USP 内包含音频，最终为 3 轨、BPM 136 |
| 损坏工程 | 选择非 ZIP 的 `损坏工程.usp`，读取返回 `Could not find EOCD`；当前工程名称、136 BPM、原 URI 和轨道保留 |
| 重启后持久授权 | 移除诊断标记、force-stop、通过手机版快捷方式重开；直接使用旧 URI 查询并打开，无需重新选择，exists/writable 均为 true；读回中文名、136 BPM、3 轨及媒体路径 |
| 六格式编码 IPC | 生产 begin → 分块 base64 → encode，48 kHz、1 秒双声道浮点输入；WAV/FLAC/MP3/OGG/Opus/M4A 均落盘。拉回宿主 FFmpeg 解码核对有限样本和非静音，不只检查返回成功 |
| 完整前端混音与 SAF 导出 | 两条同源单声道轨，前端“文件 → 导出音频”选择 WAV、44.1 kHz/16-bit，系统保存为中文名。拉回文件为 176,444 字节、44,100 帧、双声道；与居中等功率声像的预期混音逐样本比较，最大误差 1.245 个 PCM16 量化单位，左右声道一致 |
| 日志 ZIP | 真实 `export_logs` 写入系统选择器创建的 `安卓回归日志.zip`，拉回验证 ZIP CRC 与日志条目正常。另有本地路径导出对照；未把日志面板按钮本身列作 UI 验收 |
| SoVITS ZIP 导出 | 真实 `export_model` 写入系统另存为 URI；123,504,629 字节，manifest、主 ONNX、F0 ONNX、JSON 齐全，全部 CRC 正常 |
| SoVITS ZIP 导入 | 宿主仅修改导出包 manifest 的显示名，设备真实 `import_model_package` 导入独立测试副本，主/F0 权重 SHA-256 与原包完全一致，config 的 name 与 auto_f0.file 随新名更新。入口为私有测试文件路径，未覆盖模型管理页 ZIP 选择按钮；测试副本已用生产删除命令清理，原模型保留 |
| 无效模型 ZIP | 将 JSON 传给 ZIP 导入，返回 PACKAGE_INVALID，已有模型列表保持 |

六格式 IPC 输出如下。有损编码解码后的短时长差异保留记录，没有把它们计作精确帧数一致：

| 格式 | 文件字节 | 解码帧数（48 kHz） | RMS |
| --- | ---: | ---: | ---: |
| WAV | 192,044 | 48,000 | 0.18026 |
| FLAC | 42,102 | 48,000 | 0.18028 |
| MP3 | 25,388 | 48,000 | 0.17488 |
| OGG | 8,894 | 47,872 | 0.18213 |
| Opus | 32,398 | 48,000 | 0.18030 |
| M4A | 25,420 | 48,128 | 0.18053 |

另外在初始测试包上直接执行包内 ARM64 FFmpeg，完成 FLAC/MP3/OGG/Opus/M4A 编码→解码→48 kHz 重采样，五项通过；纯 CPU 诊断也跑完生产 FFmpeg probe。修复包的 FFmpeg SHA-256 相同，启动识别同一成功标记。两项记录属于组件复用验证，不是声称新版重新执行了所有 probe。

## 未覆盖及后续

尚未完成云盘/只读/撤权/实际文件删除后的设备回归、系统重启后的授权、多选 ONNX/JSON/NPY 的完整模型管理 UI、社区目录导出及部分失败回滚、乐谱/头像格式矩阵、实际扬声器播放核验。前端单元测试已覆盖部分授权和取消分支，不能代替上述设备证据。

SoVITS 以外的模型族、六种分离架构、GAME、长工程内存、后台/锁屏、原生 ARM64 真机及其 NNAPI 性能仍待验收。本轮不构成“全部功能均无问题”，也不足以启动删除旧 x86_64 产物的最终清理。

结束时删除 `android_diagnostics`，共享 `ep_mode.txt` 不存在；已验证正常重启不执行模型同步、合成或 FFmpeg 诊断。测试文件留在下载目录供人工检查。

## 本地证据位置

`D:\Desktop\temp_dir\_rt\device-regression-20261102\`：`synth-crash.log`、`cpu-selftest.log`、`xnn-selftest.log`、`fixed-build.log`、`fixed-selftest.log`、`fixed-runtime.log`、`ffmpeg-direct.json`、`ipc-exports.json`、`verified-outputs.json`、`verify_outputs.py`、`ui-mixdown.wav`、`ui-saved.usp`、`project-save-readback.json`、`corrupt-open.json`、`restart-persisted-uri.json`、`saf-logs.zip`、`model-export.zip`、`model-export.json`、`model-import.json`、`model-invalid.json`。这些是开发机本地测试产物，不随 APK 分发。

ADB 连接和诊断方法见 [ADB 记录](ANDROID_MYAPP_ADB.md) 与 [当前交接](ANDROID_PORT_HANDOFF.md)。本记录取代初始测试包“尚未设备验收”的状态，但保留上文逐项边界。
