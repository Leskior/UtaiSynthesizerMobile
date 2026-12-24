# 仓库结构与本地文件

项目仓库：[Leskior/UtaiSynthesizerMobile](https://github.com/Leskior/UtaiSynthesizerMobile)。基于 [UtaiSynthesizer](https://github.com/yasoukyoku/UtaiSynthesizer) 开发 Android 版本，保留上游 Git 历史、AGPL 许可证和第三方声明。本地 `origin` 指向 Mobile 仓库，`upstream` 保留上游地址。

## 提交的内容

| 路径 | 用途 |
| --- | --- |
| `src/`、`public/` | Android 自适应界面、编辑器、业务调用、翻译及前端测试 |
| `src-tauri/src/`、`src-tauri/crates/`、`src-tauri/tests/` | Rust 推理、音频、工程、日志和系统文件桥接 |
| `src-tauri/android/` | Kotlin 原生文件桥接和 Release Gradle 策略 |
| `src-tauri/icons/`、根目录 `icon.png` | 应用图标源码及各密度资源 |
| `data/dictionaries/*.tsv` | 构建时嵌入的八份歌词字典；与 `src-tauri/dictionaries.sha256` 对照 |
| `scripts/android/` | ARM64 构建、打包检查、签名、备份、设备连接与测试工具 |
| `docs/` | 公开用户指南、功能范围、构建说明和发布说明 |

Android 声库管理支持 [UTAI RVC 声库包与社区 PTH](UTAI-RVC-PACKAGE.md)。APK 内置的是无权重图模板，不内置声库或训练数据。

## Android 与上游桌面参考的边界

- Android APK 只使用本地 Rust/Kotlin/Java 训练与推理实现，不携带 Python、PyTorch、桌面运行包或 NSIS 安装器。
- 将桌面安装器、桌面发布及运行包脚本、CUDA 探针、ROCm 构建头文件、旧桌面用户手册和上游离线对照台移出产品仓库。Windows 上的桌面参考归档应放在 `UtaiSynthesizerMobile` 的同级目录 `UtaiSynthesizerMobile-DesktopArchive`，保留原相对路径和逐文件校验清单，不纳入 Git 或 Android 构建。已发布的上游和 Mobile 历史仍保留。
- Windows/MSYS2 上执行的 ARM64 构建、签名、设备桥接和 APK 验证是 Android 工具，继续放在 `scripts/android/`；Vite 预览也继续供手机布局迭代使用。
- `scripts/android/rvc-training/` 在开发机重建手机 RVC 训练图，依赖对应的 Python 源码。仍被构建检查、模型配置验证或该导出工具依赖的 `converter/`、`training/` 文件不按目录整块移除。`training/assets/audition_10s.wav` 是试听素材，不是桌面训练配置。
- 移出桌面 PyTorch 训练器、Python 运行包安装器、旧续训锁、Windows 事件日志查询和桌面 GPU 特征提取入口。Android 使用自己的训练与推理路径；保留仍参与旧项目读取、存储统计、模型导入与试听的元数据和迁移代码。
- Windows CUDA/DirectML 推理执行、显卡探测和下载管理移出仓库。Android 仍由 APK 加载 `libonnxruntime.so`，保留 CPU / XNNPACK / NNAPI 设置及缓存、低内存错误和 RVC 加速。旧配置中的桌面设备偏好按 Auto 读取，不丢弃数据目录及迁移状态。
- S2CV、RVC、SoVITS、RMVPE、AutoTune 和分离的宿主回归可用 CPU 版 ONNX Runtime；需要实际模型或对照素材的测试继续按各自的路径变量运行。宿主库不随仓库分发，必要时将 `ORT_DYLIB_PATH` 指向其绝对路径。一次性的桌面真曲采样台保存在同级归档，不参与构建。
- E1/G0 一次性对照台和休眠的 RVC / SoVITS 桌面训练器移入同级归档。RVC 图导出直接使用原有模型、样本读取、梅尔提取与损失辅助代码，不再加载桌面训练循环。Android 仍能导入带有旧 vocoder 元数据的 SoVITS 扩散模型。

## 忽略的本地文件

`.gitignore` 排除 npm/Rust 依赖、构建产物、APK/AAB、Gradle 缓存、生成的 Tauri Android 项目、本机路径配置、日志、模型权重、工程/自动保存状态、虚拟环境和签名私钥。`.env.example` 可以提交，真实 `.env` 及其环境变体不可提交。

`data/` 仅允许八份构建字典 TSV 入库，其它模型、缓存和用户数据继续忽略。`releases/` 保留在开发机供取包，但不进入源码提交；安装包可在需要时单独发布。发布密钥存于 Windows LocalAppData，备份步骤见 [Release 文档](ANDROID_RELEASE.md)。

Tauri `src-tauri/gen/android` 仍是本机生成项目。其 SDK 路径、预先准备的 ONNX Runtime JNI 库以及环境配置目前依赖开发工作区；[构建说明](../scripts/android/README.md) 已标明这一边界。上传源码不表示已完成全新电脑的一键搭建。

内部开发日志、交接、设备调试记录和实验报告放在仓库同级归档；需要临时在项目内编辑时，使用已忽略的 `docs/internal/`。公开文档只保留面向使用、构建、发布的内容；支持日志或私有模型、密钥不得提交。
