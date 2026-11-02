> 历史运行证据：本文对应 SHA-256 为 `cf35e09739409db75f90aff50d60a74207d4078f9a1e606f5818aa4b72cbf1a1` 的旧 APK。新版已重新构建，本文的用户运行结果不代表新版设备验收通过。当前状态见 [交接](ANDROID_PORT_HANDOFF.md)。

# 应用宝 arm64-v8a 运行能力核验（2026-11-02）

**结论：可以使用现有应用宝作为本项目的 arm64-v8a 功能测试环境，无需另装模拟器。**
底层 Android 系统为 x86_64，使用 Houdini/native bridge 转译 ARM64 原生代码。
这次结论依据应用的实际运行和合成产物，不仅依据设备 ABI 声明。

## 核验依据

检查对象为现有宿主日志 `D:\Program Files\Tencent\AndrowsData\app\logs\logcatd.log`，
重点为 **19:00:35–19:00:59、PID 1782** 的同一应用进程。**安装、启动及运行测试由用户执行**；
助手本轮只读日志和产物复核，没有执行安装、启动 APK 或界面测试。

| 项目 | 证据 |
| --- | --- |
| 系统声明 | 18:53:51 的 zygote 参数 `--cpu-abilist=x86_64,arm64-v8a` |
| 转译器 | PID 1782 加载 `/system/lib64/libhoudini.so`；版本 `13.0.1_z.Tencent_AoW_Com3.2a` |
| 实际原生库 | 19:00:37 的 `libnb_support` 成功加载应用目录的 `/lib/arm64/libutai_lib.so`，返回非零句柄 |
| 启动 | ORT 初始化完成、`setup() completed`、`mobile webview window created` |
| 模型执行 | SoVITS 模型及辅助 session 加载完成；5 个音符的乐谱完成合成 |
| 完成标记 | 19:00:59：`[utai-selftest] DONE n=105984 peak=0.9200 rms=0.2630 nan=false` |
| APK 身份 | 应用宝缓存 APK 的 SHA-256 与本轮生成的 arm64 APK 完全一致 |

APK SHA-256：`cf35e09739409db75f90aff50d60a74207d4078f9a1e606f5818aa4b72cbf1a1`。

## 输出文件复核

实际读取共享目录中的 `utai-data/selftest.wav`，解析 WAVE_FORMAT_EXTENSIBLE 的 IEEE float32
样本，而不是只信日志：

| 项目 | 实际值 |
| --- | ---: |
| 文件大小 | 424,004 字节 |
| 修改时间（上海） | 2026-11-02 19:00:59.591067 +08:00 |
| 通道与采样率 | 单声道，44,100 Hz |
| 样本数 | 105,984 |
| 时长 | 2.403265 秒 |
| 峰值 | 0.9200000167 |
| RMS | 0.2629734643 |
| NaN/Inf | 无 |

这些值与同一进程的合成完成记录一致，文件时间也吻合。
WAV SHA-256：`0d145ea2b1500226d266cc03a337bfbc6b9ef28d5ec10cba80ae43f8f6903d90`。

核验脚本：`D:\Desktop\temp_dir\_tools\confirm_arm64_runtime.py`。
固化证据位于 `D:\Desktop\temp_dir\_rt\arm64-validation\`：

- `verification.json`：结构化结果。
- `arm64-log-excerpt.txt`：同一进程的关键日志，排除了 base64 音频刷屏。
- `selftest-arm64.wav`：核验时保存的音频副本。

## 使用范围和仍需验证的事项

后续以 **arm64 APK + 应用宝 Houdini** 做开发阶段功能回归。
该次日志的模型加载约 15.09 秒、合成约 6.67 秒，仅记录为此转译环境的运行结果，
不能用来判断原生 ARM 手机的速度，也不能拿它与此前不同时段的 x86_64 数字做性能结论。
真实手机的性能、NPU/GPU 分配、内存压力和系统兼容性仍需真机测试。

该进程报告 XNNPACK/NNAPI/CPU 注册可用，这不证明某个真实手机加速器实际执行了模型。
ffmpeg probe 被旧共享 `.ffprobe_done` 跳过，因此本次只证明 arm64 的启动与歌声合成；
arm64 ffmpeg、播放和 SAF 导入导出交互尚须补测，不能视为全部功能验收完成。
代码审查还发现目录选择、工程保存身份/授权、模型配套文件导入和 FFmpeg 解码/重采样缺口，
完整清单见 [Android 功能核对](ANDROID_PORT_AUDIT.md)。

ADB daemon 可以启动，但设备列表为空，对 `127.0.0.1:5555` 和 `:15118` 的连接均失败。
现阶段继续使用共享目录和日志核验，不将“宿主有监听端口”视为已建立 ADB 通道。
19:01 的日志记录显式卸载包并停止进程，这次进程终止不能误记为 arm64 自测崩溃。

Android x86_64 产物待 arm64 剩余功能验证完成后清理；此次核验没有删除它们。
