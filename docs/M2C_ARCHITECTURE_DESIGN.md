# Lyrion M2-C — Host 播放集成架构设计

> 阶段：M2-C 架构设计（**设计文档，已实施**）
> 依据：当前仓库代码（commit `d9b1431`，M2-B.1 回调安全修复已合入）
> 实施状态：**M2-C 已实施**，见 [`M2C_REPORT.md`](M2C_REPORT.md)。本文档保留设计阶段的原始描述，供追溯设计依据与实现对应关系。
> 相关文档：[`M2C_IPC_CONTRACT.md`](M2C_IPC_CONTRACT.md)、[`M2C_STATE_MACHINE.md`](M2C_STATE_MACHINE.md)、[`M2C_OPEN_DECISIONS.md`](M2C_OPEN_DECISIONS.md)

---

## 1. 目标与范围

### 1.1 目标

将已完成的 M2-B/M2-B.1 `AudioEngine` 正式接入 Tauri Host，形成完整的 **Rust 播放控制层**，使前端可以驱动播放、查询状态、管理队列。M2-C 结束时应具备：

1. 播放、暂停、恢复、停止。
2. 加载歌曲（本地曲库曲目）。
3. Seek。
4. 获取当前播放状态。
5. 当前歌曲与播放进度管理。
6. 播放队列（含 repeat / shuffle）。
7. 播放进度事件。
8. 播放错误与设备错误传递。
9. 播放请求的并发控制与过期请求隔离。

### 1.2 范围边界（与任务授权一致）

- **不做**：完整播放器 UI、音频引擎改造、Navidrome、HTTP Range、Opus（O-31 仍阻塞 M2）、歌词动画、插件系统。
- **不改动**：Rust/TS 业务代码、数据库 schema、M2-B.1 已通过验证的回调核心（`crates/lyrion-audio/src/stream.rs` 等）。
- **不新增**：未经批准的依赖。

### 1.3 设计原则（继承自 M0–M2-B）

- Rust 是唯一权威状态源，前端只通过 Tauri Commands/Events 交互。
- 前端不直接访问文件系统、SQLite、网络、凭据。
- Tauri Command 不承载复杂业务逻辑（只做参数校验 + 调用 PlayerService + 映射错误）。
- 音频回调线程不触碰 DB/IPC/网络/日志；实时约束（无分配、无释放、无锁等待、无阻塞）由 M2-B.1 保证，M2-C 不得破坏。
- 无 Redux/Zustand；前端状态仅为镜像，不作为权威。
- 进度不通过高频 IPC 传输（默认 1 Hz 事件 + 前端本地插值）。

---

## 2. 代码审查结论（设计依据）

以下结论全部来自当前仓库实际代码，作为本设计的地基。

### 2.1 AudioEngine 现状（`crates/lyrion-audio/src/engine.rs`）

- **生命周期**：`AudioEngine::start(EngineOptions) -> AudioEngine` 启动控制线程（`lyrion-audio-control`），启动时不打开音频设备；设备流在首次 `Load` 时惰性打开。`AudioEngine::shutdown()` 发送 `Shutdown` 命令、1500 ms 内等待控制线程退出，超时则 detach（不阻塞应用退出）。
- **命令接口**：`AudioEngineHandle`（`Send + Sync`，可克隆）提供：
  - `load(AudioSource, start_ms, autoplay, track_id)`
  - `play() / pause() / stop() / seek(position_ms)`
  - `set_volume(f32) / set_muted(bool) / set_output_device(Option<String>)`
  - `snapshot() -> PlaybackStateSnapshot`（读 `RwLock`，非实时路径）
  - `diagnostics() -> AudioDiagnostics`
- **命令通道**：每个命令经有界 channel 发送到控制线程，**同步等待 ack（5 s 超时）**，超时/断连返回 `AudioError::AudioInternal`。控制线程内部串行处理命令，天然保证命令序列化。
- **事件流**：`AudioEngine::events() -> Receiver<AudioEvent>`（有界 channel，容量默认 `EVENT_CHANNEL_CAPACITY`）。`AudioEvent` 为：
  - `StateChanged(PlaybackStateSnapshot)`
  - `PositionTick { position_ms, at_unix_ms, epoch }`（控制线程按 `TICK_INTERVAL = 1000 ms` 节拍发出，注释已注明 "the Host throttles player:progress to 1 Hz"）
  - `TrackEnded { track_id, epoch }`
  - `Error(AudioError)`
  - `DeviceChanged { device_id, name }`
  - `Underrun { count_delta }`
- **内部状态**：`ControlState` 维护 `status: PlaybackStatus`、`buffering: bool`、`track_id`、`source_path`、`duration_ms`、`epoch`、`revision`、`error`、`target: ResumeTarget`、`last_intent`、`eof_epoch`、`awaiting_prepared_epoch` 等。Seek 采用 Epoch 切换 + 回调 ack（`CALLBACK_ACK_TIMEOUT = 50 ms`，超时降级为 Paused，不阻塞解码）。
- **单轨道语义**：引擎只支持单 deck（single deck）、`AudioSource::LocalFile`，**没有队列概念**。这是 M2-C 必须补足的层。

### 2.2 回调实时安全（M2-B.1，`stream.rs`）

`CallbackState` 采用预分配 SPSC 环（pending/retired）+ 固定溢出槽 + `held_new` 的所有权转移机制，退休路径无分配、无释放、无阻塞。审查确认：

- `try_retire` → 失败入 overflow；`drain_overflow` 只在控制线程回收空间；`adopt_pending` 在退休环与溢出都满时保留旧 consumer 并暂存新 consumer（`held_new`），保证 Epoch 隔离。
- 构造期一次性分配 `scratch`，不在回调路径分配。
- **未发现阻塞性问题**，M2-C 设计应保持该机制原样，不在回调路径引入任何新操作。

### 2.3 领域 DTO 现状（`crates/lyrion-core/src/types.rs`）

- `PlaybackStatus`（9 态）：`Idle / Loading / Ready / Playing / Paused / Seeking / Ended / Stopped / Error`。
- `PlaybackStateSnapshot`：已含 `status, buffering, track_id, position_ms, at_unix_ms, duration_ms, epoch, request_id, revision, volume, muted, output_device, error`。**`epoch` 与 `request_id` 字段已存在，可直接用于过期请求隔离。**
- `QueueSnapshot`：`revision, current_index, items(Vec<TrackSummary>), context, repeat, shuffle`。
- `RepeatMode`：`Off / All / One`；`PlaybackSettings` 已含 `repeat, shuffle, restore_queue_on_startup`。
- `TrackSummary` / `TrackDetail`：队列项可直接复用 `TrackSummary`；`TrackDetail` 含 `file_path`，加载播放需要文件路径。
- `ApiErrorCode`：已含完整 `Audio*` 错误码族（`AudioSourceNotFound / AudioUnsupportedFormat / AudioDecodeFailed / AudioSeekUnsupported / AudioDeviceUnavailable / AudioDeviceLost / AudioStreamError / AudioUnderrun / AudioCancelled / AudioInternal` 等）。

### 2.4 Tauri Host 现状（`src-tauri/src/lib.rs`）

- `AppState { db, log_dir, db_path, _log_guard }`，通过 `app.manage(state)` 托管。
- 现有 Command：`app_bootstrap / settings_get / library_list_roots / providers_list / diagnostics_get`，全部为薄封装，直接调用 `state.db`。
- `app_bootstrap` 已返回 `PlaybackStateSnapshot::idle(...)` 与 `QueueSnapshot::empty()`，但**尚未创建 AudioEngine**（`diagnostics_get` 中 audio 状态硬编码为 `"not_initialized"`）。
- 前端 `src/lib/ipc.ts` 已建立 `IpcBridge` 抽象 + 测试注入（`setIpcBridge`），新 Command 按同一模式扩展。

### 2.5 DB 现状（`crates/lyrion-db/src/`）

- `Db` 提供 `library_counts / root_count / list_provider_infos / list_roots / add_root / list_tracks_for_scan / apply_root_scan_outcome / upsert_scan_task / get_scan_task / latest_scan_task / load_settings / save_settings / backup_to / schema_version`。
- 曲目查询：`repo_provider.rs` 提供 `list_tracks_for_provider / get_track_detail`（`get_track_detail` 含 `file_path`）。**当前没有按"上下文（专辑/艺术家/播放列表/搜索）拉取曲目列表"的通用查询，也没有队列持久化表** —— 队列在 M2-C 为内存态，持久化属于后续阶段（见 OPEN_DECISIONS）。

### 2.6 审查发现的问题（记录，非阻塞）

1. **无输出设备列举接口**：引擎有 `set_output_device` 但没有 `list_output_devices`，前端设备选择器在 M2-C 无法获得候选设备列表（P1，见 OPEN_DECISIONS O-M2C-04）。
2. **`get_track_detail` 是否挂到 `Db` 公开面**：需确认 `Db` 是否暴露该方法（审查中 `repo_provider.rs` 存在该实现；M2-C 加载播放需要按 track_id 取 `file_path`，若未暴露则属小范围补齐，需在实施时确认）。
3. **恢复播放意图的语义**：引擎 `play()` 同时覆盖 `Ready→Playing` 与 `Paused→Playing`（Paused 时先检查预缓冲，不足则进入 buffering），前端"播放/恢复"的区分需要在 IPC 契约明确（见 OPEN_DECISIONS O-M2C-02）。

---

## 3. 总体架构

### 3.1 分层视图

```mermaid
flowchart TD
    UI["React 前端 (镜像状态)"]
    IPC["Tauri Commands / Events"]
    PS["PlayerService<br/>(M2-C 新增：队列 + 请求编排)"]
    AE["AudioEngine<br/>(M2-B/M2-B.1 既有：单轨道解码输出)"]
    DB[("SQLite (曲库)")]

    UI -->|invoke / listen| IPC
    IPC -->|薄封装: 校验→调用→映射错误| PS
    PS -->|AudioEngineHandle 命令<br/>load/play/pause/stop/seek/...| AE
    AE -->|AudioEvent 流| PS
    PS -->|player:* 事件| IPC
    PS -->|按 track_id 取 file_path<br/>（经 Db）| DB
    AE -.->|不接触| DB
    AE -.->|不接触| IPC
```

**关键约束**：`AudioEngine` 与 DB/IPC 完全隔离（虚线）；`PlayerService` 是唯一同时接触引擎与队列的层；Command 层不写业务逻辑。

### 3.2 新增 PlayerService 层（本设计核心决策）

**结论：必须新增 PlayerService。** 理由：

1. **职责缺口**：`AudioEngine` 是单轨道引擎，没有队列、repeat/shuffle、曲目解析（track_id → file_path）、请求去重等语义。若把这些逻辑塞进 Command 层，会违反"Command 不含复杂业务逻辑"的既有原则；若塞进 `AudioEngine`，会污染已验证的实时安全边界（引擎控制线程职责已满）。
2. **状态权威分离**：播放状态（`PlaybackStatus`、position、epoch）由引擎权威维护；**队列状态（顺序、current_index、repeat/shuffle、queue revision）由 PlayerService 权威维护**。两者通过事件汇合，PlayerService 负责把引擎事件翻译成前端可消费的完整视图。
3. **并发隔离**：引擎命令通道已串行化，但 PlayerService 的队列变更需要自己的串行化边界（见 §4.3），独立于引擎。

**PlayerService 职责清单**：

| 职责 | 说明 |
| --- | --- |
| 队列管理 | 持有当前队列（`Vec<TrackSummary>`）、`current_index`、`repeat`、`shuffle`、`queue_revision` |
| 命令编排 | 将 IPC 命令翻译为引擎命令 + 队列操作；保证"加载→播放"原子性（一次玩家意图只对应一个最终状态） |
| 曲目解析 | 按 `track_id` 经 `Db` 获取 `file_path`，构造 `AudioSource::LocalFile` |
| 事件翻译 | 消费 `AudioEvent`，输出 `player:*` Tauri 事件；维护 `request_id` 与 `revision` 单调递增 |
| 状态快照组装 | 合并引擎 `PlaybackStateSnapshot` 与队列快照，返回给 `player_get_state` 等命令 |
| 错误分类 | 区分状态变更错误（进入 `Error`）与反馈型错误（仅发事件，不改状态） |
| 进度节流 | 引擎已 1 Hz 发 `PositionTick`，PlayerService 直接转发为 `player:progress`（不额外节流） |
| 关闭协调 | 应用退出时先停引擎、再退出自身循环，保证无悬挂线程 |

**PlayerService 不做什么**：不做解码、不做音频输出、不直接读写 DB 队列表（M2-C 队列为内存态）、不直接发 Tauri 事件之外的任何 IPC。

### 3.3 模块布局（M2-C 实施建议）

```text
src-tauri/src/
  lib.rs                    # 注册新 Command；AppState 增加 PlayerService
  player/
    mod.rs                  # PlayerService / PlayerServiceHandle 公共面
    service.rs              # PlayerService 事件循环、队列状态、命令处理
    queue.rs                # 队列模型（顺序、current_index、repeat/shuffle、revision）
    errors.rs               # 播放命令错误 → ApiError 映射（可与 core 复用）
```

`lyrion-audio` 与 `lyrion-core` **不改动**（M2-C 不需要新增 DTO 之外的类型；如确需新增 DTO，需先经过依赖/契约评审）。

---

## 4. 关键设计决策

### 4.1 控制线程与事件循环模型

**决策：PlayerService 采用独立事件循环线程（`lyrion-player-loop`），与引擎控制线程一一对应、彼此隔离。**

- **PlayerService 持有**：
  - `AudioEngineHandle`（发命令）
  - `Receiver<AudioEvent>`（收引擎事件）
  - 队列状态（仅在自身线程内可变，无锁）
  - `Sender<PlayerCommand>` 供 Command 层投递请求
- **Command 层**（Tauri invoke，运行在 Tauri 异步运行时）：向 `PlayerServiceHandle` 投递 `PlayerCommand`，**同步等待结果**（内部用 one-shot reply，超时策略与引擎一致，建议 5 s；超时返回 `AudioInternal` 风格错误）。这样 Command 层仍保持薄封装，且队列操作天然串行。
- **为什么不用 `Mutex` 包队列**：Tauri Command 并发执行时，`Mutex` 方案容易在"命令校验→队列变更→引擎命令"之间出现交错，需要额外的锁粒度设计；独立事件循环线程把队列状态完全收敛到一个线程，与引擎"控制线程串行"的模式一致，可测试性更好（可用假引擎注入做确定性测试）。

**时序约束**：
- 引擎命令 ack 是同步等待（最长 5 s），PlayerService 事件循环在等待 ack 期间**不处理新命令**（队列命令在 `PlayerCommand` 通道排队）。这保证"一次意图一个最终状态"，避免快速连点导致命令交错。
- 引擎事件（`AudioEvent`）由 PlayerService 在事件循环中 `try_recv` 处理；`StateChanged`/`TrackEnded` 等会驱动队列状态（如 `TrackEnded` 触发 `next` 决策）。

### 4.2 状态权威与快照组装

- **播放状态**：引擎 `ControlState.status/position/epoch` 为权威；`PlaybackStateSnapshot` 由引擎 `publish_state()` 写入 `RwLock`，PlayerService 通过 `handle.snapshot()` 读取并附加自己的 `request_id`（引擎 snapshot 中已有 `request_id` 字段，PlayerService 负责赋值/递增，见 §4.3）。
- **队列状态**：PlayerService 为权威，产出 `QueueSnapshot`。
- **组合视图**：`player_get_state` 返回 `PlayerStateView = { playback: PlaybackStateSnapshot, queue: QueueSnapshot }`（新 DTO，纯组合，不含业务逻辑；需按契约评审流程新增）。

### 4.3 并发控制与过期请求隔离（RequestId / Epoch）

现有 `PlaybackStateSnapshot` 已带 `epoch` 与 `request_id`，设计如下：

1. **`epoch`**：由引擎在每次 `Load`/Seek 切换时递增（引擎已实现 `next_epoch()`）。代表"当前音频数据所属世代"。**任何事件/快照携带的 epoch 若小于前端当前已知 epoch，视为过期，前端应丢弃。**
2. **`request_id`**：由 PlayerService 为每次"用户意图命令"（load/play/pause/stop/seek/next/previous/set_repeat/set_shuffle）分配单调递增的 `u64`。规则：
   - 命令 ack 与随后产生的 `StateChanged` 事件携带该 `request_id`；
   - 前端以 `request_id` 标记"这是哪次操作的结果"，收到携带更旧 `request_id` 的事件时丢弃（防乱序/迟到事件污染 UI）。
   - 引擎内部产生的事件（`PositionTick`、`TrackEnded`、`Underrun`）沿用引擎 epoch，`request_id` 可为 0 或由 PlayerService 补齐为"最近一次意图的 request_id"（推荐补齐，保证前端判定一致）。
3. **`revision`**：引擎 snapshot 已有 `revision`（每次状态发布递增）；队列 snapshot 有 `queue_revision`。两者共同构成前端"事件新鲜度"判断。

**不引入**：请求去重表、命令队列持久化等重机制。M2-C 的并发控制以"串行事件循环 + request_id/epoch 标记"为限。

### 4.4 队列设计（内存态）

队列模型（M2-C 为内存态，持久化见 OPEN_DECISIONS）：

- **结构**：`Vec<TrackSummary>` + `current_index: Option<u32>` + `repeat: RepeatMode` + `shuffle: bool` + `revision: u64`。
- **加载**：`player_load` 接受 `track_id`（+可选 `start_ms`、`autoplay`）。PlayerService：
  1. 校验 track 存在且 `availability == playable`（经 `Db` 查询，失败返回 `NotFound`/`Conflict`）；
  2. 取 `file_path`，构造 `AudioSource::LocalFile`；
  3. 调用引擎 `load(...)`；成功则 `current_index` 指向该曲，队列可为单曲或既有队列（见加载语义决策）。
- **Next/Previous**：由 `repeat`/`shuffle` 决定：
  - `Repeat::Off`：到队尾停止（Next 到末尾 → `Ended`/`Stopped`，不循环）；Previous 到队首停止。
  - `Repeat::All`：到队尾回到队首。
  - `Repeat::One`：结束后重播当前曲。
  - `Shuffle`：M2-C 采用**固定乱序序列**（加载队列时一次性生成随机顺序，Next/Previous 在该序列上移动），不做"每次 Next 重新随机"（避免跳变感；重新随机策略见 OPEN_DECISIONS O-M2C-06）。
- **空队列**：`player_next/previous` 在空队列或越界时返回 `NotFound` 或幂等成功（契约见 IPC 文档，推荐返回 `NotFound` 并附明确错误码，避免静默）。
- **当前曲被删除/缺失**：播放中曲目文件消失属引擎 `AudioSourceNotFound` 错误路径；PlayerService 收到引擎 `Error` 事件后进入 `Error` 态并停止推进队列，前端提示后由用户决定 Next/重新加载（不做自动跳曲，避免"静默切歌"）。

### 4.5 进度事件设计

- 引擎已按 `TICK_INTERVAL = 1000 ms` 发 `PositionTick`。PlayerService 直接转发为 `player:progress`，**不增加频率**。
- 事件载荷：`position_ms, at_unix_ms, epoch, duration_ms, track_id`（duration/track_id 由 PlayerService 从快照补充，避免前端自行解析）。
- **前端本地插值**：前端在两次事件间用 `at_unix_ms` 与 `position_ms` 线性插值显示进度条；**不得**用前端计时替代权威位置。
- **Seek 即时同步**：seek 命令 ack 返回的快照即包含新位置，前端收到后立即刷新（不等下一个 1 Hz tick）。
- **暂停/缓冲/停止**：引擎在这些状态下时钟冻结，`PositionTick` 位置不再前进；前端插值自然停止，无需额外事件。
- **无旧曲污染**：引擎 Epoch 机制保证旧 PCM 不进入新 Epoch；事件携带 `epoch`，前端丢弃过期 epoch 的进度。

### 4.6 错误处理分类

| 类别 | 错误 | 处理 |
| --- | --- | --- |
| 状态变更（进入 `Error`） | `AudioSourceNotFound`、`AudioUnsupportedFormat`、`AudioDecodeFailed`、`AudioDeviceUnavailable`、`AudioDeviceLost`、`AudioStreamError`（不可恢复时） | PlayerService 置 `Error` 态，发 `player:error` 事件 + 状态事件；停止队列推进 |
| 反馈型（不改状态） | `AudioUnderrun`、`AudioSeekUnsupported`（单次 seek 失败可重试）、`AudioInternal`（命令超时） | 发 `player:error` 事件，状态保持/回退到调用前，由前端决定重试 |
| 请求级（命令直接返回） | `Validation`、`NotFound`、`Conflict`、`AudioCancelled` | Command 返回 `ApiError`，不产生状态事件（若已有状态则保持） |

**设备错误**：`AudioDeviceLost` 时引擎内部会尝试一次自动恢复（`DEFAULT_RECOVERY_BACKOFF_MS = 400 ms`）；PlayerService 在恢复成功时收到 `StateChanged` 恢复播放，失败则收到 `Error` 事件进入 `Error` 态。前端应展示"设备错误"并提供重试/切换设备入口。

### 4.7 与既有约束的符合性

- ✅ 音频回调线程不触碰 DB/IPC/网络：PlayerService 事件循环是独立线程，引擎事件经 channel 传递，回调线程零改动。
- ✅ Command 无复杂业务逻辑：Command 只做参数校验与 PlayerService 调用。
- ✅ 前端无状态库：前端仅监听事件 + 调用命令，本地状态为镜像。
- ✅ 不新增依赖：PlayerService 仅用现有 crate（`tauri`、`lyrion-audio`、`lyrion-core`、`lyrion-db`、`crossbeam-channel`）。
- ✅ 不修改 M2-B.1 回调核心：本设计不触碰 `stream.rs` 实时路径。

---

## 5. M2-C 实施顺序建议

按"先打通、再完善"的顺序，每步可独立测试：

1. **P1：PlayerService 骨架 + 引擎接入**
   - 新建 `src-tauri/src/player/`，实现事件循环、`PlayerCommand` 通道、`AudioEngine` 创建/关闭（在 `AppState` 中持有）。
   - 打通 `player_get_state`（返回引擎 idle 快照 + 空队列）与 `player_load`（单曲加载，`autoplay` 走引擎 `Load`）。
   - 验收：能加载本地曲目并收到 `StateChanged`/`PositionTick` 事件。
2. **P2：播放控制命令**
   - `player_play / player_pause / player_stop / player_seek / player_set_volume / player_set_muted`。
   - 验收：完整播放-暂停-恢复-停止-seek 链路，事件与快照一致，request_id 正确递增。
3. **P3：队列与导航**
   - 队列加载（多曲上下文）、`player_next / player_previous`、`player_get_queue`、repeat/shuffle 设置。
   - 验收：队列推进、循环/单曲/乱序行为符合 §4.4，`TrackEnded` 自动触发 Next 决策。
4. **P4：错误与设备事件贯通**
   - `player:error`、`player:device`、`player:track-ended` 事件完整对接；错误分类落地。
   - 验收：构造缺失文件/损坏文件场景，事件与状态正确。
5. **P5：收尾**
   - 全量契约测试（前端 `mockIpc` + Rust 单测）、`app_bootstrap` 集成 player 状态、更新 `diagnostics_get` 的 audio 状态为真实值。

**每步的测试要求**：Rust 侧为 PlayerService 单元测试（注入假引擎/假事件）；前端侧为 `ipc.ts` bridge 契约测试；不引入新的测试框架（沿用 Vitest + Testing Library，M1 已批准）。

---

## 6. 风险与缓解

| 风险 | 影响 | 缓解 |
| --- | --- | --- |
| 引擎命令 ack 最长 5 s，PlayerService 等待期间不处理新命令 | 快速连点时命令排队，用户感知延迟 | 命令通道有界；前端在等待期间禁用重复触发；ack 超时有明确错误码 |
| 队列为内存态，重启丢失 | 与 `restore_queue_on_startup` 设置的预期不符 | 明确记录为 M2-C 范围外，持久化列入后续阶段（OPEN_DECISIONS O-M2C-05） |
| 设备切换期间播放状态不确定 | 状态抖动 | 复用引擎 `SetOutputDevice` 的 ResumeTarget 机制，PlayerService 透传并依赖引擎 `StateChanged` 收敛 |
| `request_id`/`epoch` 语义在前端落地不一致 | 过期事件污染 UI | 契约文档明确字段语义与丢弃规则；前端契约测试覆盖乱序/迟到事件 |
| PlayerService 事件循环与 Tauri 退出时序 | 悬挂线程/退出卡顿 | 复用引擎 shutdown 模式：先停引擎（`Shutdown` + 等待），再停 PlayerService 循环，均有超时 detach |

---

## 7. 结论

当前 `AudioEngine` 已具备 M2-C 所需的全部底层能力（命令、事件、状态、Epoch、错误码），领域 DTO（`PlaybackStateSnapshot`/`QueueSnapshot`/`PlaybackStatus`）已具备队列与请求隔离所需的字段，**不需要改造引擎或新增领域依赖**。

本设计新增一个 **PlayerService 层**作为 M2-C 的核心，负责队列、请求编排、事件翻译与错误分类，采用独立事件循环线程与引擎控制线程隔离，保持 M2-B.1 回调实时安全边界不变。该设计满足全部既有架构约束，**具备进入 M2-C 编码的条件**；启动编码前需先由负责人确认 `M2C_OPEN_DECISIONS.md` 中的 P0 项。
