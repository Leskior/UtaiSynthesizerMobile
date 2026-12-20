# UtaiSynthesizerMobile

这是基于 [UtaiSynthesizer 上游桌面版](https://github.com/yasoukyoku/UtaiSynthesizer) 源码开发的 **Android 专用 fork**。目标为 `arm64-v8a`，Android 7.0 / API 24 起；当前开发版本 **0.12.4.3**，第四段为 Android 修订号。手机实验性训练需 Android 8.0 / API 26 及以上。仓库不承担桌面产品兼容维护。

项目是本地歌声合成与 AI 翻唱工作站：React / TypeScript 界面、Tauri Android 桥接、Rust 音频处理与 ONNX Runtime 推理。代码接入情况与设备验收分开记录，不将构建通过等同于全部功能可用。

下载：[GitHub Releases](https://github.com/Leskior/UtaiSynthesizerMobile/releases)。源码推送与本地测试包不等于发布 GitHub Release。原签名正式版可覆盖旧正式版；跨签名不能直接覆盖安装。

## Android 范围

- 保留钢琴卷帘、歌词与音高编辑、多轨音频、撤销重做、工程保存和恢复。
- 保留 ONNX 歌声合成、RVC / SoVITS 声音转换、预转换分离模型、GAME 人声转 MIDI、变速与音频/乐谱导出路径。各模式的 ARM64 回归进度见审计表。
- **提供实验性手机 RVC v2 声线训练。** 当前支持单说话人、40 kHz、768 维、批大小 1。五阶段预处理、文件清单、数据集 ZIP 和训练详情均在手机端运行；训练图从 [独立 Dataset](https://huggingface.co/datasets/Leskior/utai-mobile-runtimes) 按需下载（512 MiB，默认优先 HF Mirror，SHA-256 校验），不打进 APK。
- 优先导入完整 UTAI ZIP 模型包；直接导入 ONNX 时，在系统多选界面同时选择同名 JSON 和引用的 NPY 等附件。RVC 索引接受预提取 NPY，不转换 FAISS `.index`。
- 两款目录内的 UVR MDX-Net Karaoke 模型已经是 ONNX，Rust 可按上游文件指纹生成对应配置，无需 Python。其它模型通常须提供预转换 ONNX 与配套配置。
- 系统文件选择、另存为和目录导出走 Android Storage Access Framework。正常使用不需要应用宝共享目录。
- 推理使用 XNNPACK → NNAPI → CPU 尝试链；是否采用具体硬件加速取决于模型和设备。0.12.4.1 已在原生 ARM64 手机实测：12 秒 RVC 短谱在会话复用时合成 24.00 秒，触摸滚动条、WAV 和日志导出通过；[结果与适用范围](docs/ANDROID_PHONE_PERFORMANCE_2026-11-03.md)。

## 使用和开发

- [0.12.4.3 开发记录与真机验收边界](docs/ANDROID_DEVLOG_0.12.4.3.md)
- [手机 RVC 训练沙沙声修复与真机验证](docs/ANDROID_RVC_MEL_TARGET.md)
- [0.12.4.3 发布说明草稿](docs/releases/v0.12.4.3.md)
- [0.12.4.1 发布说明](docs/releases/v0.12.4.1.md)
- [人声渲染进度、修补轮次与取消](docs/ANDROID_RENDER_PROGRESS.md)

- [0.12.4.1 下载进度、CPU 配置与手机慢速排查](docs/ANDROID_PERFORMANCE_2026-11-03.md)

- [Android 用户指南](docs/user-guide.zh-CN.md)
- [手机横竖屏布局、手势与界面截图](docs/ANDROID_MOBILE_UI.md)
- [功能核对及待办](docs/ANDROID_PORT_AUDIT.md)
- [当前交接与验证结果](docs/ANDROID_PORT_HANDOFF.md)
- [ARM64 构建说明](scripts/android/README.md)
- [Release 构建、签名与备份](docs/ANDROID_RELEASE.md)
- [应用启动更新检查与 GitHub 访问设置](docs/ANDROID_UPDATES.md)
- [0.12.4.1 图标裁切修复与验证](docs/ANDROID_ICON_AND_UPDATE_2026-11-03.md)
- [仓库结构与本地文件清理](docs/REPOSITORY.md)
- [用户执行的历史应用宝运行证据](docs/ANDROID_ARM64_RUNTIME_VERIFICATION.md)

在现有 Windows / MSYS2 工作区运行：

```powershell
& D:/msys64/usr/bin/bash.exe scripts/android/build-ffmpeg-arm64.sh /d/Desktop/temp_dir
& ./scripts/android/build-arm64.ps1
& ./scripts/android/build-arm64.ps1 -Configuration Release
```

Debug APK 输出：`src-tauri/gen/android/app/build/outputs/apk/arm64/debug/app-arm64-debug.apk`。Release 另整理到 `releases/`，该目录不提交 Git。构建脚本当前依赖本工作区已有工具链与源码缓存，尚不是全新机器的一键安装器。开发机使用 Python 做静态检查，与在 Android 应用内携带 Python 无关。

应用宝的 x86_64 Android 环境经 Houdini 可运行 ARM64 库，可做功能测试；性能与硬件加速仍需真机。Android x86_64 产物等 ARM64 完成验收后再清理，Windows x86_64 工具链仍用于交叉编译。

## 目前限制

签名 Release APK 已可构建，安装包身份、设备检查和升级注意事项见 [Release 记录](docs/ANDROID_RELEASE.md)。完整功能验收边界见 [功能审计](docs/ANDROID_PORT_AUDIT.md)；长工程内存、原生手机后台/锁屏和应用商店发布仍待完成。不提供桌面自动更新、托盘或任意数据根目录迁移。模型存于应用专属目录，卸载应用可能删除数据，请提前导出工程及模型包。

真机已验证预处理及 G/D 更新；停止后续训、完成导出和实际试听仍待完整验收。Android 不携带 Python 或 PyTorch，不在手机上转换原始 `.pth/.pt/.ckpt` 或构建 FAISS 检索索引。其余桌面训练方式不属于当前 Android 支持范围。

## 许可与模型

项目遵循 [AGPL-3.0](LICENSE)。保留上游及第三方声明，完整致谢见 [NOTICE.md](NOTICE.md)。APK 不包含歌手声音模型；辅助权重与自带模型有各自许可，部分禁止商用。请遵守声音、歌曲和模型的授权条件。安全问题参考 [SECURITY.md](SECURITY.md)。


本轮触摸遗漏修复与验证范围见 [Android 触摸审计](docs/ANDROID_TOUCH_AUDIT_2026-11-03.md)。版本规则见 [更新说明](docs/ANDROID_UPDATES.md)。
