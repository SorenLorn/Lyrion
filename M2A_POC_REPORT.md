# M2A_POC_REPORT.md — Lyrion M2-A Windows 音频输出 POC 报告

- 日期：2026-12-20（Asia/Shanghai）
- 范围：**M1 收尾（O-32 / NFC）** + **M2-A（CPAL + Windows WASAPI shared 输出 POC）**
- 状态：**M2-A 输出 POC 技术验证通过；未开始 M2-B**（未实现解码/Symphonia/Opus/ring/Seek/Epoch/队列/播放器 UI）。
- 口径：本文中的所有 POC 观察值均为单机单次/少量样本测量，**不是** V0.1 验收实测；`PERFORMANCE_TARGETS.md` 的性能目标仍全部为 `TARGET / NOT VERIFIED`，除非后续按 Release 打包与正式协议测量并归档后另行标记为 VERIFIED。

---

## 1. M1 收尾结果（O-32、NFC）

详见 `M1_REPORT.md` §9 与 `Folia-Research/architecture/M1_CHANGELOG.md` 的收尾记录。摘要：

- **O-32（BlueOak-1.0.0）**：负责人已批准为 **dev-only 独立例外**，仅限 `jsdom@31.3.0 -> lru-cache@11.6.3` 测试依赖链。`scripts/check-licenses.mjs` 已改为作用域感知：要求 `package-lock` 条目 `dev=true` 且包名仅 `lru-cache`；生产依赖或其他包使用 BlueOak 直接失败；输出单独列出为例外。已用临时锁文件模拟验证：`lru-cache dev=false` → exit 1；`other dev=true` → exit 1；`lru-cache dev=true` → exit 0。当前 `npm run license:check` PASS（159 packages，5 runtime/other，154 dev-only）。
- **NFC（`unicode-normalization 0.1.26`）**：审计通过后引入。许可证 `(MIT OR Apache-2.0) AND Unicode-3.0`（Unicode-3.0 走既有单独例外，`deny.toml` 新增 `unicode-normalization` crate 例外）；MSRV 1.36；features `default=[std]`/`std=[]`，项目显式 `default-features=false, features=["std"]`；传递依赖 `tinyvec 1.13.3`（`Zlib OR Apache-2.0 OR MIT`，`alloc` feature；1.13.3 不再引入 `tinyvec_macros`）。`normalize_nfc`/`normalize_lower`/`sort_title`/`search_text`/`path_key` 先做 NFC 再做各自原有大小写/分隔符/空白处理；**未**将 NFC 等同于大小写归一化或文件身份。测试覆盖组合/预组合字符、中文、英文、德/法/西变音、文件名/路径、艺术家与专辑名（共 12 个 `lyrion-core` 测试通过）。

---

## 2. 环境与设备信息

| 项 | 实测值 |
| --- | --- |
| OS | Microsoft Windows 11 专业版，版本 10.0.26300（Build 26300），64 位 |
| CPU | AMD Ryzen 5 4600H with Radeon Graphics，6 核 / 12 逻辑处理器 |
| RAM | 15.92 GB |
| 项目 Rust 工具链 | `rustc 1.94.0 (4a4ef493e 2026-03-02)` / `cargo 1.94.0`（`rust-toolchain.toml` 覆盖为 1.94.0-x86_64-pc-windows-msvc） |
| 编译器/链接器 | MSVC Build Tools 2022 + Windows SDK（M0 已验证；本次 `cargo test/build` 使用 MSVC target） |
| POC 二进制 | `target/release/m2a-poc.exe`（Release 构建） |
| 测试日期 | 2026-12-20 23:30–23:40（Asia/Shanghai） |

### 枚举到的 WASAPI 输出设备（`m2a-poc --list`）

| # | 默认 | 名称 | CPAL Device ID | 默认配置 |
| --- | --- | --- | --- | --- |
| 0 | 是 | `耳机 (EDIFIER MT6 Pro)`（蓝牙） | `wasapi:{0.0.0.00000000}.{2e437182-8987-4b46-9db4-aedb8794e007}` | 44100 Hz, 2 ch, f32 |
| 1 | 否 | `扬声器 (Realtek(R) Audio)` | `wasapi:{0.0.0.00000000}.{34cd7443-b295-483d-8faf-5c117fafbf2b}` | 48000 Hz, 2 ch, f32 |
| 2 | 否 | `H24F8 (NVIDIA High Definition Audio)` | `wasapi:{0.0.0.00000000}.{fee760e3-7551-4e51-bb7b-1c0750b8e90f}` | 48000 Hz, 2 ch, f32 |

- 本机 3 个端点报告的 `supported_output_configs` 均为 **2 声道**，采样率覆盖 8000/11025/12000/16000/22050/24000/32000/44100/48000/64000/88200/96000/176400/192000/352800/384000 Hz，格式列表为 u8/i16/i24/i32/i64/f32/f64。**注意：报告包含 i64/f64，但实际打开失败（见 §5.2）。**

---

## 3. CPAL 版本、feature 与依赖变化

| 项 | 值 |
| --- | --- |
| CPAL 版本 | **0.18.2**（`Cargo.lock` 已锁定，M0 起既有依赖） |
| 许可证 / MSRV | Apache-2.0；`rust-version = 1.85`（项目固定 1.94.0 兼容） |
| features | `cpal = { version = "0.18.2" }`（默认 features 为空）；未启用 `asio`/`jack`/`pulseaudio`/`pipewire`/`realtime`/`wasm-bindgen`/`custom`；Windows 使用内置 WASAPI 后端与 `windows`/`windows-core`/`dasp_sample` 传递依赖（已通过许可证/审计门禁） |
| 新增 crate 依赖 | **无**（`lyrion-audio` 已存在 `cpal`，POC 未引入任何新 crate；`unicode-normalization 0.1.26` + `tinyvec 1.13.3` 仅为 M1 收尾 NFC 引入，已审计） |
| 范围边界 | 未接入 Symphonia、Opus、rubato、ringbuf、reqwest 运行时网络、Navidrome、Tauri 命令/前端；`symphonia-opus` 未加入 |

---

## 4. 实施方案（对应代码实现）

> 以下为实施前确定的方案；实现位于 `crates/lyrion-audio/src/output.rs`、`src/bin/m2a-poc.rs`、`tests/callback_realtime.rs`。

### 4.1 需要修改的文件
- `crates/lyrion-audio/src/output.rs`（新增）：设备/配置枚举、配置解析、CPAL 流构建、tone 渲染器、计数器、错误模型。
- `crates/lyrion-audio/src/lib.rs`：导出 POC 输出模块与类型（替换 M0 空注释）。
- `crates/lyrion-audio/src/bin/m2a-poc.rs`（新增）：CLI 验证工具（`--list`/`--play`/`--matrix`/`--cycles`/`--error-tests`）。
- `crates/lyrion-audio/tests/callback_realtime.rs`（新增）：计数分配器集成测试（回调路径零堆分配/零 panic/任意长度）。
- 其它：`M1_REPORT.md`、`M2A_POC_REPORT.md`、架构文档/变更记录（见 §12 与 `M2A_CHANGELOG.md`）。

### 4.2 依赖变化
- 新增外部 crate：**无**（仅使用已有 `cpal 0.18.2`、`lyrion-core` 与标准库；无 `clap`/`anyhow` 等 POC 辅助依赖，CLI 手写解析）。
- M1 收尾新增 `unicode-normalization 0.1.26`（+ `tinyvec 1.13.3`）已在 §1 审计，仅进入 `lyrion-core`。

### 4.3 线程模型
- **主/控制线程**：枚举设备、选择配置、`build_output_stream`、`stream.play()/pause()`、等待与统计、`drop(Stream)` 释放设备；所有阻塞/设备操作均不在回调线程。
- **CPAL/WASAPI 输出回调线程**（系统实时线程）：只持有 `ToneRenderer` 局部可变状态 + `Arc<PocCounters>` 原子量；执行 `sine` 计算、样本转换、写入 CPAL 提供的 `&mut [T]`、更新原子计数（`callbacks`、`frames_submitted`、`max_callback_frames`）。无锁、无堆分配/释放、无 I/O、无网络、无解码、无日志、无 panic（不使用 `catch_unwind` 作为实时方案，回调本身不包含可 panic 的索引/`unwrap`）。
- **CPAL 错误回调线程**：只做 `AtomicU64` 计数 + `AtomicU8` 最近错误种类（无格式化/日志/分配）。
- POC 不创建额外解码/重采样/网络线程；正式引擎的 ring/decoder/seek 线程模型属 M2-B。

### 4.4 设备生命周期
1. `list_output_devices()` / `find_output_device(selector)`：枚举 `cpal::default_host().output_devices()`，读取 `device.id()`、`device.description().name()`、`default_output_config()`、`supported_output_configs()`。
2. `select_cpal_config`：无显式请求 → 设备默认配置；有 `--rate/--channels/--format` → 以默认值补全后查找匹配的 `SupportedStreamConfigRange`（通过 `try_with_sample_rate`），不匹配返回 `UnsupportedConfig`；不支持的 DSD 格式返回 `UnsupportedSampleFormat`。
3. `open_tone_stream`：构建 `StreamConfig`（`BufferSize::Default`，不强制固定缓冲）；按格式泛型 `build_output_stream::<T>`；`stream.play()`；记录各阶段耗时；返回 `PocOutput`。
4. 停止/释放：`PocOutput::stop(self)` / `Drop` 释放 `Stream`，从而释放 WASAPI 设备；CLI 每次 play/cycle 都 drop 并验证可再次打开（连续 10 次）。
5. 错误：无效选择器 → `DeviceNotFound`；无默认设备 → `NoOutputDevice`；构建失败 → `OpenFailed`；play/pause 失败 → `PlayFailed`/`PauseFailed`；设备错误回调 → `StreamError` 原子状态。POC API 错误码暂映射：设备/配置/打开失败 → `AUDIO_DEVICE_UNAVAILABLE`；play/pause/stream 错误 → `AUDIO_STREAM_ERROR`；参数非法 → `VALIDATION`（正式映射在 M2-B 评审）。

### 4.5 回调工作量与上限
- 不假定回调长度上限：`ToneRenderer::render` 按 `out.chunks_mut(channels)` 处理任意长度（空/非整倍数/超大缓冲区均可），仅做 O(n) 样本运算 + 每帧一次 `sin` + 每缓冲区固定次数原子更新。
- 已实测 192 kHz 时 `max_callback_frames=4490`（>4096），因此正式引擎不能把 4096 当成设备上限；POC 不设静态 `MAX_CALLBACK_FRAMES`，M2-B 再按设计文档重新定义分块/上限语义。
- `channels == 0` 等异常由内部错误计数保护，不 panic；CPAL 回调 `&mut [T]` 切片本身不分配。

### 4.6 测试方案
- 自动化：配置解析（默认/指定/不支持/无设备/非法参数）、格式枚举与 DSD 拒绝、错误状态机（无设备/打开失败/stream error/pause/play 映射）、超大/奇数/空缓冲区与 0 声道不 panic、**计数全局分配器验证回调路径零分配**。
- 真实设备（本机 Windows 11）：`--list`、默认设备 `--play`、多配置 `--play`、`--matrix`、`--cycles`、`--error-tests`、非默认设备、外部进程 CPU/内存采样。
- 无法自动化的项（真实拔插/设备丢失、物理可听确认、小时级稳定性）明确列在 §8/§9。

### 4.7 预计风险
- CPAL `supported_output_configs` 与 WASAPI shared 实际可打开格式不一致（**已实际发生：i64/f64 报告支持但打开失败**）。
- 非 2ch 设备：本机只报告 2ch，无法在真实设备验证多声道/单声道配置（仅自动化渲染覆盖 1/2/6 ch）。
- 默认设备为蓝牙耳机（44.1 kHz），初始化与稳定性受蓝牙状态影响；不同端点行为不同。
- 设备拔插/音频服务重启无法由普通 CLI 稳定注入；只做错误状态/映射与无效配置测试。
- 没有解码/ring/seek，因此本 POC 不能证明正式引擎的实时连续性、时钟或资源上限。

---

## 5. 实际测试步骤与结果

### 5.1 自动化测试（无需真实音频设备）

命令：
```powershell
cargo test -p lyrion-audio
cargo test --workspace
```
结果：
- `lyrion-audio`：**8 tests PASS**（`output::tests` 7 + `tests/callback_realtime.rs` 1）。
- 全 Workspace：**53 tests PASS**（host 1 + scan_to_db 2 + audio 7 + callback_realtime 1 + core 12 + db 17 + providers 13；其余 0）。

覆盖点：
| 测试 | 验证 |
| --- | --- |
| `resolve_default_and_requested_configs` | 默认配置、96 kHz 请求、i16/1ch/44.1 kHz 请求解析 |
| `no_device_and_unsupported_configs_return_structured_errors` | 无默认设备 → `NoOutputDevice`；12345 Hz、u8 不支持 → `UnsupportedConfig`；API 映射 |
| `invalid_arguments_are_rejected` | 0 采样率/0 声道、tone 频率/幅度非法、Nyquist 超限 → `InvalidArgument`/`Validation` |
| `sample_format_roundtrip_and_unsupported_dsd` | 12 种样本格式 CPAL/字符串往返；DSD 返回 `None`（显式不支持） |
| `stream_error_state_tracking_reports_faults` | 模拟 stream error 后计数/最近错误/故障判定及 `AUDIO_STREAM_ERROR` 映射 |
| `renderer_handles_arbitrary_lengths_and_bad_channels_without_panicking` | 奇数长度（10,001 samples）、空缓冲、1,200,000 samples（600,000 帧）超大数据、0 声道不 panic；计数正确 |
| `pause_and_stop_errors_map_to_stream_error` | pause/device/validation 错误映射 |
| `callback_render_makes_no_allocations_and_handles_arbitrary_sizes` | 计数全局分配器确认 1/2/6 ch × 0/7/1024/4096/48000/480000 samples × f32/f64/i16/u16/i32 回调路径 **0 分配**、无 panic |

> 说明：无真实硬件时的“无可用设备/设备打开失败/设备异常回调”通过纯配置解析与原子错误状态/映射测试覆盖；真实设备上的无效设备/不支持配置/打开失败在 §5.3 验证。

### 5.2 真实设备测试

#### (a) 默认设备输出
```powershell
target/release/m2a-poc.exe --play --duration-ms 1500
```
结果（exit 0）：
- 设备：`耳机 (EDIFIER MT6 Pro)`（默认，蓝牙），配置 `44100 Hz, 2 ch, f32`。
- `callbacks=150`、`frames_submitted=66679`、`max_callback_frames=970`、`stream_errors=0`、`internal_errors=0`。
- 初始化：`device_select=15.678 ms`、`config=16.031 ms`、`build=19.327 ms`、`play=0.002 ms`、`total=51.042 ms`；墙钟 1551.3 ms。
- `STREAM_DROPPED released=true`，`PLAY_STATUS ok`。

8 秒 48 kHz f32（默认设备）用于资源采样：
- `callbacks=800`、`frames_submitted=384644`、`max_callback_frames=1124`、`stream_errors=0`、`internal_errors=0`；`init_timings total=32.913 ms`（device_select 10.256 / config 12.426 / build 10.228 / play 0.002）；`PLAY_WALL_MS 8038.2`；exit 0。

#### (b) 明确配置的采样率/样本格式（默认设备，各 200 ms）
| 采样率 | 声道 | 格式 | 结果 | 回调 | 提交帧 | 最大回调帧 | 初始化总耗时 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 44100 | 2 | f32 | ok | 20 | 9349 | 970 | — |
| 44100 | 2 | i16 | ok | 20 | 9349 | 970 | — |
| 48000 | 2 | f32 | ok | 20 | 10244 | 1124 | — |
| 48000 | 2 | i16 | ok | 20 | 10244 | 1124 | — |
| 48000 | 2 | u8 | ok | 20 | 10244 | 1124 | — |
| 48000 | 2 | i24 | ok | 20 | 10244 | 1124 | — |
| 48000 | 2 | i32 | ok | 20 | 10244 | 1124 | — |
| 48000 | 2 | i64 | **OpenFailed**（`AUDIO_DEVICE_UNAVAILABLE`，参数错误 -2147024809） | — | — | — | — |
| 48000 | 2 | f64 | **OpenFailed**（`AUDIO_DEVICE_UNAVAILABLE`） | — | — | — | — |
| 96000 | 2 | f32 | ok | 20 | 20486 | 2246 | — |
| 192000 | 2 | f32 | ok | 20 | 40970 | 4490 | — |

- 44.1/48/96/192 kHz f32 与 48 kHz i16/u8/i24/i32 均正常输出且 `stream_errors=0`。
- **CPAL `supported_output_configs` 报告 f64（以及 i64）可支持，但 `build_output_stream` 在 WASAPI shared 打开时失败**（`Failed to initialize audio client: OS Error -2004287480` 或 `参数错误 -2147024809`）。这是本次 POC 的关键发现（§7/§10）。

#### (c) `--matrix` 前 12 个报告配置（每种 150 ms）
`m2a-poc.exe --matrix --duration-ms 150 --max-configs 12`：
- 结果：**10 ok / 2 failed**（exit 1，因为 `MATRIX_RESULT ok=10 failed=2 total=12`）。
- 成功：44100 f32、8000 u8/i16/i24/i32/f32、11025 u8/i16/i24/i32。
- 失败：8000 i64、8000 f64 均为 `OpenFailed`（WASAPI 初始化参数/格式错误）。
- 说明：矩阵按报告顺序优先标准 48k/44.1k 的 7 种格式，但本机 range 为单采样率且 8000 在前，因此前 12 个包含低采样率；明确 48k 矩阵见上表。

#### (d) 声道不支持
`--play --channels 1/6/8 --duration-ms 150`：均返回 `UnsupportedConfig` / `AUDIO_DEVICE_UNAVAILABLE`（本机端点仅支持 2 声道），exit 1；未错误地打开或静默回退。多声道渲染由自动化测试覆盖（1/2/6 ch），**真实多声道设备未验证**。

#### (e) 错误路径
`m2a-poc.exe --error-tests`（exit 0）：
- 不存在的设备名 → `DeviceNotFound`（`AUDIO_DEVICE_UNAVAILABLE`）。
- 不支持采样率 12345 Hz → `UnsupportedConfig`（`AUDIO_DEVICE_UNAVAILABLE`）。
- 真实设备打开失败（f64/i64）已在 (b)/(c) 验证为 `OpenFailed`。
- “无可用输出设备”在当前有 3 个设备的机器上无法真实触发；由自动化 `resolve_config(None, …)` 测试覆盖；设备拔插/消失的真实 WASAPI 错误回调未注入（§9 未验证）。

#### (f) 连续启动/停止与释放
- `--cycles 5 --duration-ms 150`：5/5 ok（每次 15 callbacks、7144 frames、max 970、stream_errors=0；初始化约 17.6–52.9 ms；总墙钟 911 ms），exit 0。
- `--cycles 10 --duration-ms 80`：10/10 ok（每次 8 callbacks、4057 frames、max 970、stream_errors=0；初始化约 15.5–16.7 ms；总墙钟 1045.7 ms），exit 0。
- 每次均 `drop(Stream)` 后重新打开同一设备，证明正常停止/释放可重复；POC 进程退出后无残留进程（非服务）。

#### (g) 非默认设备
| 设备 | 配置 | 结果 | 回调 / 帧 | 最大回调帧 |
| --- | --- | --- | --- | --- |
| Realtek 扬声器 | 48000 Hz 2ch f32 | ok | 21 / 10656 | 1056 |
| H24F8 (NVIDIA) | 48000 Hz 2ch f32 | ok | 20 / 10176 | 1056 |

### 5.3 音频输出是否成功
- **技术层面：成功（VERIFIED for POC）** — WASAPI shared 流在默认蓝牙耳机、Realtek 扬声器、NVIDIA HDMI 设备上均成功打开并 `play()`；回调持续运行（44.1/48/96/192 kHz f32 及 48 kHz i16/u8/i24/i32），提交帧数与时长/采样率一致，`stream_errors=0`、`internal_errors=0`。

> 实现明确：本报告只验证了可听输出链路的软件侧（流打开、回调、帧提交、无错误）；**未做人耳试听或回环录音的客观“可听”确认**。请负责人/审查者在设备上运行 `m2a-poc.exe --play` 人工确认可听到 440 Hz 测试音（已按默认幅度 0.15 输出）。

### 5.4 测试命令汇总
```powershell
cargo test -p lyrion-audio
cargo test --workspace
cargo build -p lyrion-audio --release --bin m2a-poc
target/release/m2a-poc.exe --list
target/release/m2a-poc.exe --play --duration-ms 1500
target/release/m2a-poc.exe --play --duration-ms 200 --rate 48000 --channels 2 --format f32
target/release/m2a-poc.exe --play --duration-ms 200 --rate 48000 --channels 2 --format i16
target/release/m2a-poc.exe --play --duration-ms 200 --rate 48000 --channels 2 --format u8
target/release/m2a-poc.exe --play --duration-ms 200 --rate 48000 --channels 2 --format i24
target/release/m2a-poc.exe --play --duration-ms 200 --rate 48000 --channels 2 --format i32
target/release/m2a-poc.exe --play --duration-ms 200 --rate 96000 --channels 2 --format f32
target/release/m2a-poc.exe --play --duration-ms 200 --rate 192000 --channels 2 --format f32
target/release/m2a-poc.exe --matrix --duration-ms 150 --max-configs 12
target/release/m2a-poc.exe --cycles 10 --duration-ms 80
target/release/m2a-poc.exe --error-tests
target/release/m2a-poc.exe --play --device Realtek --duration-ms 200
target/release/m2a-poc.exe --play --device H24F8 --duration-ms 200
target/release/m2a-poc.exe --play --channels 1 --duration-ms 150
```

---

## 6. CPU 与内存实测（POC 进程，非 V0.1 指标）

- 方法：Release `m2a-poc.exe --play --idle-ms 1500 --duration-ms 8000 --rate 48000 --format f32`，外部 PowerShell `Get-Process` 在 700 ms（idle）与之后每秒采样 Working Set / Private Bytes / `CPU`（累计处理器秒）/线程/句柄；12 逻辑 CPU。单次运行，未做多轮统计，不含 WebView2/前端/解码。
- 播放成功：800 callbacks / 384,644 frames / 8.038 s，`stream_errors=0`。

| 采样时刻（相对启动） | 阶段 | Working Set | Private Bytes | 累计 CPU (s) | 线程 | Handle |
| --- | --- | --- | --- | --- | --- | --- |
| 700 ms | idle（未开流） | 6.04 MB | 1.06 MB | 0.016 | 4 | 93 |
| 1700 ms | playing | 11.77 MB | 2.10 MB | 0.016 | 12 | 206 |
| 2700 ms | playing | 11.77 MB | 2.10 MB | 0.016 | 12 | 206 |
| 3700 ms | playing | 11.77 MB | 2.10 MB | 0.016 | 12 | 206 |
| 4700 ms | playing | 11.77 MB | 2.10 MB | 0.016 | 12 | 206 |
| 5700 ms | playing | 11.77 MB | 2.10 MB | 0.031 | 12 | 206 |
| 6700 ms | playing | 11.77 MB | 2.10 MB | 0.047 | 12 | 206 |

- 开流后相对 idle：WS **+5.73 MB**、Private **+1.04 MB**、线程 **+8**（4→12）、Handle **+113**（93→206）。
- CPU：约 0.016→0.047 s / 5 s = **0.031 s / 5 s ≈ 0.62% 单核**（整机约 0.05%，12 逻辑核）；采样粒度 1 s、进程寿命 8 s，属粗略 POC 观察。
- 设备初始化：默认设备 44.1 kHz f32 首测 51.04 ms；48 kHz f32 首测 32.91 ms；循环内 15.5–26 ms（暖机后）；主要花在 device id/description、default/supported config 查询与 `build_output_stream`（WASAPI 初始化），`play()` 约 0.002 ms。
- 所有数字仅为 POC 观察，不替代 `PERFORMANCE_TARGETS.md` 的 Release 打包/进程树采样目标；引擎 <30 MB 增量等目标仍 `TARGET / NOT VERIFIED`。

---

## 7. 已知问题

1. **CPAL 0.18.2 WASAPI `supported_output_configs` 包含实际打不开的格式**：f64（48 kHz）以及 i64（8000/48000 Hz）尝试打开时返回 WASAPI `AUDIOCLIENT` 失败；`i64`/`f64` 在报告列表里但 shared 模式不可用。正式引擎不得直接枚举列表后随意尝试；应优先默认配置/f32，遇到打开失败回退（见 §10）。
2. **默认设备是蓝牙耳机**（44.1 kHz），初始化比 48 kHz 略长（51 ms vs 33 ms 首测）；蓝牙链路状态、延迟与稳定性未做长时间测试；建议 POC/后续在 Realtek/有线或虚拟设备重复。
3. **真实设备仅 2 声道**：`1/6/8 ch` 请求在此端点返回 `UnsupportedConfig`；真实多声道/单声道设备未验证（渲染器已自动化覆盖 1/2/6 ch）。
4. **真实设备拔插/错误回调未注入**：`stream error` 状态逻辑仅单元测试模拟；未通过硬件拔插或停止音频服务触发真实 CPAL 错误回调。
5. **未做人耳/回环录音的客观可听确认**：技术链路成功；需要人工试听确认测试音。
6. **无暂停/恢复真实设备测试**：POC 提供 `PocOutput::pause()`，但 CLI 未做 pause/resume 场景（属 M2-B 生命周期测试范围）；`\`--cycles\`` 仅测试停止/释放。
7. **Release 编译时间**：`lyrion-audio` 目前直接依赖 `symphonia`/`reqwest`（为未来阶段），即使 POC 不用也需在 release 编译（本次冷构建约 3 分钟，含 aws-lc-sys C 编译）；不影响正确性，但后续可考虑 feature/依赖收窄（需架构评审）。
8. **`m2a-poc` 是验证 CLI**，不属于正式产品接口，不应作为 Tauri/前端契约的一部分发布。

---

## 8. 自动化测试 vs 需要真实 Windows 音频设备的手工测试

| 类别 | 覆盖内容 |
| --- | --- |
| 自动化（无需音频设备） | 配置解析（默认/指定/不支持/无设备/非法参数）、样本格式枚举与 DSD 拒绝、错误码映射、stream error 原子状态、任意缓冲区长度/0 声道/超大缓冲区不 panic、计数全局分配器证明回调零堆分配 |
| 真实 Windows 音频设备（脚本化 CLI + 外部采样） | `--list` 设备/配置枚举；默认/Realtek/NVIDIA 设备打开；44.1/48/96/192 kHz f32 与 48 kHz i16/u8/i24/i32 输出；`--matrix`；10 次连续启停与释放；`--error-tests` 无效设备/不支持配置；`--cycles`；CPU/内存/线程/句柄采样 |
| 需要人工/特殊环境（未验证） | 人耳可听确认/回环录音；物理拔插/禁用设备/音频服务重启触发真实 `err_fn` 与恢复；多声道硬件输出；蓝牙长时间/断开场景；1 小时稳定性 |

---

## 9. 未验证事项与风险

- 未验证/未实现（M2-B 及后续）：`lyrion-audio` 正式引擎状态机、Symphonia 解码、rubato 重采样、SPSC ring（R1 双 ring/R2）、Seek/Epoch 同步、预缓冲/underrun 持久化、10 分钟时钟漂移、暂停/恢复连续性、设备丢失自动恢复 1 次、下混/削波、引擎 <30 MB 增量、WebView2 进程树性能、冷启动缓存清理、Release 打包启动。
- 未验证真实硬件：设备拔插/消失时的 CPAL 错误回调与恢复；蓝牙耳机断连/重连；多声道/单声道真实端点；长时间（小时级）播放与资源泄漏。
- 未做客观音频内容验证（录音回环比对频率/幅度）；仅验证流/回调/帧计数与格式转换逻辑与无分配测试。
- 上述所有性能数据均为单次 POC 观察；`PERFORMANCE_TARGETS.md` 全部 Lyrion 目标仍为 `TARGET / NOT VERIFIED`。`M2A_POC_REPORT.md` 中的 `VERIFIED (POC)` 仅适用于“该单机 POC 输出链路/配置/错误路径实测通过”，不等同于 V0.1 性能目标 VERIFIED。

---

## 10. 对正式 `lyrion-audio` 架构的建议

1. **配置策略**：默认优先使用 `default_output_config()`（本机为 44.1 kHz f32，即使设备支持 48 kHz）；如需 48 kHz 输出，沿重采样路径到实际流采样率。不要把 `supported_output_configs` 当作“必然能打开”；对非默认配置尝试 `build_output_stream` 失败时，回退默认配置并在诊断中记录一次（不静默无限重试）。
2. **格式支持范围**：首版正式引擎仅在 WASAPI shared 下选用 f32/i16/i32/u8/i24（实测可打开）；**默认不选 i64/f64**（报告支持但打开失败）；若必须支持 f64，需在打开失败时回退并在 M2-B 专门评审。
3. **回调设计**：保留 POC 的“回调只做样本生成/转换 + 原子计数”的无锁无分配形态；正式 ring 消费按 `out.len()` 任意长度分块处理，**不要假定 ≤4096 帧**（192 kHz 实测 4490 帧）；`MAX_CALLBACK_FRAMES` 需在 M2-B 明确为“分块处理策略”而非设备上限；不要用 `catch_unwind` 代替无 panic 设计（保持无索引 panic/无 unwrap）。
4. **错误模型整合**：正式 `AudioError` 建议按 POC 实测区分：设备枚举失败/打开失败/配置不支持 → `AUDIO_DEVICE_UNAVAILABLE`（retryable 视情况）；`stream.play`/`pause`/CPAL 错误回调 → `AUDIO_STREAM_ERROR`；stream error 回调仅写原子/有界无阻塞通知，由控制线程处理恢复/1 次重试。
5. **生命周期**：继续在控制线程执行枚举/构建/play/pause/drop；`Stream` 必须显式保持至停止/切歌；`Stop`/退出 drop 流；设备切换前先停流再 drop，再以新配置重建；M2-B 需验证真实设备拔插与 `err_fn` 到控制线程的恢复路径。
6. **初始化与资源**：POC 暖机后打开约 15–26 ms、首测 33–51 ms；保持启动时不枚举/不开流（`ARCHITECTURE.md` §4 禁止启动打开音频流），首次 Play 才初始化。正式引擎需实测自身 ring+decoder 内存增量目标（<30 MB 仍 TARGET）。
7. **测试基础设施**：保留计数分配器回调测试与合成配置解析测试作为 CI 门禁；真实设备测试继续放在手工/本机脚本（CI runner 无真实 WASAPI 输出端点，不宜把稀疏响铃测试放进强制 CI）。

---

## 11. M2-A 验收对照

| 要求 | 状态 | 证据 |
| --- | --- | --- |
| 枚举系统音频输出设备 | 完成/VERIFIED (POC) | `--list` 枚举 3 个 WASAPI 设备 |
| 获取设备名称与支持输出配置 | 完成/VERIFIED (POC) | 名称/ID/默认配置/多采样率/格式/声道范围列表 |
| 打开默认输出设备 | 完成/VERIFIED (POC) | 默认 EDIFIER MT6 Pro 成功 |
| 输出可识别测试 PCM（440 Hz 测试音） | 完成/技术链路 VERIFIED；人耳确认待人工 | 回调/帧数/无 stream error；幅度 0.15 |
| 正常停止并释放设备 | 完成/VERIFIED (POC) | `STREAM_DROPPED released=true`；cycles 10/10 |
| 设备不可用/打开失败/关闭 | 错误路径完成/部分 VERIFIED | 结构化 `NoOutputDevice`/`DeviceNotFound`/`UnsupportedConfig`/`OpenFailed`；真实无设备/拔插未注入 |
| 不同采样率/声道/样本格式 | 采样率/格式 VERIFIED (POC)；多声道真实设备未验证 | 44.1/48/96/192 kHz f32、48 kHz i16/u8/i24/i32；1/6/8ch 明确 `UnsupportedConfig`；1/2/6ch 渲染自动化 |
| 记录初始化耗时与资源占用 | 完成 | init 15–52 ms；WS +5.73 MB / Private +1.04 MB / CPU ≈0.62% 单核（粗采样） |
| 回调无 IO/网络/解码/锁/日志/分配 | 完成 | 代码审查 + 计数全局分配器测试 0 分配；回调仅算术/样本转换/原子 |
| 不假定固定回调长度；异常配置明确报错；不 panic；不用 catch_unwind | 完成 | 最大 4490 帧实测；奇数/空/120 万样本/0 声道测试；显式错误；无 catch_unwind |
| 测试区分自动化 vs 真实设备 | 完成 | §5.1 / §5.2 / §8 |
| 输出 M2-A POC 报告 | 完成 | 本文件 |

**结论：M2-A 的输出 POC 技术验收通过（带明确未验证项与人工可听确认事项）；不自动开始 M2-B。**

---

## 12. 对 M2-B 的建议（不实施）

- 在 M2-A 结论基础上实现 `AudioEngine` 骨架：控制线程 + 单解码线程 + 固定 SPSC ring（优先验证 R1 双 ring；对比 R2 三阶段屏障）、Symphonia 解码（不含 Opus；O-31 仍 BLOCK-M2）、rubato 重采样、预缓冲 200 ms、underrun 只填静音不改 `frames_rendered`。
- 补齐 POC 未覆盖的真实设备测试：拔插/禁用设备、音频服务重启、蓝牙断连、默认设备切换、Realtek/虚拟设备重复、真实 `err_fn` 触发与 1 次恢复；`StreamConfig` 打开失败回退默认配置。
- 重新定义 `MAX_CALLBACK_FRAMES` 与分块策略（以观测到的 970–4490 帧为输入，不设错误设备上限假设）；加入真实回调延迟/underrun 观测（不打印日志在回调）。
- 形成正式 `AudioError` 与 `TAURI_API_CONTRACT` 错误码映射；实现 `player_*` 命令前只做无 UI 的引擎集成测试。
- 仍不得引入 `symphonia-opus` 或实现完整播放器 UI/Navidrome；O-31 的 Opus POC 需单独按 `M2_OPUS_POC_PLAN.md` 执行并获批准。
