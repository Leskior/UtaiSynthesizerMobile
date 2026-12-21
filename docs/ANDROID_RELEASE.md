# Android Release 构建与签名

本仓库的发布目标为 Android `arm64-v8a`。Release 采用 Rust `opt-level=3`、LTO、单 codegen unit、符号剥离和 Android R8 压缩，关闭应用/JNI 调试和明文网络访问；仍保留产品的操作日志与 ZIP 导出。

## 构建


在当前 Windows 工作区仓库根目录运行：

```powershell
./scripts/android/build-arm64.ps1 -Configuration Release
```

依赖配置见 [构建脚本说明](../scripts/android/README.md)。APK 输出到 `src-tauri/gen/android/app/build/outputs/apk/arm64/release/app-arm64-release.apk`，正式包另整理到 `releases/`，附 SHA-256、签名报告、R8 mapping 和许可证。脚本验证 ARM64、16 KB ELF 对齐、库与前端一致、文件桥接、图标、FFmpeg 组件、APK 签名、包名及非调试属性。Release 的 aapt2 会缩短资源路径并重压缩 PNG，校验器读取资源表定位后用 Pillow 比较全部 15 张图标的尺寸与 RGBA 像素；Debug 优先比较文件字节。当前宿主 Python 已安装 Pillow 12.2.0，手机不携带 Python。`-CleanApk` 会清理整个 app 构建目录，包括以前的 Debug 产物。

`-ReleaseCheck` 仅用于设备回归，包名增加 `.releasecheck`，与现有安装并存；使用相同 Release 原生代码、优化和签名，但不作为发布包。它与正式包共用构建输出位置，复制保留测试包后应再次运行不带该参数的正式构建。

## 签名身份

原始发布身份在首次构建时创建，采用 RSA 3072 位 / PKCS12 密钥，别名 `utai-release`，证书有效期 10000 天。后续正式构建必须复用该身份，不在缺失时自动重新生成。私钥位于 `%LOCALAPPDATA%\UtaiSynthesizer\signing\utai-android-release.p12`；随机密码以当前 Windows 用户的 DPAPI 加密保存在同目录 `credentials.dpapi`，目录 ACL 仅授权当前用户。构建只通过进程环境传递密码，不打印密码，不将私钥放入 Git 或 APK。仅独立 ReleaseCheck 允许新建测试身份。

DPAPI 凭据与 Windows 账户/机器绑定，仅复制这两个文件不能保证跨机器恢复。请在交互终端制作可迁移备份，并将备份密码单独保管：

```powershell
. ../_tools/env_android.ps1
./scripts/android/backup-release-signing.ps1 -Destination '<安全的仓库外位置>\utai-release.p12'
```

此工具要求自行输入至少 12 字符的备份密码，将**同一私钥**导出为新密码保护的 PKCS12，不修改原签名身份，也不会覆盖现有备份。备份位置由维护者自行选择；本次自动构建未代替维护者输入备份密码。

换机器或 CI 构建可以提供全部四个进程环境变量：`UTAI_ANDROID_STORE_FILE`、`UTAI_ANDROID_STORE_PASSWORD`、`UTAI_ANDROID_KEY_ALIAS`、`UTAI_ANDROID_KEY_PASSWORD`。指向备份密钥，别名仍为 `utai-release`，密码为备份时设置的密码。应通过交互安全输入或 CI secret 设置，避免把密码写入源码和终端历史。只有四项都提供才使用外部签名；部分提供时构建拒绝继续。

## 安装与发布

正式包的 ID 为 `com.utaisynthesizer.app`。Debug 与 Release 签名不同，Android 不允许直接覆盖安装；卸载 Debug 会删除其私有数据。先在应用内导出工程和所需数据，再自行决定切换。并行回归使用 ReleaseCheck，不卸载用户的 Debug。

后续发布保持同一签名并递增 `versionCode`；同一密钥丢失后无法给现有用户直接更新。当前目标为直接分发 APK，尚未配置应用商店提交/AAB。本仓库采用 AGPL-3.0-only；对外提供二进制时应一并提供对应源码、许可证与相关依赖声明，不能仅链接未包含 Android 修改的上游源码。

应用宝的 Houdini ARM64 转译用于功能检查，原生 ARM64 手机性能、后台/锁屏行为仍须单独验证。
历史版本的改动及 APK 校验见 [GitHub Releases](https://github.com/Leskior/UtaiSynthesizerMobile/releases)。
