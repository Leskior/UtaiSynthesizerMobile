# Android 应用更新

从本地 0.12.4.1 构建开始，默认每次冷启动自动检查一次 Mobile 仓库的正式 ARM64 版本；切回后台中的应用不会重复检查。启动渲染后约 6.5 秒开始请求，不阻塞编辑器。设置 → 版本与更新提供持久化开关及手动检查；关闭推理资产检查不会关闭应用更新检查。

## 来源和版本规则

- 仓库为 `Leskior/UtaiSynthesizerMobile`，不是桌面上游。
- 从 GitHub Releases API `/repos/Leskior/UtaiSynthesizerMobile/releases?per_page=30` 读取最近 30 条发布记录。
- 采用设置 → 下载源 → GitHub 的当前配置：所选预设/自定义 HTTPS 前缀优先，失败后直连。直连模式只访问直连；不轮询用户未选的镜像。自定义前缀沿用现有 `<镜像前缀>/<原始完整 URL>` 格式。
- 某些镜像只支持下载附件、不支持 `api.github.com`，这时会按失败处理并尝试直连；两条路都失败则显示/记录检查失败，不会误报“已是最新”。每条路连接限时 6 秒、整个请求限时 12 秒，响应上限 2 MiB。
- 只接受 `android-v主.次.补丁` 的正式发布，忽略 draft、prerelease、桌面标签和资源包标签；按三个整数比较版本，不依赖字符串排序或发布时间。
- 发布记录必须包含精确命名的 `UtaiSynthesizer-版本-arm64-v8a-release.apk`，且附件 URL 必须属于本仓库该标签。附件尚未上传完成的记录不会产生更新提醒。

## 用户交互与日志

发现新版后，等待工程恢复、资源提示等既有确认窗口关闭，再显示新版提醒。同一时刻的手动与自动检查共享请求和提醒。点击“稍后”不下载；点击“下载 APK”按当前 GitHub 设置在系统浏览器中打开对应附件，安装由 Android 系统确认，工程保持打开。

未发现新版时，自动检查安静完成，手动检查显示“当前已是最新的正式版本”。断网、限流、镜像返回网页、请求超时等失败在自动检查时仅写日志，手动检查时显示重试提示。日志包含 IPC 操作、请求路线、失败原因、当前版本和发现版本，可通过现有日志 ZIP 导出。

更新当前没有内置下载进度或静默安装。新版提示会在下次冷启动再次检查，不持久屏蔽某一版本。

## 发布约定和验证

发布新版本需要同步 package/Tauri/Cargo 版本，增加 Android versionCode，使用 `android-v版本` 标签并上传上述 ARM64 APK，保持现有发布签名。`scripts/android/build-arm64.ps1` 自动从 Tauri 版本计算 versionCode，并同步生成项目的 `tauri.properties`。

前端行为测试：

```powershell
npm.cmd test -- src/lib/appUpdate.test.ts src/lib/ipcParity.test.ts
```

网络与发布筛选测试使用生产 Rust 模块，独立编译以避免链接整个 DAW；通过本机 HTTP 服务验证镜像网页/403 后回退、相同/旧版本、429 和非法 JSON，以及草稿/预发布/附件筛选：

```powershell
cargo test --manifest-path scripts/android/update-check-tests/Cargo.toml
```

对应实现为 `src/lib/appUpdate.ts`、`src-tauri/src/app_update.rs` 和 `src-tauri/src/commands/update.rs`。


## 版本编号

桌面基线当前为上游 `0.12.4`，Android 第一次迭代显示为 **0.12.4.1**。第四段是 Android 修订号；只有实际同步上游版本后才改变前三段。npm、Cargo、Tauri 的内部 SemVer 为 `0.12.4+android.1`，前端、支持信息、原生日志及 APK versionName 统一显示四段版本。

Android `versionCode` 独立单调递增，正式 0.12.4.1 为 `12007`，超过此前本地测试包 `12006`。不要直接按第四段推导安装序号。构建脚本检查 npm/Cargo/Tauri 版本一致、APK 的 versionName/versionCode 和签名。下一次 Android 修订同时递增内部 `android.N` 和配置的 versionCode。

更新服务按四个整数逐段比较，三段历史版本视为修订 0；支持 `android-v0.12.4.2` 标签及 `UtaiSynthesizer-0.12.4.2-arm64-v8a-release.apk` 资产。已公开的 0.12.4 保持原身份；历史未发布 0.12.5 的日志和散列保留作验证记录。0.12.4.1 的发布记录见 [版本说明](releases/v0.12.4.1.md)。
