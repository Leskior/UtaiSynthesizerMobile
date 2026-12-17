# 帮助与社区链接修复（2026-12-01）

## 问题与原因

用户反馈“更多 → 帮助与社区”中的用户指南、项目主页、QQ 群等入口点击后只关闭“项目与工具”菜单，没有打开外部页面。

`Titlebar.tsx` 的五个帮助入口使用 `@tauri-apps/plugin-shell` 的 JavaScript `open()`，并通过 `.catch(() => {})` 吞掉全部失败。菜单本身先关闭是既有行为，因此外部跳转失败时没有反馈。

本机使用的 `tauri-plugin-shell 2.3.5` 中，JavaScript `plugin:shell|open` 对应 `commands.rs::open`，调用 `crate::open::open` → `OpenScope::open` → `open::that_detached`。`open 5.3.5` 在 Android 走 Unix 外部打开器路径，例如 `xdg-open`；它没有调用该插件 Rust `Shell::open` 中的 mobile handler。插件虽附有 Android `ShellPlugin.kt`，也不代表这条 JavaScript 调用会使用 Android Intent。

当前配置已经包含 `shell:default` 和 `plugins.shell.open=true`，所以不能通过重复放开权限解决这条调用路径。代码审阅定位了平台调用问题；本次没有连接手机重现原版具体报错。

## 改动

- 在现有 Android 原生桥接中添加 `openExternalUrl`：校验绝对 HTTP(S) URL，在主线程调用 `Intent.ACTION_VIEW`，附 `CATEGORY_BROWSABLE`，交给系统的浏览器或已关联的应用处理。
- Rust 注册 `android_open_external_url`，前端通过已有、带操作日志的 IPC 边界调用。系统未找到可处理应用等错误回传并记入日志。
- 帮助页的用户指南、项目主页、Score2ConVec、QQ 群、Discord 入口统一使用新入口；打开失败显示本地化提示。QQ 群保留 HTTPS 分享链接，由系统/网页决定是否转至 QQ，不强行构造新的自定义协议。
- 更新提示中的 APK 下载也改用同一原生入口，保留已配置的 GitHub 镜像 URL。
- 保留原始完整 URL，不重新编码或裁剪 QQ 分享参数、镜像下载路径。
- Android 修订版本调整为 `0.12.4.2`（内部 SemVer `0.12.4+android.2`），versionCode `12008`。当前为本地修复版本，已发布版本仍为 `0.12.4.1`。

## 验证范围

全前端测试 **381 项通过、4 项跳过**，其中新增 13 项外部链接测试，覆盖原生 IPC、QQ 查询串保留、镜像下载 URL、失败提示、错误传播及非网页目标拒绝。既有 6 项应用更新检查测试继续通过。TypeScript 与 Vite 生产构建通过。

ARM64 ReleaseCheck 构建用于验证真实 Rust、Kotlin、R8 及打包链。APK 检查增加原生 `openExternalUrl` 方法、`ACTION_VIEW` 和 `CATEGORY_BROWSABLE` 存在性检查；这类静态检查不能替代系统分发链接的设备测试。

构建已通过：独立测试包 `releases/UtaiSynthesizer-0.12.4.2-arm64-v8a-releasecheck.apk`，26,972,116 字节，SHA-256 `795b60b02a334688931a37c92d0ec41ecbc486e535d8ee5c144d76d18b4d26af`。版本为 0.12.4.2 / 12008，唯一 ABI arm64-v8a、非调试、16 KiB ELF 对齐、v2 签名与包内资源检查通过。DEX 中 `ExternalUrlArgs` 和原生方法都在 R8 后保留。此包的证书为本次本机新建身份，不能覆盖旧正式包；签名 SHA-256 `6865d2850a1f9ed964371650969c7c03d6359e98d18e90d84a07caac37a90769`。

恢复原密钥后，另已完成可覆盖正式版的 `releases/UtaiSynthesizer-0.12.4.2-arm64-v8a-release.apk`：26,972,109 字节，SHA-256 `31c46f29006a86bbc9837b74655294f86b02253b126089f380febd47588c5eba`，包名与原证书均与历史正式版一致，versionCode 12008，完整构建与签名检查通过。独立 ReleaseCheck 包仅保留作历史测试身份。

本次 ADB 无已连接设备，没有真机验证浏览器切换、QQ 唤起或加入群聊，也没有发送加入请求。

## 本机签名状态

**后续已找回并恢复原签名。** 原文件位于 Windows 应用包的重定向目录，创建于 11 月 2 日，证书与历史发布一致，原私钥签名验证通过。当前构建路径已恢复，并在 `D:\UtaiSynthesizer-signing-backup\original-20261102\` 另作备份。见 [恢复记录](ANDROID_SIGNING_RECOVERY_2026-12-01.md)。以下为恢复前的调查经过，不代表当前阻塞。

构建前原位置 `%LOCALAPPDATA%\UtaiSynthesizer\signing` 未提供历史签名文件，既有初始化脚本自动创建了一对新密钥/DPAPI 文件。本次从一开始就采用 `-ReleaseCheck`，包名为 `com.utaisynthesizer.app.releasecheck`，不会覆盖正式应用。已在桌面工作区、Documents 和原签名相关目录按密钥文件名检查，暂未找到原密钥备份；没有删除或替换已存在的旧密钥。

历史发布证书 SHA-256 为 `ac2a79121f19d65b4819b7dfdfdbf2a641f7b25d5fd9b83e76c311b1a2cdbcda`。新增正式构建签名检查，证书不符时在构建之前拒绝继续，已验证新密钥被正确拒绝。独立 ReleaseCheck 允许使用测试身份。

恢复前无法用新证书覆盖原版；恢复后已恢复正常更新构建能力。独立测试包与正式更新包须按其实际证书和包名区分。本次不发布 GitHub Release，不改变现有发布附件。
