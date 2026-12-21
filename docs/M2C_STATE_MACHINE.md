# Lyrion M2-C — 播放状态机

> 阶段：M2-C 架构设计（状态机设计，不实现）
> 依据：`crates/lyrion-audio/src/engine.rs` 中 `ControlState` 的实际状态维护逻辑、`crates/lyrion-core/src/types.rs` 的 `PlaybackStatus`
> 配套文档：`M2C_ARCHITECTURE_DESIGN.md`、`M2C_IPC_CONTRACT.md`

---

## 1. 状态定义

沿用引擎既有 9 态 `PlaybackStatus`（**不新增、不重命名**）：

| 状态 | 含义 | 引擎内实际语义 |
| --- | --- | --- |
| `Idle` | 初始/空闲，无曲目 | 引擎启动后的默认态，未加载任何曲目 |
| `Loading` | 正在加载/探测/预缓冲 | `handle_load` 启动解码 epoch 后、`on_prepared` 前 |
| `Ready` | 已加载，等待播放 | `on_prepared` 且 `autoplay=false` 时；可接受 `play` |
| `Playing` | 正在播放 | 时钟推进中；可能叠加 `buffering=true`（预缓冲不足，输出静音但逻辑在播放） |
| `Paused` | 已暂停 | 时钟冻结；`play` 可恢复（恢复时可能先进入 buffering） |
| `Seeking` | 正在跳转 | seek 的 Epoch 切换 + 回调 ack 等待期（最长 50 ms，超时降级 Paused） |
| `Ended` | 曲目自然结束 | `on_decoder_eof` 且队列不自动续播时；等待用户 Next/重新加载 |
| `Stopped` | 已停止 | `handle_stop` 后；位置重置，曲目保留可再播放 |
| `Error` | 错误态 | 加载失败/解码失败/设备不可用等不可恢复错误 |

**关键说明：`buffering` 不是独立状态，而是 `Playing` 上的布尔维度**（引擎快照 `PlaybackStateSnapshot.buffering` 字段）。前端可展示为"缓冲中"，但权威状态仍是 `playing`。

**状态权威**：`Idle/Loading/Ready/Playing/Paused/Seeking/Ended/Stopped/Error` 由 **AudioEngine 控制线程**权威维护（`ControlState.status`）；**队列状态（current_index/repeat/shuffle/queue_revision）由 PlayerService 权威维护**。前端仅为镜像，不产生权威状态。

---

## 2. 状态转换图

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Loading: player_load
    Loading --> Ready: 解码完成(autoplay=false)
    Loading --> Playing: 解码完成(autoplay=true)
    Loading --> Error: 文件缺失/格式不支持/解码失败
    Ready --> Playing: player_play
    Playing --> Paused: player_pause
    Paused --> Playing: player_play(预缓冲充足)\n或经 buffering
    Playing --> Seeking: player_seek
    Paused --> Seeking: player_seek
    Seeking --> Playing: seek 完成且保持播放
    Seeking --> Paused: seek 完成(原暂停) 或 ack 超时降级
    Playing --> Ended: 曲目自然结束
    Paused --> Ended: 曲目已结束但未消费
    Ready --> Ended: 曲目已结束但未消费
    Playing --> Stopped: player_stop
    Paused --> Stopped: player_stop
    Seeking --> Stopped: player_stop
    Ready --> Stopped: player_stop
    Ended --> Stopped: player_stop
    Loading --> Stopped: player_stop(取消加载)
    Idle --> Stopped: player_stop(幂等)
    Stopped --> Ready: player_load(同曲)
    Stopped --> Loading: player_load(新曲)
    Ended --> Loading: player_load / player_next / player_previous
    Playing --> Loading: player_load(切歌)
    Paused --> Loading: player_load(切歌)
    Stopped --> Loading: player_load(切歌)
    Idle --> Loading: player_load
    Error --> Idle: 重新加载/重新启动后加载
    Error --> Loading: player_load(用户重试)
    Error --> Stopped: player_stop(尽力停止)
    Error --> Paused: 设备恢复成功(自动恢复路径)
    Playing --> Error: 设备丢失且恢复失败
    Paused --> Error: 设备丢失且恢复失败
    Seeking --> Error: 设备丢失且恢复失败
    Loading --> Error: 设备打开失败
```

> 图中省略了"幂等自环"（如 `Playing --play--> Playing`、`Paused --pause--> Paused`），实际实现为幂等成功。

---

## 3. 转换表（权威规则）

| # | 从 | 到 | 触发 | 引擎实际行为（代码依据） | 命令层/PlayerService 处理 |
| --- | --- | --- | --- | --- | --- |
| 1 | Idle | Loading | `player_load` | `handle_load`：取消旧 epoch → `next_epoch()` → 校验文件存在 → 启动解码 epoch，状态置 `Loading` | PlayerService 解析 track_id → file_path，调引擎 `load`；失败直接返回错误 |
| 2 | Loading | Ready | 解码完成 + `autoplay=false` | `on_prepared`：`target=Ready`，状态 `Ready`，发布快照 | 命令 ack 返回 `Ready` 快照 |
| 3 | Loading | Playing | 解码完成 + `autoplay=true` | `on_prepared`：`target=Playing`，启动时钟推进，状态 `Playing` | 命令 ack 返回 `Playing` 快照 |
| 4 | Loading | Error | 文件缺失/格式不支持/解码失败/设备打开失败 | `handle_load` 中文件检查失败 → `enter_error`；`on_decoder_failed` → `enter_error` | 命令返回 `AUDIO_*` 错误；状态事件为 `Error` |
| 5 | Ready | Playing | `player_play` | `handle_play`：`Ready → Playing`，时钟开始推进 | ack 返回 `Playing` 快照 |
| 6 | Playing | Paused | `player_pause` | `handle_pause`：时钟冻结、输出静音，状态 `Paused` | ack 返回 `Paused` 快照 |
| 7 | Paused | Playing | `player_play` | `handle_play`：检查预缓冲；充足 → 直接 `Playing`；不足 → `Playing + buffering=true`（静音直到预缓冲达标） | ack 返回快照，前端注意 `buffering` |
| 8 | Playing/Paused | Seeking | `player_seek` | `handle_seek`：记录 `seek_previous_position_ms` → 预检（`preflight_seek`）→ 切换 Epoch → 等待回调 ack（`CALLBACK_ACK_TIMEOUT=50ms`） | ack 返回 seek 后快照；seek 期间新 play/pause 命令**排队不执行** |
| 9 | Seeking | Playing | seek 完成且原为 Playing | `on_prepared`（seek 路径）：保持 `target=Playing`，时钟从目标位置继续 | 无需额外命令 |
| 10 | Seeking | Paused | seek 完成且原为 Paused，或 ack 超时降级 | ack 超时（`check_callback_ack_timeout`）：冻结时钟、输出静音、置 `Paused` | 快照体现降级；前端可提示"跳转后暂停，可再播放" |
| 11 | Playing | Ended | 曲目自然结束 | `on_decoder_eof`：`eof_epoch` 标记，状态 `Ended`（队列自动续播时直接转 Loading 播放下一首，不暴露 Ended） | PlayerService 收到 `TrackEnded` → 按 repeat/shuffle 决策：续播（转 Loading→Playing）或停止（暴露 `Ended`） |
| 12 | Playing/Paused/Ready/Seeking/Loading | Stopped | `player_stop` | `handle_stop`：停止播放、取消解码、重置位置，状态 `Stopped`（`Loading` 中 stop 会取消加载） | ack 返回 `Stopped` 快照；队列 `currentIndex` 保留 |
| 13 | 任意 | Loading | `player_load`（切歌） | `handle_load`：取消当前 epoch → 新 Epoch | PlayerService 更新队列并调引擎 `load` |
| 14 | Stopped/Ended | Loading | `player_next/player_previous` 或 `player_load` | 同 #13 | 队列推进后调引擎 `load` |
| 15 | Error | Loading | `player_load`（用户重试） | `handle_load` 从 Error 恢复：重置错误、重新走加载 | 命令成功则状态离开 Error |
| 16 | Error | Paused | 设备自动恢复成功 | `handle_stream_fault`：恢复成功 → 按 `ResumeTarget` 恢复（可能 `Playing`/`Paused`） | 事件驱动，前端无需命令 |
| 17 | Playing/Paused/Seeking | Error | 设备丢失且自动恢复失败 | `handle_stream_fault`：恢复失败 → `enter_error` | `player:error` + `player:state(Error)` |
| 18 | Error | Stopped | `player_stop` | 尽力停止：关闭后端、取消解码，置 `Stopped` | ack 返回快照 |

**幂等规则**：`Playing` 时 `player_play`、`Paused/Idle/Stopped/Ended` 时 `player_pause`、`Idle/Stopped` 时 `player_stop` 均为幂等成功（引擎直接返回 Ok，不产生状态事件）。

**非法操作规则**：`Idle/Stopped/Ended/Error` 时 `player_play`（未加载曲目）返回 `VALIDATION`，提示先 `player_load`。

---

## 4. AudioEngine 与 PlayerService 的分工

| 维度 | AudioEngine（控制线程） | PlayerService（事件循环线程） |
| --- | --- | --- |
| 权威状态 | `PlaybackStatus`、`position`、`epoch`、`buffering`、`duration`、`volume/muted`、`error` | 队列顺序、`current_index`、`repeat`、`shuffle`、`queue_revision`、`request_id` 分配 |
| 转换决策 | 引擎内部状态转换（见 §3 表"引擎实际行为"） | 队列推进决策（`TrackEnded` → next/previous/停止）、`player_next/previous` 的队列导航 |
| 事件 | 产出 `AudioEvent`（`StateChanged/PositionTick/TrackEnded/Error/DeviceChanged/Underrun`） | 消费 `AudioEvent` → 产出 `player:*` 事件；`TrackEnded` 触发队列决策后调引擎 `load` |
| 命令执行 | 串行执行引擎命令并 ack | 串行执行玩家命令（含引擎命令编排），串行处理队列变更 |
| 失败处理 | 引擎级错误（解码/设备/流） | 命令级校验、错误分类、重试建议 |

**冲突点与解决**：

1. **`TrackEnded` 的自动续播**：引擎只发 `TrackEnded` 事件，不负责"下一首"。PlayerService 收到后决定：续播则调 `player_load`（新 Epoch），否则暴露 `Ended` 状态。**引擎不会在 `Ended` 上自动加载**，避免引擎层出现队列语义。
2. **`player_next` 与 `TrackEnded` 同时到达**：两者都走 PlayerService 事件循环串行处理，天然互斥。若 `TrackEnded` 的自动续播已推进队列，随后到达的 `player_next` 会基于最新队列再推进一步（用户主动 Next 覆盖自动行为，语义明确）。
3. **seek 期间到达 play/pause**：引擎控制线程在 seek 的 Epoch 切换期间不处理新命令（命令在通道排队），`player_play/pause` 在 PlayerService 侧同样排队，seek 完成后按序执行，无状态交错。

---

## 5. 快速操作与并发时序

### 5.1 快速连续点击 Play/Pause

```mermaid
sequenceDiagram
    participant U as 前端
    participant C as Command 层
    participant P as PlayerService
    participant E as AudioEngine

    U->>C: player_play (点击1)
    C->>P: PlayerCommand::Play
    P->>E: play()
    E-->>P: ack (Playing)
    P-->>C: Playing 快照
    C-->>U: Playing
    U->>C: player_pause (点击2)
    C->>P: PlayerCommand::Pause
    P->>E: pause()
    E-->>P: ack (Paused)
    P-->>C: Paused 快照
    C-->>U: Paused
```

**规则**：命令经 PlayerService 串行执行，点击 2 在点击 1 完成后才执行，**不会出现"播放与暂停交错"**。前端在等待 ack 期间应禁用重复触发，避免无谓排队。

### 5.2 加载中再次加载（切歌）

```mermaid
sequenceDiagram
    participant U as 前端
    participant C as Command 层
    participant P as PlayerService
    participant E as AudioEngine

    U->>C: player_load(曲目A)
    C->>P: PlayerCommand::Load(A)
    P->>E: load(A)
    E->>E: 状态 Loading，启动解码 A
    U->>C: player_load(曲目B)
    C->>P: PlayerCommand::Load(B)
    Note over P: Load(B) 在通道排队，等 Load(A) ack
    E-->>P: ack (Loading，A 解码中)
    P-->>C: A 的加载 ack（Loading）
    C-->>U: A 加载中快照
    P->>E: load(B)
    E->>E: 取消 A epoch → 新 Epoch，状态 Loading
    Note over E: 旧 A 的 PCM 因 Epoch 隔离不再进入输出
    E-->>P: ack
    P-->>C: B 的加载结果
```

**规则**：`player_load` 的引擎语义是"新 Load 总是取消上一个 Epoch"（`handle_load` 中 `stop_decoder_join + next_epoch`），因此快速切歌安全，旧曲音频立即静音。**排队期间前端仍看到上一操作的中间快照**，属预期；最终以最后一次 ack 为准。

### 5.3 停止正在加载的曲目

```mermaid
sequenceDiagram
    participant U as 前端
    participant C as Command 层
    participant P as PlayerService
    participant E as AudioEngine

    U->>C: player_load(曲目A)
    C->>P: PlayerCommand::Load(A)
    P->>E: load(A)
    E->>E: Loading，解码 A
    U->>C: player_stop
    C->>P: PlayerCommand::Stop
    Note over P: Stop 排队，等 Load ack
    E-->>P: ack (Loading)
    P->>E: stop()
    E->>E: 取消解码，状态 Stopped
    E-->>P: ack (Stopped)
    P-->>C: Stopped 快照
```

**规则**：`player_stop` 在 `Loading` 上生效（引擎 `handle_stop` 处理 `Loading` 状态：取消解码、置 `Stopped`）。若解码已完成进入 `Ready/Playing`，stop 同样生效。**stop 不等待解码完成，直接取消**。

### 5.4 快速连续 Seek

```mermaid
sequenceDiagram
    participant U as 前端
    participant C as Command 层
    participant P as PlayerService
    participant E as AudioEngine

    U->>C: player_seek(10s)
    C->>P: PlayerCommand::Seek(10s)
    P->>E: seek(10s)
    E->>E: 状态 Seeking，Epoch 切换，等回调 ack
    U->>C: player_seek(20s)
    C->>P: PlayerCommand::Seek(20s)
    Note over P: 排队，等前一次 seek ack
    E-->>P: ack (Seeking→Playing, 位置10s)
    P-->>C: 10s 快照
    P->>E: seek(20s)
    E->>E: Seeking→Epoch 切换
    E-->>P: ack (位置20s)
    P-->>C: 20s 快照
```

**规则**：seek 在引擎内串行，第二次 seek 基于第一次完成后的状态执行，**不会出现两个 Epoch 交错**。前端可立即用每次 ack 的快照刷新进度条（seek 即时同步）。ack 超时（5 s）返回 `AUDIO_INTERNAL`，前端可重试。

### 5.5 迟到的解码结果（on_prepared 晚于命令 ack）

```mermaid
sequenceDiagram
    participant U as 前端
    participant C as Command 层
    participant P as PlayerService
    participant E as AudioEngine

    U->>C: player_load(曲目A, autoplay=true)
    C->>P: PlayerCommand::Load(A)
    P->>E: load(A)
    E->>E: 进入 Loading，开始解码（耗时可能 > 0）
    Note over E: 命令 ack 只表示"已接受并启动加载"，<br/>不代表解码完成
    E-->>P: ack (Loading)
    P-->>C: Loading 快照（requestId=R1）
    C-->>U: Loading
    Note over E: 解码完成
    E-->>P: StateChanged(Playing, epoch=E2, requestId=R1)
    P-->>U: player:state (Playing, requestId=R1)
```

**规则**：`player_load` 的 ack 语义是**"加载已启动"**，解码完成通过 `player:state` 事件异步到达。前端必须用 `requestId`/`epoch` 判定事件新鲜度，不能把 ack 当作最终播放状态。

### 5.6 过期事件（旧 epoch 的进度）

```mermaid
sequenceDiagram
    participant U as 前端
    participant P as PlayerService
    participant E as AudioEngine

    Note over E: 曲目A 播放中，epoch=5
    E-->>P: PositionTick(A, epoch=5, pos=10s)
    P-->>U: player:progress(epoch=5, pos=10s)
    Note over E: 用户 seek 到 20s，epoch=6
    E-->>P: PositionTick(A, epoch=5, pos=12s)  （迟到/乱序）
    P-->>U: player:progress(epoch=5, pos=12s)
    Note over U: 前端判定 epoch=5 < 已知 epoch=6 → 丢弃
    U-->>U: 忽略该事件，保持 20s 视图
```

**规则**：前端在事件监听层应用 §4 IPC 契约规则：丢弃 `epoch` 小于已知值的任意事件；同一 `epoch` 下丢弃 `revision` 更小的 `player:state` 快照；`requestId` 仅用于关联操作，不作为全局新鲜度闸门。后端保证旧 epoch 事件保留原 `requestId`，不会被重标为新请求。

---

## 6. 恢复与退出

### 6.1 设备丢失与恢复

- 引擎检测到流故障（`handle_stream_fault`）：先按 `DEFAULT_RECOVERY_BACKOFF_MS = 400 ms` 退避，尝试一次自动恢复（重开后端，按 `ResumeTarget` 恢复播放）。
- **恢复成功**：状态经 `StateChanged` 收敛回 `Playing/Paused`，发 `player:device` 事件；前端无需操作。
- **恢复失败**：`enter_error` → `Error` 态，发 `player:error`（`AUDIO_DEVICE_LOST`/`AUDIO_STREAM_ERROR`）+ `player:state(Error)`；前端提示并让用户选择重试/切换设备。
- **用户切换设备**：`player_set_output_device` 走引擎 `ResumeTarget` 恢复逻辑，状态可能短暂变化后由事件收敛。

### 6.2 应用退出

```mermaid
sequenceDiagram
    participant App as Tauri 应用
    participant P as PlayerService
    participant L as PlayerService 事件循环
    participant E as AudioEngine

    App->>P: PlayerService::shutdown()
    P->>P: shutdown_flag = true
    P->>L: try_send(Shutdown) 非阻塞引导（通道满也可忽略）
    Note over L: 循环每轮检查 shutdown_flag；<br/>若正在等引擎命令 ack，最多 5 s 返回
    L-->>P: loop_done 完成信号（≤ 6 s 等待）
    P->>L: join()（收到完成信号后）
    P->>E: AudioEngine::shutdown()
    E-->>P: 引擎控制线程退出（≤1500 ms，超时 detach）
    App->>App: 正常退出
```

**规则（M2-C.1 修订）**：

1. 先通过共享原子 `shutdown_flag` 标记退出，并用**非阻塞** `try_send(Shutdown)` 引导；即使命令通道已满，循环也会在下一轮检查中退出，不会无限等待发送。
2. `PlayerService` 最多等待 `PLAYER_LOOP_SHUTDOWN_TIMEOUT = 6 s` 的循环完成信号（覆盖一次在途引擎命令 ack 的 5 s 超时 + 200 ms tick）；收到后正常 `join()`；仅在超时警告后 detach，并仍会调用 `AudioEngine::shutdown()` 释放音频设备。
3. 循环退出后调用 `AudioEngine::shutdown()`；引擎自身有界等待（命令 ack 超时最多 5 s + 控制线程退出等待 1.5 s，超时才 detach）。
4. 命令层 `dispatch` 使用有界 `send_timeout(COMMAND_SEND_TIMEOUT = 500 ms)`，通道满时快速返回 `AUDIO_INTERNAL`，不会无限阻塞调用方。
5. 退出最长等待：正常情况 < 1 s；理论上界约为循环等待 6 s + 引擎关闭 ≤ 6.5 s（极端情况下）。

---

## 7. 前端状态使用规则

1. 前端只维护**镜像状态**：以 `player_get_state` 的 `PlayerStateView` 为基线，`player:*` 事件增量更新。
2. **位置权威在 Rust**：进度条用事件 `positionMs/atUnixMs` 插值，禁止前端自建计时器推算位置。
3. **新鲜度过滤**：按 §4 IPC 契约的 `epoch/requestId/revision` 规则在事件监听层统一过滤。
4. **状态驱动 UI**：`status` + `buffering` 决定控件可用性（如 `Idle/Stopped/Error` 时禁用播放按钮，`Loading/Seeking` 时禁用 seek 等）。
5. **错误展示**：`player:error` 按 `code/retryable` 分类展示；状态变更类错误后等待 `player:state` 收敛，反馈型错误不改变 UI 状态。

---

## 8. 状态机设计结论

- 复用引擎既有 9 态与 `buffering` 布尔维度，**无状态语义冲突、无新增状态**。
- 引擎与 PlayerService 的分工清晰：引擎管"音频生命周期状态"，PlayerService 管"队列生命周期"，通过事件汇合，无重叠职责。
- 快速操作（连点、切歌、stop、连续 seek）均由**串行命令通道 + Epoch 机制**保证正确性，时序示例已覆盖任务要求的 7 类压力场景。
- 迟到事件与过期事件通过 `epoch/requestId/revision` 在前端统一过滤，无旧曲污染风险。
- **状态机设计具备进入 M2-C 编码的条件**，需与 P0 开放决策（见 `M2C_OPEN_DECISIONS.md`）一并确认。

---

## 9. M2-C.1 修订说明（缺陷修复后）

1. **队列真正接通**：新增 `player_set_queue` 作为多曲目队列入口（解析全部曲目→替换队列→设置 `currentIndex=startIndex`→加载起始曲目）；`player_next`/`player_previous`/`TrackEnded` 自动续播均基于真实队列。`player_load` 在队列内时移动 `currentIndex`，队列外时替换为单曲队列（`context.type = "single"`），保证队列快照始终与当前曲目一致。
2. **Shuffle 索引语义**：`currentIndex` 始终是 `items` 中的原始曲目索引；开启/关闭 Shuffle 不改变当前曲目身份，Next/Previous 按固定乱序序列在 `repeat` 规则下导航，关闭后恢复原始顺序。
3. **事件归因**：引擎事件不再使用全局最新 `requestId`。同步命令产生的事件归因到该命令的 `requestId`；异步事件按 `epoch → requestId` 归属表归因；旧 epoch 事件保留原 `requestId`。`requestId` 只为播放影响命令递增，纯队列操作（`set_repeat`/`set_shuffle`）不递增。
4. **退出流程**：`PlayerService` 先停自身事件循环（共享退出标志 + 非阻塞引导 + 6 s 有界等待 + 完成后 join），再停引擎（引擎自身有界等待）。命令通道满时不再阻塞退出。
