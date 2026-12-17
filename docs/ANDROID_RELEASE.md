# Android Release 构建与签名

本仓库的发布目标为 Android `arm64-v8a`。Release 采用 Rust `opt-level=3`、LTO、单 codegen unit、符号剥离和 Android R8 压缩，关闭应用/JNI 调试和明文网络访问；仍保留产品的操作日志与 ZIP 导出。

## 构建

2026-12-01 本地修复状态：帮助链接改为 Android 原生跳转，修订版本 0.12.4.2；原发布签名已从 Windows 应用包重定向目录找回并恢复，另在 D 盘备份。正式构建要求密钥已存在并通过历史证书校验，不接受新密钥替代。见 [链接修复](ANDROID_EXTERNAL_LINKS_2026-12-01.md) 与 [签名恢复记录](ANDROID_SIGNING_RECOVERY_2026-12-01.md)。以下 0.12.4.1 等发布身份为历史记录。

在当前 Windows 工作区仓库根目录运行：

```powershell
./scripts/android/build-arm64.ps1 -Configuration Release
```

依赖配置见 [构建脚本说明](../scripts/android/README.md)。APK 输出到 `src-tauri/gen/android/app/build/outputs/apk/arm64/release/app-arm64-release.apk`，正式包另整理到 `releases/`，附 SHA-256、签名报告、R8 mapping 和许可证。脚本验证 ARM64、16 KB ELF 对齐、库与前端一致、文件桥接、图标、FFmpeg 组件、APK 签名、包名及非调试属性。Release 的 aapt2 会缩短资源路径并重压缩 PNG，校验器读取资源表定位后用 Pillow 比较全部 15 张图标的尺寸与 RGBA 像素；Debug 优先比较文件字节。当前宿主 Python 已安装 Pillow 12.2.0，手机不携带 Python。`-CleanApk` 会清理整个 app 构建目录，包括以前的 Debug 产物。

`-ReleaseCheck` 仅用于设备回归，包名增加 `.releasecheck`，与现有安装并存；使用相同 Release 原生代码、优化和签名，但不作为发布包。它与正式包共用构建输出位置，复制保留测试包后应再次运行不带该参数的正式构建。

## 签名身份

原始发布身份在首次构建时创建，采用 RSA 3072 位 / PKCS12 密钥，别名 `utai-release`，证书有效期 10000 天。后续正式构建必须复用该身份，不在缺失时自动重新生成。私钥位于 `%LOCALAPPDATA%\UtaiSynthesizer\signing\utai-android-release.p12`；随机密码以当前 Windows 用户的 DPAPI 加密保存在同目录 `credentials.dpapi`，目录 ACL 仅授权当前用户。构建只通过进程环境传递密码，不打印密码，不将私钥放入 Git 或 APK。仅独立 ReleaseCheck 允许新建测试身份；原密钥恢复位置与本机备份见上述恢复记录。

DPAPI 凭据与 Windows 账户/机器绑定，仅复制这两个文件不能保证跨机器恢复。请在交互终端制作可迁移备份，并将备份密码单独保管：

```powershell
. ../_tools/env_android.ps1
./scripts/android/backup-release-signing.ps1 -Destination 'E:\Backups\utai-release.p12'
```

此工具要求自行输入至少 12 字符的备份密码，将**同一私钥**导出为新密码保护的 PKCS12，不修改原签名身份，也不会覆盖现有备份。备份位置由维护者自行选择；本次自动构建未代替维护者输入备份密码。

换机器或 CI 构建可以提供全部四个进程环境变量：`UTAI_ANDROID_STORE_FILE`、`UTAI_ANDROID_STORE_PASSWORD`、`UTAI_ANDROID_KEY_ALIAS`、`UTAI_ANDROID_KEY_PASSWORD`。指向备份密钥，别名仍为 `utai-release`，密码为备份时设置的密码。应通过交互安全输入或 CI secret 设置，避免把密码写入源码和终端历史。只有四项都提供才使用外部签名；部分提供时构建拒绝继续。

## 安装与发布

正式包的 ID 为 `com.utaisynthesizer.app`。Debug 与 Release 签名不同，Android 不允许直接覆盖安装；卸载 Debug 会删除其私有数据。先在应用内导出工程和所需数据，再自行决定切换。并行回归使用 ReleaseCheck，不卸载用户的 Debug。

后续发布保持同一签名并递增 `versionCode`；同一密钥丢失后无法给现有用户直接更新。当前目标为直接分发 APK，尚未配置应用商店提交/AAB。本仓库采用 AGPL-3.0-only；对外提供二进制时应一并提供对应源码、许可证与相关依赖声明，不能仅链接未包含 Android 修改的上游源码。

应用宝的 Houdini ARM64 转译用于功能检查，原生 ARM64 手机性能、后台/锁屏行为仍须单独验证。

## 2026-11-03：0.12.4.1

当前正式产物 `releases/UtaiSynthesizer-0.12.4.1-arm64-v8a-release.apk`，versionCode 12007，26,969,975 字节；SHA-256 `9acd477fc2b5b7c6510128b87419603d999140ab7fcfe9d5dc7b2927e492ce53`。沿用原发布证书，非调试、唯一 ABI arm64-v8a、minSdk 24、targetSdk 36；当前前端、模型/FFmpeg 原生依赖、16 KiB ELF 对齐、图标、签名与包名检查通过。前端 368 项通过、4 跳过；独立 Rust 16 项通过。

本版包含 [渲染进度](ANDROID_RENDER_PROGRESS.md)、[触摸修复](ANDROID_TOUCH_AUDIT_2026-11-03.md)、[下载/推理修复](ANDROID_PERFORMANCE_2026-11-03.md) 和 [图标/更新检查](ANDROID_ICON_AND_UPDATE_2026-11-03.md)。此前同版本 versionCode 12006 / SHA-256 `66c3f822…` 是手机测速检查点，保留其历史身份，不作为此发布附件。当前包已用同证书覆盖安装手机，用户数据保留；真机基础测速、证据与范围见 [真机记录](ANDROID_PHONE_PERFORMANCE_2026-11-03.md)。

发布入口：[Android v0.12.4.1](https://github.com/Leskior/UtaiSynthesizerMobile/releases/tag/android-v0.12.4.1)，变更与附件见 [版本说明](releases/v0.12.4.1.md)。构建日志保存在工作区 `_rt/android-0.12.4.1-progress-release-build.log`。以下 0.12.4 为上次发布的历史记录。

## 2026-11-02 构建与验收

正式产物：`releases/UtaiSynthesizer-0.12.4-arm64-v8a-release.apk`，包名 `com.utaisynthesizer.app`，0.12.4 / versionCode 12004，minSdk 24、targetSdk 36，唯一 ABI 为 arm64-v8a。

- 大小：**26,919,118 字节（25.67 MiB）**，比本轮 UI Debug 的 42,621,056 字节减少约 **36.84%**。
- APK SHA-256：`6976c246c16938008af38d42f8466f7558d8d3e7367ef49ce999b86753ae92be`。
- 发布证书 SHA-256：`ac2a79121f19d65b4819b7dfdfdbf2a641f7b25d5fd9b83e76c311b1a2cdbcda`；主体 `CN=UtaiSynthesizer Android, O=UtaiSynthesizer`，RSA 3072 位。
- `apksigner verify --verbose --print-certs` 通过，v2 签名验证通过；不是 Android Debug 证书。APK 包含 JAR 签名文件，验证器在当前 minSdk 下报告 v2 为有效方案。
- 正式 Manifest 包名正确，未设置 `debuggable`，明文访问为 false，保留 native library 解压以执行 FFmpeg。`zipalign -c -P 16 -v 4` 通过；四个 AArch64 ELF 的 16 KB 页对齐、依赖闭合和源库一致性通过。
- 前端类型/生产构建、优化 Rust、Kotlin、R8、Gradle Release 与 APK 校验全部通过。Rust/Gradle 仍有已有警告；本轮未重新运行整套前端测试，UI 阶段的 349 通过/4 跳过保留原身份。
- 实际修复了数据/日志目录写死包名的问题：在启动早期读取自身进程包名和 Android 用户 ID，无需在 Tauri setup 同步调用主线程 JNI；正式用户 0 仍使用原目录。日志模块 **7 项测试通过**，含正式/测试包名、工作资料用户和非法路径回退。
- aapt2 优化会改写图标文件名并重压 PNG；已修正校验器，15 张图标全部尺寸/RGBA 像素一致，自适应资源存在。DEX 内系统文件桥接类、ONNX Runtime 1.24.3、XNNPACK/NNAPI、音频编码器及当前嵌入前端检查通过。

| native library | 字节数 |
| --- | ---: |
| libc++_shared.so | 1,794,776 |
| libffmpeg.so | 4,978,000 |
| libonnxruntime.so | 25,831,632 |
| libutai_lib.so | 35,701,416 |

设备验收采用独立包名 ReleaseCheck：APK SHA-256 `54a7963ff2628b1a6e2e0291c2f7938f54a81039ed31eb8fc1588cc3cdb09bf8`。正式包与测试包的**全部四个 native library 逐字节一致**，包括嵌入前端的 libutai_lib；Android 包名及相应生成代码不同。未用正式签名覆盖现有 Debug。

应用宝 Android 13 / Houdini 上安装启动成功，首页/版本号/钢琴卷帘可见，创建轨道/音符及自动保存记录成功；系统打开文件界面与取消正常。Release `dumpsys package` 无 DEBUGGABLE，进程无 WebView DevTools socket。日志页实际导出 ZIP 至 Downloads，拉回后 CRC 通过，包含 `recent-session.json`、`support-info.json`、会话标记及日志文件；103 条近期记录，Android 13/ABI/历史退出诊断解析正常，证明 R8 后 Kotlin 反射/JNI 文档和诊断桥接可用。

测试包未装辅助模型，启动提示缺失模型，自动调教返回 `AUX_FILE_MISSING` 并显示缺失模型对话框；日志记录完整，未将其记作合成验证成功。本轮不下载 1.4 GB 模型，不声称重跑完整合成/音频导出回归。

同签名测试包覆盖安装后，重启仍能读出此前轨道/音符的自动保存，并提示恢复。测试结束已卸载本轮独立 ReleaseCheck 包（其测试数据已删除，日志 ZIP/截图已保留），重新打开用户原 Debug；没有卸载 Debug 或删除用户数据。

本地构建证据：`D:\Desktop\temp_dir\_rt\android-release-production-build.log`、`android-release-logging-tests.log`、`android-releasecheck-logcat.txt`、`android-releasecheck-reinstall-logcat.txt`；设备导出 ZIP 为同目录 `utai-release-logs.zip`，截图为 `utai-release-*.png`。首个校验器因假定 Debug 资源路径而报错，调整为读取 Release 资源表和像素校验后通过。

此处为本地构建时的验证记录。GitHub 发布入口为 [Android v0.12.4](https://github.com/Leskior/UtaiSynthesizerMobile/releases/tag/android-v0.12.4)，发布说明见 [版本记录](releases/v0.12.4.md)，附件包含同一 APK、校验文件、公开签名报告和许可证，源码由对应标签提供。Mobile 使用 `android-v0.12.4` 标签，避免与保留的上游桌面版 `v0.12.4` 混淆。尚未提交应用商店，也未替维护者完成可迁移私钥备份；真机性能、后台/锁屏及完整功能回归仍有前述边界。
