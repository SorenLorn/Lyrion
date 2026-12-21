# M2B_REPORT.md — Lyrion M2-B 音频引擎骨架阶段报告

- 日期：2026-12-21（Asia/Shanghai）
- 范围：**M2-B `AudioEngine` 骨架**（控制线程 + 单解码线程/epoch + R1 双 ring/epoch 协议 + Symphonia 本地解码 + rubato 5.1 重采样 + 时钟 + 音量/静音 + 设备切换 + 错误恢复 + 资源释放）与无 UI 的引擎集成测试、真实设备验证 CLI。
- 状态：**M2-B 自动化测试与真实设备功能验证通过；未开始 M2-C/M3；未实现 Opus/HTTP 流/Navidrome/播放器 UI/Tauri `player_*` 命令**。
- 口径：本文所有毫秒/MB/CPU 数字均为本机单次/少量样本 POC 观测，**不是** V0.1 验收实测；`PERFORMANCE_TARGETS.md` 的全部 Lyrion 目标仍为 `TARGET / NOT VERIFIED`。

---

## 1. 摘要与结论

- 在 `crates/lyrion-audio` 实现了 M2-B 要求的 `AudioEngine` 骨架，模块清晰分离：`error`、`ring`、`pcm`、`resampler`、`clock`、`decoder`、`stream`、`engine`、`testing` 与验证 CLI `m2b-engine`。
- **R1 双 ring** 已实现并经单元/引擎集成/真实设备测试：每 epoch 独立 `HeapRb`，旧 consumer 经预分配 SPSC ring（`retired_prod`）或固定 overflow 区退回控制线程 drop；回调路径不分配、不释放、不阻塞、不丢弃 Consumer（M2-B.1 修订，详见 `M2B1_CALLBACK_SAFETY_REPORT.md`）；旧 epoch PCM 物理上无法进入新 ring；R2 评估后不采用（`ringbuf 0.6` 无安全跨端 reset API）。
- `MAX_CALLBACK_FRAMES` 已重新定义为回调内分块策略 `CALLBACK_CHUNK_FRAMES = 1024`（不是设备上限）；任意回调长度循环处理，真实设备 44.1 kHz/48 kHz 最大回调 970/1056 帧；线程局部计数全局分配器（分别统计 `alloc`/`alloc_zeroed`/`realloc`/`dealloc`）证明回调线程内真实回调路径（含 epoch 切换、retired 满/overflow 满、音量变化）**0 堆分配、0 堆释放**（M2-B.1 修订；测试范围与局限见 `M2B1_CALLBACK_SAFETY_REPORT.md`）。
- 解码仅本地文件 + Symphonia 0.6.1（MP3/FLAC/WAV-PCM/AAC-LC/ALAC/Ogg Vorbis）；**未加入 `symphonia-opus`，O-31 仍 BLOCK-M2**；HTTP Range 流未实现。
- 真实设备（Windows 11，3 个 WASAPI shared 端点）18 项脚本化用例全部通过：3 端点播放、自然结束、暂停/恢复冻结、Seek、25 次快速连续 Seek、Realtek→NVIDIA/默认/EDIFIER（48→44.1 目标切换）设备切换、无效设备回退默认、6ch 5.1 WAV 下混立体声输出、44.1→48 重采样、错误输入结构化报错；最终各用例 `underrun_frames=0`、`stream_errors=0`，`latency_ms≈31.9 ms`。
- 修复一次真实设备（NVIDIA H24F8）曲末 1 个回调（480 帧）的伪 underrun：引入 `eof_epoch`，曲末排空静音不计入 `underrun_frames`。
- 发现并修复 M0 的 Symphonia feature 遗漏：补开 `pcm`（WAV/PCM 解码必需）；`Cargo.lock` 仅新增官方传递 crate `symphonia-codec-pcm 0.6.1`（MPL-2.0），无新增直接 crate 依赖。
- **10 分钟时钟漂移（真实设备，44.1 kHz 源 → 48 kHz Realtek 重采样，600 s，静默渲染）**：自然 Ended；`rendered_frames=28,800,000`（=600 s×48 kHz，**精确无缺帧**）、`pos_ms=600,000`（=duration）、`rendered_ms=600,000.000`、`underrun_frames=0`、`stream_errors=0`、`callbacks=60,004`、`latency≈31.89 ms`、`wall_ms=600,106`（含加载约 105 ms；播放阶段墙钟与渲染时长差约 1 ms 量级）；逻辑时钟相对渲染 PCM 漂移 0 ms，远低于 `TARGET <50 ms` 的 POC 验证线（V0.1 正式口径仍 `TARGET / NOT VERIFIED`）。
- 资源观测（Release 进程，48→48 旁路，12 s 播放）：idle→playing 增量 WS **+5.28 MB** / Private **+1.33 MB** / 线程 +2（POC 进程观测，非 V0.1 引擎 <30 MB 验收）。
- 自动化测试：`lyrion-audio` 60 passed（lib 58 + 2 集成）；全 workspace 105 passed。未删除或放宽任何既有测试。

---

## 2. 范围边界与禁止事项确认

**已实现（M2-B 授权范围内）**
- `AudioEngine` 骨架：控制线程、状态机、Load/Play/Pause/Stop/Seek/SetVolume/SetMuted/SetOutputDevice/Shutdown、事件/快照/诊断。
- R1 双 ring/epoch 协议；200 ms prebuffer；固定 1.5 s ring；decoder 10 ms 批写；旧 consumer 控制线程 drop。
- Symphonia 本地文件探测/解码（无 Opus）；rubato 5.1 FFT 重采样（等采样率旁路、延迟补偿、EOF flush）。
- 下混（1ch/2ch/>2ch Positioned 布局 + 未知布局回退）与软限幅；音量/静音 10 ms ramp。
- 默认配置优先 + 打开失败回退策略（规避 CPAL 报告支持但打不开的 f64/i64）；设备切换/默认回退/stream error 单次恢复。
- 正式 `AudioError` ↔ `ApiErrorCode` 映射；无 UI 引擎集成测试；真实设备验证 CLI 与执行记录。

**明确未做/禁止事项**
- 未加入 `symphonia-opus`，未实现 Opus 解码或 Opus POC（O-31 仍 BLOCK-M2）。
- 未实现 HTTP/HTTP Range 流（`AudioSource` 仅 `LocalFile`）、Navidrome、队列管理、History/封面/歌词、完整播放器 UI、歌词动画、插件系统。
- 未增加数据库业务 schema、未改前端业务功能、未暴露 Tauri `player_*` IPC 命令、未实现 Host 集成。
- 未修改既有架构决策（仅追加 M2-B 实现记录与 OPEN 状态）；未扩大 V0.1 范围；未自动开始 M2-C/M3。

---

## 3. 环境与依赖

### 3.1 环境（与 M2-A 同机）

| 项 | 值 |
| --- | --- |
| OS | Windows 11 Pro 10.0.26300（64 位） |
| CPU / RAM | AMD Ryzen 5 4600H 6C/12T / 15.92 GB |
| Rust | `rustc 1.94.0 (4a4ef493e 2026-03-02)` / cargo 1.94.0（`rust-toolchain.toml` 固定） |
| 输出设备 | 默认 `耳机 (EDIFIER MT6 Pro)` 44.1 kHz/2ch/f32（蓝牙）；`扬声器 (Realtek(R) Audio)` 48 kHz/2ch/f32；`H24F8 (NVIDIA High Definition Audio)` 48 kHz/2ch/f32 |
| 验证二进制 | `target/release/m2b-engine.exe`（Release） |

### 3.2 依赖变化

- **新增直接 crate：无**。`lyrion-audio` 使用既有 `cpal 0.18.2`、`symphonia 0.6.1`、`rubato 5.1.1`、`ringbuf 0.6.0`、`crossbeam-channel 0.5.17`、`lyrion-core`；新增绑定 `tracing`（workspace 既有依赖，未新增 lock 包）用于控制/解码线程日志（回调内不使用）。
- **`symphonia` 补开 `pcm` feature**：M0 配置 `default-features=false` 且 features 为 `mp3, flac, wav, aac, alac, vorbis, ogg, isomp4`，遗漏 WAV/PCM 实际解码所需的 `pcm`，导致 WAV 可探测但解码报 `AUDIO_UNSUPPORTED_FORMAT`。M2-B 在同一 `symphonia 0.6.1` 上补开 `pcm`；`Cargo.lock` 仅新增 `symphonia-codec-pcm 0.6.1`（MPL-2.0，Symphonia 官方 crate，与既有 Symphonia 系列同许可证义务），已在 `DEPENDENCY_LICENSE_AUDIT.md` §2.7 记录。
- 未加入 `symphonia-opus` 或任何 Opus crate；Rust 许可证门禁检查包数 354 → **355**，PASS。

---

## 4. 实现总览（修改文件与设计映射）

### 4.1 修改/新增文件清单

| 文件 | 变更 | 对应设计文档 |
| --- | --- | --- |
| `Cargo.toml` | `symphonia` features 增加 `pcm` | `AUDIO_ENGINE_DESIGN.md` §1.2/§4.1/§12；`DEPENDENCY_LICENSE_AUDIT.md` §2.3/§2.7 |
| `Cargo.lock` | 仅新增 `symphonia-codec-pcm 0.6.1` | `DEPENDENCY_LICENSE_AUDIT.md` §2.7 |
| `crates/lyrion-audio/Cargo.toml` | 新增 `tracing.workspace = true` | 日志仅在控制/解码线程（§3/§5.2） |
| `crates/lyrion-audio/src/error.rs` | `AudioError` 结构/构造/映射 | `AUDIO_ENGINE_DESIGN.md` §10；`TAURI_API_CONTRACT.md` §3 |
| `crates/lyrion-audio/src/ring.rs` | 固定容量立体声 SPSC ring 包装/R1 测试 | `AUDIO_ENGINE_DESIGN.md` §4.3 |
| `crates/lyrion-audio/src/pcm.rs` | 格式转换、声道下混、软限幅 | §4.1 |
| `crates/lyrion-audio/src/resampler.rs` | rubato 5.1 FFT 流式重采样/旁路/延迟/flush | §4.1、§14 |
| `crates/lyrion-audio/src/clock.rs` | 时钟模型与 latency EMA | §7 |
| `crates/lyrion-audio/src/decoder.rs` | 本地解码线程、seek 预检/preroll、错误策略、取消/join detach | §3、§4.2、§4.3、§5.3、§12 |
| `crates/lyrion-audio/src/stream.rs` | CPAL 输出流、真实实时回调、R1 consumer 通道、共享原子状态、设备/配置解析、错误回调 | §4.3、§5、§8、§10 |
| `crates/lyrion-audio/src/engine.rs` | 控制线程/状态机/命令事件/设备切换/恢复/EOF/buffering/诊断 | §3、§4.3、§4.4、§6、§7、§8、§9、§10、§11 |
| `crates/lyrion-audio/src/testing.rs` | `#[doc(hidden)] CallbackProbe` | §13 测试设施 |
| `crates/lyrion-audio/src/test_support.rs` | 测试 WAV 夹具生成（`cfg(test)`） | §13 |
| `crates/lyrion-audio/src/lib.rs` | 模块与公共 API 导出；保留 M2-A `output` | — |
| `crates/lyrion-audio/src/engine_tests.rs` | 无硬件引擎集成测试（Fake 后端 + 真实解码线程） | §13、`TAURI_API_CONTRACT.md` 无 UI 集成要求 |
| `crates/lyrion-audio/tests/engine_callback_alloc.rs` | 线程局部计数全局分配器真实回调零分配/零释放测试（alloc/alloc_zeroed/realloc/dealloc 分项） | §13.8 |
| `crates/lyrion-audio/src/bin/m2b-engine.rs` | 真实设备验证 CLI（含 WAV 生成） | §13、`M2A_POC_REPORT.md` §12 |
| `M2B_REPORT.md` | 本报告 | — |
| 架构文档 `M2B_CHANGELOG.md` / `OPEN_DECISIONS.md` / `AUDIO_ENGINE_DESIGN.md` §16 / `DEPENDENCY_LICENSE_AUDIT.md` §2.3/§2.7 / `REVISION_CHANGELOG.md` §8 | 变更记录、实现记录、OPEN 状态、许可证审计、修订日志 | 全部 |

### 4.2 线程模型与数据流

```text
Host/AudioEngineHandle ──bounded(64) EngineMessage(reply)──▶ 控制线程 (lyrion-audio-control)
  ▲  snapshot/diagnostics 原子/RwLock                        │
  └── bounded(事件, 默认512) AudioEvent ◀──────────────────────┤
                                                               ├─ 每 epoch 一个解码线程 (lyrion-decoder-N)
                                                               │    File→Symphonia→f32立体声→下混→rubato
                                                               │    →R1 ring Producer (仅解码线程持有)
                                                               │    →预缓冲 200ms→ready_epoch→Prepared/Eof/Failed
                                                               └─ 持有 CPAL Stream (WASAPI shared)
CPAL 回调线程: 仅回调状态 (pending_cons/consumer/held_new/retired_prod/overflow/scratch) + StreamShared 原子量
  - 观察 current_epoch → 采纳 pending consumer → 退回旧 consumer
  - 分块 1024 帧 pop_slice → volume ramp → 样本转换 → 写出
  - frames_rendered 仅实际 PCM；underrun 填 0 且 EOF 排空不计
```

- 控制线程负责所有阻塞/设备操作：打开设备、加入/分离解码线程、`preflight_seek`、设备切换、错误恢复退避；`AudioEngine::start` **不打开设备流**，首次 Load 才懒加载。
- 回调线程与 Host/控制线程不共享锁；快照与诊断通过 `RwLock`/原子量在非实时路径读取。
- R1 ring consumer 通过每流预分配 SPSC ring（pending，cap 32）发布；旧 consumer 通过预分配 SPSC ring（retired，cap 128）+ 固定 overflow 区（34 槽）+ `held_new` 退回，由控制线程 drop；回调路径不 drop Consumer、不分配/释放内存、不阻塞（M2-B.1 修订）。

### 4.3 关键实现决定

1. **R1 vs R2**：实现 R1；R2 因 `ringbuf 0.6` 缺少安全跨端 reset 且需共享可变游标/额外不安全假设而不采用；R1 经 25 次快速连续 Seek 实测与单测验证物理隔离。
2. **50 ms 回调 ack watchdog**：R1 下解码线程不等待 ack；Seek 后 50 ms 内未采纳新 epoch 则降级 Paused（目标位置、保留 pending consumer、不 drop Stream、不 reset ring）并告警。与 §4.3 步骤 4 原文差异在 `AUDIO_ENGINE_DESIGN.md` §16.2 明确记录。
3. **500 ms 解码线程 join detach**：done channel + `JoinHandle` detach；旧线程只持有旧 ring/解码器，epoch/取消检查隔离；`detached_decoders` 入诊断；EOF 时提前 join（100 ms）。
4. **Seek 预检**：`preflight_seek` 在推进 epoch 前验证可 seek；不可 seek 时保持当前 ring/输出/状态/位置不变，仅记录快照 `error` 并返回 `AUDIO_SEEK_UNSUPPORTED`。
5. **EOF 伪 underrun 修复**：`StreamShared::eof_epoch`；解码线程发完所有帧后写入，回调对 `eof_epoch == epoch` 的曲末静音填充不累计 underrun；修复 NVIDIA 端点曲末 480 帧伪计数。
6. **`DeviceChanged`（CPAL 路由变化）**：仅告警不重建（CPAL 文档说明流仍活跃、无需重建）；`DeviceNotAvailable/HostUnavailable` → `AUDIO_DEVICE_LOST`；其余 → `AUDIO_STREAM_ERROR`；每故障自动恢复最多 1 次，失败或恢复期间再失败 → 最终 Error 保留曲目/队列/位置。
7. **解码错误策略**：连续 ≤3 个 `DecodeError` 包跳过并告警；>3 → `AUDIO_DECODE_FAILED`；`UnexpectedEof` 截断按 EOF 处理；`ResetRequired` → `AUDIO_DECODE_FAILED`。
8. **Seek 允许在 `seeking` 中再次发起**（最新 epoch 胜出），`idle/loading/stopped/error` 拒绝（`VALIDATION`）；目标按已知 duration 钳制；`ended` seek 后停在 Paused。
9. **WAV/PCM**：补开 `symphonia` `pcm` feature（M0 遗漏）。
10. **未知布局/多声道输出**：非 Positioned 或通道数不匹配时取前两声道；>2 声道输出设备仅前两声道 L/R、其余静音（本机硬件无双声道以上端点，仅 Fake 测试覆盖）。

---

## 5. 测试命令与真实执行结果

### 5.1 自动化测试

| 命令 | 真实结果 |
| --- | --- |
| `cargo test -p lyrion-audio --lib` | **58 passed; 0 failed**（engine 13、decoder 8、stream 9、output 7、pcm 7、resampler 6、clock 4、ring 4） |
| `cargo test -p lyrion-audio` | **60 passed; 0 failed**（lib 58 + `callback_realtime` 1 + `engine_callback_alloc` 1） |
| `cargo test --workspace` | **105 passed; 0 failed**（audio 60、core 12、db 17、providers 13、src-tauri host 1 + scan_to_db 2） |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS（`Finished dev profile`，0 warnings） |
| `cargo fmt --all -- --check` | PASS（exit 0） |
| `node scripts/check-rust-licenses.mjs` | PASS（355 registry packages；`symphonia-codec-pcm` MPL-2.0；Unicode-3.0 单独例外不变） |
| `npm run license:check` | PASS（159 packages；5 runtime/other，154 dev-only；BlueOak 仅 dev-only `lru-cache`） |
| `npm run test` / `typecheck` / `build` | PASS（4 tests / `tsc --noEmit` exit 0 / `vite build` 538 ms exit 0） |
| `cargo deny check licenses` / `cargo deny check bans` | PASS（本地 0.22.3：`bans ok, licenses ok`；CI 版本 0.21.0 临时安装路径复跑同样 `bans ok, licenses ok`） |
| `cargo audit` | exit 0；4 个 allowed unmaintained 告警（沿用既有：paste / zbus_names / zvariant / zvariant_derive） |

**覆盖点摘要**
- `ring`：容量 1.5 s×rate、200 ms prebuffer、帧对齐/满 ring/顺序、R1 双 ring 隔离。
- `pcm`：软限幅透明区/上限/非有限值；mono 复制、stereo 直通、5.1 系数、7.1+height 削波保护、未知布局前两声道回退、通道数与布局不匹配。
- `resampler`：等采样率严格旁路；44.1→48 在 1/147/1000/2048/3333/9999 帧不规则输入下长度 ±2、频率 ±1 Hz、RMS ±0.01；48→44.1、96→48；延迟补偿（首样本 DC/脉冲）；空/5 帧输入；非法采样率。
- `clock`：位置公式/延迟钳制、暂停冻结与恢复基线、Seek 新零点/上限钳制、EMA 收敛/钳制/无效样本。
- `decoder`：WAV 44.1→48（Prepared/EOF/duration/帧数/峰值）、mono 复制、Seek 相位与 preroll、缺失/随机文本/截断 WAV、取消及时退出（<400 ms）、预检（WAV 通过/垃圾/缺失）、PCM16→f32 精确转换。
- `stream`：未启用/未 ready 写静音不推进时钟；实际 PCM 推进/underrun 填 0；1/2/6 声道任意长度与尾部清零、0 声道安全；10 ms 音量 ramp/静音/取消静音；R1 epoch 切换采纳新 consumer、旧 PCM 不混入、旧 consumer 退回；CPAL 时间戳 latency EMA；EOF 排空不计 underrun；错误码映射与首码保留。
- `engine`（Fake 后端驱动真实回调体 + 真实解码线程/临时 WAV）：完整生命周期（Load/Play/Pause/Resume/Volume/Mute/Stop/重载 Ready→Play）；Seek/快速连续 Seek/越界 clamp/不允许状态拒绝；自然结束 TrackEnded/Ended/帧数精确；44.1→48 全链路 24000 帧；坏文件/缺失文件/设备打开失败；underrun 恢复与 >1 s buffering 转换；stream error 单次恢复并保持位置；恢复失败最终 Error 无重试循环；设备切换（48k 新流重启）、无效设备回退默认、双失败 Error；shutdown 有界并关闭后端；单声道输出设备。
- `tests/engine_callback_alloc.rs`：线程局部计数全局分配器（alloc/alloc_zeroed/realloc/dealloc 分项）；1/2/6 声道 × 0/1/7/1024/2185/10000 帧 × f32+i16 × 运行中 epoch 切换/音量/静音 + retired 满/overflow 满路径 → **0 堆分配、0 堆释放**（仅统计执行回调的线程；其他线程/测试框架分配不计入）。

### 5.2 真实设备测试（Release `m2b-engine.exe`，本机 Windows 11）

统一夹具由 `m2b-engine --gen-wav` 生成（PCM16、440 Hz 正弦、低幅度 0.05，避免长时间噪声；10 分钟用例 `--volume 0.0` 静默渲染以保持 PCM/时钟路径不变）。完整日志保存在本机 `target/m2b-real-logs/`（不入库）。

| 用例 | 命令要点 | 结果（真实设备） |
| --- | --- | --- |
| t01 `--list` | 枚举 3 端点 | EDIFIER 默认 44.1 kHz/2ch/f32；Realtek 48 kHz/2ch/f32；NVIDIA 48 kHz/2ch/f32 |
| t02 默认设备播放 | 48k 源 3 s → EDIFIER 44.1k | Ended；rendered=**132300**（=3 s×44.1k）；underrun=0；stream_errors=0；latency≈31.90 ms；max_cb=970；wall 3058 ms |
| t03 Realtek 播放 | 48k 源 3 s → Realtek 48k | Ended；rendered=**144000**；underrun=0；stream_errors=0；latency≈31.94 ms；max_cb=1056；wall 3058 ms |
| t04 NVIDIA 播放 | 48k 源 3 s → H24F8 48k | Ended；rendered=**144000**；underrun=**0**（修复 EOF 前曾观测 480）；stream_errors=0；latency≈31.90 ms；wall 3115 ms |
| t05 暂停/恢复 | 20 s 源；800 ms 暂停 700 ms 后恢复；3 s 停止 | Paused 时 pos=778 ms 冻结、rendered 38880 在 3 次采样（wall 1039/1290/1543 ms）中不增长；paused_for≈710 ms 后恢复并继续至 2226 ms；Stopped pos=0、设备释放；underrun=0 |
| t06 Seek | 20 s 源；600 ms 时 Seek 到 10000 ms | Seeking(pos=10000, epoch 3)→Playing(pos≈9968=目标−latency)，随后正常前进至 11348 ms；underrun=0；epoch→4(Stop) |
| t07 快速连续 Seek | 25 次连续 Seek（137 ms 步进） | 25 次全部 `Ok(())`；最终 epoch=28；无 Error 事件；underrun=0；随后 Stop 正常 |
| t08 设备切换 48→48 | Realtek → NVIDIA（800 ms 时） | DeviceChanged；epoch 2→4；位置 778→748 ms 连续恢复；underrun=0；Stop 后释放 |
| t09 设备切换 48→44.1 | Realtek → EDIFIER（蓝牙，重采样目标变化） | DeviceChanged；新流 44.1 kHz/2ch/f32；位置 768→748 ms；继续播放；underrun=0 |
| t10 切换系统默认 | Realtek → `default`（EDIFIER） | DeviceChanged 默认设备；位置 778→748 ms；underrun=0 |
| t11 无效设备回退 | Realtek → `NoSuchDeviceXYZ` | 请求设备打开失败后回退系统默认成功（DeviceChanged EDIFIER）；位置 778→758 ms；继续播放；underrun=0 |
| t12 6ch 5.1 下混 | 6ch WAVE_FORMAT_EXTENSIBLE 2 s → Realtek 立体声 | 解码/下混/输出成功；Ended；pos=2000；rendered=**96000**（=2 s×48k）；underrun=0 |
| t13 无效文件 | 文本伪装 `.wav` | Load→Error；`AudioUnsupportedFormat`（probe: no suitable format reader found，retryable=false）；rendered=0；可正常 shutdown |
| t14 文件不存在 | 缺失路径 | CLI 预检报错退出（引擎 `AUDIO_SOURCE_NOT_FOUND` 路径由自动化集成测试覆盖） |
| t15 无效输出设备 Load | `--device NoSuchDeviceXYZ` | Load 同步失败：`AUDIO_DEVICE_UNAVAILABLE: output device not found` |
| t16 Ready→Play | `--no-autoplay --play-delay-ms 500` | 35 ms 进入 Ready，500 ms 自动 Play→Playing，3 s 后 Ended；rendered=144000；wall 3548 ms（≈500+3000）；underrun=0 |
| t17 起始位置 | `--start-ms 12000` | Loading/Playing pos=12000（Playing 初值 11971=12000−latency）；1.5 s 后 Stop；rendered 72480；underrun=0 |
| t18 44.1→48 重采样 | 44.1k 源 3 s → Realtek 48k | Ended；pos=3000；rendered=**144000**；underrun=0；stream_errors=0 |

**真实设备结论**：3 个 WASAPI shared 端点的打开/播放/自然结束、暂停恢复、Seek/快速 Seek、设备切换（含采样率变化与默认/无效回退）、6ch 下混、重采样、错误映射均通过；各用例无流错误、最终 underrun 0。**未**做人耳试听/回环录音音质确认；**未**在真实硬件上注入 CPAL `err_fn`（拔插/禁用端点/音频服务重启/蓝牙断连）——恢复逻辑由 Fake 后端注入 stream error 的两条集成测试覆盖。

### 5.3 10 分钟时钟漂移（真实设备）

- 命令：`m2b-engine.exe --play target/m2b-fixtures/sine_44k1_stereo_600s.wav --device Realtek --volume 0.0 --poll-ms 60000 --duration-ms 620000`（44.1 kHz 立体声 PCM16 600 s 合成正弦，经 rubato 重采样到 Realtek 48 kHz；`volume=0.0` 保持听感静默，PCM/重采样/回调/时钟路径完整运行）。
- 结果（Release，`target/m2b-real-logs/t20_drift_10min.out.log`）：
  - 开始：Loading 89 ms → Playing 105 ms；`duration_ms=600000`。
  - 每分钟快照（wall 60/120/180/240 s）：`rendered_frames` 精确为 `2,880,000 / 5,760,000 / 8,640,000 / 11,520,000`（=60 s×48 kHz 的整数倍），`underrun_frames=0`，`stream_errors=0`，`max_cb_frames=1056`。
  - 结束：`wall_ms=600106`、`status=Ended`、`pos_ms=600000`、`duration_ms=600000`、`rendered_frames=28800000`、`rendered_ms=600000.000`、`latency_ms=31.89`、`submitted_frames=28802496`、`callbacks=60004`、`underrun_frames=0`、`stream_errors=0`、`internal_warnings=0`、`detached_decoders=0`。
  - 漂移分析：逻辑时钟 `pos_ms=duration=600000`；`rendered_ms=600000.000`（相对源时长 0 ms 逻辑漂移）；`wall_ms=600106` 含加载/启动约 105 ms，播放阶段墙钟与渲染时长差约 1 ms 量级（WASAPI shared 设备时钟/采样抖动）。满足 POC 验证目标 <50 ms；V0.1 正式口径仍 `TARGET / NOT VERIFIED`。
  - 运行中外部采样（约 255 s / 328 s 时刻）：WS ≈13.5 MB / Private ≈3.7–3.8 MB / 7 线程；累计 CPU 约 5.67 s / 255 s、7.55 s / 328 s，平均约 **2.2–2.3% 单核**（粗采样，含 WAV 解码 + FFT 重采样 + 回调；测试期间本机并行执行了其他构建/测试）。

### 5.4 资源观测（Release 进程，POC）

- 方法：`m2b-engine.exe --play target/m2b-fixtures/sine_48k_stereo_20s.wav --device Realtek --idle-ms 1500 --duration-ms 12000 --poll-ms 60000 --volume 0.2`；外部 PowerShell 每 700 ms `Get-Process` 采样 Working Set / Private / CPU / 线程 / Handle。48k→48k（重采样旁路）。
- 结果：

| 阶段 | WS | Private | 线程 | Handles | 累计 CPU |
| --- | --- | --- | --- | --- | --- |
| idle（未 Load/未开流，0.78 s） | 7.22 MB | 2.00 MB | 5 | 101 | 0.0156 s |
| playing 稳定（2.22–12.96 s） | 12.50 MB | 3.33 MB | 7 | 182 | 2.94 s 时 0.0625 s → 12.96 s 时 0.1563 s（≈0.9–1.2% 单核，700 ms 粗采样） |

- 增量（playing − idle）：WS **+5.28 MB**、Private **+1.33 MB**、线程 **+2**、Handles +81。
- 重采样路径（44.1 kHz 源 → 48 kHz，10 分钟测试进程中途采样）：255 s 时 WS ≈13.5 MB / Private ≈3.75 MB / 7 线程 / 累计 CPU 5.67 s；328 s 时 WS ≈13.7 MB / Private ≈3.78 MB / 累计 CPU 7.55 s，平均约 **2.2–2.3% 单核**（含启动，粗采样；WAV 解码 + FFT 重采样 + 回调；期间本机并行跑过其他构建/测试，仍 0 underrun）。
- 以上仅为 M2-B Release CLI 进程观测，**不是 V0.1 验收**：不含 WebView2/前端/封面；`PERFORMANCE_TARGETS.md` 的引擎增量 <30 MB（TARGET）、播放场景整进程树 PWS ≤+60 MB（TARGET）、20–80 ms 目标延迟（TARGET，本机实测估计延迟 ~31.9 ms 仅 POC）、10 分钟漂移 <50 ms（TARGET）等仍全部 `TARGET / NOT VERIFIED`。

---

## 6. 未通过项、风险与未验证事项（NOT VERIFIED 清单）

**自动化/真实设备未通过项**：无（最终收尾本地检查见 §7）。

**风险 / 已知限制**
1. **真实硬件 `err_fn` 注入未验证**：物理拔插/禁用音频端点、Windows Audio 服务重启、蓝牙断连未在本机执行；仅通过测试后端注入 `DeviceNotAvailable`/打开失败验证了单次恢复与失败停止逻辑。默认蓝牙设备若物理断开且 CPAL 未报错，需用户 Stop/Load 或重新选择设备恢复。
2. **多声道真实输出未验证**：本机 3 个端点均仅报告 2ch；1ch/>2ch 输出路径与 5.1/7.1 下混仅有单元/合成 WAV/Fake 测试；真实 5.1 设备未验证。
3. **音质客观验证缺失**：未做人耳/回环录音、THD、频响曲线、相位对齐的客观测量；仅合成正弦 RMS/频率/长度断言与真实设备帧数/无错误验证。
4. **Seek 预检开销**：每次 Seek 在控制线程重新打开/探测文件并实际 seek；本机 25 次快速 Seek 正常，但网络/慢盘可能增加延迟（未来可缓存 seekability）。
5. **50 ms callback ack watchdog**：仅降级为 Paused 并保留 pending consumer，不 drop Stream、不 reset ring（R1 无需 reset）；与设计文档 §4.3 步骤 4 原文的 R2 措辞差异已记录在 `AUDIO_ENGINE_DESIGN.md` §16.2。若设备持续不回调且不触发 err_fn，状态停在 Paused/Seeking，用户需 Stop/Load 恢复。
6. **暂停/恢复位置瞬态**：按 §7 公式 `position = start + rendered − latency`，恢复瞬间会先减去当前延迟估计（本机约 32 ms）再随渲染前进；在歌词 80 ms 容差内，但严格连续性可在后续调优。
7. **解码错误容忍**：连续 ≤3 个坏包被跳过；若产品要求任何损坏包即失败需调整策略（当前策略已记录）。
8. **`DeviceChanged` 路由变化**：按 CPAL 语义仅告警不重建；若未来需要跟随重路由设备刷新名称，可监听并重新枚举（post-M2-B）。
9. **HTTP/网络流未实现**：`AudioSource` 仅本地文件；`AUDIO_NETWORK`/`AUDIO_HTTP_ERROR` 路径未实现；Navigation/Navidrome 阶段再引入。
10. **Opus 未实现**：`symphonia-opus 0.1.3` 仍候选未加入；O-31 阻塞正式 Opus 支持。

**NOT VERIFIED（明确标记）**
- 所有 `PERFORMANCE_TARGETS.md` Lyrion 指标：引擎自身增量 <30 MB（TARGET）、播放场景整进程树 PWS ≤+60 MB（TARGET）、延迟 20–80 ms（TARGET；本机估计 ~31.9 ms 为 POC 观测）、10 分钟时钟漂移 <50 ms 的 V0.1 正式口径（TARGET，本机 POC 实测见 §5.3）、歌词同步 ≤50 ms、WebView2 进程树测量、冷启动缓存清理口径。
- 真实硬件拔插/禁用设备、音频服务重启、蓝牙断连、真实 `err_fn` 触发与恢复。
- 真实多声道/单声道输出端点；真实硬件 192 kHz 长播（M2-B 真实矩阵仅 44.1/48 kHz；M2-A 已测 96/192 kHz 输出流）。
- 1 小时以上长稳/内存泄漏/线程残留；蓝牙长期稳定性；客观音质（THD/频响/回环）。
- Opus 解码/Seek/异常文件/长播与性能（O-31 未执行）。
- HTTP Range 流/Navidrome 兼容性/seek 能力（未实现）。
- TypeScript/Tauri `player_*` IPC 集成、Host 事件节流（1 Hz `player:progress`）与前端播放器 UI（M2-C/M3）。

---

## 7. 最终收尾检查

- `cargo fmt --all -- --check`：**PASS**（exit 0）
- `cargo clippy --workspace --all-targets -- -D warnings`：**PASS**（0 warnings）
- `cargo test --workspace`：**105 passed; 0 failed**（audio 60、core 12、db 17、providers 13、src-tauri 3）
- `node scripts/check-rust-licenses.mjs`：**PASS**（355 packages）
- `npm run license:check` / `npm run test` / `npm run typecheck` / `npm run build`：**PASS**（159 packages / 4 tests / tsc exit 0 / build exit 0）
- `cargo deny check licenses` / `bans`（本地 0.22.3 与 CI 0.21.0）：**PASS**（`bans ok, licenses ok`）
- `cargo audit`：**exit 0**；4 个既有 allowed unmaintained 告警
- Git commit / push / GitHub Actions：提交 **`b66d868`**（M2-B 实现与报告）+ **`25537de`**（CI 时序脆弱测试加固）已推送 `origin/main`。GitHub Actions run **`50658715766` = SUCCESS**：Rust checks 14m11s（Rustfmt、Clippy、Cargo test、Cargo check、Rust license gate、Cargo deny licenses、Cargo deny bans、Cargo audit 全部 success）；Frontend checks 31s（typecheck、Vitest、Vite build、license gate 全部 success）。首次 run `50656964125` 的 Rust job 在 `sustained_underrun_over_one_second_enters_buffering_state` 上因 2 vCPU CI runner 调度时序失败（其余 57 个音频测试与 Frontend 通过）；已将该测试改为 60 s 夹具 + 8×300,000 帧确定性泵送（保证无 EOF 干扰、underrun 必现并覆盖 >1 s 窗口），并在本机用 2 核进程亲和性模拟 CI 连跑两轮 58/58 通过后由上述第二次 run 全绿验证。

---

## 8. M2-B 验收对照

| 要求（M2-B 授权/建议） | 状态 | 证据 |
| --- | --- | --- |
| `AudioEngine` 骨架：控制线程 + 单解码线程 + 固定 SPSC ring（R1 双 ring；对比 R2） | 完成/VERIFIED（POC） | `engine.rs`/`ring.rs`/`stream.rs`/`decoder.rs`；R1 单测/引擎集成/真实 25 次快速 Seek；R2 评估记录 §16.2 |
| Symphonia 解码（**不含 Opus**；O-31 仍 BLOCK-M2） | 完成/VERIFIED（POC） | 本地 MP3/FLAC/WAV-PCM/AAC-LC/ALAC/Ogg Vorbis 路径；WAV/mono/seek/损坏/截断测试；真实 WAV 播放；`Cargo.toml` 无 `symphonia-opus` |
| rubato 重采样（等采样率旁路） | 完成/VERIFIED（POC） | `resampler.rs` 单测 44.1↔48/96→48/延迟/flush；引擎 44.1→48 全链路；真实 44.1→48 3 s 输出 144000 帧、44.1→48 10 分钟运行 |
| 200 ms 预缓冲 | 完成/VERIFIED（POC） | decoder Prepared 阈值/短文件 EOF；真实 Loading→Playing 约 22–55 ms（含 probe/预缓冲） |
| underrun 只填静音不改 `frames_rendered` | 完成/VERIFIED（POC） | stream 单测（actual 100/200、underrun 100、clock=100）；引擎 underrun 测试与 >1 s buffering 测试；真实矩阵 underrun=0 |
| 默认配置优先、打开失败回退、避免 f64/i64 | 完成/VERIFIED（POC） | `stream.rs choose_config`（优先默认，exotic 默认改选同采样率常用格式，不支持 f64/i64）；真实 3 端点 f32 打开成功；Fake 打开失败测试 |
| 重定义 `MAX_CALLBACK_FRAMES` 为分块策略（真实 970–4490 帧输入） | 完成/VERIFIED（POC） | `CALLBACK_CHUNK_FRAMES=1024` 循环；真实 max 970@44.1k、1056@48k；测试 0/1/7/1024/2185/10000 帧；零分配、零释放（M2-B.1 修订） |
| 真实设备：3 端点、暂停/恢复、Seek、快速 Seek、设备切换、默认/无效回退、44.1↔48、6ch 下混、错误文件 | 完成/VERIFIED（POC） | 真实矩阵 t01–t18（§5.2）；各用例 underrun=0、stream_errors=0 |
| 真实设备：拔插/禁用/服务重启/蓝牙断连/真实 `err_fn` 恢复 | **NOT VERIFIED** | 无法在本机安全注入；恢复逻辑由 Fake 后端注入 stream error 成功/失败两路径测试覆盖（`engine_tests.rs`） |
| 10 分钟时钟漂移 | 完成/VERIFIED（POC；V0.1 正式口径仍 TARGET） | §5.3：600 s、28,800,000 帧精确、pos=600000、underrun=0、stream_errors=0、逻辑漂移 0 ms（墙钟含加载 600.106 s） |
| 引擎 <30 MB 增量 | **TARGET / NOT VERIFIED**（POC 观测 WS +5.28 MB / Private +1.33 MB） | §5.4 |
| 正式 `AudioError` ↔ `TAURI_API_CONTRACT` 映射 | 完成/VERIFIED（测试） | `error.rs` + `AUDIO_ENGINE_DESIGN.md` §16.6；错误映射单测/真实无效文件/无效设备 |
| 无 UI 引擎集成测试 | 完成 | `engine_tests.rs` 13 测试 + 2 集成测试（合计 audio 60） |
| 未 UI/Navidrome/歌词/插件/DB 变更/V0.1 扩围 | 确认 | 文件与 git diff 范围；§2 |
| 生成阶段报告、更新 OPEN_DECISIONS 与变更记录 | 完成 | 本报告、`M2B_CHANGELOG.md`、`OPEN_DECISIONS.md` O-10、`REVISION_CHANGELOG.md` §8、`AUDIO_ENGINE_DESIGN.md` §16、`DEPENDENCY_LICENSE_AUDIT.md` §2.7 |

**结论：M2-B 验收在自动化测试、无 UI 集成测试与真实设备功能矩阵范围内通过；真实硬件故障注入、客观音质、WebView2/打包性能等已明确列为 NOT VERIFIED/TARGET，不阻塞进入下一阶段评审，但相关项仍为发布门禁（O-10/O-20/O-21 等）。**

---

## 9. 对后续阶段的影响与建议（M2-C/M3，不实施）

1. **M2-C（建议：Host 播放器集成 / 媒体库播放链路）**：将 `AudioEngine` 接入 Host/`src-tauri`，实现 `player_*` 命令、Host 侧 `requestId`/`epoch` 去重、队列/repeat/shuffle、1 Hz `player:progress` 节流与前端播放器状态消费；需保持 Rust 唯一权威状态源，前端不直接访问文件/SQLite/音频。
2. **Opus POC（O-31，需单独授权）**：按 `M2_OPUS_POC_PLAN.md` 测试 `symphonia-opus 0.1.3`（MPL-2.0）的解码/Seek/异常文件/长播/性能与 preroll/padding 处理；通过前保持 `.opus` unsupported 且不加入正式依赖。
3. **HTTP Range 流**：引入 `SecretUrl`/`HttpStream` `Read+Seek`（超时分离、禁止重定向、脱敏）前需单独设计与 POC；Navidrome 仍按 O-07 等待测试实例/决策。
4. **真实硬件/长稳验证**：在可控环境补充物理拔插/禁用设备、音频服务重启、蓝牙断连测试，以及 1 小时长播、真实多声道端点、回环/THD 测量；按 `PERFORMANCE_TARGETS.md` 的 Release 打包协议测量整进程树 PWS/延迟/漂移。
5. **可选优化（不改变架构边界）**：缓存本地文件 seekability 以避免每次 Seek 重新 probe；按 §7 公式调优暂停恢复瞬态；评估跨平台（当前重点 Windows 11；`OutputBackend` trait 已隔离 CPAL）。
6. 在获得负责人对下一阶段范围（M2-C/M3/Opus POC）批准前，不自动开始后续阶段。

---

## 10. M2-B.1 回调实时安全审查与修复（2026-12-21）

> 专项报告：`M2B1_CALLBACK_SAFETY_REPORT.md`；变更记录：`M2B_CHANGELOG.md` §6。

- **原始问题**：M2-B 的 `CallbackState` 使用 `crossbeam_channel` 的 retired 通道 + 4 槽 overflow；当两者都满或通道断开时，`retire_consumer`/`drain_overflow` 会在 CPAL 回调线程执行 `drop(old)`；`engine_callback_alloc.rs` 只统计 allocation、不统计 deallocation，因此“零分配”结论并未覆盖堆释放。
- **修复**：pending/retired 改为预分配的 `ringbuf` SPSC ring（pending cap 32、retired cap 128）+ 固定 overflow 区（34 槽）+ `held_new` 单槽。回调路径不再有任何 `drop(Consumer)`：旧 consumer 只能移入 retired ring 或 overflow；两者都满时保留旧 consumer、把新 consumer 留在 `held_new`/pending 中，输出静音（旧 PCM 不会混入新 epoch），控制线程排空 retired 后自动恢复采纳。`CallbackState::drop`（仅在显式流 teardown 时由 CPAL 工作线程在回调循环结束后或测试线程执行）把剩余 consumer 交给 retired ring，由控制线程释放；`RealBackend::drop` 在停止流前先在控制线程排空 retired。
- **分配器测试**：`tests/engine_callback_alloc.rs` 重写为线程局部计数，分别统计 `alloc`/`alloc_zeroed`/`realloc`/`dealloc`；仅在执行 `CallbackState::callback` 的线程与区间内计数，预热/准备/断言/其他线程分配均不计入；新增 instrumentation 自检与跨线程隔离测试，以及 retired 满/overflow 满路径的零分配零释放验证。结果：所有被测回调路径 **alloc=0、alloc_zeroed=0、realloc=0、dealloc=0**。
- **压力测试**：新增 `tests/engine_callback_stress.rs`（3 个测试：控制侧延迟排空 + retired/overflow/pending 全满 + epoch 隔离；pending 积压恢复；120 步混合 epoch/输出开关/音量/静音/部分排空）与 2 个引擎级测试（80 次快速连续 Seek + 并发泵送；6 轮 Load/Seek/Pause/Stop 混合）。所有消费者均有账可查（`created = retired_drained + retired_len + pending_len + 1 active + parked ≤ overflow_cap`），最终 `retired_drained == created - 1`，无丢失、无泄漏、无死锁。
- **回归**：`cargo test --workspace` **117 passed**（audio lib 64 + callback_realtime 1 + engine_callback_alloc 4 + engine_callback_stress 3 + core 12 + db 17 + providers 13 + src-tauri 3）；fmt/clippy/license/deny/audit/前端检查均通过（详见 `M2B1_CALLBACK_SAFETY_REPORT.md`）。
- **真实设备回归**：重新构建 Release `m2b-engine.exe` 并执行 18 项矩阵；本次运行期间本机仅枚举到 `扬声器 (Realtek(R) Audio)` 1 个端点（EDIFIER 蓝牙与 NVIDIA HDMI 端点当时不在枚举中），因此仅 Realtek 实际播放、暂停/恢复、Seek、25 次快速 Seek、6ch 下混、44.1→48 重采样、无效文件/设备回退与 10 分钟漂移可重新验证（结果正常，0 underrun/0 stream error）；真实跨端点切换（NVIDIA/EDIFIER）本次未能复测（NOT VERIFIED for this run；M2-B 先前运行曾通过）。
- **CI**：提交 `2e5ab58` 的 GitHub Actions run **`50705755777` = SUCCESS**（Rust checks 17m07s：fmt/clippy/test 117/check/license gate/cargo-deny licenses+bans/cargo-audit 全 success；Frontend checks 33s 全 success）。详见 `M2B1_CALLBACK_SAFETY_REPORT.md` §7。
