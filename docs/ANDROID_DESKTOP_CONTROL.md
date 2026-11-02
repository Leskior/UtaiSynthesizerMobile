# Windows 提权界面控制

用于在开发机上测试以管理员身份运行的应用宝。用户于 2026-11-02 授权助手编写并启动该工具，取代此前“所有点击由用户操作”的安排。Windows 的 UAC 授权仍由用户亲自确认。

## 启动与退出

仓库根目录运行：

```powershell
& ./scripts/android/start-desktop-control.ps1
# 其它 Python 安装路径可通过 -Python 指定。
```

默认使用 `D:\miniconda3\python.exe`，仅依赖 Python 标准库。脚本通过 Windows `ShellExecuteW(..., "runas", ...)` 请求 UAC，后台进程使用 `pythonw.exe`，无须以管理员身份重启整个开发工具。若已有可用进程，再次启动复用当前会话。

也可双击 `scripts/android/start-desktop-control.cmd`。它只为本次 PowerShell 启动设置 ExecutionPolicy，不修改系统策略。

停止：

```powershell
& D:/miniconda3/python.exe scripts/android/desktop-control.py stop
```

后台进程空闲 30 分钟或运行满 4 小时自动退出；没有添加开机启动、计划任务、服务或永久提权设置。用户拒绝 UAC 时启动失败，不能代替用户确认 UAC。

## 操作

```powershell
$uiPython = 'D:\miniconda3\python.exe'
$uiScript = './scripts/android/desktop-control.py'
& $uiPython $uiScript status
& $uiPython $uiScript windows --title UtaiSynthesizer
# 以下 hwnd 使用 windows 命令返回的实际句柄替换。
& $uiPython $uiScript focus --hwnd 0x12345
& $uiPython $uiScript screenshot --hwnd 0x12345
& $uiPython $uiScript click --hwnd 0x12345 --x 500 --y 300
& $uiPython $uiScript doubleclick --hwnd 0x12345 --x 500 --y 300
& $uiPython $uiScript key --hwnd 0x12345 --keys CTRL+O
& $uiPython $uiScript text --hwnd 0x12345 --text '中文工程名'
```

返回 JSON。`status` 的 `elevated: true` 表示后台进程实际取得管理员权限；前台命令本身仍可普通权限运行。

坐标为**窗口左上角起算的物理像素**，包含标题栏。点击前自动聚焦目标，并核对坐标位于窗口内且没有被其它窗口遮挡；无法聚焦或位置被遮挡时返回错误。截图仅截取目标窗口在桌面的可见部分，重叠窗口会出现在图中，所以应先 focus 再截图、核对图像后点击。窗口移出屏幕时返回 `screen_rect` 中的裁剪起点。

按键支持 Ctrl/Alt/Shift 组合、字母数字、Enter/Esc/Tab/Space/Backspace/Delete、方向键/Home/End。文本通过 Unicode SendInput 输入，不使用剪贴板；输入前需确认正确控件已聚焦。

## 本机通信与记录

后台进程仅监听 `127.0.0.1` 的随机端口，以随机 token 验证每条请求。会话信息、截图及操作元数据保存在 `%LOCALAPPDATA%\UtaiSynthesizer\desktop-control`；目录 ACL 限制为当前 Windows 用户和 SYSTEM。HTTP 客户端不走系统代理。

操作仅限窗口查询、聚焦、截图、鼠标和键盘、状态及退出，没有远程执行脚本或 shell 命令的接口。截图只能写入上述目录。`actions.jsonl` 记录动作类型、时间和句柄，不记录输入文本。启动异常写入 `startup-error.log`。停止后删除会话 token 文件，截图与记录保留以供核验。

脚本属于开发工具，不进入 Android APK。ADB 仍优先用于日志、文件及设备命令，桌面工具用于需要实际界面交互的测试。

## 本次实测

- UAC 授权后 `status` 返回 `elevated: true`，后台进程正常运行；退出和重新启动也已执行成功。
- 窗口查询、聚焦、物理像素截图及管理员应用宝内点击成功：点击缺少模型弹窗的“稍后”，截图确认回到主界面。
- 错误 token 返回 HTTP 403；未知动作和窗口外坐标被拒绝；目录 ACL 实测只有当前用户和 SYSTEM。
- 键盘补充 `MapVirtualKeyW` 扫描码后生效。应用宝会拦截 Esc 显示自身退出确认；本次已点击“取消”恢复。Android 返回使用 ADB `shell input keyevent 4`，不要把主界面的 Esc 当成 Android 返回。
- 点击“文件 → 打开”后，ADB 确认顶层活动为 `com.android.documentsui/.picker.PickActivity`、Intent 为 `ACTION_OPEN_DOCUMENT`；截图显示应用宝定制的系统文件选择界面。用 Android 返回取消后截图确认回到空工程。这仅验证选择器启动与取消，没有读取用户文件，不代表工程保存/授权回归已完成。
- Unicode 文本和双击接口已实现，尚未逐一验证应用宝内的输入控件；不能仅根据 SendInput 返回成功认定 Android 控件已接收文本。Ctrl+O 本次未观察到选择器启动，界面测试优先使用已验证的菜单点击。

本次截图、动作记录保留在上述本机目录；没有将包含系统文件列表的截图加入仓库。

后续设备回归已验证 Windows 原生“选择文件”对话框：先查询其独立 HWND，发送 Alt+N，输入完整中文路径并 Enter，可以上传中文 USP/WAV。应用宝接收后还需要点击 Android 文件列表中的文件行；上传完成不等于已返回文件选择结果。Android 主界面文本输入与 Windows 对话框输入是不同路径，不互相替代验收。工程读写和导出结果见 [设备回归](ANDROID_DEVICE_REGRESSION_2026-11-02.md)。
