# Android arm64-v8a 构建与验证


本 fork 只维护 Android 产品。主目标 `arm64-v8a`；Android x86_64 在 ARM64 验收完成后清理，开发机的 Windows x86_64 工具不在清理范围。

脚本适用于现有 Windows / MSYS2 工作区，依赖 `_tools/env_android.ps1`、Android SDK/NDK 27、JDK 17、GNU Rust、Gradle 8.14.3、缓存的 FFmpeg/LAME/Ogg/Vorbis/Opus 源码压缩包。尚不是任意新机器的一键安装器。

## 构建

正式签名 Release：`./scripts/android/build-arm64.ps1 -Configuration Release`。签名保管、备份、并行测试包和 Debug 切换说明见 [Release 文档](../../docs/ANDROID_RELEASE.md)。下面的默认命令仍构建 Debug。

0.12.4.1 增加比例自适应图标与启动更新检查，Android 版本号由构建脚本同步。独立 Rust 更新测试：`cargo test --manifest-path scripts/android/update-check-tests/Cargo.toml`；原生图标遮罩验证脚本为 `verify-icon-masks.ps1`，可查看脚本参数后在开发机运行。

在仓库根目录运行；先将示例路径替换为开发机上的实际路径：

```powershell
$msysBash = 'C:/msys64/usr/bin/bash.exe'
& $msysBash scripts/android/build-ffmpeg-arm64.sh '<构建工作区的 MSYS2 路径>'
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
python -B scripts/android/verify-arm64-apk.py src-tauri/gen/android/app/build/outputs/apk/arm64/debug/app-arm64-debug.apk --ffmpeg-config ../_rt/ff/arm64/src/FFmpeg-n7.1.1/config_components.h
```

原生元数据与日志脚本在开发机验证相应生产模块；它们不构建桌面产品，也不代替整个 Rust crate 或设备回归。

静态检查涵盖唯一 ABI、AArch64、16 KB 页、动态库依赖闭合、本地/包内库与当前前端一致、ORT 1.24.3 与两个 Android EP、DEX 文档桥接类、系统文件命令和 FFmpeg 自测标记。指定 config 时还核对实际生成配置中的解复用器、解码器、复用器与编码器。编码器字符串或编译配置不能替代设备编码、播放和系统文档交互测试。
Debug APK 输出到 `src-tauri/gen/android/app/build/outputs/apk/arm64/debug/app-arm64-debug.apk`。
