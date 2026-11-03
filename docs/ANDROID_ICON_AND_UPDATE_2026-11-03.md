# 0.12.4.1 图标与启动更新检查

用户提供的小米手机安装/桌面截图显示外圈被裁切。旧前景 XML 使用固定 72dp 居中层，没有随 AdaptiveIconDrawable 请求的边界同比缩放。图层本身在遮罩前会向四周扩张，因此小尺寸下图案过大被裁、大尺寸下又过小。

修复为四边 `19.444444%` 的比例 inset，相当于 108 单位中保留 66 单位图案；同时统一图标背景为根目录图案的 `#1d2422`。多密度 PNG 和原有配色不变。

## 原生验证

`scripts/android/IconMaskProbe.java` 在应用宝 Android 13 中通过 `app_process` 加载 APK 中已编译的实际 drawable，输出 Android 默认遮罩渲染，并按自适应图层扩张规则检查圆形、圆角矩形、超椭圆、泪滴四种遮罩。每种检查 48、72、108、192px 四个边界尺寸。

旧包 16 组累计裁切 2,804 个图案像素，48px 圆形一组裁切 734 个；修复后全部 16 组为 0，且均包含非空图案。计数以与背景色差大于 60、alpha 大于 128 的图案像素判断；属于渲染回归指标。以下是实际 drawable 的遮罩输出对比，左旧右新：

![不同尺寸和遮罩的图标对比](images/android-mobile/icon-masks-before-after.png)

这是 Android 原生 drawable 检查，不等于已在用户的小米桌面复测；手机更新后的启动器缓存和系统主题表现仍需在该手机确认。

验证入口（需要 Android 8+ 的 ADB 设备、JDK 17、SDK 36 和 build-tools 35.0.0；输出保留 JSON 与 PNG）：

```powershell
./scripts/android/verify-icon-masks.ps1 -Apk ./releases/UtaiSynthesizer-0.12.4.1-arm64-v8a-release.apk -AdbPath '<adb.exe 完整路径>' -AdbPort 5038 -Serial '127.0.0.1:5555'
```

不安装 APK、不改变已有应用数据。探针临时文件在设备 `/data/local/tmp/utai-icons-*` 下。

## 应用更新

默认每次启动自动检查 Mobile 仓库，复用已配置的 GitHub 访问路线，提供手动检查和持久开关。只识别带 ARM64 APK 的更高正式版本，默认不因离线而弹窗，发现新版后由用户选择打开 APK 下载地址。完整规则见 [更新说明](ANDROID_UPDATES.md)。

前端更新行为与 IPC 契约 8 项通过，生产 Rust 模块筛选与本机 HTTP 回退 5 项通过。测试涵盖并发检查、已有弹窗、自动检查关闭/取消、断网、错误镜像、限流，以及版本整数比较和非 Android 发布排除。

图标/更新检查点为正式签名的本地 `0.12.4.1 / versionCode 12006` ARM64 APK。后续按用户要求加入渲染进度并发布 `android-v0.12.4.1`，安装序号递增至 12007，见 [Release 记录](ANDROID_RELEASE.md)。APK 的 SHA-256 和签名记录随安装包存于本地 `releases/`，构建检查当前前端、ARM64、图标、原生库依赖、16 KiB ELF 对齐及非调试发布属性。

同版本随后加入下载状态与推理修正，最终包为 26,961,381 字节，SHA-256 `0b74716e72d3a7449773a2afc3b0c2af1fd91c3da6125adfd974e629b808d189`；详见 [性能与下载记录](ANDROID_PERFORMANCE_2026-11-03.md)。原生模型探针与界面预览已验证，最终 APK 未在反馈手机验收。

本轮临时 `.releasecheck` ADB 安装成功，但宿主拒绝 `am start`，进程未启动；应用宝普通协议启动又提示未上架。打开 APK 后出现宿主安装确认，助手未点击，随后仅卸载本轮临时包并恢复生产构建；原 Debug 安装与私有数据保留。该限制使本轮不能声称完成了真实 APK 启动更新请求的端到端检查。
