# mame-singer 调研（2026-11-03）

## 结论

mame-singer 是“参考录音 + 乐谱 → 歌声”的零样本歌声合成引擎。官方已有完整的 ONNX 神经网络模型，适合作为 Android 端新增独立引擎的候选，无需为了接入在手机上安装 Python 或训练模型。但现成网页版仍运行 Python 前处理，不能直接视为已满足本项目的无 Python 要求。

当前配套模型面向日语假名歌词，不能据此宣称支持中文歌唱。完整模型链还有个人/非商用等限制，不能按全套 MIT、可自由商用的模型发布。

本次完成源码审阅、模型下载校验、电脑端 ONNX 图检查与官方完整流程试运行。没有修改应用引擎、打包 APK 或完成手机性能/音质验收。

## 官方来源与调查版本

- [源码](https://github.com/kizuna-intelligence/mame-singer-oss)，本次源码版本 `fd6357e5774b61dea928bcbc0ed58d440f3f21dc`。
- [在线演示](https://huggingface.co/spaces/kizuna-intelligence/mame-singer-oss)。
- [模型仓库](https://huggingface.co/kizuna-intelligence/mame-singer-oss)，本次下载固定 revision `6fd06901b8d5dfdeaea6ba022c76af723c11d66a`。
- [本次源码 README](https://github.com/kizuna-intelligence/mame-singer-oss/blob/fd6357e5774b61dea928bcbc0ed58d440f3f21dc/README.md)、[模型条款](https://github.com/kizuna-intelligence/mame-singer-oss/blob/fd6357e5774b61dea928bcbc0ed58d440f3f21dc/MODEL_TERMS.md)。以下分析以实际代码、配置和权重条款为依据。

## 能做什么

用户提供几秒钟的说话或唱歌录音，以及带歌词和音符的乐谱，即可合成对应音色的歌声。官方界面建议使用约 5–10 秒、环境安静的录音；不要求每个音色有单独的歌唱训练数据。参考音色能否准确还原仍取决于录音和模型能力，本次没有验证真实音色的相似度。

多个录音会分别得到 embedding，再平均、归一化。`mode=1` 默认偏向参考说话音色，`mode=0` 偏向歌唱表现。界面的 A/B/C 对应 PrettyPitch 条件中的三个编号，不是三份独立的用户克隆音色。

它不是标准 so-vits-svc/RVC 模型，也不能将其 `.pt`、ONNX 或整个压缩包直接导入本项目现有 RVC/SoVITS 模型页使用。

官方谱面读取器覆盖 MusicXML/MXL、UST、USTX、MIDI、VSQ/VSQX/VPR、SVP/S5P、CCS；这是文件格式兼容性。实际配置 `lang=ja`、50 个日语音素，README 明确要求假名歌词。目录中存在英语字典不代表配套权重支持英语，更不代表支持中文。

## 实际推理管线

1. 参考音频转为 22.05 kHz 单声道，做活动区 RMS 归一化、STFT，OpenVoice v2 参考编码器输出 256 维音色向量。
2. 歌词/音符转日语音素；PrettyPitch 子音时长 MLP 预测、时长后处理、短语切分。
3. PrettyPitch conditioner 与 diffusion denoiser 生成音高/清浊信息，再执行基线、颤音和音高修正等处理。
4. 声学模型结合音素、帧位置、F0、清浊、音色向量、mode，生成 128 通道 mel。
5. NHVSing 声码器将 mel、F0、UV 转为 44.1 kHz 波形，再按短语时间拼接。

源码入口为 [`web/mame_web.py`](https://github.com/kizuna-intelligence/mame-singer-oss/blob/fd6357e5774b61dea928bcbc0ed58d440f3f21dc/web/mame_web.py)、`mame_singer/singer.py`、`mame_singer/model.py`、`mame_singer/voice.py`，以及 `third_party/PrettyPitch` 的时长/音高代码。

这条路径直接生成歌声，不经过本项目当前的 CV 采样生成、音域补唱、RVC/SoVITS 转换流程。因此可以避免那套采样扩展工作，但也不会自动继承其语言覆盖和已有音色模型。

### 模型与体积

| 文件 | 下载字节数 | 用途 |
| --- | ---: | --- |
| `acoustic.onnx` | 4,066,999 | 声学模型 |
| `voice_encoder.onnx` | 3,255,730 | 提取参考音色 |
| `f0_cond.onnx` | 2,583,277 | 音高条件 |
| `f0_denoise.onnx` | 4,874,161 | 音高扩散去噪 |
| `vocoder.onnx` | 7,635,188 | 波形生成 |

五个 ONNX 合计 **22,415,355 字节，约 22.42 MB / 21.38 MiB**。加上本次下载的子音时长 NPZ、配置、音素表和模型条款，共 22,544,825 字节；这不包含额外许可证附件、应用或运行时。所有文件的 SHA-256 已写入本地调查清单。

子音时长模型已经导出成 `cons_dur.npz`，用 embedding、矩阵运算、LayerNorm、ReLU 等即可实现，不必运行 PyTorch。神经网络无需重新从 `.pt` 导出。

### 移植容易遗漏的细节

- 采样率 44.1 kHz、hop 256，帧率 **172.265625 Hz**；本项目 `score2svc.rs` 的 CV 帧率为 50 Hz，不能直接共用数组索引。
- 虽然 `f0.json` 写着 `infer_steps=1`，网页实际按 schedule 的 10 个 beta 倒序循环。本次也实测到了 **10 次 denoiser 调用**。
- conditioner 输出 `(1,256,T)`，denoiser 输入 `(1,2,T)`；声学输出 `(1,128,T)`，声码器 mel 输入则是 `(1,T,128)`。
- 声学模型的 `unvoiced` 和声码器的 `uv` 不能直接套用“1 表示有声”的数组；官方做了反转，且声码器还强制屏蔽停顿音素。
- 参考录音前处理包括活动区阈值、目标 RMS 0.111、reflect padding、periodic Hann、1024 点 FFT、hop 256、幅度平方加 `1e-6` 再开方。Rust 重写需要数值对照。
- 现有 Rust 重采样可以复用基础设施，但不能未经对拍就认定与官方 librosa 重采样数值相同。
- 官方参考录音处理对全零、极短或无有效录音缺乏完整保护，产品接入应校验输入、归一化分母及 embedding 范数。
- 时长后处理、短语起点前移和拼接 offset 也属于完整引擎；只运行声学 ONNX 并不等于完成移植。

## 网页版并未消除 Python

[`web/worker.js`](https://github.com/kizuna-intelligence/mame-singer-oss/blob/fd6357e5774b61dea928bcbc0ed58d440f3f21dc/web/worker.js) 使用 ONNX Runtime Web 1.20.1 和 Pyodide 0.27.2。Python/NumPy/SciPy/PyYAML 执行乐谱前端和后处理，五个网络使用 `executionProviders: ["wasm"]`，没有启用 WebGPU。

跨源隔离成功时最多使用 4 个 WASM 线程，否则为 1 个。初始加载同时创建五个模型会话。模型来自 Hugging Face，失败时回退 Space 自带文件；首次启动还需要获取 CDN 运行时、Python 包及 `py.zip`。浏览器本地计算不等于首次使用完全离线。

本项目的实现方向应是 **原生 ARM64 ONNX Runtime + Rust 前后处理**。嵌入整套网页仍会引入 Python，不符合既定范围。

## 本次实际验证

运行环境为 Windows x64、ONNX Runtime **1.24.3**、CPUExecutionProvider、每会话 intra-op 2 线程，与 Android 使用相同 ORT 版本，但不是相同平台或执行提供程序配置。

- 五个 ONNX 均通过 `onnx.checker`，且成功创建 ORT 会话；前四个模型为标准域 opset 17，声码器为 opset 18。
- 用人工生成的 5 秒谐波信号作为参考，按官方 `WebSinger` 流程合成 120 BPM、四个音符、歌词“かえるの”（逐音符为 `か`、`え`、`る`、`の`）的短句。未使用用户录音。
- 音色向量形状 `(256,)`，L2 范数为 1；生成 112,896 个样本，即 2.56 秒、44.1 kHz 的波形，offset 约 0.31 秒；所有模型输出和最终波形均为有限数值。
- 调用次数为 encoder 1、conditioner 1、denoiser 10、acoustic 1、vocoder 1。
- 此次流程耗时约 0.674 秒，不包含会话初始化；声码器约 0.589 秒。它仅反映这一段人工输入、这台电脑和这次配置，不能用来预测手机速度或证明音质。

测试执行官方前处理和后处理；宿主适配仅复现 `build_space.py` 的空 `duration_model/__init__.py`，以及为新版 SciPy 补充官方空 torch 占位模块的类型检查属性，没有运行 PyTorch 模型。测试用 Python 仅存在于开发机，不进入 Android 产品。

本地证据保存在工作区外 `D:\Desktop\temp_dir\_rt\mame-singer-research\`：`model-manifest.json`、`probe-pipeline.py`、`probe-result.json`、源码 ZIP 和下载的模型。没有将上游源码副本或模型权重加入本仓库。

尚未验证真实参考录音的相似度、歌唱自然度、长曲稳定性、手机内存峰值、线程利用率或速度。小文件体积不代表低峰值内存，也不保证实时；手机上仍需按短语测试声码器和音高多轮推理。

## 许可证与再分发

| 部分 | 官方条件概要 |
| --- | --- |
| Kizuna 自有代码与声学模型 | CC BY 4.0，需署名 |
| OpenVoice 参考编码器代码/权重 | MIT |
| PrettyPitch 代码 | MIT |
| PrettyPitch F0 与子音时长权重 | 遵守各歌声数据库条款，个人/非商用为前提，不能按 MIT 权重处理 |
| NHVSing 声码器代码 | MIT |
| NHVSing 声码器权重 | 非商用，官方明确禁止商用 |

官方要求的署名为：`mame-singer（Kizuna Intelligence） https://huggingface.co/spaces/kizuna-intelligence/mame-singer-oss`。模型再分发需附 `CREDITS.txt` 和 `夏目悠李_利用規約.txt`，同时遵守原数据库等具体条款。完整链路不能仅凭根目录 CC BY 标识判断使用范围。

上游 `web/build_space.py` 的旧 CARD 文本仍将 F0/声码器写为 MIT，部分 CREDITS 也有旧概述，与当前 README、MODEL_TERMS 和页面提示不一致。不能据这些旧概述推导权重可商用，应核对明确的权重条款及原始来源。

## 本项目后续接入建议

当前 `src-tauri/src/inference/mod.rs` 的 `VoiceBackendType` 只有 RVC、SoVITS。mame 的输入张量、参考 embedding 和谱面生成路径均不同，应新增独立引擎和模型包类型，避免让它伪装成 SoVITS。

建议顺序：

1. 明确产品使用/分发范围并准备准确的第三方声明；将模型作为可选下载包管理，固定版本与散列。
2. Rust 实现参考音频校验、22.05 kHz 重采样、STFT、256 维 embedding 提取与缓存，用官方输出对拍。
3. 从现有编辑器音符数据建立日语音素、子音时长、帧序列和短语对齐；复用现有文件桥接、日志和下载管理。
4. 移植 PrettyPitch 的时长 MLP、音高扩散调度及后处理；单独处理用户音高曲线到 172.265625 Hz 的对齐。
5. 接入 acoustic/vocoder、短语拼接、进度与取消，在 ARM64 真机做内存、线程、速度和真实录音听测。

也可以先使用手动指定的音高验证声学/声码器，但这只是阶段性子集，不能标为官方完整自动音高流程。当前资料和试运行结果足以支持原型开发，尚不足以替换现有发布引擎。
