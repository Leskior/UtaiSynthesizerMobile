# UtaiSynthesizer → Android 移植：交接文档

> **已归档的历史快照，不表示当前状态。** 本文包含 18:15 基线及后加的运行修正，
> 其中“唯一可运行的是 x86_64”“arm64 未重建”“全部文件交互已修”“现状唯一权威”等结论已经过时或范围过宽。
> 当前以 [交接说明](ANDROID_PORT_HANDOFF.md) 和 [代码核对清单](ANDROID_PORT_AUDIT.md) 为准。
> 安装、启动和此前界面测试由用户执行，助手复核日志及输出文件。

> **2026-11-02 后续目标调整：** 用户明确要求以主流手机的 `arm64-v8a` 为主要移植目标，
> arm64 移植完成后可删除 Android x86_64 产物。后续构建方法和验证状态见
> `scripts/android/README.md`。下文的产物大小、磁盘、ABI 完成度是本轮调整前的历史快照。
>
> **环境事实修正（已有运行证据）：** 应用宝通过 Houdini 支持 `arm64-v8a`。
> 2026-11-02 19:00 的进程 1782 已加载 `/lib/arm64/libutai_lib.so`、创建 WebView 并完成
> 乐谱歌声合成自测，产出 105,984 个有效样本。**以后采用应用宝作为 arm64 功能测试环境，
> 不需要另装模拟器。** 它是 x86_64 上的 ARM 转译环境，性能和真实手机硬件加速仍须真机验证。
> 完整证据和验证边界见 `docs/ANDROID_ARM64_RUNTIME_VERIFICATION.md`。
> 此外本轮加载 `_tools/env_android.ps1` 后执行 `adb devices -l`，ADB daemon 已成功启动，
> 但设备列表为空。下文「ADB daemon 起不来」不再代表当前状态；仍未建立可用设备连接。
> 本轮对宿主监听端口 `127.0.0.1:5555` 和 `:15118` 的 ADB 连接尝试均失败。

> **这份文件是给「新对话」的接手者看的。** 它取代此前所有口头结论与摘要，
> 里面的每个数字都在 2026-11-02 18:12 前后实测复核过。
>
> 旧的流水账在 `docs/ANDROID_PORT_DEVLOG.md`（718 行，只追加不改写）。本文件是**现状的唯一权威**，
> 与 devlog 冲突时以本文件为准；devlog 里已标出三处过期记录。
>
> 阅读顺序：§1 目标 → §2 现状一句话 → §3 已验证完成 → §4 未完成（含 arm64 为什么不成功）
> → §5 构建流水线 → §6 坑（最高价值）→ §7 环境事实 → §8 交接者先做什么。

---

## 1. 目标（不变）

| 项 | 内容 |
|---|---|
| 目标 | 把 UtaiSynthesizer 的**歌声合成**管线移植到 Android，尽可能复用 Utai 自己的 parts/core |
| 参照 | OpenUtauMobile（OUM）**仅作参考**，不采用其架构 |
| 源码真源 | `D:\UtaiSynthesizer`（已安装的桌面版，含模型/运行时/ORT 二进制） |
| 工作副本 | `D:\Desktop\temp_dir\UtaiSynthesizer`（改这个、构建这个） |
| 平台 | **只做 Android**，桌面端行为必须保持不变 |
| 技术栈 | Utai 的 Rust core（不动）+ Tauri 2 Android 打包 + 原 React 前端 |

管线：`乐谱(音符+歌词) → Rust 两级 G2P → Score2ConVec(ONNX) → SVC 解码(ONNX, SoVITS) → 音频`。
`src-tauri/src/inference/` 里没有任何 `tauri::` 引用 ⇒ 天然可移植。

---

## 2. 现状一句话

**x86_64 这条路已经完全跑通并且是当前唯一可运行、可验证的形态**：应用宝 VM（Android 13 / x86_64）
里能开界面、能渲染、能导出 MP3/WAV、能导入文件，端到端全部经用户手动验收。
**arm64 那条路是「从未在新基线上重建」，不是「失败」** —— 详见 §4。

---

## 3. 已验证完成（有证据，不是「应该能用」）

### 3.1 三条历史「真缺口」全部闭合

| # | 缺口 | 状态 | 证据 |
|---|---|---|---|
| 1 | Python 转换运行时 | **不修，改方案**（见 §4.3） | 桌面转 `.pth→.onnx` 经共享目录投递 |
| 2 | ffmpeg 缺失 | **已修** | 自编译 `libffmpeg.so` 进 APK；flac/mp3/ogg/opus/m4a 五种格式在 VM 内实测编码成功 |
| 3 | 文件对话框返回 `content://` | **已修 + 用户验收** | 导出 MP3 82,590 B、WAV 352,844 B，宿主 ffmpeg 验明可播放 |

### 3.2 推理提速（执行提供器链）—— 经**同进程 A/B** 证实

`src-tauri/src/inference/engine.rs` 的 `android_ep_chain()`：顺序 **XNNPACK → NNAPI(disable_cpu) → CPU**，
全部 `.build()`（不用 `.error_on_failure()`，注册失败静默跳过、CPU 兜底）。

实测（pid 1812，13:38:56–13:39:11，同一进程内连续两遍、同一份乐谱）：

| pass | sessions loaded | rendered | RTF |
|---|---|---|---|
| `off`（纯 CPU） | 9.19 s | 0.87 s | **0.359** |
| `auto`（XNNPACK→NNAPI→CPU） | 3.73 s | 0.55 s | **0.230** |

⇒ **渲染 1.56×、建 session 2.46×**；两遍 `peak=0.9200 rms=0.2636 nan=false` 完全一致（加速未改数值）。
`[ep] available xnnpack=true nnapi=true cpu=true` ⇒ ORT 1.24.3 的 `.so` 确实把这两个 EP 编进去了。

**⚠️ 一个被推翻的旧结论**：「RTF 0.563 → 0.282，约 2× 提速」是**错的**。同一份 `mode=auto` 链，
02:15 量到 0.282、13:32 量到 0.573 —— 同配置差 2.0×。**宿主机器自身负载就能把 RTF 挪动这么大，
跨进程、跨时段的比较全是噪声。** 任何新测量都必须是同进程 A/B。

### 3.3 ORT 版本/ABI 一致性（已修）

- `jniLibs` 四个 ABI 的 `libonnxruntime.so` **全是 1.24.3**（实测见 §3.4 清单）。
- `runtime/ort/libonnxruntime.so` 原为 1.22.0 arm64，**已换成 1.24.3 arm64（25,831,632 B）**。
  理由：`ort-sys 2.0.0-rc.12` 默认 `api-24` ⇒ `GetApi(24)` 打在 1.22.0 上返回 null 并在持有
  `G_ENV` 锁时静默挂死（进程活着、CPU 0、无 panic、无 ANR）。**这是历史上耗时最久的一个坑。**

### 3.4 当前 jniLibs 实际清单（2026-11-02 实测）

```
arm64-v8a    1,794,776  10-31 23:34  libc++_shared.so
arm64-v8a   25,831,632  03-05 06:07  libonnxruntime.so   ← 已是 1.24.3（VERS_1.24.3 / AArch64）
arm64-v8a  468,261,544  11-01 13:51  libutai_lib.so      ← 陈旧，见 §4.1
armeabi-v7a 18,356,280  11-01 17:12  libonnxruntime.so   ← 缺 libutai_lib.so 与 libffmpeg.so
x86         31,046,864  11-01 17:12  libonnxruntime.so   ← 同上缺
x86_64       1,617,608  10-31 23:34  libc++_shared.so
x86_64       4,567,736  11-01 20:33  libffmpeg.so
x86_64      31,316,520  11-01 17:12  libonnxruntime.so
x86_64     491,398,016  11-02 13:36  libutai_lib.so      ← 当前构建，含全部改动
```

x86_64 的 `libutai_lib.so` 内嵌前端 bundle = `index-SnUDg0F0.js`，
与 `dist\assets\index-SnUDg0F0.js`（1,471,529 B）**一致** ⇒ 前端与二进制同步，没有陈旧资产。

### 3.5 当前 APK 与运行状态

- APK：`src-tauri\gen\android\app\build\outputs\apk\x86_64\debug\app-x86_64-debug.apk` = **286,196,621 B**（11-02 13:38）
- 已装进 VM 并运行过（pid 1812），`INSTALL_SUCCEEDED`；boot 日志：
  `[utai-boot] ort: init() committed` → `skipping quiet_ort_logging on android` → `setup() completed`
  → `mobile webview window created` → `[ep] available ...` → 两遍 selftest 均 `DONE n=105984 peak=0.9200 rms=0.2636 nan=false`
- 共享目录状态：`/data/share/utai-data/` 下 `data/models` **18 个文件 / 1.51 GB**、
  `selftest.wav` 424,004 B、`.ffprobe_done` sentinel 存在（ffmpeg 探测已跑过、不再重复）
- 门控文件 `selftest_ab`、`ep_mode.txt` **都不存在** ⇒ 正常单遍自测、`mode=auto`

---

## 4. 未完成的事

### 4.1 arm64：为什么「没有成功实现」—— 三个硬阻塞 + 一个误解

**先纠正一个误解**：不是编译失败。arm64 只编译过**一次**，产物至今还在：

`src-tauri\gen\android\app\build\outputs\apk\arm64\debug\app-arm64-debug.apk` = **942,915,220 B**（11-01 13:52）

它里面的东西是**当时的基线**，早已过时：
- `libonnxruntime.so` = **18,214,224 B（1.22.0）** ⇒ 装到真机会重现 `GetApi(24)` 空指针死锁
- `libutai_lib.so` = 468,261,544 B，内嵌 bundle `index-DxeBO361.js`；字节串扫描
  `export_audio_pcm_chunk_b64`=0、`materialize_uri`=0、`__UTAI_ANDROID__`=0、
  `XNNPACK -> NNAPI -> CPU`=0、`utai-android-saf-retry`=0
  ⇒ **早于 SAF 直写、base64 PCM、平台标志、EP 链全部工作**
- **没有 `libffmpeg.so`**

也就是说：这个 APK 从 11-01 13:52 之后就再没重建过，而 11-01 下午到 11-02 的全部修复
（SAF、base64、EP 链、写重试）都没进 arm64。**它从来没被搁置后的新基线重建。**

三个硬阻塞（按难度排序）：

1. **磁盘**：arm64 的 `debug` target 目录预计与 x86_64 同量级 ≈ **10.6 GB**，
   而当前 **D: 只剩 5.27 GB**（C: 9.70 GB）。曾因 `os error 112`（磁盘满）失败过。
   **可省的空间（本文件新发现）**：`Cargo.toml:17` 的
   `crate-type = ["lib", "staticlib", "cdylib"]` 里的 `staticlib` 产出 `libutai_lib.a`
   **1,201,340,782 B**，且在 `debug\` 与 `debug\deps\` 各存一份 ⇒ **每个 target 目录白占 2.4 GB**。
   - Android 用的是 `cdylib`（`libutai_lib.so`），桌面用的是 `lib`（`src\main.rs` 的 `utai` bin
     `use utai_lib::run()`）。**`staticlib` 是 iOS 才需要的产物，本移植不涉及 iOS** ⇒ 可安全去掉。
   - 另：`_rt\target\debug`（宿主 Windows 构建）7.91 GB 可整体删掉，纯可再生。
2. **ffmpeg 没有 arm64 版本**：`_tools\ff_build_android.sh` 第 27-32 行**硬编码**
   `CC="$NDKBIN/x86_64-linux-android$API-clang"`、`API=21`、`--arch=x86_64`；
   `_rt\ff\prefix\lib` 里只有 x86_64 静态库（libmp3lame.a 426,598 / libogg.a 31,546 /
   libopus.a 856,988 / libvorbis.a 285,454 / libvorbisenc.a 774,662 / libvorbisfile.a 36,588）。
   ⇒ 要 arm64 的 `libffmpeg.so` 必须**整套重编**（4 个静态库 + ffmpeg 本体），工具链换成
   `aarch64-linux-android21-clang`，prefix 也要换目录（否则会覆盖 x86_64 的）。
3. **没有任何 arm64 运行环境**：应用宝 VM 是 x86_64（`AOSP_on_Intel_Platform`）；
   `adb` 在本机不可用（`adb.exe: main.cpp:54 cannot open ...\adb.log: Permission denied`
   → `failed to start daemon`）；无 USB Android 设备。
   ⇒ **arm64 只能编译，无法在本机验证**。这是最本质的阻塞：改完没法证明对。

**arm64 的 `libonnxruntime.so` 这一项其实已经修好了**（见 §3.4，25,831,632 B / VERS_1.24.3）。
devlog 里「仍是 1.22.0」那条是**过期错误记录**，已在本轮修正。

**若要动手，正确的顺序**（预计 2–4 小时，其中一半是等编译）：
```
1. 腾磁盘：删 _rt\target\debug（7.91 GB）→ D: 约 13 GB
2. 从 Cargo.toml 的 crate-type 去掉 "staticlib" → 每个 target 省 2.4 GB
3. 改 ff_build_android.sh：ARCH/CC/PREFIX 参数化，prefix 用 _rt\ff\prefix_arm64
   重编 libmp3lame → libogg（手编，见 §6.2）→ libvorbis → libopus → ffmpeg
   产出 libffmpeg.so（arm64），放进 jniLibs\arm64-v8a\
4. cargo build --target aarch64-linux-android --features custom-protocol
5. 拷 libutai_lib.so 进 jniLibs\arm64-v8a\
6. gradle :app:assembleArm64Debug
7. **无法验证** —— 只能靠二进制字符串校验（见 §6.8）+ 与 x86_64 逐项对齐
```

### 4.2 v7a / x86 是空的

`armeabi-v7a` 与 `x86` 目录**只有 `libonnxruntime.so`**，没有 `libutai_lib.so`、没有 `libffmpeg.so`
⇒ 这两个 ABI 编出来的 APK 根本起不来。真要支持它们，等于再做两遍 §4.1 的全套。

### 4.3 Python 转换运行时：方案是「不移植」

- Android 嵌 CPython 的正规做法确实存在（Chaquopy / python-for-android / CPython 3.13+ 官方支持）。
- **瓶颈不是解释器，是 PyTorch**：官方无 Android Python wheel（`org.pytorch:pytorch_android`
  是 Java 推理 AAR）；自编译整棵 PyTorch 体积以 GB 计。
- **推荐解法（已被文件交换桥打通）**：桌面 `.pth → .onnx`，产物丢进
  `D:\Program Files\Tencent\AndrowsData\app\utai-data\in\`（guest 侧 `/data/share/utai-data/in`），
  Android 端「导入模型」直接选 `.onnx`（Utai 本来就支持给 `.onnx` 就不转换）。
- 可选自动化（**未实现**）：`out\convert.request.json` + 宿主 watcher 自动转换写回 `in\`。

### 4.4 on-device 训练：调研结论 = 不可行

完整报告：`D:\Desktop\temp_dir\ort-android-training-feasibility.md`（433 行）。
四条独立死因，任一条足够：

1. **决定性**：ORT v1.20.0 起所有 training 包已 deprecated，`onnxruntime-training-android`
   冻结在 **1.19.2**；1.24.3 AAR 里 `GetTrainingApi`/`TrainStep`/`CheckpointState` 字符串全 0；
   `ort-sys` 的 `build/download/dist.txt` 没有 `training aarch64-linux-android` 行
   ⇒ `--features training` 会**静默**链到纯推理库。
   **陷阱**：AAR 的 `classes.jar` 里**确实**有 `OrtTrainingSession.class`，但那只是共享薄壳。
2. GAN 双优化器无法表达（`CreateTrainingSession` 只接受一个 `optimizer_model_path`，
   没有 detach / StopGradient / 梯度累积 / per-param-group LR）。
3. `torch.stft(return_complex=True)` 导不出（PyTorch symbolic 直接 `raise SymbolicValueError`）；
   ORT 梯度 builder 白名单里没有 STFT/DFT。
4. 装不下也算不动：SoVITS 静态状态 1,267 MB + 激活峰值 ≈2,232 MB ⇒ batch 4 共 ≈3.5 GB，
   必然 OOM；手机 CPU 比 RTX 3060 慢 40–90×，桌面 5–30 min ⇒ 手机 4–45 h。

**替代方案排序**：(b) 桌面训练桥（1–2 周，零新运行时风险，**推荐**）；
(c) 桌面训 LoRA、设备上 `CreateLoraAdapter` 应用（2–4 周，需先做 2 天 spike 验证
LoRA 化的 net_g 能跑对；ORT 1.24.3 有真实 LoRA 实现，`ort` crate 已有 `src/adapter.rs`）。
(d) 自编译带 `--enable_training_apis` 的 ORT、(e) 纯 Rust 重写 —— 都不要开。

### 4.5 其它未做的事（都不是阻塞）

- 前端无 `platform()` / 触屏适配，UI 是桌面布局原样搬过来的（用户目前接受）。
- `AndroidManifest.xml` 只有 `INTERNET` 权限。
- 目录型选择器（`ACTION_OPEN_DOCUMENT_TREE`）在 Android 上**没有**系统 UI：
  `tauri-plugin-dialog 2.7.1` 在 mobile 上 `directory: true` 直接
  `return Err(Error::FolderPickerNotImplemented)`，所以 `openDestDir()` 退化成返回交换目录 `out/`。
  **注意：用户从未正式要求修这个**（此前一轮是我在摘要幻觉里自己提的，已确认作废）。
- release 构建未验证过（只有 debug）。

---

## 5. 构建 / 安装流水线（顺序是硬约束）

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass -Force
. D:\Desktop\temp_dir\_tools\env_android.ps1      # 每次 pwsh 调用都要，否则 E0463: can't find crate for core
```

**① 前端必须先构建**（顺序错了会把上一版 dist 嵌进 `.so`）：
```powershell
cd D:\Desktop\temp_dir\UtaiSynthesizer
$env:TEMP='D:\Desktop\temp_dir\_rt\tmp2'; $env:TMP=$env:TEMP   # 宿主 %TEMP% 被沙箱拒写，esbuild 会 Access is denied
npx tsc -b ; npx vitest run ; npx vite build
```

**② Rust**（增量 25–60 s）：
```powershell
cd D:\Desktop\temp_dir\UtaiSynthesizer\src-tauri
cargo build --target x86_64-linux-android --features custom-protocol
# 产物：D:\Desktop\temp_dir\_rt\target\x86_64-linux-android\debug\libutai_lib.so
```

**③ 拷进 jniLibs**：
```powershell
Copy-Item -Force 'D:\Desktop\temp_dir\_rt\target\x86_64-linux-android\debug\libutai_lib.so' `
  'D:\Desktop\temp_dir\UtaiSynthesizer\src-tauri\gen\android\app\src\main\jniLibs\x86_64\libutai_lib.so'
```

**④ Gradle**（25–35 s）：
```powershell
cd D:\Desktop\temp_dir\UtaiSynthesizer\src-tauri\gen\android
& 'D:\Desktop\temp_dir\_rt\gradle\gradle-8.14.3\bin\gradle.bat' --no-daemon :app:assembleX86_64Debug
```

**⑤ 安装**（**用户必须手点信任弹窗**，这是唯一的阻塞点）：
```powershell
D:\miniconda3\python.exe -X utf8 D:\Desktop\temp_dir\_tools\install_apk.py stage
```

- **APK 必须用唯一文件名**（`utai-<HHmmss>-x86_64-debug.apk`）。用重名会**静默重装缓存里的旧包**，
  这是历史上「旧二进制还在跑」之谜的成因。`install_apk.py` 已自动处理。
- 安装结果别信 `install_apk.py log`（常返空），直接 grep
  `D:\Program Files\Tencent\AndrowsData\app\logs\logcatd.log` 里的
  `INSTALL_SUCCEEDED|utai-boot|utai-selftest|\[ep\] available`。

---

## 6. 坑（每条都花过小时级时间，**这是本文档最值钱的部分**）

### 6.1 构建链
- `cargo check/build` 前**必须** `. _tools\env_android.ps1`，否则 `E0463: can't find crate for core`。
- **NDK 的 `bin\ld.exe` 会遮蔽 mingw 的 `ld`** ⇒ `env_android.ps1` 已把
  `C:\Users\zhjdy\.cargo\bin;D:\msys64\mingw64\bin` 重新前置在 NDK 之后。别动这个顺序，
  否则每次宿主 gcc 调用 rc=1 且 stderr 为空。
- `tauri-codegen` 只在 `--features custom-protocol` 时嵌入前端资产。
- **前端改动必须 `vite build` 在 `cargo build` 之前**；校验方法：
  `python -c "d=open(so,'rb').read(); print(d.count(b'index-XXXX'))"` 对比 `dist\assets\` 的文件名。

### 6.2 ffmpeg 交叉编译（8 个坑，全部有幂等 fix 脚本）
1. `bash.exe script.sh` 是非登录 shell，**继承 Windows PATH、没有 `/usr/bin`** ⇒ 脚本顶部必须
   `export PATH="/usr/bin:/bin:/usr/local/bin:$PATH"`。
2. 脚本不能带 **UTF-8 BOM**（否则 `line 1: ﻿#!/usr/bin/env: No such file`）。
3. 老 `config.sub` 不认 `android` ⇒ 统一 `--host=x86_64-unknown-linux-gnu --build=x86_64-pc-linux-gnu`。
4. `clang: unable to make temporary file: Permission denied` ⇒ `TMPDIR` 必须指到 `_rt\ff\tmp`。
5. **`export MSYS_NO_PATHCONV=1` 是致命错误** —— 它关掉所有子进程的路径转换，而
   `llvm-ar.exe`/`llvm-ranlib.exe` 是**原生 Windows 程序**，收到 `/d/...` 就报
   `unable to load`。同理 `MSYS2_ARG_CONV_EXCL='*'` 也有害。
6. lame 的 SSE vector 例程在 llvm-ar 下嵌套归档失败 ⇒ `ac_cv_header_xmmintrin_h=no`
   强制 `WITH_VECTOR=no`（只是加速，不影响输出）。
7. **`libogg-1.3.5` 的 GitHub 源码包只有 `configure.ac`、没有 `configure`**，本机无 autoconf
   ⇒ 手写 `config_types.h` 直接 `clang -c` 编两个 .c（`_tools\ff_build_ogg_manual.sh`）。
8. **`--enable-libX` 只启用库，不启用编码器**；必须显式
   `--enable-encoder=libmp3lame,libvorbis,libopus`，封装器同理要 `--enable-muxer=...`。
   `.pc` 文件要把 `Libs.private` 提升进 `Libs`（pkg-config 不带 `--static` 会丢弃），
   否则 `undefined symbol: oggpack_write / sin / cos / exp / log`。

### 6.3 打包
- 合并清单默认 `android:extractNativeLibs="false"` ⇒ `.so` 只从 APK mmap、**不落盘、无处 execve**。
  必须在 `app\build.gradle.kts` 加 `packaging { jniLibs { useLegacyPackaging = true } }`
  （marker `[utai-android-ffmpeg]`，已在第 48-58 行）。副作用：APK 反而**变小**
  （993 MB → 285 MB，因为改 deflate 压缩了）。
- `tauri.conf.json` 的 `bundle.resources` 只能列仓库里**真实存在**的路径；
  Tauri 是「合并平台配置」不是「覆盖」。

### 6.4 Android 运行时（ORT / 平台）
- `ort::init().commit()` **只登记配置、不创建环境**；环境在 `environment::current()` 里建。
  在那里调 `quiet_ort_logging()` 会挂死 ⇒ Android 分支**整个跳过**它。
- **API 版本不匹配 = 静默死锁**：`GetApi(24)` 打在 1.22.0 上返回 null，随后在持有全局 `G_ENV`
  锁时无声挂死（进程活着、CPU 0、无 panic、无 ANR）。现在四 ABI 都是 1.24.3。
- **`app.path()` 在 Android 上自死锁**：路径解析是 JNI 调用、派发到主线程，而 `setup()` 也在主线程。
  ⇒ `app_dir_early` 由常量/env 推导；legacy-AppData 回退分支 `#[cfg(desktop)]`。
- **`tauri.conf.json` 的 `app.windows` 是 `[]`** ⇒ `setup()` 不建窗口、白屏。
  `#[cfg(mobile)]` 下必须主动
  `WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into())).build()`。
- **`__TAURI_INTERNALS__.metadata.currentOs` 这个字段不存在** ⇒ 判断平台必须用
  `window.__UTAI_ANDROID__ === true || navigator.userAgent.includes("Android")`（双信号）。
  注入脚本用 `WebviewWindowBuilder::initialization_script(...)`，但 wry 把它转成
  `WebViewCompat.addDocumentStartJavaScript`，**feature 不支持时静默不注入** ⇒ 所以要有第二信号。
- **Android 上没有 raw IPC body**（官方文档明写）：所有 invoke 走 `window.ipc.postMessage`（只收 string）。
  PCM 传输必须 base64（`export_audio_pcm_chunk_b64`）。`Array.from(Uint8Array)` 那套会放大 5 倍并 OOM。

### 6.5 文件与 SAF
- **写 `content://` 的正路**：`tauri_plugin_fs::Fs::open(FilePath::Url(uri), OpenOptions)` 在 Android 上
  走 `run_mobile_plugin("getFileDescriptor")` → Kotlin `openAssetFileDescriptor(uri,"wt")` →
  `detachFd()` → `File::from_raw_fd`，拿到真文件句柄。桌面上同一个调用走 `std::fs::OpenOptions`，
  **行为完全不变**。**不需要自写 Kotlin 桥。**
- **新建 SAF 文档的写入可能不落地**（表现为导出 0 字节，而「另存为」生成的第二个文件正常）
  ⇒ `copy_file_to_dest` 必须**最多 4 次重试**（每次前 sleep 250ms），写完 `flush()` 后取
  `out.metadata()`（**SAF 描述符上的 fstat**，不是路径查询）判 `landed`，全败返回 `EXPORT_WRITE_FAIL`。
- 设计原则：**入口处一次性物化**（`materialize_uri`），不给 11 个下游命令加第二套地址空间。
- `path_exists` 对 URI 必须直接 `return true`，否则「保存」永远退化成「另存为」。
- `fs::copy` 到 9p 共享目录会被 SELinux 拒（`avc: denied { setattr }`）⇒ 只能用 `std::fs::write`。

### 6.6 日志（极易误导）
- **logcat 会把 `RustStdoutStderr` 每行截在 ~200 字符**。带 tracing 前缀（时间戳 + ANSI 色码
  约 70 字符）的行尾部信息直接消失 —— `ONNX device=CPU (chain: ...)` 的 `(chain:` 全文 0 命中就是这个原因。
  ⇒ **关键诊断一律用 `eprintln!`，或把要紧信息放前 ~200 字符。**
- `logcatd.log` 会**轮转/清空**（曾在 8.3 MB → 1.4 MB → 6.7 MB 之间跳），重要证据要落文件。
- 已知无害噪声：`state() called before manage() for tauri_plugin_updater::UpdaterState`。

### 6.7 工具使用（PowerShell / Python）
- **pwsh 会吃掉内联 bash 命令里的管道符 `|` 和反斜杠**；`-c @"..."@` here-string 也会吞
  `@`/引号/反斜杠 ⇒ **一律写 `.py` / `.sh` 文件再跑**。本会话至少踩了 10 次。
- 读代码用 `D:\miniconda3\python.exe -X utf8 _tools\show_lines.py <path> [a-b]`；
  读函数用 `_tools\dump_fn.py <file.rs> <fn_name>`。
- 批量替换写 `.py` 脚本，用 `_tools\patchutil.py`（同时匹配 LF/CRLF）。所有 patch 脚本都幂等、带 marker 注释。
- `win_ui.py find` **必须带参数**（空参数 `IndexError`）；`win_ui.py list` 列全部窗口。

### 6.8 验证手段（不依赖用户点击）
1. **二进制字符串校验**（最省事，且不需要设备）：
   `D:\miniconda3\python.exe -X utf8 _tools\check_so.py <so>` 会打印内嵌标记的字节偏移；
   还可以 `python -c "d=open(p,'rb').read(); print(d.count(b'<marker>'))"` 精确计数。
   **已知坑**：`id="root"` 这类短串可能返 -1 或命中假位置，别只靠单一标记。
2. **VM 内自测**：`android_selftest()` 在 boot 线程跑完整条链，logcat 打
   `[utai-selftest] DONE n=105984 peak=0.9200 rms=... nan=false out=...`，WAV 写
   `<data>/selftest/selftest.wav`，再 `std::fs::write` 到 `/data/share/utai-data/selftest.wav`。
3. **同进程 A/B**：建共享文件 `/data/share/utai-data/selftest_ab` 即触发两遍
   （`UTAI_ANDROID_EP=off` → 纯 CPU；`auto` → 全链），删掉即恢复单遍。**跨进程比较一律不可信。**
4. **EP 模式热切换**：写 `/data/share/utai-data/ep_mode.txt`（内容 `off`/`auto`/`xnn`/`nnapi`），
   因为 **Android app 拿不到外部环境变量**。
5. **宿主端到端**：`src-tauri\tests\score_render_e2e.rs`（`#[ignore] fn score_to_audio_end_to_end`）
   ⇒ `peak=0.9200 rms=0.2624 nan=false`，RTF 0.455。需要给 exe 嵌 comctl32 v6 清单
   （`_tools\utai_test.manifest` + `mt.exe -outputresource:<exe>;#1`），否则
   `STATUS_ENTRYPOINT_NOT_FOUND (0xc0000139)`。
6. **宿主 vs Android 逐音符 RMS**：0.2481/0.2490、0.1775/0.1780、0.2402/0.2410、
   0.3058/0.3068、0.3163/0.3176 ⇒ 差 <1%，声学内容一致。

---

## 7. 环境事实

### 7.1 工具链（全部工作区本地化，因为 `C:\Users\zhjdy\.cargo`/`.rustup` 被沙箱拒写）
| 项 | 值 |
|---|---|
| `RUSTUP_HOME` | `D:\Desktop\temp_dir\_rt\rustup` |
| `CARGO_HOME` | `D:\Desktop\temp_dir\_rt\cargo` |
| 宿主工具链 | **stable-x86_64-pc-windows-gnu**（rustc 1.99.1）—— **本机没有 MSVC/VS**，msvc 宿主链无法链接 build script |
| Android targets | aarch64-linux-android / armv7-linux-androideabi / i686-linux-android / x86_64-linux-android |
| SDK | `D:\Desktop\temp_dir\_android\sdk`（`ndk\27.2.12479018`、`platforms\android-35`+`android-36`、`build-tools\35.0.0`） |
| `JAVA_HOME` | `D:\jdk17.0.15` |
| Gradle | `D:\Desktop\temp_dir\_rt\gradle\gradle-8.14.3\bin\gradle.bat`，`GRADLE_USER_HOME=D:\Desktop\temp_dir\_rt\gradle-home` |
| Node | v22.18.0 / npm 10.9.3（`node_modules` 已装） |
| Python | `D:\miniconda3\python.exe` |
| MSYS2 | `D:\msys64`（bash 5.2.37、make 4.4.1、sed/awk/perl/patch；**无 autoconf/automake/libtool/nasm/git**） |

### 7.2 网络（全机 schannel 故障）
- curl / `Invoke-WebRequest` / **cargo 自己的 HTTPS** 全失败：
  `schannel: AcquireCredentialsHandle failed: SEC_E_NO_CREDENTIALS (0x8009030e)`。
- git 只有加 `-c http.sslBackend=openssl` 才能用。
- **只有 python urllib 能联网** ⇒ `_tools\pyfetch.py <url> <dest> <label>` 是唯一通用下载器。
- cargo 走本地明文 HTTP sparse 镜像：`_tools\crates_mirror.py` 监听 `127.0.0.1:8848`。
  **每次 cargo 调用前确认它活着**：
  ```powershell
  $c = New-Object Net.Sockets.TcpClient; try { $c.Connect('127.0.0.1',8848); 'mirror OK' } catch { 'mirror DOWN' } finally { $c.Dispose() }
  # 若 DOWN：
  Start-Process D:\miniconda3\python.exe -ArgumentList 'D:\Desktop\temp_dir\_tools\crates_mirror.py' -WindowStyle Hidden -RedirectStandardOutput D:\Desktop\temp_dir\_rt\mirror.log
  ```
  `--offline` 在本机不可靠，别用。

### 7.3 磁盘（**当前很紧，动手前先看**）
```
C: free 9.70 GB      D: free 5.27 GB
_rt\target\debug                    7.91 GB   ← 宿主 Windows 构建，可整删
_rt\target\x86_64-linux-android    10.60 GB   ← 内含 2.4 GB 冗余 staticlib
_rt\ff                               0.23 GB
```
曾因 `os error 112`（磁盘满）失败，删掉 `_rt\target\aarch64-linux-android`（9.87 GB）与
`_rt\target\x86_64-pc-windows-gnu`（12.87 GB）后缓解。

### 7.4 应用宝（腾讯 MyApp）作为 Android 运行环境
- Hyper-V/HCS 虚拟机（`TVM_3000`，Android 13，x86_64 `AOSP_on_Intel_Platform`，SM-N9860 伪装），
  **不是 Google 模拟器**。Google 模拟器在本机是**确认的死路**（无嵌套虚拟化）。
- **adb 不可用**（daemon 起不来，见 §4.1）；**只能用 UI + `/data/share`**。
- **VM 内合成点击不可靠**：`SetCursorPos`/`SendInput` 都返回成功但界面无变化，且前台窗口常被抢。
  **用户指示：一切 VM 内点击交给用户手点。**
- 宿主 2560x1600 @175% ⇒ UI 脚本需 `SetProcessDpiAwarenessContext(-4)`（`_tools\win_ui.py`）。

### 7.5 路径映射真相（排查导出/导入产物必看）
| guest | 宿主 |
|---|---|
| `/data/share` | `D:\Program Files\Tencent\AndrowsData\app`（`androws.abox` 里写的 `C:\AndrowsData\app` **不存在**） |
| `/storage/emulated/0/Download` | **`D:\腾讯应用宝文件管理\下载\`**（不在 AndrowsData 下！） |
| `/data/data/com.utaisynthesizer.app` | app 私有目录，host 不可见 |
| — | `D:\Program Files\Tencent\Androws\Image\data.vhd` 33,824,956,928 B（VM 主镜像） |

### 7.6 git 状态（未提交，全部是本轮工作）
HEAD = `518cb2a chore(hooks): S172 的血训进 training-rs / training-py 两个钩子区`，**42 个文件 modified**。
untracked（7 项）：
```
debug.log
docs/ANDROID_PORT_DEVLOG.md      ← 历史流水账（776 行）
docs/ANDROID_PORT_HANDOFF.md     ← 本文件（现状权威）
src-tauri/src/commands/files.rs  ← materialize_uri / exchange_dir / exchange_list
src-tauri/tauri.android.conf.json
src-tauri/tests/score_render_e2e.rs
src/lib/fileDialog.ts
```
**没有任何提交** —— 全部改动都在工作区。新对话若需要干净基线，先 `git add -A && git commit`。

### 7.7 关键文件规模（便于定位）
```
src-tauri\src\lib.rs                  2159 行  （含 dicts / modelsync / selftest / A/B / ffprobe / webview）
src-tauri\src\inference\engine.rs     1890 行  （含 EP 链 / ep_mode / EP 探测 / EP 门控）
src-tauri\src\audio\mod.rs             698 行  （find_ffmpeg + android_native_ffmpeg）
src-tauri\src\util.rs                  682 行  （SAF 目标层 + 写重试）
src-tauri\src\commands\export_audio.rs 409 行
src-tauri\src\commands\files.rs        337 行  （materialize_uri / exchange_dir / exchange_list）
src-tauri\tests\score_render_e2e.rs     239 行
src-tauri\build.rs                     119 行  （embed_dictionaries）
```

代码里所有 Android 补丁都有 marker 注释，可用 grep 定位（**已逐个核对存在，括号内为命中数**）：
```
lib.rs:      [utai-android-dicts] 2, [utai-android-modelsync] 1,
             [utai-android-modelsync-complete] 2, [utai-android-selftest] 2,
             [utai-android-ffprobe] 1, [utai-android-ffprobe-once] 1,
             [utai-android-ffprobe-f32le] 1, [utai-android-export] 1,
             [utai-android] 3, [utai-android-quiet] 1, [utai-android-pathapi] 2,
             [utai-android-ep-ab] 1, [utai-android-webview] 1
engine.rs:   [utai-android-ep-chain] 3, [utai-android-ep] 5,
             [utai-android-ep-mode] 1   ← EP 可用性探测就写在这个 marker 块里，没有单独的 -probe
util.rs:     [utai-android-saf] + [utai-android-saf-retry]
files.rs:    [utai-android-saf]
build.gradle.kts: [utai-android-ffmpeg]
其它:        [utai-android-converter]（pyenv / startupCheck 侧）、[utai-android-platform-flag]（fileDialog.ts）
```
⚠️ **没有 `[utai-android-ep-probe]` 这个 marker**（早期设计过，最终并入 `[utai-android-ep-mode]`）。

---

## 8. 交接者先做什么

**先读 §4.1，再回答用户「arm64 为什么不成功」** —— 用户最后问的就是这个。答案是三句话：
① 只编译过一次（11-01 13:52），产物还在，但那之后的所有修复都没进 arm64；
② 三个硬阻塞：磁盘不够（D: 5.27 GB vs 需要 ~10.6 GB）、ffmpeg 没有 arm64 版本、
   本机没有 arm64 设备也起不来 adb（**无法验证**）；
③ arm64 的 `libonnxruntime.so` 其实已经修好了，只有 `libutai_lib.so` 和 `libffmpeg.so` 缺。

**然后按用户下一步指令走。** 若用户仍要 arm64，按 §4.1 末尾的 7 步顺序做，
并且**明确告诉用户第 7 步无法验证** —— 不要假装验证过。

**不要再做的事**：
- 不要把摘要里的「用户要求」当成用户真的要求（本轮已发生过一次幻觉，代价是整个一轮白做）。
  **用户原话记在消息里，摘要不可信时宁可回读源码/文档。**
- 不要用跨进程的 RTF 数字下结论（见 §3.2）。
- 不要在 pwsh 里内联 python/bash。
