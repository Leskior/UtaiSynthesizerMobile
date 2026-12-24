# UTAI RVC 声库包规范

状态：**草案 0.4**。`.zip` 容器沿用现有包格式 v1。可逆子配置覆盖 **标准 RVC v1（256 维）或 v2（768 维）/ 32、40 或 48 kHz / 带 F0 / FP32 / `sid` / 不含原件**。版本与采样率的每种组合有独立模板，不能串用。Android 声库管理已接入严格 ZIP 读写和社区 PTH/NPY 导出。手机训练推理图采用独立配置，只有识别为受支持的训练图时才可导出推理 PTH。

## 1. 分类和处理策略

| 类别 | 适用材料 | PTH 导出 | INDEX 导出 |
|---|---|---|---|
| `rvc-v1-{32k,40k,48k}-f0-fp32-rebuild-v1` | 对应采样率已核对模板的完整 FP32 主图，256 维 Float32 NPY，无原件 | 按 v1 绑定表重建 **RVC 推理 PTH** | 256 维 FlatL2 |
| `rvc-v2-{32k,40k,48k}-f0-fp32-rebuild-v1` | 对应采样率已核对模板的完整 FP32 主图，768 维 Float32 NPY，无原件 | 按绑定表重建 **RVC 推理 PTH**，不承诺原件一致 | 从同一批向量建立 FlatL2 |
| `rvc-<version>-<rate_tag>-f0-fp32-rebuild-no-index-v1` | 同上，未携带 NPY | 同对应版本和采样率的可逆配置 | 无索引 |
| 原件保留包（待规范） | 包内实际有原始 PTH 或 INDEX | 对存在的原件按字节复制 | 原 `.index` 存在则按字节复制，否则有向量才重建 |
| 通用推理包（现有） | 旧包、未知拓扑、第三方图、无逆向契约 | 照常导入支持的推理模型；不盲目重建 PTH，可另验证并迁移 | 有合法的 NPY 可独立重建，不代表模型可重建 |
| `rvc-v2-40k-f0-fp32-android-ort-inference-v1` | 手机训练导出的 ORT 推理 ONNX，不包含训练检查点 | 对已登记的 v2 / 40 kHz / 带 F0 结构，逐位保留生成器推理权重；其余结构不开放 | 无索引；以后从预处理特征单独构建 |
| 推理加速产物 | FP16、INT8、分图、固定帧长或后端缓存 | 不作为本子配置的反向输入 | 如有合法 NPY，可独立处理 |

其他版本或采样率、无 F0、`spk_mix`、保留原件等情形**不得**套用可逆子配置。这里 `sid` 不要求 embedding 只有一行，也不允许推断表的行数就是训练过的说话人数。

## 2. ZIP 布局

```text
voice.zip
├── utai-package/manifest.json
├── voice.onnx
├── voice.json
└── voice.npy
```

- Android 写入器统一用 `voice` 作为 `stem`。模型文件只能在 ZIP 根；包名可以不同。带 NPY 的可逆包**恰好四个文件**，无检索可逆包和训练推理包**恰好三个文件**（不含 `voice.npy`）。允许 `utai-package/` 目录标记但不把目录当作文件。UTF-8 名称，路径区分大小写，分隔符 `/`。不允许同名成员、大小写重名、绝对路径、反斜杠、路径跳转、链接、加密、多卷或嵌套包。压缩方法只允许 ZIP Stored / Deflate，严格包使用普通 ZIP（不需要 ZIP64）。头像、音域记录和 FP16 缓存不进入严格包；不会从本机声库删除。
- 新写入器须生成安全且可移植的 `stem`：`[a-z0-9][a-z0-9_-]{0,63}`，且排除 Windows 保留设备名（`con`、`prn`、`aux`、`nul`、`com1`–`com9`、`lpt1`–`lpt9`）。中文等显示名放在 `name`，不受 ASCII 限制。导入库后可由客户端改名；严格再导出时重新生成 `stem` 和清单，不更改权重/向量字节。
- 不带 `.src.pth`、`.index`、其他 JSON、分图、外置 ONNX tensor、缓存或训练材料。旧版重新打包可能省略逆向字段或改变 `stem`，须重新校验才能认定为本子配置。
- 单个 JSON 不超过 64 KiB；ONNX 不超过 256 MiB；NPY 向量数据不超过 128 MiB，NPY 头不超过 4 KiB；整个 ZIP 不超过 512 MiB。校验解压后的真实长度，不只相信 ZIP 声明；校验完成前不安装、不覆盖已有模型。

## 3. JSON 规则

两个 JSON 都是 UTF-8 对象，不接受重复键、非有限数、注释或尾逗号。下表列出的字段之外，严格写入器不得新增；出现未来子配置时按未来版本处理，不默认为可重建。一般的 UTAI 导入器可以保留兼容旧包的宽松策略，但不能把宽松导入等同于验证通过。

### 3.1 `utai-package/manifest.json`

| 字段 | 类型 | 取值和含义 |
|---|---|---|
| `format` | string | 固定 `utai-model-package` |
| `version` | integer | 固定 `1`；ZIP 容器版本，不是 RVC 版本 |
| `app` | string | 固定 `UtaiSynthesizer`；兼容标识，不是发行版名称 |
| `name` | string | 去首尾空白、非空、无控制字符的显示名（最多 128 个 Unicode 字符） |
| `model_type` | string | 固定 `rvc` |
| `stem` | string | §2 给定的主文件名，不带扩展名 |

以上全部必填。

### 3.2 `<stem>.json`（推理配置）

| 字段 | 类型 | 取值和含义 |
|---|---|---|
| `name` | string，可选 | 若有，等于清单显示名 |
| `type` | string | `rvc` |
| `version` | string | `v1` 或 `v2`，必须匹配子配置 |
| `sample_rate` | integer | `32000`、`40000` 或 `48000`，输出音频采样率，必须匹配子配置 |
| `features_dim` | integer | v1 固定 `256`，v2 固定 `768`，ContentVec 特征宽度 |
| `hop_ms` | integer | `10`，每帧输出 `sample_rate / 100` 个采样点（320、400 或 480） |
| `n_speakers` | integer | `1..1024`，等于 `emb_g.weight` 第 0 维和回写 `config[15]`；是 `sid` 的上界，不是训练过的声部数 |
| `min_frames` | integer | `12`（这些模板的最小帧长） |
| `inputs` | array of strings | 精确顺序 `['phone','phone_lengths','pitch','pitchf','sid','rnd']` |
| `noise` | object | 仅 `rnd_input: [1,192,"T"]` 和 `default_scale: 0.66666` 两键；`rnd` 为外部提供、已经缩放的噪声 |
| `rvc_roundtrip` | object | 可逆包必填，见 §3.3；训练推理包不得出现 |
| `rvc_training_origin` | object | 训练推理包必填，见 §3.4；可逆包不得出现 |

除 `name` 和两种互斥的子配置对象外，以上全部必填。默认界面使用 `sid=0`，不添加 `speakers` / `spk_mix`。这不删除 embedding 的其他行。

### 3.3 `rvc_roundtrip`（重建契约）

| 字段 | 类型 | 取值和含义 |
|---|---|---|
| `profile` | string | 有 NPY：`rvc-<version>-<rate_tag>-f0-fp32-rebuild-v1`；无 NPY：`rvc-<version>-<rate_tag>-f0-fp32-rebuild-no-index-v1`。`<version>` 取 `v1`/`v2`，`<rate_tag>` 取 `32k`/`40k`/`48k`，必须匹配推理配置 |
| `f0` | integer | 固定 `1`（不是 JSON 布尔值） |
| `precision` | string | 固定 `fp32`；所指是主图有效权重，不指原 PTH 的存储精度 |
| `config` | array | 第 4 节定义的完整 18 项，用于写回 RVC PTH |
| `template` | object | 恰好四键：`id`（`utai-stock-rvc-<version>-<sample_rate>-f0`，其中 `<sample_rate>` 是 `32000`/`40000`/`48000`）、`map_version: 1`、`graph_sha256`、`recipe_sha256`。指向程序自带的可信去权重图与映射表，不是包中可指定的 URL 或脚本 |
| `onnx_sha256` | string | ZIP 中 ONNX 成员解压后的原始文件字节的 SHA-256，不对 ONNX 重新序列化 |
| `retrieval` | object 或 null | 无 NPY 时为 `null`；其余恰好 `rows`（正整数）、`dim`（等于 `features_dim`）、`dtype: "float32-le"`、`order: "C"`、`ids: "zero-based-row"`、`metric: "l2"`、`export_index: "flat-l2"`、`npy_sha256` 八键；`npy_sha256` 覆盖整个解包后的 NPY 文件字节（含头） |

以上全部必填。各 SHA-256 是 64 位小写十六进制字符，表示原始文件的 32 字节摘要；ONNX 与 NPY 校验和识别串包或文件替换，**不证明包的发布者身份**。模板用 `(id, map_version, graph_sha256, recipe_sha256)` 在安装的可信注册表中查找；不登记的指纹不参与逆向。以下是同一工具链生成并验证的指纹；不同工具链若改变序列化，必须作为另一个经验证的注册表条目处理。

| 版本 / 采样率 | `graph_sha256` | `recipe_sha256` |
|---|---|---|
| v1 / 32 kHz | `081dd99004b5f81b2be92e473286c533ef1dd352d7bb3adaa9c741a2a0afb698` | `8929baff5b65b26dbc7a30837589612b91ee7a8105a017df7b0581252538df84` |
| v1 / 40 kHz | `076eb58e6d72309eb67436fc93f42b5fcc06aea9478d40d168d979a3b1b7801a` | `79dfcf515ece044a88dc3937b8fdd2e0acaed3b35b02bfb053b26d33420f5c96` |
| v1 / 48 kHz | `aa62d4d0a7463e11658e50fa71d2e4c399fcff69bb6b9e2f579deabee6b3f442` | `5d477fb0284aa7bc7508890e853dc2c897474002ab164f1cccc70330a4dc76a3` |
| v2 / 32 kHz | `1e5b1b38c099908dc96e7e13751a3a0a732232de72e1cede552feab529905dd0` | `4a718c5fdee13baa338625200b391fe5443333da257dd6d1565fcc9d784ba127` |
| v2 / 40 kHz | `2826e664f88cc9358025965e6a38cafd6542eaeeff1f8f5fc2af0d11fc19011c` | `0cb17468772e68a86b1a6320baa5067f8468af928cec1618893dfa7a1ee5252f` |
| v2 / 48 kHz | `cb77b3ab4f3bd4a9bdd33747b237deae8b7ae9174880c1cb3271fb2830206050` | `255b96e307fd9eb639e5b0432d68dd6ab4b9cb0d346d1be09797115d2fb838c6` |

### 3.4 `rvc_training_origin`（手机训练推理包）

恰好四键，全部必填：`kind: "android-ort"`、`version: 1`、`profile: "rvc-v2-40k-f0-fp32-android-ort-inference-v1"`、`onnx_sha256`（与 §3.3 相同定义）。基础字段用 v2 / 40000 / 768；这里 `n_speakers: 1` 指手机训练交付时开放的一个 `sid`，不宣称底模 embedding 物理上只有一行。必须无 NPY，且不得加 `rvc_roundtrip`。来源标签不是签名，也不是可信可逆图的证明；旧训练图不会自动补标。包中只带推理图，恢复训练仍需要独立的 ORT 检查点。

Android 的「社区 PTH」资格由 ONNX 本体决定，而不是上述来源标签。对已登记的训练图，App 核对推理节点（含属性）、opset、输入/输出定义和非训练常量的结构指纹，再按内置 v2/40 kHz 映射校验全部 457 个 `model.*` 张量的名称、形状与内嵌 FP32 存储。实际 embedding 行数写入 PTH `config[15]`。导出不重新计算 `weight_g` / `weight_v`，不转换精度；拒绝非有限值或无效的归一化权重。旧声库即使没有来源标签，只要图结构匹配也可导出 PTH，不需重训；不为其补写标签或改写 ONNX。此能力不新增 ZIP 成员：训练 PTH 单独导出，无 NPY 或 `.index`，也不包含优化器、判别器、`enc_q` 或训练步数。

## 4. RVC `config` 与推理图契约

| 从 0 开始的位置 | RVC 参数 | 本子配置固定值或规则 |
|---:|---|---|
| 0 | `spec_channels` | 32/40/48 kHz 分别为 `513` / `1025` / `1025` |
| 1 | `segment_size`（帧） | 见采样率专表 |
| 2 | `inter_channels` | `192` |
| 3 | `hidden_channels` | `192` |
| 4 | `filter_channels` | `768` |
| 5 | `n_heads` | `2` |
| 6 | `n_layers` | `6` |
| 7 | `kernel_size` | `3` |
| 8 | `p_dropout` | 数值 `0` |
| 9 | `resblock` | 字符串 `"1"` |
| 10 | `resblock_kernel_sizes` | `[3,7,11]` |
| 11 | `resblock_dilation_sizes` | `[[1,3,5],[1,3,5],[1,3,5]]` |
| 12 | `upsample_rates` | 见采样率专表 |
| 13 | `upsample_initial_channel` | `512` |
| 14 | `upsample_kernel_sizes` | 见采样率专表 |
| 15 | `spk_embed_dim` | 有效 ID 表行数，与 `n_speakers` 一致；不要复制原 PTH 中可能不一致的声明 |
| 16 | `gin_channels` | `256` |
| 17 | `sr` | 整数 `32000` / `40000` / `48000`；社区 PTH 顶层另写 `sr: "32k"` / `"40k"` / `"48k"` |

| 版本 / 采样率 | `config[1]` | `config[12]` | `config[14]` | ONNX 权重槽 / PTH 张量 |
|---|---:|---|---|---:|
| v1 / 32 kHz | 40 | `[10,4,2,2,2]` | `[16,16,4,4,4]` | 393 / 516 |
| v1 / 40 kHz | 32 | `[10,10,2,2]` | `[16,16,4,4]` | 353 / 457 |
| v1 / 48 kHz | 24 | `[10,6,2,2,2]` | `[16,16,4,4,4]` | 393 / 516 |
| v2 / 32 kHz | 40 | `[10,8,2,2]` | `[20,16,4,4]` | 353 / 457 |
| v2 / 40 kHz | 32 | `[10,10,2,2]` | `[16,16,4,4]` | 353 / 457 |
| v2 / 48 kHz | 36 | `[12,10,2,2]` | `[24,20,4,4]` | 353 / 457 |

除了第 8 项允许 JSON 数值（如 `0.0`），数字和数组中的数字都必须是整数。ONNX 的默认域 opset 17、主输出 `audio` 为 `float32[1,1,(sample_rate/100)*T]`（图上是动态轴）。`sample_rate`、`config[17]`、模板、上采样倍率乘积和 PTH 采样率标签必须一致。在这里逆向是恢复原采样率的模型，不是对模型或音频重采样。输入为 `phone: f32[1,T,features_dim]`、`phone_lengths: i64[1]`、`pitch: i64[1,T]`、`pitchf: f32[1,T]`、`sid: i64[1]`、`rnd: f32[1,192,T]`。256/768 维指的是 `phone` 特征，不是 `config[4]` 的滤波通道数。不能只按文件名、Shape 或输入名猜架构。须以可信映射定位每个 tensor，检查类型、形状、重复键、有限值和归一化维度；去权重后比较完整图与可信模板。非权重常量允许 int64 等原始类型，FP32 要求不意味着把整个图都转成 Float32。

对 NPY，接受合法 NumPy `.npy` v1.0/v2.0 头，头部 `descr: '<f4'`、`fortran_order: False`、`shape: (rows, features_dim)`。只允许紧接头部的对应长度数据；不接受对象数组、空矩阵、尾随数据、NaN/Inf、转置或自动截行。第 `i` 行对应 FAISS ID `i`，v1 与 v2 的检索向量不能互换。

## 5. 回转算法与承诺

1. 先校验包、JSON、文件摘要、推理配置与可信模板。权重槽与 PTH 张量数量见 §4；映射是随程序发布的开发产物，不接受包内提供代码或映射覆盖。
2. 普通权重按映射复制 Float32；若映射标记转置，则执行逆转置。对合并后的 `W`，每个归一化组取 `v=W`、`g=||W||₂`（用 Float64 求范数，再存为 Float32）。若某组为零，设 `g=0`，`v` 取同形状单位基向量，避免除零。第一版拒绝过小或过大的非零范数（`<1e-12` 或 `>1e12`）；不靠静默截断使模型“通过”。输出的 `g/v` 是**有效卷积的一个等价表示**，不是原参数。
3. 输出社区 RVC 推理 PTH，张量保持 FP32。顶层为 `weight`（完整推理生成器张量表）、`config`、`version`（原 `v1` 或 `v2`）、`f0: 1`、`sr`（按 §4），可加自描述 `info`。不要填假训练步数，不添加优化器、判别器或推理不含的 `enc_q`。参考脚本按 PyTorch ZIP 写入 CPU tensor，不需要 PyTorch 来写；加载时用现有生态的标准加载器验证。
4. 从 NPY 逐行加到 FAISS `IndexFlatL2(features_dim)` 并核对 `reconstruct_n`；目标是每行比特一致，行 ID 不变。输出 `.index` 是新索引，不保证与原 IVF 文件的分桶、近似搜索结果、耗时或字节一致。要求 IVF 的第三方工具是后续单独的兼容性配置；不要把 FlatL2 文件标成 IVF。更大的矩阵使用 FlatL2 时须单独评估查询成本。

### 验收规则

- **指标分开**：不宣称 PTH 恢复原字节；NPY→FlatL2 保证验证过的向量位一致，不承诺原索引结构；重建的 PTH 只能标「重建推理版」。
- **模型回转**：新 PTH 用至少一个 PyTorch 社区式加载器加载，生成器推理权重覆盖率 100%；再经可信配方绑回 ONNX 并核对主图。分别用 `T=12/40/73/137`、已知输入、有效 `sid` 测试，覆盖有声/无声片段。控制外部 `rnd` 和图内随机节点，检查输出尺寸及 NaN/Inf；首版参考 CPU 回归门槛为峰值绝对误差 `≤1e-5` 且非静音 SNR `≥90 dB`。这不是对每个第三方播放器、不同精度和设备的输出承诺。
- **索引回转**：FAISS 加载后确认维数、距离类型、行数、行 ID 和每个向量的 Float32 比特；至少一项查询回归（距离并列时允许并列项次序不同）。
- **拒绝项**：缺失该子配置指定的文件或字段、维数不符、未知模板、内容不符、FP16/INT8、未支持布局或非有限权重须给出原因。Android 原生可逆包检查的是本机绑定器的规范 ONNX 编码（去权重图为原始前缀，后续权重记录与可信映射顺序吻合）；任意工具重新序列化后的等价 ONNX 不自动认作规范包。
- **App 导出**：「社区 PTH + 可选 NPY」按用户要求原样复制 NPY，不输出 `.index`。需要 FAISS 文件的下游可对同一 NPY 使用离线转换工具。社区 PTH 不携带 UTAI 的运行数据；不是续训权重。

当前仓库中的 [离线参考转换器](../scripts/android/probe_rvc_reverse.py) 接受明确选定的可信图/配方和本地 ONNX，不是本规范完整的 ZIP 校验器，也没有接到手机或电脑版菜单。可使用模板生成器产出的受信任文件（在宿主端生成模板需要 PyTorch，执行反向写入不需要）：

```sh
python scripts/android/probe_rvc_reverse.py \
  voice.onnx kit/v2-40000.graph kit/v2-40000.json exported.pth \
  --npy voice.npy --out-index exported.index
```

依赖 Python、NumPy、ONNX；只有导出 INDEX 时需要 `faiss`。从 `v1-32000` 等六种可信图和配方中选择对应项。不带 `--npy` 和 `--out-index` 可单测模型部分，不代表该输入通过整个包配置的验证。

### 手机训练图的兼容性

训练 PTH 的兼容保证是保留已验证训练图的原始生成器参数，供标准 RVC 推理加载；它不保证第三方引擎逐采样复现原来的 ORT 波形。旧训练图的 NSF 相位计算和社区实现可能不同。用新训练资源生成的图需要独立登记结构指纹；登记前仍可用 UTAI ZIP 保存和迁移。检索向量须从预处理特征另建，不能从 ONNX 推断。

推理分支生成与数值对照方法见 [Android RVC 开发工具](../scripts/android/rvc-training/README.md)。
