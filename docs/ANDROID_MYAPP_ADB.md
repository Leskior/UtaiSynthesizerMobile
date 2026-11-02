# 应用宝安装与 ADB（2026-11-02）

## 当前日志增强包

22:15 已通过现有 ADB `install -r` 安装日志增强包，42,610,610 字节，SHA-256 `9d7c17d9868963ae1dbeba42eb85323f558a6f1cb3534b53c8e13225c90c9362`；设备 base.apk hash 一致，22:19 已实际通过日志按钮→系统保存导出 ZIP。操作日志、受控异常和导出内容见 [日志验收](ANDROID_LOGGING.md)。

## 21:34 前次修复包

21:34 已通过现有 ADB `install -r` 安装修复包，42,581,394 字节，SHA-256 `a354fa8221d8b79a00509037957e778ee64571f8d970dac0f8e4a485e6275aaa`。设备 `base.apk` hash 一致。默认合成、工程文件交互与编码等设备结果见 [本轮回归](ANDROID_DEVICE_REGRESSION_2026-11-02.md)。以下 20:55 安装与首次 ADB 查询保留为历史证据。

## 20:55 初始安装证据

- APK：`src-tauri/gen/android/app/build/outputs/apk/arm64/debug/app-arm64-debug.apk`。
- SHA-256：`b35579ee2714b0c6544b711ebaa9114607a53e4640b2c4708e6ff49442934f69`，42,576,934 字节，0.12.4 / 12004，仅 arm64-v8a。
- 助手复制相同 hash 的 APK 到应用宝共享目录并通过系统文件关联打开安装器；本次安装确认由用户亲自操作。之后用户授权使用需 UAC 确认的 [桌面控制脚本](ANDROID_DESKTOP_CONTROL.md) 进行界面测试。
- 应用宝 `Androws.log`：20:55:04 开始安装 `utai-b35579ee-arm64-debug.apk`；20:55:07 `OnVmAppInstallResult` 为 `Success`，错误码 0；20:55:10 `LaunchSucc`。
- 安装缓存 `D:\Program Files\Tencent\AndrowsData\app\loced9a6551edda1b30_com.utaisynthesizer.app_0.12.4.apk` 的 SHA-256 与构建包一致。
- 宿主 `AndrowsData\app\logs\logcatd.log`：20:55:11 Rust 输出应用私有目录 `/data/data/com.utaisynthesizer.app`，部署 8 份字典；20:55:13 完成字典指纹读取。
- 截图显示主界面，以及“缺少必要组件 / 推理核心模型包（约 1.4GB）”提示。此提示本身不是崩溃，当前尚未验证下载或导入模型。

以上仅确认安装、启动及核心初始化。新版 SAF 授权与保存、FFmpeg 编解码、模型推理仍须单独验收。旧包合成证据见 [历史记录](ANDROID_ARM64_RUNTIME_VERIFICATION.md)。

## ADB 开关与连接排查

当前应用宝版本 `5.10.7600.6676`，安装目录为 `D:\Program Files\Tencent\Androws\Application\5.10.7600.6676`。其自带 `adb.exe` 为 ADB 1.0.41 / 33.0.2。

本机设置页面 `offline-page/offline_page.html` 中实际存在 `developer.adb_status` 复选框，但开发者分类默认隐藏。代码中的触发器为 `w(7,500,()=>{I(!0)})`，绑定在左侧“性能”分类点击事件：**设置 → 快速连续点击左侧“性能”7 次（相邻点击小于 500 ms）→ 开发者模式 → adb 调试 → 保存设置**。代码还要求客户端包含 `dev_mode` feature；用户已成功通过上述方式显示该项并勾选。

用户开启后，注册表 `HKCU\Software\Tencent\Androws\Settings\Androws` 的 `AndroidAdbMode` 从 0 变为 1。助手没有直接改注册表，也没有模拟点击。安装确认设置与 ADB 无关，无须关闭。

Androws 进程监听 5555、15118，但它们是宿主 LocalVsockProxy 转发端口。开关关闭时标准 ADB CNXN 没有收到响应；“端口能连接”不等同于 adbd 可用，也不足以判定为 RSA 授权问题。开启开关后，已实测 5555 可用；15118 未在开启后另行验证。

为避免干扰 SDK 的 5037 server，排查使用应用宝自带 ADB 的独立 **5038 server**：

```powershell
$myappAdb = 'D:\Program Files\Tencent\Androws\Application\5.10.7600.6676\adb.exe'
& $myappAdb -P 5038 start-server
& $myappAdb -P 5038 connect 127.0.0.1:5555
& $myappAdb -P 5038 devices -l
```

仓库脚本 `scripts/android/connect-myapp.ps1 -AdbPath $myappAdb` 执行同样的连接，遇到旧 offline transport 会断开该 endpoint 后重连一次；要求设备状态为 `device` 后才查询 shell 身份、Android 版本、ABI、native bridge 和应用包路径。它不模拟点击、不安装 APK、不关闭其它 ADB server。

开启后，先断开旧 offline transport，再重连，实测 `127.0.0.1:5555` 与自动扫描的 `emulator-5554` 均为 **device**。两者对应同一模拟器，脚本固定使用显式 endpoint，避免多个 transport 时 ADB 报错。

## 已成功执行的设备核对

| 查询 | 结果 |
| --- | --- |
| `shell id` | `uid=2000(shell)` |
| `getprop ro.build.version.release` | `13` |
| `getprop ro.product.cpu.abilist` | `x86_64,arm64-v8a,x86,armeabi-v7a,armeabi` |
| `getprop ro.dalvik.vm.native.bridge` | `libnb.so` |
| `dumpsys package com.utaisynthesizer.app` | `primaryCpuAbi=arm64-v8a`，`secondaryCpuAbi=null`，版本 0.12.4 / 12004 |
| `pm path com.utaisynthesizer.app` | 返回设备内安装路径 `.../base.apk` |
| `sha256sum` 设备内 `base.apk` | `b35579ee2714b0c6544b711ebaa9114607a53e4640b2c4708e6ff49442934f69` |
| `run-as com.utaisynthesizer.app id` | 成功切换调试应用身份 `uid=10073(u0_a73)` |
| `pidof com.utaisynthesizer.app` | 查询时进程为 3143 |

当前是具备 ARM64 转译能力的 x86_64 Android 模拟器，不是原生 ARM64 CPU 环境。ADB 通道与调试应用私有目录访问均可用；功能验收的最新状态见上面的回归记录。宿主保存的初始安装摘录为 `../_rt/myapp-b35579ee-install-evidence.log`，初始 ADB 核对日志为 `../_rt/myapp-b35579ee-adb-verification.log`。

应用宝还包含带调用者身份验证的 MCP ADB handler；本次不伪造认证或使用私有 IPC 绕过它。普通 ADB 设置是当前排查路径。
