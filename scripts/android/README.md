# Android arm64-v8a 构建与验证

0.12.4.1 的下载状态、CPU 策略与反馈日志结论见 [性能记录](../../docs/ANDROID_PERFORMANCE_2026-11-03.md)。`OrtThreadProbe.java` 对真实 SoVITS 图比较旧线程策略、并行策略和纯 CPU；`AutoTuneProbe.java` 对实际模型运行仓库 7 组 θ 对拍并复现 XNNPACK 负例。均用同版本 `onnxruntime-android` AAR 的 classes.jar/JNI，通过 javac → d8 → app_process 运行，不安装应用。模拟器原生 x86 探针结果不等于手机 ARM64 性能。

本 fork 只维护 Android 产品。主目标 `arm64-v8a`；Android x86_64 在 ARM64 验收完成后清理，开发机的 Windows x86_64 工具不在清理范围。

脚本适用于现有 Windows / MSYS2 工作区，依赖 `_tools/env_android.ps1`、Android SDK/NDK 27、JDK 17、GNU Rust、Gradle 8.14.3、缓存的 FFmpeg/LAME/Ogg/Vorbis/Opus 源码压缩包。尚不是任意新机器的一键安装器。

## 构建

正式签名 Release：`./scripts/android/build-arm64.ps1 -Configuration Release`。签名保管、备份、并行测试包和 Debug 切换说明见 [Release 文档](../../docs/ANDROID_RELEASE.md)。下面的默认命令仍构建 Debug，历史 Debug 验收记录予以保留。

0.12.4.1 增加比例自适应图标与启动更新检查，Android 版本号由构建脚本同步。独立 Rust 更新测试：`cargo test --manifest-path scripts/android/update-check-tests/Cargo.toml`；原生图标遮罩验证脚本为 `verify-icon-masks.ps1`，参数与结果见 [图标修复记录](../../docs/ANDROID_ICON_AND_UPDATE_2026-11-03.md)。

仓库根目录运行：

```powershell
& D:/msys64/usr/bin/bash.exe scripts/android/build-ffmpeg-arm64.sh /d/Desktop/temp_dir
& ./scripts/android/build-arm64.ps1 -CleanApk
```

第一步编译独立 ARM64 音频依赖和 FFmpeg，输出 `../_rt/ff/arm64/prefix/bin/libffmpeg.so`。它是按 Android 打包规则命名的 CLI 可执行文件，不是供 Rust 动态链接的 FFmpeg API 库。已包含 WAV muxer、常用音频解复用/解码、五种压缩编码器及重采样；网络和视频不在产品范围。

第二步构建前端、Rust ARM64，复制 native libraries，确保 Gradle 引入 `src-tauri/android/utai-files.gradle.kts`，编译 `android/src/main/java` 的原生文件桥接，然后执行 Gradle 与 APK 检查。`-CleanApk` 通过 Gradle 的 app clean 重新打包，避免增量 ZIP 更新保留大空洞；日常增量可省略此参数。

原生桥接源码位于可跟踪的 `src-tauri/android/`，不依靠直接修改被忽略的 `gen/android` Java/Kotlin 文件。绕过本脚本构建时，也必须把该 Gradle apply 接入生成项目，否则缺少 `FilesPlugin`。

Rust 与 FFmpeg 均采用 16 KB ELF 页对齐。Android 调试构建关闭调试符号和增量缓存，不生成无用的大 staticlib。Windows 上的 Python 仅用于静态打包检查，APK 不携带 Python 运行时或训练脚本；Android 原始 PyTorch/FAISS 转换不受支持。

## 测试与静态检查

```powershell
npx vitest run
& ./scripts/android/test-native-metadata.ps1
& ./scripts/android/test-logging.ps1
D:/miniconda3/python.exe -B scripts/android/verify-arm64-apk.py src-tauri/gen/android/app/build/outputs/apk/arm64/debug/app-arm64-debug.apk --ffmpeg-config ../_rt/ff/arm64/src/FFmpeg-n7.1.1/config_components.h
```

前端测试 349 项通过、4 项跳过，含 12 项布局断点和 10 项日志回归；训练专用测试已随功能删除。原生元数据脚本在开发机 GNU Rust 上测试生产 MDX 模块与 Android EP 策略，6 项通过；另有日志模块脚本 6 项通过。两者不构建桌面产品，也不代表整个 Rust crate 测试已运行。

静态检查涵盖唯一 ABI、AArch64、16 KB 页、动态库依赖闭合、本地/包内库与当前前端一致、ORT 1.24.3 与两个 Android EP、DEX 文档桥接类、系统文件命令和 FFmpeg 自测标记。指定 config 时还核对实际生成配置中的解复用器、解码器、复用器与编码器。编码器字符串或编译配置不能替代设备编码、播放和系统文档交互测试。

## 2026-11-02 最新产物

APK：`src-tauri/gen/android/app/build/outputs/apk/arm64/debug/app-arm64-debug.apk`。

0.12.4 / versionCode 12004，minSdk 24、targetSdk 36；大小 **42,621,056 字节（40.65 MiB）**。

SHA-256：`8d532be0f9453026f2ad7700db99e1f1cf7a4b5bbfa1a8dfd26ad3003a6950f9`。

| native library | 字节数 |
| --- | ---: |
| libc++_shared.so | 1,794,776 |
| libffmpeg.so | 4,978,000 |
| libonnxruntime.so | 25,831,632 |
| libutai_lib.so | 66,284,152 |

最后一次前端、Rust ARM64、Kotlin、Gradle 干净构建与静态核对通过；`apksigner verify` 验证 v2 调试签名，`aapt dump badging` 显示唯一 ABI 为 arm64-v8a。当前不是正式发布签名包，不含歌手模型。

**当前界面包已安装并启动，设备 APK hash 一致。** 横竖屏、10 组尺寸/70 页面预览、触摸与弹层撤销检查见 [手机 UI](../../docs/ANDROID_MOBILE_UI.md)。真实 APK 运行检查没有注入模拟后端；Android 原生截图确认画布、音符与 v0.12.4。图标从根目录图案生成，构建时同步 `src-tauri/icons/android` 到生成项目，静态检查核对 15 张 PNG 的完整字节及自适应资源。

前次 `9d7c17d9…` 日志包的 ZIP 内容/异常检查见 [日志验收](../../docs/ANDROID_LOGGING.md)，`a354fa82…` 包的合成、音频、编码与 SoVITS ZIP 结果见 [前次设备回归](../../docs/ANDROID_DEVICE_REGRESSION_2026-11-02.md)；未在当前界面包全部重跑。隐藏调试入口与 ADB 5038 见 [连接记录](../../docs/ANDROID_MYAPP_ADB.md)。

应用宝通过 Houdini 确实能运行 ARM64，可做功能回归；其自动推理现跳过 NNAPI。原生手机仍保留原自动加速策略，真机性能、锁屏/后台与全部模式仍待验证。启动诊断需要显式 `android_diagnostics` 标记，本轮结束已移除；位置及验收顺序见 [当前交接](../../docs/ANDROID_PORT_HANDOFF.md)。正常文件操作不依赖 VM 共享目录。

[功能审计与缺口](../../docs/ANDROID_PORT_AUDIT.md) · [用户指南](../../docs/user-guide.zh-CN.md)。

开发机中以管理员身份运行的应用宝可通过 [Windows 桌面控制工具](../../docs/ANDROID_DESKTOP_CONTROL.md) 测试：运行 `start-desktop-control.ps1` 或双击同名 `.cmd`，由用户确认 UAC 后可截图、点击与发送键盘输入。
