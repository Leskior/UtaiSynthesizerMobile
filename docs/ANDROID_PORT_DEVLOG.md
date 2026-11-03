# UtaiSynthesizer → Android 移植开发文档 / 开发日志

> **本文件保留为历史流水账。** 当前交接见 [ANDROID_PORT_HANDOFF.md](ANDROID_PORT_HANDOFF.md)，
> 功能与缺口见 [ANDROID_PORT_AUDIT.md](ANDROID_PORT_AUDIT.md)。旧记录中的完成度、ABI、权限和环境结论
> 不代表当前状态；安装、启动及此前界面测试由用户执行，助手读取代码、日志和产物复核。
>
> 以下为原始维护约定（仍适用）。
>
> 本文件是**历史开发记录**。前半部分是「到目前为止做过的全部事情」（回溯整理），
> 后半部分是**动作日志**（Action Log）——每做一步新操作就在末尾追加一条，带时间戳。
>
> 维护约定：
> 1. 新动作追加到 `## 动作日志` 末尾，格式 `### [YYYY-MM-DD HH:MM] 标题`。
> 2. 改了什么代码、为什么改、验证结果如何，三件事都要写。
> 3. 失败/踩坑也要写（"试过 X，因为 Y 失败"），避免下次重蹈。
> 4. 涉及路径一律写绝对路径。

---

# 第一部分：项目全貌（回溯整理，截至 2026-11-01 19:15）

## 1. 目标与决策

| 项 | 内容 |
|---|---|
| 目标 | 把 UtaiSynthesizer 的**歌声合成**管线移植到 Android，尽可能复用 Utai 自己的 parts/core |
| 参照 | OpenUtauMobile（OUM）**仅作参考**，不采用其架构 |
| 源码真源 | `D:\UtaiSynthesizer`（已安装的桌面版，含模型/运行时/ORT 二进制） |
| 工作副本 | `D:\Desktop\temp_dir\UtaiSynthesizer`（改这个，构建这个） |
| 技术栈 | Rust core（不动）+ Tauri 2 Android 打包 + 原 React 前端 |

决策演进：最初考虑「读 Utai 管线 → 借 OUM 的布局/合成逻辑 → 选更简单的框架」，
后经用户明确指示改为「**复用 Utai 全部部件与核心**，OUM 只看不抄」，
于是框架收敛为「保留 Utai 的 Rust core + Tauri 2 Android 包 + Utai 的 React 前端」。

## 2. 合成管线（Utai 架构）

```
乐谱(音符+歌词)
  → Rust 两级 G2P（g2p.rs，含词典 + 音素映射）
  → Score2ConVec (ONNX, auxiliary/score2cv_768.onnx)
  → SVC 解码 (ONNX, sovits/teto_sovits_best.onnx，SoVITS4.0/4.1；可选浅扩散 + NSF-HiFiGAN)
  → 音频 (AudioBuffer → 前端 Web Audio 播放 / 导出)
```

关键事实：`src-tauri/src/inference/`（g2p.rs / score2cv.rs / score2svc.rs / sovits.rs / rvc.rs /
diffusion.rs / engine.rs / features.rs / vocal_range.rs …）**没有任何 `tauri::` 引用**，
只依赖 `crate::{Result, UtaiError}`、`crate::audio::AudioBuffer`、`crate::models::ModelConfig`
⇒ 天然可移植。音频播放是前端纯 Web Audio（`src/lib/audio/playback.ts`），Rust 侧不依赖音频输出设备。

移植靶点：
- `render_score_sovits(...)` — `src-tauri/src/inference/score2svc.rs:1376`
- `ScoreEvt` — `src-tauri/src/inference/g2p.rs:92`
- `VOCAL_FLAT_VOL = 0.1` — `src-tauri/src/commands/inference.rs:1693`（`pub(crate)`）

## 3. 宿主环境（全部工作区本地化）

> `C:\Users\zhjdy\.cargo` / `.rustup` 被沙箱拒绝访问，所以工具链全部放在 `D:\Desktop\temp_dir\_rt\`。

| 项 | 值 |
|---|---|
| `RUSTUP_HOME` | `D:\Desktop\temp_dir\_rt\rustup` |
| `CARGO_HOME` | `D:\Desktop\temp_dir\_rt\cargo` |
| 宿主工具链 | **stable-x86_64-pc-windows-gnu**（rustc 1.99.1）——本机**没有 MSVC/VS**，msvc 宿主链无法链接 build script |
| Android targets | aarch64-linux-android / armv7-linux-androideabi / i686-linux-android / x86_64-linux-android |
| SDK | `D:\Desktop\temp_dir\_android\sdk`（`ndk\27.2.12479018`、`platforms\android-35`+`android-36`、`build-tools\35.0.0`、`platform-tools`） |
| `JAVA_HOME` | `D:\jdk17.0.15` |
| Gradle | `D:\Desktop\temp_dir\_rt\gradle\gradle-8.14.3\bin\gradle.bat`，`GRADLE_USER_HOME=D:\Desktop\temp_dir\_rt\gradle-home` |
| Node | v22.18.0 / npm 10.9.3（`node_modules` 已装） |
| Python | `D:\miniconda3\python.exe`（跑所有辅助脚本） |
| MSYS2 | `D:\msys64`（bash 5.2.37、make 4.4.1、sed/awk/perl/patch 有；**无 autoconf/automake/libtool/nasm/git**；有 `mingw-w64-x86_64-cmake`） |
| bsdtar | `C:\Windows\System32\tar.exe`（libarchive 3.8.9，支持 xz） |

**每次 pwsh 调用的前置动作**（否则环境变量不全）：

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass -Force
. D:\Desktop\temp_dir\_tools\env_android.ps1
```

**关键坑：NDK 的 `bin\ld.exe` 会遮蔽 mingw 的 `ld`** ⇒ `env_android.ps1` 在 NDK 路径之后
**重新把 `C:\Users\zhjdy\.cargo\bin;D:\msys64\mingw64\bin` 前置**，否则每次宿主 gcc 调用
都 rc=1 且 stderr 为空。

## 4. 网络限制（全机 schannel 故障）

- curl / `Invoke-WebRequest` / **cargo 自己的 HTTPS** 全部失败：
  `schannel: AcquireCredentialsHandle failed: SEC_E_NO_CREDENTIALS (0x8009030e)`。
- git 只有加 `-c http.sslBackend=openssl` 才能用。
- **只有 python urllib 能联网** ⇒ `D:\Desktop\temp_dir\_tools\pyfetch.py <url> <dest> <label>`
  是唯一通用下载器（direct → proxy → direct 重试）。
- **绝不在 pwsh 里内联 python**：引号/反斜杠会被 PowerShell 吃掉（本项目已踩 5 次以上），
  一律写成 `.py` 文件再跑。
- cargo 走本地明文 HTTP sparse 镜像：`D:\Desktop\temp_dir\_tools\crates_mirror.py` 监听
  `127.0.0.1:8848`（缓存由 `_tools\seed_crates.py` 播种，628 个 `.crate` / 96.2 MB）。
  **每次 cargo 调用前必须确认镜像活着**：

```powershell
$c = New-Object Net.Sockets.TcpClient; try { $c.Connect('127.0.0.1',8848); 'mirror OK' } catch { 'mirror DOWN' } finally { $c.Dispose() }
# 若 DOWN：
Start-Process D:\miniconda3\python.exe -ArgumentList 'D:\Desktop\temp_dir\_tools\crates_mirror.py' -WindowStyle Hidden -RedirectStandardOutput D:\Desktop\temp_dir\_rt\mirror.log
```

- `--offline` 在本机不可靠，别用。

## 5. 磁盘

`D:` 长期紧张（多次在 4–27 GB 间波动）。曾因 `os error 112`（磁盘满）失败，删除
`_rt\target\aarch64-linux-android`（9.87 GB）与 `_rt\target\x86_64-pc-windows-gnu`（12.87 GB）后缓解。
**做大文件操作前先看 `(Get-PSDrive D).Free/1GB`。**

## 6. Android 移植过程中「必须修」的问题（每条都花了小时级时间）

### 6.1 依赖与配置
- `reqwest` → `default-features = false, features = ["stream","rustls-tls","charset","http2"]`
  （openssl-sys 无法交叉编译）。
- `zstd` → `features = ["no_asm"]`。
- `Cargo.toml` 必须以 UTF-8 写入，否则 cargo 拒绝解析。
- `tauri.conf.json` 的 `bundle.resources` 只能列**仓库里真实存在**的路径
  （Tauri 是「合并平台配置」不是「覆盖」，写错路径直接构建失败）。

### 6.2 桌面专属 API 门控
`#[cfg(desktop)]` / `#[cfg(mobile)]` 包住：托盘、`tauri::menu`、`tauri_plugin_window_state`
（`StateFlags`/`AppHandleExt`）、updater 插件、`WebviewWindowBuilder::decorations`、
`window.unminimize()`。`creation_flags` 换成 `crate::util::hide_console()`。
`dirs_next` 移除；`legacy_log_dir()` 加 `#[cfg(target_os = "android")]` 分支 →
`/data/data/com.utaisynthesizer.app/files/logs`。

### 6.3 `app.path()` 在 Android 上自死锁
路径解析是 JNI 调用，被派发到 Android 主线程；而 `setup()` 也跑在主线程 ⇒ 死锁。
对策：`app_dir_early` 由常量/env 推导（`/data/data/com.utaisynthesizer.app`），
legacy-AppData 回退分支 `#[cfg(desktop)]`。

### 6.4 ORT 初始化
- `ort::init().commit()` **只是登记配置，不创建环境**；环境在 `environment::current()` 里创建。
  在那里调 `quiet_ort_logging()` 会在 Android 上挂死 ⇒ Android 分支**整个跳过**它。
- **ORT API 版本不匹配 = 静默死锁（4 小时的真凶）**：
  `ort-sys 2.0.0-rc.12` 默认 `api-24` ⇒ `GetApi(24)` 打在 maven `onnxruntime-android 1.22.0`
  （最高 API 22）的 `.so` 上返回 **null**，随后在持有全局 `G_ENV` 锁的情况下无声挂死
  （进程活着、CPU 0、无 panic、无 ANR）。
  **修复**：换成 **onnxruntime-android 1.24.3**，四个 ABI 的 `.so` 存于
  `D:\Desktop\temp_dir\_probe_ort\x86_64_1243\`：
  `x86_64_libonnxruntime.so` 31,316,520 / `arm64_v8a_libonnxruntime.so` 25,831,632 /
  `armeabi_v7a_libonnxruntime.so` 18,356,280 / `x86_libonnxruntime.so` 31,046,864，
  放到 `jniLibs/<abi>/libonnxruntime.so`。

### 6.5 白屏
`tauri.conf.json` 的 `app.windows` 是 `[]` ⇒ `setup()` 不建窗口，mobile stub 只**查询**
`get_webview_window("main")`。修复（`_tools\patch_mobile_webview.py`）：`#[cfg(mobile)]` 下
若不存在则 `WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::App("index.html".into())).build()`。
另：前端只在 `--features custom-protocol` 构建时才被内嵌（`tauri-codegen` 在 dev+dev_url 时跳过资产）。

### 6.6 词典
Android 上 `bundle.resources` 不生效 ⇒ `build.rs` 的 `embed_dictionaries()` 把
`../data/dictionaries/*.tsv` 编成 `UTAI_DICT_FILES`，`provision_bundled_dictionaries()`
在启动时写到 `<app_dir>/data/dictionaries`。

### 6.7 启动「缺少必要组件」弹窗
判据（`src/lib/startupCheck.ts`）：`converter_env_ready` **且** `asset_pack_status` 的
`aux-inference.missing == 0` 才不弹。
- `converter_env_ready` 原本检查 Windows 专属 `.venv/Scripts/python.exe` ⇒ Android 永远 false ⇒
  打补丁让 Android 返回 `true`（marker `[utai-android-converter]`）。转换器在 Android 上确实不可用，
  真去用时报 `RUNTIME_PACK_REQUIRED`。
- `AUX_FILES` 是 13 项 + 独立的 `aux-autotune` 包 ⇒ **少一个文件弹窗就永久卡住**。

### 6.8 模型灌入
应用宝共享目录：guest `/data/share` ← 宿主 `D:\Program Files\Tencent\AndrowsData\app`
（`androws.abox` 里写的是 `C:\AndrowsData\app`，但 `C:\AndrowsData` 不存在，真实是 D: 下那个）。
`android_sync_models_from_share()` 从 `/data/share/utai-data/data/models` 复制 **18 个文件**
（15 个 `auxiliary`（其中含 `autotune_a1.json` / `autotune_a1.onnx` 与两份 NOTICE） + 3 个 `sovits`，共 **1.51 GB**；2026-11-02 实测 18 文件）到 app 私有目录，
用 `.part` + `rename_with_retry`；**早退探针必须检查全部 18 个**（曾只探一个文件，
导致半灌状态永久卡死，marker `[utai-android-modelsync-complete]`）。

### 6.9 渲染崩溃（SIGSEGV @ 0x0）
用户点「渲染」→ 崩溃：`Fatal signal 11 (SEGV_MAPERR), fault addr 0x0 in tid 4744 (tokio-rt-worker)`。
调用栈：`render_vocal_segment → ensure_aux_loaded_on → load_model_with → build_session →
build_session_auto → SessionBuilder::with_execution_providers`。
**根因**：渲染走 `DeviceConfig::Auto`，会探测 CUDA 和 DirectML；Android 版 ORT 只有 CPU EP，
`ort` 的 `with_execution_providers` 通过 `GetExecutionProviderApi` 拿到 **NULL** 指针后解引用
⇒ 原生段错误（不是 Rust panic，所以没有 panic 日志）。自测没崩是因为它显式设了 `Cpu`。
**修复**（marker `[utai-android-ep]`，`src-tauri/src/inference/engine.rs`）：
- `build_session_auto`：`let android_cpu_only = cfg!(target_os = "android");`，
  `skip_cuda` 加 `android_cpu_only`，`let try_dml = !crate::ort_build_is_cuda() && !android_cpu_only;`
- 显式 `DirectMl` 分支前置 `DML_UNSUPPORTED_ON_ANDROID`，显式 `Cuda` 分支前置
  `CUDA_UNSUPPORTED_ON_ANDROID`。
用户随后确认：「好了现在看起来能正常工作了」。

## 7. 构建 / 安装流水线（可重复）

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass -Force
. D:\Desktop\temp_dir\_tools\env_android.ps1

# 1) Rust（增量 25–45 s）
cd D:\Desktop\temp_dir\UtaiSynthesizer\src-tauri
cargo build --target x86_64-linux-android --features custom-protocol

# 2) 拷进 jniLibs（同目录还需要 libc++_shared.so 1,617,608 / libonnxruntime.so 31,316,520）
Copy-Item -Force 'D:\Desktop\temp_dir\_rt\target\x86_64-linux-android\debug\libutai_lib.so' `
  'D:\Desktop\temp_dir\UtaiSynthesizer\src-tauri\gen\android\app\src\main\jniLibs\x86_64\libutai_lib.so'

# 3) 前端（只在改了前端时才需要）
cd D:\Desktop\temp_dir\UtaiSynthesizer
$env:TEMP='D:\Desktop\temp_dir\_rt\tmp2'; $env:TMP=$env:TEMP   # 宿主 %TEMP% 被沙箱拒写，esbuild 会失败
npx tsc -b; npx vitest run; npx vite build

# 4) Gradle（25–32 s）
cd D:\Desktop\temp_dir\UtaiSynthesizer\src-tauri\gen\android
& 'D:\Desktop\temp_dir\_rt\gradle\gradle-8.14.3\bin\gradle.bat' --no-daemon :app:assembleX86_64Debug

# 5) 安装（必须用唯一文件名，否则应用宝会重装缓存里的旧包！）
D:\miniconda3\python.exe -X utf8 D:\Desktop\temp_dir\_tools\install_apk.py stage
```

- **用户必须手点「信任此应用」+「已知潜在风险，依然安装」**（这是每次安装唯一的阻塞点）。
- 安装结果别信 `install_apk.py log`（常返空），直接 grep
  `D:\Program Files\Tencent\AndrowsData\app\logs\logcatd.log` 里的
  `utai-boot|utai-selftest|modelsync|INSTALL_SUCCEEDED|utaisynthesizer`。
- 该日志文件约 10 MB、噪声极多（`SensorManager RotationTrace DROP` 刷屏）。

## 8. 验证手段（不依赖用户点击）

1. **宿主端到端测试**：`src-tauri\tests\score_render_e2e.rs`（`#[ignore] fn score_to_audio_end_to_end`）
   ⇒ `peak=0.9200 rms=0.2624 nan=false`，RTF 0.455。
   需要给 exe 嵌 comctl32 v6 清单（`_tools\utai_test.manifest` + `mt.exe -outputresource:<exe>;#1`），
   否则 `TaskDialogIndirect` 缺失 → `STATUS_ENTRYPOINT_NOT_FOUND (0xc0000139)`。
2. **VM 内自测**：`android_selftest()` 在 boot 后跑同一条链，logcat 打
   `[utai-selftest] DONE n=105984 peak=0.9200 rms=0.2620 nan=false`，
   sessions 5.86–9.68 s，RTF 0.563（**注：这是 1.22.0 时代的数字，已被 2026-11-02 的
   同进程 A/B 取代 —— 见 `ANDROID_PORT_HANDOFF.md` §3.2**）；WAV 写 `<data>/selftest/selftest.wav`，
   再用 `std::fs::write` 导出到 `/data/share/utai-data/selftest.wav`（424,004 B）。
   - `fs::copy` 会被 SELinux 拒（`avc: denied { setattr }` on 9p），只能 `fs::write`。
   - logcat 分块传 base64 会丢行（曾 105/176 块），不可用。
3. **宿主 vs Android 逐音符 RMS 对比**：0.2481/0.2490、0.1775/0.1780、0.2402/0.2410、
   0.3058/0.3068、0.3163/0.3176 ⇒ 差 <1%，声学内容一致。

## 9. 应用宝（腾讯 MyApp）作为 Android 运行环境

- 它是 Hyper-V/HCS 虚拟机（`TVM_3000`，Android 13，x86_64 `AOSP_on_Intel_Platform`，
  SM-N9860 伪装），**不是 Google 模拟器**。Google 模拟器在本机是**确认的死路**（无嵌套虚拟化）。
- **adb 不可用**：15118 端口能 TCP 连上但从不发 adb banner；扫 IP 无结果。
  只能用 UI + `/data/share`。
- 安装方式：删掉 `D:\Program Files\Tencent\AndrowsData\app\` 里的 `*.apk`，
  把新包复制成**唯一名字** `utai-<HHmmss>-x86_64-debug.apk`，`Start-Process` 它，
  应用宝会弹「安装本地APK」。**用重名会静默重装缓存里的旧文件**（这是「旧二进制还在跑」之谜的成因）。
- 宿主 2560x1600 @175%，UI 脚本需 `SetProcessDpiAwarenessContext(-4)`（`_tools\win_ui.py`）。
- **`/storage/emulated/0/Download` 的宿主镜像不在 `AndrowsData` 下**，而在 `D:\腾讯应用宝文件管理\下载\`（应用宝的文件管理导出目录）。
  验证导出产物时必须先看这里；`...\utai-data\out\` 已不再是导出落地处。
- **VM 内输入注入不可靠**：`SetCursorPos`/`SendInput` 都返回成功，但点击不产生任何界面变化，
  且前台窗口常被抢走 ⇒ 已放弃合成点击。**用户指示（m03910）**：
  「像点击什么的你直接让我点吧你的多模态能力和控制能力实在不怎么好」⇒ 一切 VM 内点击交给用户。

## 10. 常用工具脚本（`D:\Desktop\temp_dir\_tools\`）

| 脚本 | 用途 |
|---|---|
| `env_android.ps1` | 环境变量（RUSTUP/CARGO/JAVA/NDK/SDK/GRADLE + PATH 顺序修正） |
| `pyfetch.py` | 唯一可用的 HTTPS 下载器 |
| `crates_mirror.py` | cargo 本地 sparse 镜像（8848 端口） |
| `install_apk.py stage\|log` | 暂存并启动 APK 安装 / 读 logcat |
| `win_ui.py find\|list\|shotrect` | 找窗口、列窗口、按屏幕坐标截图（DPI 感知） |
| `check_so.py` | 检查 `.so` 里的内嵌标记 |
| `wav_stats.py` | WAV 统计（逐音符 RMS/peak） |
| `patch_*.py` | 所有源码补丁脚本，幂等，带 marker 注释 |

已用过的 patch 脚本（幂等、可重复跑）：
`patch_mobile_webview.py`、`patch_android_converter.py`、`patch_modelsync_full.py`、
`patch_modelsync_probe.py`、`patch_android_selftest.py`、`fix_selftest_thread.py`、
`fix_selftest_models_path.py`、`patch_selftest_export.py`、`patch_selftest_b64.py`（废弃）、
`patch_selftest_fswrite.py`、`patch_android_ep.py`、`patch_android_ep2.py`、
`patch_rustplugin.py`、`add_exchange_i18n.py`、`add_exchange_codes.py`。

## 11. 功能缺口盘点（Android 版 vs 桌面版）

### 真缺口
| # | 缺口 | 影响 | 状态 |
|---|---|---|---|
| 1 | Python 转换运行时（PyTorch 磁盘包全是 Windows x86_64） | 导入 `.pth/.ckpt`→ONNX、MSST 自动转 ONNX、**训练全模块**、试听候选转换 | 未修（见第 12 节方案） |
| 2 | ffmpeg 缺失 | 导出 **flac/mp3/ogg/opus/m4a** 全走 `encode_ffmpeg`，缺则 `EXPORT_FFMPEG_MISSING`；非 symphonia 格式（Opus/WMA/APE/WavPack）导入 | **已修**（自编译 `libffmpeg.so` 进 APK，五种格式 VM 内实测通过） |
| 3 | 文件对话框返回 `content://` | 导出音频/导出乐谱/保存工程/打开工程/导入模型全废（连 WAV 导出也卡这） | **已修 + 已验收**（SAF URI 直写，见第 13 节） |

只有 WAV 导出是纯 Rust（hound）本来就可用；导入侧 symphonia 已开
`["mp3","flac","ogg","vorbis","pcm","wav","aac","isomp4","mkv"]`，所以这些格式**导入**本来就可用。

### 不算缺口（桌面专属）
托盘、原生菜单、窗口状态、自动更新、多窗口装饰 —— 全部 `#[cfg(desktop)]`。

### 移植债（待办）

> **2026-11-02 18:15 复核修正**：下面第一条是**过期错误记录**。arm64 的
> `libonnxruntime.so` 实测已是 **1.24.3**（25,831,632 B，`llvm-readelf` 确认 AArch64，
> `llvm-strings` 含 `VERS_1.24.3`）。真正陈旧的是 `libutai_lib.so` 与缺失的 `libffmpeg.so`。
> 完整分析见 `docs/ANDROID_PORT_HANDOFF.md` §4.1。

- ~~`arm64-v8a/libonnxruntime.so` 仍是 **1.22.0**（18,214,224 B）~~ → **已修正：现为 1.24.3，
  25,831,632 B。**（1.22.0 只残留在**已过期的 arm64 APK**里，见下条。）
- `arm64-v8a/libutai_lib.so` 是旧构建（468,261,544 B，11-01 13:51），**早于 SAF / base64 PCM /
  平台标志 / EP 链全部工作**；同目录的 `app-arm64-debug.apk`（942,915,220 B，11-01 13:52）
  也带着 1.22.0 的 ORT 且**没有 `libffmpeg.so`** ⇒ 该 APK 不可用，需在新基线上整体重建。
- `armeabi-v7a` / `x86` 目录**只有** `libonnxruntime.so`，缺 `libutai_lib.so` 与 `libffmpeg.so`
  ⇒ 这两个 ABI 编出的 APK 起不来。
- 前端无 `platform()`/触屏适配，UI 是桌面布局原样搬过来的。
- `AndroidManifest.xml` 只有 `INTERNET` 权限。

## 12. 第 1 条缺口（Python）的方案分析（本轮结论）

Android 上嵌 CPython 的正规做法确实存在：**Chaquopy**（Gradle 插件，把 CPython + pip 包装进 APK）、
**python-for-android**（Kivy 生态）、**CPython 官方 Android 支持**（3.13 起官方文档有
"Using Python on Android"，嵌入式解释器 + 交叉编译）。

**但问题不在解释器，在 PyTorch**：官方没有 Android 的 PyTorch Python wheel
（`org.pytorch:pytorch_android` 是给 Java 推理用的 AAR，不是 Python 包）。
要在 Android 上 `import torch` 得自己交叉编译整棵 PyTorch，体积以 GB 计；
而 Utai 的转换/训练脚本都是桌面 PyTorch 代码。**在手机上转模型/训练性价比极低。**

**推荐解法（且已被第 3 条修好的交换桥打通）：**
1. 桌面侧转换：`.pth → .onnx` 在 PC 上做（用 `D:\UtaiSynthesizer` 自带的转换器），
   把产出的 `.onnx` + `.json` 丢进 `...\utai-data\in\`，Android 端「导入模型」直接选 `.onnx`
   （Utai 本来就支持「给 `.onnx` 就不需要转换」）。
2. 训练同理：桌面训练完把 ONNX 拷过来。
3. 可选的自动化（尚未实现，候选功能）：Android 端把待转换的 `.pth` 写进 `out\`（带一个
   `convert.request.json` 描述目标格式），宿主侧一个 watcher 脚本自动转换并写回 `in\`，
   app 端轮询到 `.onnx` 就自动导入 —— 等价于「把 PC 当转换后端」，用户体验上像手机自己在转。
4. 若确实要在设备上做：只能走 Chaquopy + 自编译 PyTorch（不推荐，包体 +2 GB，且无 GPU）。

---

## 13. 第 3 条缺口（文件对话框 / `content://`）的最终解法（已验收）

**两次方案演进：**
1. 初版：绕开 SAF，让 app 往 `/data/share/utai-data/out/` 写、从 `in/` 读（交换目录桥）。
   能用，但用户明确要求（m05288）「还是弹系统保存框，在系统框里选位置，软件写到那个位置」。
2. 终版：**保留系统 SAF 保存框，并把 `content://` 当成真正可写的目标**。

**关键发现：`tauri-plugin-fs` 已经自带 Android content URI 写能力**，不必自写 Kotlin 桥。
`tauri_plugin_fs::Fs::open(FilePath::Url(uri), OpenOptions)` 在 Android 上走
`run_mobile_plugin("getFileDescriptor")` → Kotlin `contentResolver.openAssetFileDescriptor(uri, "wt")`
→ `detachFd()` → `std::fs::File::from_raw_fd`，拿到的是真文件句柄，之后就是普通 `write_all`。
桌面上同一个调用走 `std::fs::OpenOptions`，**行为完全不变**（一套代码两端通）。

**统一目标层（`src-tauri\src\util.rs`，marker `[utai-android-saf]`）：**
`is_content_uri` / `open_dest_for_write` / `open_dest_for_read` /
`copy_file_to_dest`（非 URI 先试 `rename`，否则 1MB 缓冲拷贝）/
`write_bytes_to_dest` / `materialize_for_read`（URI 读前先复制进 cache，给需要 seek 的 zip 用）。

**第二个缺口：Android 上没有 raw IPC body。**
Tauri 官方在 `InvokeBody` 文档里写死：Android 上永远是 `InvokeBody::Json`，且
`window.ipc.postMessage` 只收字符串 ⇒ 原 `export_audio_pcm_chunk` 的 `InvokeBody::Raw` 必然报
`EXPORT_BAD_PCM: expected a raw chunk body`。官方建议「把原始字节当 base64 String 传」。
→ `Cargo.toml` 加 `base64 = "0.22"`，新增命令 `export_audio_pcm_chunk_b64(chunk: String)`，
前端 Android 分支把每块 PCM 转 base64（8MB → 约 10.7MB 文本，只放大 33%；数字数组方案会放大 5 倍）。

**验收证据（用户 m05806：「提示了导出完成，你看看」）：**
- logcat：`com.android.documentsui/.picker.PickActivity` 正常起落（真 SAF 框走完），
  `txshare_folder_manager` 记录 `path=/data/media/0/Download/export.mp3%20%281%29`，
  **无任何 `EXPORT_*` 错误码**。
- 产物在宿主 `D:\腾讯应用宝文件管理\下载\export.mp3 (1)`，**82,590 B，23:36:44**。
- 宿主 `D:\UtaiSynthesizer\ffmpeg.exe` 校验：
  `mp3, encoder Lavf61.7.100, Duration 00:00:02.00, 44100 Hz, stereo, 320 kb/s`，ID3v2.4 头。
  ⇒ 真 MP3、可播放，链路 base64 PCM → ffmpeg/hound → SAF 写入全通。

# 第二部分：动作日志（Action Log）

> 从这里往下是流水账，只追加、不改写。较早的条目是回溯补记，标注「(回溯)」。

### [2026-11-01 16:27] (回溯) 白屏修复 + 首次成功启动
`patch_mobile_webview.py` 让 `#[cfg(mobile)]` 下主动创建 main 窗口；`--features custom-protocol`
确保前端被内嵌。APK 993,044,003 B。

### [2026-11-01 16:44] (回溯) 模型首次灌入（8 文件）+ 自测线程
`android_sync_models_from_share` 首版只搬 8 个文件，`[modelsync] done: 8 copied, 0 failed`。
自测放独立线程（`std::thread::spawn`），因为建 session 会阻塞几十秒而 `setup()` 必须返回。

### [2026-11-01 17:14] (回溯) ORT 1.24.3 替换 → 自测首次全通
换掉 1.22.0 后 `[utai-selftest] DONE n=105984 peak=0.9200 rms=0.2626 nan=false`，RTF 0.563。
WAV 用 `fs::write` 导出到 `/data/share/utai-data/selftest.wav`（424,004 B），
逐音符 RMS 与宿主差 <1%。

### [2026-11-01 17:43] (回溯) modelsync 扩到 18 文件 + `converter_env_ready` Android 分支
启动弹窗消失，DAW 完整渲染。

### [2026-11-01 17:54] (回溯) 用户手动点渲染 → SIGSEGV
见 6.9。修好并经用户确认「好了现在看起来能正常工作了」。

### [2026-11-01 18:18] (回溯) 用户定优先级
「先修你说的第三条吧…第一条和第二条也有对应解法吧」。⇒ 先修文件对话框缺口。

### [2026-11-01 19:00] (回溯) 文件交换桥落地
新增 `src-tauri/src/commands/files.rs`（`exchange_dir`/`exchange_list`/`exchange_reserve`）、
`src/lib/fileDialog.ts`、`src/components/common/ExchangePicker.tsx` + `.css`，
9 处 dialog 调用点全部改走包装层，三语 i18n + 6 个新错误码补齐。
`tsc` 无错、`vitest` 483 passed、APK 993,500,331 B 装机，VM 内自测 rms=0.2620 全通。

### [2026-11-01 19:10] 宿主侧建交换目录 + 放测试文件
- 建 `D:\Program Files\Tencent\AndrowsData\app\utai-data\in\` 与 `out\`
- 把 `selftest.wav` 复制成 `in\test-vocal.wav`（424,004 B），供用户验证「导入」路径。

### [2026-11-01 19:15] 用户下达本轮指令
1. **先修第 2 条（ffmpeg）**。
2. 问：不引入手机版 Python，能否实现模型转换和训练？（见第 12 节结论）
3. **写开发文档**，记录此前所有操作，并在之后每次新行动时追加（即本文件）。

### [2026-11-01 19:16] 环境勘察（为 ffmpeg 方案定案）
- 磁盘 `D:` 剩 **4.34 GB**。
- MSYS2：`bash.exe`(5.2.37) / `mingw32-make.exe` / `usr/bin/make.exe` 都在；
  **autoconf/automake/libtool/nasm/yasm/git 均无** ⇒ 只能跑发布包自带的 `configure`，
  且 ffmpeg 必须 `--disable-x86asm`。
- NDK 有 `x86_64-linux-android21-clang`（无扩展名的 sh 包装，MSYS2 bash 可直接跑）+ `.cmd` 版。
- `C:\Windows\System32\tar.exe` = bsdtar 3.8.9（支持 `.tar.xz`）。
- **`app/build.gradle.kts` 的合并清单是 `android:extractNativeLibs="false"`** ⇒
  jniLibs 里的 `.so` 不会被解包到 `nativeLibraryDir`，**无法从那里 exec 一个二进制**。
  要跑 ffmpeg CLI 必须打开 legacy packaging（`jniLibs.useLegacyPackaging = true`），
  代价是 522 MB（libutai_lib 489 + ORT 31 + libc++ 1.6）会被解包到 `/data`。
- `export_audio.rs` 的编码参数：`-c:a flac` / `libmp3lame` / `libvorbis` / `libopus` / `aac`，
  输入是 `-f f32le -ar .. -ac 2` 原始 PCM ⇒ **要覆盖全部 5 种格式，ffmpeg 必须带
  libmp3lame + libvorbis + libopus 三个外部库**（flac/aac 是 ffmpeg 原生编码器）。
- 结论：走「自编译静态 ffmpeg CLI（+ 3 个外部编解码库）→ 命名 `libffmpeg.so` 放 jniLibs →
  `find_ffmpeg()` 加 Android 分支（用 `/proc/self/maps` 从已加载的 `libutai_lib.so`
  反推 nativeLibraryDir）」这条路。

### [2026-11-01 20:36] ffmpeg 缺口闭合：五种导出格式在 Android 全部实测通过

**结论：第 2 条缺口（ffmpeg）已解决。** flac / mp3 / ogg / opus / m4a 五种导出格式
在应用宝 VM 里全部 `status=Some(0)`，产物真实落盘到宿主共享目录。

编译链（MSYS2 bash，脚本 `_tools\ff_build_android.sh`）：

| 库 | 产物 | 大小 | 说明 |
|---|---|---|---|
| libmp3lame 3.99 | `libmp3lame.a` | 426,598 | 必须 `ac_cv_header_xmmintrin_h=no`，否则 SSE 向量例程的嵌套 `.a` 在 llvm-ar 下失败 |
| libogg 1.3.5 | `libogg.a` | 31,546 | GitHub 源码包**无 `configure`**，用 `_tools\ff_build_ogg_manual.sh` 手编（手写 `config_types.h`） |
| libvorbis 1.3.7 | `libvorbis.a` / `libvorbisenc.a` | 285,454 / 774,662 | |
| libopus 1.5.2 | `libopus.a` | 856,988 | |
| ffmpeg 7.1.1 | `ffmpeg` → `libffmpeg.so` | 4,567,736 | 静态链接，NEEDED 仅 `libm.so` + `libc.so`，PIE 可 execve |

三个必踩的坑（都已修好，修复脚本幂等）：

1. **`MSYS_NO_PATHCONV=1` 是致命的**：它关掉子进程的 POSIX→Windows 路径转换，而
   `llvm-ar.exe` / `llvm-ranlib.exe` 是原生 Windows 程序，收到 `/d/...` 就报
   `unable to load '...': No such file or directory`。`_tools\ff_fix_pathconv.py` 剥掉它。
2. **pkg-config 丢 private 依赖**：ffmpeg 调 `pkg-config --cflags --libs`（不带 `--static`），
   libvorbis / libopus 把 `-logg` / `-lm` 写在 `Libs.private`，全被丢弃 ⇒
   `ld.lld: undefined symbol: oggpack_write / cos / log10 / exp2`。
   `_tools\ff_fix_pc.sh` 把 private 依赖提升进 `Libs`，并补了 upstream 没有的
   `libmp3lame.pc` 与 `opus.pc`。
3. **`--enable-libX` 只启用库，不启用编码器**：编码器本身要显式列在
   `--enable-encoder=...,libmp3lame,libvorbis,libopus`；**封装器也要显式列**，
   否则按扩展名找不到 muxer ⇒ `Unable to choose an output format for '.../ffprobe.mp3'`。
   最终 muxer 白名单：`flac,mp3,ipod,ogg,opus,mp4,adts,pcm_s16le`。

打包方式：`app/build.gradle.kts` 加 `packaging { jniLibs { useLegacyPackaging = true } }`
（`_tools\patch_android_ffmpeg.py`）—— 因为合并清单原本是 `extractNativeLibs="false"`，
`.so` 直接从 APK mmap、不落盘，就无处 execve。打开后合并清单变 `extractNativeLibs="true"`，
APK 从 993 MB 缩到 285 MB（大 `.so` 改 deflate 压缩，安装时解包到 `/data`）。

`find_ffmpeg()` 的 Android 分支（`src-tauri\src\audio\mod.rs`）：读 `/proc/self/maps`，
找以 `/libutai_lib.so` 或 `/libonnxruntime.so` 结尾的映射行，取 `parent()` 作为
nativeLibraryDir，返回 `dir.join("libffmpeg.so")`。实测返回
`/data/app/~~.../com.utaisynthesizer.app-.../lib/x86_64/libffmpeg.so`，正确。

设备内实测（`android_ffmpeg_probe()`，marker `[utai-android-ffprobe-f32le]`，
pid 7212，20:34:25）：探测**用 f32le 原始 PCM 输入**，与 `export_audio.rs` 的真实
输入形状完全一致（lavfi 被 `--disable-everything` 关掉，且真实导出器也从不使用它）：

```
[ffprobe] size = 4567736 bytes
[ffprobe] -encoders status=Some(0) found=["flac","libmp3lame","libvorbis","libopus","aac"]
[ffprobe] encode flac (flac)         status=Some(0) bytes=8448
[ffprobe] encode mp3 (libmp3lame)    status=Some(0) bytes=16970
[ffprobe] encode ogg (libvorbis)     status=Some(0) bytes=4114
[ffprobe] encode opus (libopus)      status=Some(0) bytes=394
[ffprobe] encode m4a (aac)           status=Some(0) bytes=1273
```

宿主侧 `D:\Program Files\Tencent\AndrowsData\app\utai-data\out\` 里五个文件全部出现
（flac 8,448 · m4a 1,273 · mp3 16,970 · ogg 4,114 · opus 394，20:34:23–24）。
探测完成后已清理这些临时文件。

APK：`utai-203355-x86_64-debug.apk` 285,541,909 B，`lib/x86_64/` 四项
（libutai_lib 489,737,856 / libonnxruntime 31,316,520 / libffmpeg 4,567,736 /
libc++_shared 1,617,608），`20:34:12 INSTALL_SUCCEEDED`。
自测链路同时保持全通：`[utai-selftest] DONE n=105984 peak=0.9200 rms=0.2622 nan=false`。

### [2026-11-01 21:10] 修复导出弹 SAF 框：isAndroid() 恒为 false

**症状（用户 m05069「报错了你自己看日志吧」）**：点导出 → 弹出的仍是 Android 原生 SAF 保存框
（`com.android.documentsui.picker.PickActivity`），文件建在 `/data/media/0/Download/export.mp3`
且 `size=0`，Rust 拿到 `content://` 后写不进去。

**根因**：`fileDialog.ts` 的 `isAndroid()` 读 `__TAURI_INTERNALS__.metadata.currentOs` —— **这个字段不存在**。
Tauri 的 `core.js:10` 把 os 名放在 IIFE 私有常量里（`const osName = __TEMPLATE_os_name__`，只用于
`convertFileSrc` 判断），`metadata` 只有 `currentWindow` / `currentWebview`。所以判断恒 false，
代码走进了桌面分支，弹真 SAF 框。

**修复（marker `[utai-android-platform-flag]`）**：
1. `src-tauri/src/lib.rs` 的 `#[cfg(mobile)]` 窗口创建处加
   `.initialization_script("window.__UTAI_ANDROID__ = true;")`。
2. `src/lib/fileDialog.ts` 的 `isAndroid()` 改成双信号：
   `window.__UTAI_ANDROID__ === true` **或** `navigator.userAgent.includes("Android")`。
   双信号是必要的：wry 把 initialization_script 转成 AndroidX
   `WebViewCompat.addDocumentStartJavaScript`，设备 WebView 缺 `DOCUMENT_START_SCRIPT` 特性时会
   **静默不注入**（AOSP 常见），UA 兜底。
3. 模块加载时打一行 `[utai-saf] isAndroid=… injected=…` 到 console —— Android WebView 的
   `console.*` 会被 wry 的 `RustWebChromeClient` 转进 logcat，这是没有 adb 时唯一的可见性。

**验证**：logcat 出现
`Tauri/Console: File: http://tauri.localhost/assets/index-CokBTKUX.js - Line 55 - Msg: [utai-saf] isAndroid=true injected=true`
⇒ 前端已走 Android 分支。

**顺带修的**：`android_ffmpeg_probe()` 原来每次启动都在 `out/` 里写五个探测文件，把用户导出目录弄脏。
改成一次性自测：`/data/share/utai-data/.ffprobe_done` 存在就跳过；跑完删掉自己的产物再写 sentinel。

**构建顺序（血的教训，第二次踩）**：必须 **先 `vite build` 再 `cargo build`**，
否则 `tauri-codegen` 嵌进 `.so` 的是上一版 `dist/`。检查办法：
`python -c "d=open(so,'rb').read(); print(d.count(b'index-XXXX'))"` 看嵌的是哪个 bundle 文件名。
本轮先 cargo 后 vite，导致 `.so` 里仍是 `index-BAbnHYCy`；重跑后才是 `index-CokBTKUX`。

APK 285,498,040 B，`utai-210839-x86_64-debug.apk`，`21:09:24 INSTALL_SUCCEEDED`。

### [2026-11-01 22:45] 导出改回系统保存框：SAF `content://` 成为真正可写的目标

**用户要求（m05288）**：不要固定写进 `out/` 交换目录，要「弹系统保存框 → 用户在框里选位置 → 软件写到那个位置」。
同时报告 `EXPORT_BAD_PCM: expected a raw chunk body`（第一次按导出「似乎成功」，之后必报）。

#### 根因一：Android 没有 raw IPC body
`tauri-2.11.2\src\ipc\mod.rs` 的 `InvokeBody` 文档写得很直白：
「On Android, `InvokeBody::Raw` is not supported. The enum will always contain `InvokeBody::Json`.
… consider passing raw bytes as a base64 `String`」。
`scripts/ipc-protocol.js` 里 `const canUseCustomProtocol = osName !== 'android'`，注释是
「Android does not have support to reading the request body」⇒ 所有 invoke 走 `window.ipc.postMessage`，
只接受字符串。`export_audio_pcm_chunk` 里那句 `let InvokeBody::Raw(bytes) = request.body() else { … }`
在 Android 上必然进 else 分支。

**修复**：`Cargo.toml` 加 `base64 = "0.22"`；`export_audio.rs` 把入栈逻辑抽成 `fn append_chunk(bytes: &[u8])`，
新增 `export_audio_pcm_chunk_b64(chunk: String)` 解码后调它；前端 `exportAudio.ts` 在 Android 分支
`btoa` 分段编码（8KB 窗口，避免 `String.fromCharCode.apply` 爆栈）再调 `_b64` 命令。桌面仍走 raw body，
零拷贝路径不变。

#### 根因二：SAF 只给 `content://`，而所有写盘点都是 `std::fs`
`tauri-plugin-dialog` 的 Android 后端 `DialogPlugin.kt:232` 是 `callResult.put("file", uri.toString())`，
桌面分支用的是路径。所有 `File::create` / `std::fs::write` / `metadata(path)` / `rename` 在 URI 上全线失败。

**修复（不必自写 Kotlin 桥）**：`tauri-plugin-fs 2.5.1` 的 Android 实现已经把这条路打通——
`Fs::resolve_content_uri` 走 `run_mobile_plugin("getFileDescriptor")`，Kotlin 侧
`contentResolver.openAssetFileDescriptor(uri, mode).parcelFileDescriptor.detachFd()`，Rust 侧
`File::from_raw_fd(fd)` 拿到真正的 `std::fs::File`；桌面实现是 `std::fs::OpenOptions`，行为完全不变。

在 `src-tauri/src/util.rs` 末尾新增统一目标层（`[utai-android-saf]`）：
- `is_content_uri(dest)` — 判断是否 `content://`
- `open_dest_for_write(app, dest)` / `open_dest_for_read(app, dest)` — 经 `app.fs().open(...)` 拿 `File`
- `copy_file_to_dest(app, src, dest)` — 非 URI 先试 `rename`，否则 1MB 缓冲拷贝
- `write_bytes_to_dest(app, dest, bytes)`
- `materialize_for_read(app, dest, cache_dir)` — URI 复制到 cache 再交给 `zip::ZipArchive`

**踩坑**：`tauri_plugin_fs::FilePath::from_str` 返回 `Result<FilePath, Infallible>`，必须 `match` 展平；
`OpenOptions` 的 builder 取 `&mut self`，不能按 std 那样链式 by-value。

#### 各命令接上目标层
| 命令 | 处理方式 |
|---|---|
| `export_audio_encode` | 编码永远先落到 staging（ffmpeg/hound 只认真实路径），再 `copy_file_to_dest`；`file_bytes` 用拷贝写入的字节数，不再 `metadata(out_path)` |
| `export_score_files` | URI 时 staging 到 temp 再拷回 |
| `save_project_archive` | URI 时先写 temp 再 `copy_file_to_dest`；**放弃原子 rename**（SAF 下不成立） |
| `open_project_archive` | `materialize_for_read` 把 URI 复制进 cache 再解 zip |
| `path_exists` | URI 恒返回 `true`（否则「保存」永远退化成「另存为」） |
| `export_model` / `save_binary_file` | 同样 staging + 拷贝 |

#### 前端
`saveTarget()` 两平台都调 `nativeSave()`，把返回的 `content://` 原样当 `outPath` 传给后端；
`exchange_reserve` 已无调用者，**连同后端命令一起删除**（`_tools/patch_retire_exchange_reserve.py`）。
新增 `destFileName(dest)` 统一「从 URI 或路径取显示名」（`ExportAudioDialog` / `ExportScoreDialog` 用它）。

`EXPORT_READ_FAIL` 新错误码三语闭合（`_tools/patch_export_read_code.py`）。
`fileDialog.ts` 模块加载的 `console.info` 包进 `typeof window` 守卫（vitest 里没有 window）。

#### 验证
- `npx tsc -b` 通过；`npx vitest run` → **36 passed | 4 skipped (40 files)，483 passed | 4 skipped (487 tests)**（`ipcParity` 转绿）。
- `cargo check --target x86_64-linux-android --lib` → `Finished dev profile in 9.11s`，12 warnings（全既有）。
- `npx vite build` → `index-BQK2I22D.js` 1,473,741 B。
- `cargo build --target x86_64-linux-android --features custom-protocol` → 56.67s，`libutai_lib.so` **490,504,168 B**；
  内嵌 bundle 校验 `index-BQK2I22D=1 / index-CokBTKUX=0 / export_audio_pcm_chunk_b64=9 / __UTAI_ANDROID__=1`。
- `gradle --no-daemon :app:assembleX86_64Debug` → BUILD SUCCESSFUL 41s，APK **285,905,247 B**。
- `install_apk.py stage` → `utai-224314-x86_64-debug.apk`，等用户手点信任弹窗。

### [2026-11-01 23:47] 导出端到端验收通过：系统保存框 + content:// 直写，产物经宿主 ffmpeg 校验

- 用户在 VM 里手动点「导出音频 → MP3」，软件弹「导出完成」。
- logcat（23:36:45）：`PickActivity` 起落正常，`txshare_folder_manager` 记录
  `/data/media/0/Download/export.mp3%20%281%29`（系统自动改名避冲突），无 `EXPORT_*` 错误。
- 全盘搜索（`D:\` 与 `C:\` 递归 `export.mp3*`，167 s）只命中两个文件：
  `D:\腾讯应用宝文件管理\下载\export.mp3`（0 B，20:39:47，isAndroid 恒 false 那次的残留）
  与 `export.mp3 (1)`（**82,590 B，23:36:44**，本次成功）。
- 宿主 ffmpeg 校验成功文件：`mp3 / Lavf61.7.100 / 00:00:02.00 / 44100 Hz stereo / 320 kb/s`，
  文件头 `49 44 33 04`（ID3v2.4）。**证明 base64 PCM → 编码 → SAF `content://` 写入全链路成立。**
- 路径映射修正：guest `/storage/emulated/0/Download` 的宿主镜像是
  `D:\腾讯应用宝文件管理\下载\`，**不是** `...\AndrowsData\app\utai-data\out\`
  （后者现在只剩 ffmpeg 探测的临时目录用途）。

### [2026-11-02 00:24] 系统文件选择器推广到全部文件选择点（输入侧 SAF 物化）

**用户要求**：把「调用系统默认文件管理器」的交互推广到全程序所有需要用户选文件的地方（上传音频、乐谱等）。

**为什么不是逐命令加 URI 支持**：下游 11 个输入命令（`load_audio_file`、`import_score_file`、
`import_model`、`probe_audio_duration`、`transpose_audio`、`analyze_segment_tempo`、
`stretch_segment_audio`、`extract_midi_from_audio`、`open_project_archive`、
`import_local_msst_model`、`install_runtime_pack_local`）全部按 `std::fs` 路径语义工作
（读字节算 xxh3、`fs::copy`、zip 解包、ffmpeg 子进程、hound）。教它们第二套地址空间是永久税，
且每加一个命令就要再教一次。改为**在入口处一次性物化**：前端拿到 `content://` 立刻换成真实本地文件，
下游一行不改。

**后端**（`src-tauri/src/commands/files.rs`，102 → 336 行，marker `[utai-android-open-saf]`）
新增 `materialize_uri(uri, suggested_name) -> String`：
- 非 `content://` 原样返回 ⇒ 桌面零成本，前端可无条件调用。
- 落在 `state.cache_dir/picked`，**内容寻址命名** `{stem}-{xxh3前8}{ext}`：重复选同一文件命中已有
  文件直接返回（缓存不增长），不同文件永不撞名。
- **流式**：`util::open_dest_for_read` 拿 SAF fd，1 MiB 窗口边读边算 `xxhash_rust::xxh3::Xxh3Default`，
  同时写唯一 `.part`，再 `util::rename_with_retry` 发布（与 `load_audio_file` 同一套发布纪律）。
  绝不整块缓冲 —— 一个 200 MB 的 wav 不该在内存里住两遍。
- 扩展名：URI 自带名字优先；没有则按首字节嗅探（`MThd`→mid、`fLaC`→flac、`OggS`→ogg、`ID3`→mp3、
  `RIFF..WAVE`→wav、`ftyp`→m4a、MPEG frame sync→mp3；文本含 `ustx_version`→ustx、
  含 `[#SETTING]`/`[#TRACK]`→ust）。
- `name_from_uri` 处理 DocumentProvider 的 percent-escaped document id
  （`primary%3AMusic%2Fsong.mp3` → `song.mp3`）；MediaProvider 的纯数字 id 返回 None 交给嗅探。
- 错误码 `PICK_MATERIALIZE_FAIL: {open|copy|publish|mkdir|empty file}`（细节在消息尾，便于定位）。
- 注册于 `src-tauri/src/lib.rs`，紧跟 `exchange_list`。

**前端**（`src/lib/fileDialog.ts`，223 → 251 行）
- `openSource` / `openSources` 两平台都走真 `nativeOpen()`，拿到 `content://` 后过 `materializeUri`。
- **Android 没有系统文件夹选择器**：`tauri-plugin-dialog 2.7.1/src/commands.rs` 在 mobile 上
  `directory: true` 直接返回 `FolderPickerNotImplemented`。所以目录类调用分两路：
  - **读取侧**（`openSource/openSources` 的 `directory: true`）→ 退回共享收件箱 `in/`；
  - **写入侧** → 新增 `openDestDir()`，Android 返回 `out/` 并 toast `exchange.exportDirHint`，
    桌面走真目录框。三个导出型调用点（`TrainingPage` 社区格式导出、`MsstModelManager` 社区格式导出、
    `Settings` 数据目录迁移）已改用 `openDestDir`。

**退役死代码**（`noUnusedLocals: true` 会因此编译失败，必须删）
`pickFromExchange`、`filterExtensions`、`ExchangePicker.tsx` / `.css`、store 的 `exchangePicker` 字段、
`showExchangePicker` 声明与实现、`ExchangePickerRequest` 类型、`App.tsx` 的挂载。
`ExchangeEntry` 类型保留（`exchange_list` 仍用）。`exchange` i18n 块从 4 键收敛为 1 键 `exportDirHint`。

**验证**：`npx tsc -b` 通过；`npx vitest run` 36 passed / 483 tests（新 CODE `PICK_MATERIALIZE_FAIL`
补三语后转绿）；`cargo check` 9.99 s 12 warnings；`vite build` → `index-D0poyQMp.js`；
`cargo build` 31.87 s → `libutai_lib.so` 491,067,104 B（内嵌校验 `index-D0poyQMp=1`、
`index-BQK2I22D=0`、`materialize_uri=61`）；gradle 31 s → APK **286,057,870 B**；
`install_apk.py stage` 推 `utai-002429-x86_64-debug.apk`。

### [2026-11-02 01:14] 导出偶发 0 字节：新建 SAF 文档的写入不落地，改为「校验 fstat 再重试」

**现象**（用户报告「我导出的 wav 是空的」）。宿主 `D:\腾讯应用宝文件管理\下载\` 同一目录下：

| 文件 | 大小 | 时间 |
|---|---|---|
| `export.wav` | **0 B** | 00:42:52（失败） |
| `export.wav (1)` | 352,844 B | 00:43:18（成功，宿主 ffmpeg 验明 `pcm_s16le 44100 Hz stereo` 2.00 s） |
| `export.mp3` | 0 B | 11-01 20:39:47（同型失败） |
| `export.mp3 (1)` | 82,590 B | 11-01 23:36:44（成功） |

**根因**：写「全新的 SAF 文档」不落地，写「已存在的文档」成功。logcat 里第一次导出
（`00:42:49 START u0 {act=android.intent.action.CREATE_DOCUMENT}`）的时序是：

```
00:42:53.763099 txshare_folder_manager: processEvent: filePath=/data/media/0/Download/export.wav mask=256
00:42:53.767477 txshare_folder_manager: processEvent: ... mask=8      ← CLOSE_WRITE
00:42:53.775705 E StorageManager: Failed to get extended attributes for .../export.wav ... No such file or directory
00:42:53.779829 E MetadataRetrieverClient: offset (0) bigger than file size (0)
00:42:53.788257 W ModernMediaScanner: Trouble scanning .../export.wav: setDataSource failed: status = 0xFFFFFFEA
```

picker 刚用 `ACTION_CREATE_DOCUMENT` 建好 MediaProvider 的 DB 行，磁盘上的文件尚未 materialize。
此时 `ContentResolver.openAssetFileDescriptor(uri, "wt")` 的 fd **接受** write，字节却不落地。
第二次导出被系统自动改名成 `export.wav (1)`（另一条路径 + 延迟 16 s），于是成功。

**修复**（`_tools\patch_saf_write_retry.py`，marker `[utai-android-saf-retry]`，落在
`src-tauri\src\util.rs` 的 `copy_file_to_dest`）：

- `content://` 目的地最多尝试 4 次，普通路径仍是 1 次（桌面行为完全不变）；
- 每次尝试前 `sleep(250ms)`，给 MediaProvider 完成 materialize 的时间；
- 写完 `out.flush()` 后取 `out.metadata()`（这是 SAF 描述符上的 **fstat**，不是路径查询，所以对
  `content://` 也有效），只有 `fstat >= written && written > 0` 才算落地；
- 日志 `[export] copy attempt={}/{} dest={} written={} fstat={:?} landed={}`；
- 四次都失败返回 `EXPORT_WRITE_FAIL: the destination accepted no bytes (wrote {written}, provider reported {fstat:?})`
  —— 不再是静默 0 字节成功。

**同时加的前端诊断**（marker `[utai-export-diag]`）：`saveTarget` / `runAudioExport` /
`ExportAudioDialog` 各打一行 `[utai-export] …` 的 `console.info`。理由：Android 上失败只弹 toast，
toast 不进 logcat；WebView 的 `console.*` 经 wry 的 `RustWebChromeClient` 会进 logcat，是没 adb 时
唯一的可见性。

**验证**：`cargo check --target x86_64-linux-android --lib` 7.21 s（12 个既有 warning）→
`cargo build --target x86_64-linux-android --features custom-protocol` 27.06 s →
`libutai_lib.so` 491,082,088 B → `gradle :app:assembleX86_64Debug` BUILD SUCCESSFUL 27 s →
APK 286,101,654 B → `install_apk.py stage` 推 `utai-011414-x86_64-debug.apk`。待用户复现验证。

### [2026-11-02 13:39] 执行提供器链的严格 A/B：渲染 1.56×、建 session 2.46×

前面记录过「RTF 0.563 → 0.282，约 2× 提速」。**那个结论是错的，已推翻。**

同一份 `mode=auto` 链，02:15 那次量到 RTF 0.282，13:32 那次量到 0.573 —— 两次同配置、
同模拟器、同模型，差 2.0×。与 ORT 1.22.0 时代的 0.563 相比更不成立：不同的库、隔了一天。
结论：**宿主机器自身的负载就能把 RTF 挪动这么大，跨进程、跨时段的比较全是噪声。**

所以把自测改成**同进程、同二进制、两遍完全相同乐谱**（`lib.rs` 的 boot 线程，marker
`[utai-android-ep-ab]`）：

- pass 1：`UTAI_ANDROID_EP=off` → 纯 CPU（打补丁前的行为）
- pass 2：`UTAI_ANDROID_EP=auto` → XNNPACK → NNAPI(disable_cpu) → CPU

每遍各自 `InferenceManager::new()`，所以 session 真的带着该遍的链；两遍串行，进程级
环境变量不会竞态。门控用**共享目录文件** `/data/share/utai-data/selftest_ab` 而不是环境
变量 —— Android app 拿不到外部环境变量（`android_ep_mode()` 读 `ep_mode.txt` 也是同一个
约束）。删掉文件即恢复单遍，正常开机零成本。

实测（pid 1812，13:38:56–13:39:11，同一进程内连续两遍）：

| pass | sessions loaded | rendered | RTF |
|---|---|---|---|
| `off`（纯 CPU） | 9.19 s | 0.87 s | **0.359** |
| `auto`（XNNPACK→NNAPI→CPU） | 3.73 s | 0.55 s | **0.230** |

⇒ **渲染 1.56×，建 session 2.46×**。两遍 `peak=0.9200 rms=0.2636 nan=false` 完全一致，
说明加速没有改变数值结果（不是靠降精度换速度）。

顺带证实的两件事：
- `[ep] available xnnpack=true nnapi=true cpu=true` —— ORT 1.24.3 的 `libonnxruntime.so`
  确实把 XNNPACK 与 NNAPI 编进去了，两者都注册成功。
- 建 session 提速 2.46× 比渲染提速更明显：session 构建里的图优化与 prepack 吃到了
  XNNPACK 的好处，而 net_g 的前向只有一部分算子被 XNNPACK 接管。

**日志坑（新增，务必记住）**：logcat 会把 `RustStdoutStderr` 的行截在 ~200 字符。带
tracing 前缀（时间戳 + ANSI 色码约 70 字符）的行，尾部信息直接消失 —— 此前
`ONNX device=CPU (chain: ...)` 的 `(chain:` 全文 0 命中就是这个原因。**关键诊断一律用
`eprintln!`，或把要紧的信息放在前 ~200 字符。**（`[perf]` 行 396 字符完整，说明截断阈值
由 logcat 的 maxPayload 决定，不是固定 200。）

门控文件已删除，下次开机恢复单遍自测。

### [2026-11-02 18:20] 重新整理文档：新建交接文档 + 修正本文三处过期记录

用户原话（m06938）：「你已经严重降智了，我现在希望你重新整理文档，记录最新进展，我将交接给新对话」。

**做了什么**

1. 新建 `docs/ANDROID_PORT_HANDOFF.md`（462 行），作为**现状的唯一权威**，供新对话接手。
   内容：目标 → 现状一句话 → 已验证完成（含 A/B 表格与 jniLibs 清单）→ 未完成（arm64 三个硬阻塞、
   Python 方案、on-device 训练四条死因）→ 构建流水线 → **坑（8 类，最高价值）** → 环境事实
   （含路径映射表、磁盘现状）→ 交接者先做什么。
2. 修正本文三处过期记录（脚本 `_tools\devlog_handoff_fix.py`，幂等）：
   - 头部加指向交接文档的提示，并说明本文降级为历史流水账；
   - 第 11 节 ffmpeg 一行从「本轮在修」改为「已修（五种格式 VM 内实测通过）」；
   - 第 11 节「移植债」里 arm64 的两条**整块重写**：`libonnxruntime.so` 已是 1.24.3 那条划掉并注明
     是过期错误记录；真正陈旧的是 `libutai_lib.so`（早于 SAF/base64/EP 链）与缺失的
     `libffmpeg.so`；补充 v7a/x86 两个 ABI 目录是空的事实；
   - 第 8 节验证手段里 RTF 0.563 的基线加注「已被同进程 A/B 取代」。

**为什么要重写 arm64 那两条**

原文写「`arm64-v8a/libonnxruntime.so` 仍是 1.22.0（18,214,224 B）」，但本轮实测：
该文件 = **25,831,632 B**（03-05 06:07），`llvm-readelf` 显示 `Machine: AArch64`，
`llvm-strings` 含 `VERS_1.24.3` ⇒ **早就在某次操作里被换过了**。1.22.0 的 18,214,224 B
只残留在**已过期的 arm64 APK 内部**（`app-arm64-debug.apk`，11-01 13:52，942,915,220 B）。
留着旧记录会让接手者以为「arm64 只差换一个 .so」，实际差得远。

**arm64 的真实结论（写进交接文档 §4.1）**

不是编译失败，是**从未在新基线上重建**：唯一一次编译产物在 11-01 13:52，此后 11-01 下午到
11-02 的全部修复（SAF 直写、base64 PCM、平台标志、EP 链、写重试）都没进 arm64。
三个硬阻塞：① 磁盘 D: 只剩 5.27 GB 而 arm64 debug target 需 ~10.6 GB（本轮新发现
`staticlib` 产出 1.2 GB 的 `libutai_lib.a` 且在 `debug/` 与 `debug/deps/` 各存一份，可省 2.4 GB/target）；
② ffmpeg 只有 x86_64 版本（`_tools\ff_build_android.sh` 第 27-32 行硬编码工具链），要 arm64 得整套重编；
③ 本机没有 arm64 设备、adb 也起不来 ⇒ **只能编译，无法验证**。

**本轮没有改任何代码**，只动文档。构建产物与 VM 内状态均未触碰
（APK 286,196,621 B / 11-02 13:38；门控文件 `selftest_ab`、`ep_mode.txt` 都不存在 ⇒ 正常单遍 `mode=auto`）。

**教训（写进交接文档 §8 末尾）**：不要再把摘要里的「用户要求」当成用户真的要求。
本轮已经因为摘要编造的「用户要求修 openDestDir」白做了一整轮（m06849 用户判定为幻觉）。
摘要不可信时，宁可回读源码与文档。

## 2026-11-02 Android 专用收敛与文件桥接修复

本轮按用户明确范围舍弃训练/Python，不再维护桌面兼容。已实现新的 Kotlin SAF 桥接、工程原 URI 保存及授权检查、模型配套分组、系统目录导出、日志 ZIP、原生 MDX-Net 配置生成，并补齐 FFmpeg 音频组件和成功标记规则。启动自测改为显式诊断。

前端 327 通过/4 跳过，MDX Rust 模块 3 通过；ARM64 Rust/Kotlin/Gradle 干净构建与静态检查、v2 调试签名通过。新 APK SHA-256 `b35579ee2714b0c6544b711ebaa9114607a53e4640b2c4708e6ff49442934f69`，42,576,934 字节。本轮没有安装运行新包；旧界面/安装/合成测试由用户执行。当前以 [交接](ANDROID_PORT_HANDOFF.md) 和 [审计](ANDROID_PORT_AUDIT.md) 为准，以上早期记录可能已经过时。

## 2026-11-02 20:55 新 ARM64 包安装与 ADB 排查

助手通过 APK 文件关联打开应用宝安装器，用户亲自确认安装；用户要求之后所有界面点击由其亲自执行。新 hash `b35579ee…` 的安装缓存核对一致，20:55:07 应用宝报告安装成功，20:55:10 启动成功，Rust 核心与字典初始化日志已出现，界面提示尚缺推理模型包。未复用旧包的合成或 FFmpeg 结论。

ADB 起初 offline。读取本机设置代码发现需对“性能”分类快速连点 7 次才显示开发者模式，用户照此成功勾选 adb 调试；`AndroidAdbMode` 从 0 变为 1。助手断开旧 transport 后连接 `127.0.0.1:5555`（独立 server 5038），状态为 device，shell、Android 13/ABI、已安装 ARM64 包的真实 hash、`run-as` 均验证成功。新增 `scripts/android/connect-myapp.ps1`，详见 [安装与 ADB 记录](ANDROID_MYAPP_ADB.md)。

## 2026-11-02 用户授权临时提权界面控制

用户随后授权编写启动时请求 UAC 的电脑点击脚本，以便助手亲自执行界面测试，取代此前全部点击由用户操作的安排。新增标准库 Python 本机控制进程、PowerShell/CMD 启动器和 [说明](ANDROID_DESKTOP_CONTROL.md)。通过 Windows runas 请求管理员权限，仅本机随机端口+token 通信，按窗口坐标截图/点击，支持键盘与停止；空闲 30 分钟或运行 4 小时退出。

UAC 由用户确认，实测 elevated=true；助手成功点击“稍后”、打开文件菜单并启动 Android 系统文件选择器，取消返回主界面。键盘扫描码修正后生效，但应用宝拦截 Esc 为退出确认，已取消；Ctrl+O 和 Android Unicode 文本未记为通过。错误 token、未知动作和越界点击均被拒绝，目录 ACL 核对通过。此工具不进入 APK，本轮不改 Android 产品代码，工程读取/保存与推理验收仍待执行。

## 2026-11-02 助手执行设备回归与修复

真实测试发现初始包包含 NNAPI 的链在应用宝 ARM64 转译环境中合成后 Scudo 堆损坏；纯 CPU、仅 XNNPACK 对照通过。新增 Android EP 策略，在 ARM 程序运行于 x86 系统时自动跳过 NNAPI，原生 ARM 手机与显式诊断模式不变。独立 Rust 模块测试扩展到 6 项并通过。

工程普通保存实际报暂存路径不存在：启动工作流缓存清理删除了空 TMPDIR。已将暂存移至 Tauri 平台缓存下的 `utai-tmp`。重建 APK 42,581,394 字节，SHA-256 `a354fa8221d8b79a00509037957e778ee64571f8d970dac0f8e4a485e6275aaa`，21:34 安装启动，本地与设备 hash 一致。

新默认合成 2.05 秒完成，105,984 样本、peak 0.92、RMS 0.2626、无 NaN，进程持续存活。已实测中文工程原 URI 保存/另存为/取消/进程重启后旧 URI、损坏工程保护、中文 WAV 导入、完整前端双轨混音→SAF WAV 保存、六格式真实编码 IPC、日志 ZIP、SoVITS 完整 ZIP 导出及独立副本导入/无效包拒绝。模型导入使用真实后端 IPC，未把模型管理页多选 UI 列作通过；实际播放、社区目录导出、其它模型族和真机仍待测。诊断标记已移除，恢复正常启动。详细方法、数字、证据路径和边界见 [设备回归记录](ANDROID_DEVICE_REGRESSION_2026-11-02.md)。

### [2026-11-02 22:23] 操作日志系统、诊断导出与设备验收

原日志系统已有 Rust 文件/面板及 ZIP 命令，但缺少完整前端操作链和异常捕获。本轮接入统一业务 invoke、七个 store 动作中间件、界面/生命周期/console 与全局异常记录；命令含关联 ID、阶段与耗时，连续编辑合并，参数/大数据摘要并对常见认证字段脱敏。前端队列有界，导出前提交，失败/超时提示重试。面板使用单调 seq，文字“导出日志 ZIP”按钮通过系统另存为保存，并反馈成功/失败；复制对当前筛选、导出保留历史。Rust 文件增加 16MiB 大小轮转，ZIP 增加近期事件和 Android 11+ 进程退出诊断。

前端 337 通过/4 跳过，原生日志模块 6 项通过，ARM64 Rust/Kotlin/Gradle 和静态核对通过。当前 APK 42,610,610 字节，SHA-256 `9d7c17d9868963ae1dbeba42eb85323f558a6f1cb3534b53c8e13225c90c9362`，22:15 安装启动，设备 hash 相同，v2 签名验证通过。

实际界面验证添加轨道、BPM142/撤销/重做、系统保存工程、导出取消、错误筛选后真实按钮→系统保存 ZIP；拉回 13,132 字节 ZIP，CRC、73 行近期日志/61 个前端事件、保存关联 ID/URI/耗时、三种受控异常及 SDK33/退出信息全部通过，私有日志落盘与 seq 增量查询也通过。真实桌面点击复制显示成功；CDP 无焦点写剪贴板报错会显示提示，读取剪贴板被 WebView 权限拒绝，未以脚本读回内容作为通过证据。测试工程已保存，无未保存编辑。系统此次未提供 native trace，未人为制造 native 崩溃；强杀尾部/真机等边界见 [日志说明与设备验收](ANDROID_LOGGING.md)。前次合成/编码/模型全套回归不冒充在此日志包重跑。

### [2026-11-02 23:22] 手机布局、触摸工作区、图标和版本标识

修改 `D:\Desktop\temp_dir\UtaiSynthesizer\src\styles\adaptive.css` 和工作区/编辑器组件，实现手机竖屏底部导航、横屏侧栏、手机单编辑器、平板分屏及整页资源/设置/日志。歌手、轨道和菜单使用滚动弹层；增加浏览/编辑模式、手形平移/双指缩放、节点点按添加与端口点按连接。保留深蓝/青紫/直角风格。参考 OpenUtauMobile 的公开交互说明，没有重新安装参考应用。

修复隐藏画布 OffscreenCanvas 零尺寸崩溃、再次打开同一片段不切页、320px 工具栏裁切、键盘缩小视口改变导航，以及轨道弹层直接关闭导致撤销事务未结束的问题。预览热更新期间调试用模块导入曾指向旧 store，重启 Vite 后重新断言；未将其误当生产缺陷。应用宝 CDP 截图漏掉 canvas 合成层，改读画布像素并用原生 screencap 核对。

按用户追加要求，把根目录 `D:\Desktop\temp_dir\UtaiSynthesizer\icon.png` 对应的 Android 图标同步纳入构建，补自适应安全区前景和原图背景；原生成目录仍用 Tauri 默认图标是问题原因。静态核对增加全部 15 张密度 PNG 的逐字节一致性。左上 UTAI 右下显示从 Tauri 读取的 v0.12.4。

349 项前端测试通过、4 跳过；10 个尺寸/70 页面无越界和运行异常；触摸、旋转保留音符、键盘缩放与弹层关闭撤销通过。真实 APK 执行触摸/弹层/资源/日志页面检查，原生屏幕确认音符和版本号，临时显示约束恢复。日志系统保存与取消在本轮早期 UI 包检查，前次全套合成/编码/ZIP 内容检查未在最终包重跑。

最终包 `D:\Desktop\temp_dir\UtaiSynthesizer\src-tauri\gen\android\app\build\outputs\apk\arm64\debug\app-arm64-debug.apk`，42,621,056 字节，SHA-256 `8d532be0f9453026f2ad7700db99e1f1cf7a4b5bbfa1a8dfd26ad3003a6950f9`，设备 hash 一致，v2 签名及 AAPT 图标引用检查通过。证据见 `D:\Desktop\temp_dir\_rt\adaptive-layout-20261102`，设计/边界见 `D:\Desktop\temp_dir\UtaiSynthesizer\docs\ANDROID_MOBILE_UI.md`。尝试在应用宝外接显示打开 Android 应用详情页被系统多显示权限拒绝，未以此声称验证了启动器缓存刷新。

### [2026-11-02 23:44] 正式签名 ARM64 Release

按用户要求补齐 `D:\Desktop\temp_dir\UtaiSynthesizer\scripts\android\build-arm64.ps1` 的 Release 构建、持久 RSA3072 签名和发布产物整理；策略保存在 `D:\Desktop\temp_dir\UtaiSynthesizer\src-tauri\android\utai-release.gradle.kts`，由原生桥接 Gradle 入口引入，避免只修改生成目录。采用优化 Rust/LTO/剥离和 R8，关闭 app/JNI 调试及明文网络，保留业务日志。私钥在当前 Windows 用户的 LocalAppData，密码以 DPAPI 加密；另提供交互式可迁移备份工具，自动构建未代用户设置备份密码。

为保留用户 Debug 数据，使用独立 `.releasecheck` 包名验证。代码检查发现日志和数据目录写死正式包名，修正 `D:\Desktop\temp_dir\UtaiSynthesizer\src-tauri\src\logging.rs` 与 lib.rs，通过自身进程包名/Android 用户 ID 解析路径，避免主线程 JNI 死锁；日志模块 7 项测试通过。Release 首次静态校验失败于 aapt2 缩短资源路径和 PNG 重压缩，校验器改用资源表定位、逐像素核对，全部 15 图标通过，未放宽成仅检查文件存在。

独立 ReleaseCheck 安装/启动、轨道与音符编辑、自动保存、系统文档打开与取消、真实日志 ZIP 导出通过。拉回 `D:\Desktop\temp_dir\_rt\utai-release-logs.zip`（10,521 字节），CRC、103 条近期记录、原生日志落盘和 Android 13 诊断均正常；R8 后桥接反射可用。辅助模型未安装，自动调教的缺失文件错误和提示按预期出现，未声称验证合成。不可调试且无 WebView DevTools socket，同签名覆盖安装重启后仍读到自动保存并提示恢复。测试结束卸载本轮独立包并重新打开原 Debug，未改其 APK/私有数据。

正式包 `D:\Desktop\temp_dir\UtaiSynthesizer\releases\UtaiSynthesizer-0.12.4-arm64-v8a-release.apk`，26,919,118 字节（25.67 MiB，比 Debug 小36.84%），SHA-256 `6976c246c16938008af38d42f8466f7558d8d3e7367ef49ce999b86753ae92be`；v2 发布证书 SHA-256 `ac2a79121f19d65b4819b7dfdfdbf2a641f7b25d5fd9b83e76c311b1a2cdbcda`。所有四个 native library 与已测 ReleaseCheck 逐字节一致，签名/包名/非调试/明文关闭/16KB ELF/zipalign/当前前端检查通过。构建日志 `D:\Desktop\temp_dir\_rt\android-release-production-build.log`。正式包未覆盖安装 Debug，未上传外部平台；备份、切换签名与验收边界详见 `D:\Desktop\temp_dir\UtaiSynthesizer\docs\ANDROID_RELEASE.md`。

### [2026-11-03 19:55] 0.12.5 图标、更新、下载状态与手机慢速排查

修正自适应图标固定 dp 前景导致的裁切，原生 4 尺寸 × 4 遮罩均为零裁切。新增默认每次启动按 GitHub 配置路线检查 Mobile 正式版，更新逻辑、网络失败和用户取消均测试。应用宝新独立包 ADB 安装成功但宿主拒绝启动；打开 APK 弹出宿主确认，未点击，仅移除本轮临时包，原 Debug 与私有数据保留。最终 APK 启动更新链和小米桌面仍待真机复测。

依据用户反馈日志，RVC 基础合成解码占 96–97%，之后音域扩展继续多轮修补；不关闭算法、不虚构真机提速。乐谱渲染将无用 ContentVec/RMVPE 改为可延迟加载句柄，并保留所需 ScoreToCV 会话。核对 ORT 1.24.3 源码纠正 XNNPACK 默认每核一线程的错误说法，明确设置两个线程池、关闭 ORT 空转，提供计算链和线程数对照选项，补进程 CPU/线程/允许核心/RSS 诊断。

在应用宝原生 x86 ORT 的隔离 app_process 探针中，自动音高纯 CPU 通过 7 组对拍且误差为 0；加入 XNNPACK 复现反馈中完全相同的 node_view_8 Reshape 错误，遂将该小模型固定纯 CPU。真实 SoVITS 图 A/B 输出稳定，热运行时间差小，不将它解释为原生 ARM 手机整曲加速。探针首次将 c 的 T/D 轴接反导致测试进程退出，按模型元数据修正后重跑；跨调用序号比较还受到图内部 RNG 干扰，最终按同调用序号对齐。未改用户模型文件。

下载增加进度条、总量、完成/缺失/断点/校验文件列表及快照重连，修复终止事件与忙碌状态的先后竞态。预览桥接最初只保留一个事件监听器，导致丢进度；修正模拟器的监听广播后，4 个视口、实时进度、重开设置、校验和失败恢复通过。这是预览测试夹具问题，未误报生产缺陷。

360 项前端测试通过、4 跳过；独立 Rust 模块 12 项通过；ARM64 优化构建、当前前端、原生依赖、16 KiB ELF、全部图标、非调试与正式签名检查通过。最终包 D:\Desktop\temp_dir\UtaiSynthesizer\releases\UtaiSynthesizer-0.12.5-arm64-v8a-release.apk，26,961,381 字节，SHA-256 0b74716e72d3a7449773a2afc3b0c2af1fd91c3da6125adfd974e629b808d189。发布证书与 0.12.4 一致；未自动上传新 Release。

详细记录 D:\Desktop\temp_dir\UtaiSynthesizer\docs\ANDROID_PERFORMANCE_2026-11-03.md。证据在 D:\Desktop\temp_dir\_rt\ort-cpu-probe、D:\Desktop\temp_dir\_rt\download-ui-20261103 和 D:\Desktop\temp_dir\_rt\android-0.12.5-performance-build.log；用户原始反馈不入库。尚无该 Redmi 更新后的核心调度和整曲性能结论。


### [2026-11-03] 0.12.4.1 版本规则与全交互层触摸审计

上游基线核实仍为 0.12.4；Android 第四段递增，本次显示 0.12.4.1，内部 SemVer 0.12.4+android.1，安装序号独立递增到 12006。旧的未发布 0.12.5 记录保留其原包散列身份。

修复共用滚动条、推子、总览图、预听条、轨道列表触摸滚动，以及轨道设置未同步实时混音的问题；补音符操作面板、节点/连线点按菜单、纵向高度调节与整轨复制。长按和释放 click 的冲突通过真实触摸事件复现后修复；取消/失焦/卸载关闭拖动事务，多指不劫持正在进行的单指编辑。

363 项前端测试、15 项独立 Rust 测试、TypeScript 和四种尺寸的 CDP 触摸验证通过。实际编辑器滚动条含鼠标回归，编曲平移/缩放、轨道列表、音符创建/重复/撤销/长按及工作流点按菜单验证通过。详见 ANDROID_TOUCH_AUDIT_2026-11-03.md。

最终包 SHA-256 66c3f822ba613b2475ad597fe1d622eaffc282bd5e858867edad47858d9f20c4；已在连接的 Android 16 真机用同证书 install -r 升级，保留数据，尚未发布 Release。系统最初拒绝 ADB 模拟点击；用户开启 USB 调试安全设置后恢复操作，完成下述真机验证。

### [2026-11-03 21:05] 用户手机已有 RVC 模型测速

在 25057RA09C / Android 16 / 原生 ARM64 手机上通过实际界面导入新建 12 秒 UST，选择已有 tetoRVC_best，完成四轮渲染。首次合成 26.92 秒、含加载 IPC 29.840 秒；两次空闲释放后重建分别合成 23.71 和 23.89 秒；最后在上一轮结束约 18 秒后重渲染，复用会话，合成 24.00 秒、IPC 24.015 秒。默认 ORT / XNNPACK 各 4 线程，解码占 98%，进程平均忙碌约 3.4–3.6 核，较大核参与；没有把 lastCPU 当作全程驻留比例。未改模型或设备调度策略。

普通谱合成确认 ContentVec / RMVPE 延迟加载，AutoTune 12 音符实际成功。底部滚动条连续拖到右端并反向拖回通过；真实系统保存日志 ZIP 和 WAV，拉回后 ZIP CRC、12 秒非静音 PCM 音频检查通过。首次拉取日志时文件尚未写完，随后等导出成功重新拉取并完成校验，没有把空文件记为通过。349 条 CPU 采样有一次线程枚举退出错误，原样保留；采样 VmRSS 峰约 1255.93 MiB，不冒称 PSS 或精确峰值。

本次是短谱、音域内 RVC；没有 SoVITS、超音域补唱、长曲和同机旧版对照。用户工程/模型数据保留；测试文件留在下载目录，原始日志只保存本地不提交。详细结果见 [真机渲染记录](ANDROID_PHONE_PERFORMANCE_2026-11-03.md)。

### [2026-11-03] 渲染进度与 0.12.4.1 发布包

用户在发布前追加渲染进度需求。新增全局渲染面板，共用手动/播放前/导出前人声渲染入口，显示阶段、当前轮次百分比、分块、已用时间及取消。加载用动态条；音域修补可能动态增加轮次，使用本轮进度并明确标出新轮次。按 request_id 与 node_id 隔离事件，失败/取消保留旧音频，后端计算排空前保持互斥；单个 ONNX 调用期间不虚构进度。

前端 368 项通过、4 跳过，独立 Rust 16 项通过；四尺寸真实页面检查加载/修补/取消/成功生命周期及无越界。ARM64 优化、R8、前端嵌入、原生依赖、16 KiB、图标与正式签名校验通过。正式 APK 26,969,975 字节，versionCode 12007，SHA-256 `9acd477fc2b5b7c6510128b87419603d999140ab7fcfe9d5dc7b2927e492ce53`；已覆盖升级手机保留数据。构建首次因新增测试中的可空数组访问未通过 TypeScript，修正后重建成功；浏览器首次附带上页历史异常，后续干净页面运行无异常，未当作生产问题。

发布说明与对应标签使用 `android-v0.12.4.1`，包含代码、文档、APK 校验和许可证；源码与二进制对应。渲染进度前的手机四轮测速仍保留其 versionCode 12006 身份。发布说明见 [版本记录](releases/v0.12.4.1.md)。

### [2026-11-03 21:36] 发布 APK 的真机进度与取消复核

用户解锁后，正式 versionCode 12007 手机验证完成：加载动态条、单块解码阶段/本轮百分比/计时、完成后面板收起正常。第二轮计算期间点取消，29 ms 收到取消命令回执，面板保持「等待当前计算结束后取消」，约 18.5 秒后后端排空并返回 CANCELLED；未提前解除渲染互斥。取消后直接导出第一轮的 12 秒非静音 WAV，日志无追加合成或取消结果加载。真实 ZIP/截图/WAV 只存本地；详细数字与性能比较边界见 [进度文档](ANDROID_RENDER_PROGRESS.md)。本轮仅补文档与发布说明，APK/签名/源码标签保持不变。
