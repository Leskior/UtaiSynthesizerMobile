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
| `docs/` | 使用说明、设计、功能审计、设备验证和历史开发记录 |

`converter/`、`training/`、部分历史脚本及 Rust 桌面条件代码继承自上游，不代表 Android 提供训练或桌面功能。部分 Rust 类型还有依赖，尚不能按目录整块删除；Android 不携带 Python 运行时，不嵌入训练脚本。

## 忽略的本地文件

`.gitignore` 排除 npm/Rust 依赖、构建产物、APK/AAB、Gradle 缓存、生成的 Tauri Android 项目、本机路径配置、日志、模型权重、工程/自动保存状态、虚拟环境和签名私钥。`.env.example` 可以提交，真实 `.env` 及其环境变体不可提交。

`data/` 仅允许八份构建字典 TSV 入库，其它模型、缓存和用户数据继续忽略。`releases/` 保留在开发机供取包，但不进入源码提交；安装包可在需要时单独发布。发布密钥存于 Windows LocalAppData，备份步骤见 [Release 文档](ANDROID_RELEASE.md)。

Tauri `src-tauri/gen/android` 仍是本机生成项目。其 SDK 路径、预先准备的 ONNX Runtime JNI 库以及环境配置目前依赖开发工作区；[构建说明](../scripts/android/README.md) 已标明这一边界。上传源码不表示已完成全新电脑的一键搭建。

## 2026-11-02 工作区清理

已将干净的 OUM 参考克隆 `D:\Desktop\temp_dir\OpenUtauMobile`、四个 `_probe_*` 探测目录、旧 `.venv310` 和零散 C 探测文件移入 Windows 回收站。项目内 `debug.log` 同样移入回收站。共约 882 MiB，可通过回收站恢复；未清空回收站。

保留 `D:\Desktop\temp_dir\_android`、`_rt`、`_tools`：它们包含正在使用的 SDK/NDK、Cargo/Gradle、FFmpeg、构建环境脚本及设备验证证据，属于本地构建依赖，不上传 GitHub。

入库前重新执行前端测试：349 项通过、4 项跳过；八份字典通过既有 SHA-256 清单检查，暂存内容的空白检查通过。字典在 `.gitattributes` 中关闭换行转换，保持与 APK 构建输入相同的字节。Release APK 本身未因仓库整理重新打包，仍使用 [Release 记录](ANDROID_RELEASE.md) 的身份。
