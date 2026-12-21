# Lyrion M2-C — IPC 契约

> 阶段：M2-C 架构设计（契约设计，不实现）
> 依据：现有 `TAURI_API_CONTRACT.md` 约定、`crates/lyrion-core/src/types.rs` 与 `error.rs` 实际定义
> 配套文档：`M2C_ARCHITECTURE_DESIGN.md`、`M2C_STATE_MACHINE.md`

---

## 1. 通用约定

| 约定 | 规则 |
| --- | --- |
| 命名 | Rust 侧 Command/函数 **snake_case**；JSON 字段与事件载荷 **camelCase**（沿用 `#[serde(rename_all = "camelCase")]`） |
| 枚举值 | `PlaybackStatus` / `RepeatMode` / `QueueContextType` 等沿用现有 **lowercase** 字符串（如 `"playing"`、`"all"`、`"library"`），不新增变体 |
| ID | 一律 `string`（`type Id = String`），不使用数字 ID 混用 |
| 时间 | Unix 毫秒（`i64` / `u64`），字段名 `atUnixMs`、`positionMs`、`durationMs`、`startMs`，不混用秒/毫秒 |
| 错误 | 所有 Command 失败返回 `ApiError`（`code/message/retryable/details`），沿用 `ApiErrorCode` 现有值；**不新增 M2-C 专属错误码**（复用 `Validation/NotFound/Conflict/Audio*` 族） |
| 阻塞语义 | 所有 Command 为**同步等待 PlayerService ack**（内部 5 s 超时）；超时返回 `AUDIO_INTERNAL`。前端不得在等待期间重复触发同义命令 |
| 事件 | 统一前缀 `player:`，载荷为 JSON 对象；事件不承诺严格顺序，前端以 `epoch`/`requestId`/`revision` 做新鲜度判定 |
| 版本 | 本契约在现有 `IPC_CONTRACT_VERSION = 1` 基础上**增量扩展**；新增 Command/Event 不改变既有字段，M2-C 完成时评估是否升版本 |

**既有 M1 Command（不变）**：`app_bootstrap`、`settings_get`、`library_list_roots`、`providers_list`、`diagnostics_get`。

**M2-C 对 `app_bootstrap` 的唯一变化**：返回的 `player` 字段由"始终 idle 快照"改为**真实引擎快照**（首次启动为 idle，之后反映当前播放状态）；`queue` 字段返回 PlayerService 当前队列快照。字段结构不变。

---

## 2. 新增 Commands

所有 Command 均为薄封装：参数校验 → 调用 PlayerService → 映射 `AudioError`/内部错误为 `ApiError`。

### 2.1 状态与队列查询

#### `player_get_state`

- **入参**：无
- **返回**：`PlayerStateView`
- **语义**：返回当前播放状态 + 队列快照的权威组合视图。前端启动/唤醒/重连时调用，作为事件流的基线。
- **错误**：内部错误 `INTERNAL`（理论上仅当 PlayerService 未就绪时发生，正常启动后始终可用）。

```json
{
  "playback": {
    "status": "playing",
    "buffering": false,
    "trackId": "trk_01",
    "positionMs": 42000,
    "atUnixMs": 1770000000000,
    "durationMs": 215000,
    "epoch": 3,
    "requestId": 17,
    "revision": 42,
    "volume": 0.8,
    "muted": false,
    "outputDevice": { "id": "speaker-1", "name": "Speakers" },
    "error": null
  },
  "queue": {
    "revision": 5,
    "currentIndex": 2,
    "items": [ { "id": "trk_01", "title": "A", "artistDisplay": "X", "durationMs": 215000, "availability": "playable", "isLocal": true, "...": "TrackSummary 全字段" } ],
    "context": { "type": "album", "id": "alb_01" },
    "repeat": "off",
    "shuffle": false
  }
}
```

> `PlayerStateView` 为 M2-C 新增纯组合 DTO（`playback: PlaybackStateSnapshot` + `queue: QueueSnapshot`），无业务逻辑，需经契约评审后加入 `lyrion-core`。

#### `player_get_queue`

- **入参**：无
- **返回**：`QueueSnapshot`
- **语义**：仅返回队列视图，供队列面板单独刷新，避免整页 `player_get_state` 的开销。

### 2.2 加载与播放控制

#### `player_load`

- **入参**：

```json
{
  "trackId": "trk_01",
  "startMs": 0,
  "autoplay": true
}
```

- `trackId`（string，必填）：曲库中的曲目 ID。
- `startMs`（number，可选，默认 0）：起始位置，用于恢复播放/跳转。
- `autoplay`（boolean，可选，默认 true）：加载后是否立即进入播放（`true` → `Playing`，`false` → `Ready` 待播放）。
- **返回**：`PlaybackStateSnapshot`（加载完成/失败时的最新状态快照）。
- **错误**：
  - `VALIDATION`：trackId 为空或 startMs 为负。
  - `NOT_FOUND`：曲目不存在、非本地可播放或 `availability != "playable"`。
  - `AUDIO_SOURCE_NOT_FOUND`：文件已从磁盘消失（引擎层返回）。
  - `AUDIO_UNSUPPORTED_FORMAT` / `AUDIO_DECODE_FAILED`：文件存在但无法解码。
  - `AUDIO_DEVICE_UNAVAILABLE` / `AUDIO_DEVICE_LOST`：输出设备打开失败（进入 `Error` 态）。
- **语义**：加载为**新意图**，递增 `requestId` 与引擎 `epoch`；旧曲目音频立即静音（引擎 `Load` 已实现 Epoch 切换）。**加载期间队列不自动变更**：若队列中已有曲目，`currentIndex` 保持不变直到加载成功并设置新曲目；加载失败不破坏现有队列与播放状态（若此前有播放，则保持原状并返回错误快照）。

#### `player_play`

- **入参**：无
- **返回**：`PlaybackStateSnapshot`
- **语义**：从 `Ready` 或 `Paused` 恢复/开始播放（引擎 `play()` 语义，Paused 时若预缓冲不足则进入 `buffering`）。`Playing` 时幂等成功。`Idle/Stopped/Ended/Error` 时返回 `VALIDATION`（提示需先加载）。
- **错误**：`VALIDATION`（状态不允许）、`AUDIO_DEVICE_*`（设备错误）。

#### `player_pause`

- **入参**：无
- **返回**：`PlaybackStateSnapshot`
- **语义**：暂停播放，时钟冻结。`Paused/Idle/Stopped/Ended` 时幂等成功。
- **错误**：`VALIDATION`（如未在播放但携带不可恢复设备错误时）。

#### `player_stop`

- **入参**：无
- **返回**：`PlaybackStateSnapshot`
- **语义**：停止播放并**重置当前曲目位置**（引擎 `stop()` 语义），进入 `Stopped`。队列 `currentIndex` 保留（不推进），便于再次播放同曲。`Idle/Stopped` 时幂等成功。
- **错误**：`AUDIO_DEVICE_*`（罕见，设备错误时停止仍应尽力完成）。

#### `player_seek`

- **入参**：

```json
{ "positionMs": 90000 }
```

- `positionMs`（number，必填）：目标位置，必须 `>= 0` 且（若已知 duration）`<= durationMs`。
- **返回**：`PlaybackStateSnapshot`（含 seek 后位置，**立即生效**，不等下一个进度 tick）。
- **错误**：
  - `VALIDATION`：位置越界/负数。
  - `AUDIO_SEEK_UNSUPPORTED`：当前编码/文件不支持 seek（反馈型，不进入 Error）。
  - `AUDIO_INTERNAL`：seek 超时（5 s ack 超时）。
- **语义**：seek 是引擎 Epoch 切换；若当前为 `Paused`，seek 后仍为 `Paused`；若 `Playing`，seek 后保持 `Playing`（引擎内部处理缓冲）。

#### `player_set_volume`

- **入参**：`{ "volume": 0.8 }`（number，必填，`0.0..=1.0`）
- **返回**：`PlaybackStateSnapshot`
- **语义**：设置音量并持久化到设置（`AudioSettings.volume`）。非有限值或越界返回 `VALIDATION`。

#### `player_set_muted`

- **入参**：`{ "muted": true }`（boolean，必填）
- **返回**：`PlaybackStateSnapshot`
- **语义**：设置静音，持久化到 `AudioSettings.muted`。

#### `player_set_output_device`

- **入参**：`{ "deviceId": "speaker-1" }` 或 `{ "deviceId": null }`（null = 系统默认）
- **返回**：`PlaybackStateSnapshot`
- **语义**：切换输出设备。引擎内部按当前状态恢复（Playing/Paused/Ready 分别恢复），期间状态可能短暂切换后由 `StateChanged` 收敛。**设备列举接口缺失**，前端在 M2-C 需先通过其他途径（或 P1 补充 `player_list_output_devices`，见 OPEN_DECISIONS O-M2C-04）获取候选设备。
- **错误**：`VALIDATION`（空字符串）、`AUDIO_DEVICE_UNAVAILABLE` / `AUDIO_DEVICE_LOST`。

### 2.3 队列导航与设置

#### `player_next`

- **入参**：无
- **返回**：`PlayerStateView`（含新当前曲目快照与队列）
- **语义**：按 repeat/shuffle 规则推进到下一首并**自动加载+播放**。`Repeat::One` 不推进（重播当前）。队列空或越界返回 `NOT_FOUND`（附明确错误码，不静默）。
- **错误**：`NOT_FOUND`（队列空/越界）、`AUDIO_*`（新曲加载失败，此时队列已推进但状态进入 `Error`，前端提示后可重试或 previous）。

#### `player_previous`

- **入参**：无
- **返回**：`PlayerStateView`
- **语义**：回到上一首并加载播放。`Repeat::One` 不改变当前曲（仅重置到开头）。越界/空队列 `NOT_FOUND`。

#### `player_set_repeat`

- **入参**：`{ "mode": "off" | "all" | "one" }`
- **返回**：`QueueSnapshot`
- **语义**：设置重复模式，立即生效于下一次 `next/previous/TrackEnded` 决策。非法值 `VALIDATION`。

#### `player_set_shuffle`

- **入参**：`{ "shuffle": true }`
- **返回**：`QueueSnapshot`
- **语义**：开启/关闭乱序。**开启时立即对当前队列（保留 currentIndex 曲为当前）重新生成一次固定乱序序列**；关闭时恢复原顺序。乱序算法为一次性固定序列，不在每次 Next 重新随机（见 OPEN_DECISIONS O-M2C-06）。

### 2.4 Command 一览表

| Command（Rust） | invoke 名 | 入参 | 返回 | 备注 |
| --- | --- | --- | --- | --- |
| `player_get_state` | `player_get_state` | — | `PlayerStateView` | 基线快照 |
| `player_get_queue` | `player_get_queue` | — | `QueueSnapshot` | 队列单独刷新 |
| `player_load` | `player_load` | `trackId, startMs?, autoplay?` | `PlaybackStateSnapshot` | 核心加载 |
| `player_play` | `player_play` | — | `PlaybackStateSnapshot` | 幂等 |
| `player_pause` | `player_pause` | — | `PlaybackStateSnapshot` | 幂等 |
| `player_stop` | `player_stop` | — | `PlaybackStateSnapshot` | 重置位置 |
| `player_seek` | `player_seek` | `positionMs` | `PlaybackStateSnapshot` | 即时生效 |
| `player_set_volume` | `player_set_volume` | `volume` | `PlaybackStateSnapshot` | 持久化 |
| `player_set_muted` | `player_set_muted` | `muted` | `PlaybackStateSnapshot` | 持久化 |
| `player_set_output_device` | `player_set_output_device` | `deviceId?` | `PlaybackStateSnapshot` | 设备切换 |
| `player_next` | `player_next` | — | `PlayerStateView` | 自动加载播放 |
| `player_previous` | `player_previous` | — | `PlayerStateView` | 自动加载播放 |
| `player_set_repeat` | `player_set_repeat` | `mode` | `QueueSnapshot` | 立即生效 |
| `player_set_shuffle` | `player_set_shuffle` | `shuffle` | `QueueSnapshot` | 重排序列 |

> 未列入：`player_insert_queue`、`player_remove_queue_item`、`player_clear_queue`、`player_list_output_devices`、`player_restore_queue` 等。队列编辑与设备列举在 M2-C 范围外，如需要须先补充设计并经批准（见 OPEN_DECISIONS）。

---

## 3. 新增 Events

所有事件由 PlayerService 发出，载荷 camelCase。前端必须按 §4 的新鲜度规则过滤。

### 3.1 `player:state`

- **触发**：播放状态发生变化（`StateChanged`），以及队列发生变化（`queue_revision` 递增）时。
- **载荷**：`PlaybackStateSnapshot`（完整字段，含 `epoch/requestId/revision`）。
- **用途**：前端权威状态镜像。

### 3.2 `player:progress`

- **触发**：引擎 `PositionTick`（1 Hz）。仅当 `status == "playing"` 且 `!buffering` 时位置前进；暂停/停止/缓冲时位置冻结（事件仍会发出但位置不变，前端插值自然停止；**可选优化**：暂停时停发 progress 事件，见 OPEN_DECISIONS O-M2C-07）。
- **载荷**：

```json
{
  "trackId": "trk_01",
  "positionMs": 42000,
  "durationMs": 215000,
  "atUnixMs": 1770000000000,
  "epoch": 3,
  "requestId": 17
}
```

- **性能说明**：1 Hz 事件对 Tauri IPC 无压力；前端用 `atUnixMs` 与 `positionMs` 本地插值，**不得**前端自行计时替代权威位置。

### 3.3 `player:track-ended`

- **触发**：当前曲目自然播放结束（引擎 `TrackEnded`）。
- **载荷**：

```json
{ "trackId": "trk_01", "epoch": 3, "requestId": 17, "atUnixMs": 1770000000123 }
```

- **语义**：PlayerService 收到后按 repeat/shuffle 决策：自动 `next`（`Repeat::All/One` 或队列还有下一首）或停止（`Repeat::Off` 到队尾）。**事件先于自动 next 的状态事件发出**，前端可先展示"本曲结束"，再由 `player:state` 展示新曲。

### 3.4 `player:error`

- **触发**：引擎 `Error` 事件或 PlayerService 自身检测到错误。
- **载荷**：

```json
{
  "code": "AUDIO_SOURCE_NOT_FOUND",
  "message": "audio source unavailable: ...",
  "retryable": false,
  "details": null,
  "trackId": "trk_01",
  "epoch": 3,
  "atUnixMs": 1770000000123
}
```

- **语义**：错误分类见架构文档 §4.6。状态变更类错误同时伴随 `player:state`（status=`error`）；反馈型错误不改变状态。前端按 `code` 展示，`retryable=true` 时提供重试。

### 3.5 `player:device`

- **触发**：输出设备变化（引擎 `DeviceChanged`，含自动恢复后的实际设备）。
- **载荷**：`{ "deviceId": "speaker-1", "name": "Speakers", "epoch": 3, "atUnixMs": ... }`
- **用途**：设备切换/恢复后前端刷新设备显示。

### 3.6 `player:underrun`

- **触发**：引擎 `Underrun`（缓冲不足）。
- **载荷**：`{ "countDelta": 2, "epoch": 3, "atUnixMs": ... }`
- **语义**：**反馈型，不改状态**。用于诊断面板；播放继续（引擎填零）。

### 3.7 事件一览表

| 事件 | 频率 | 载荷核心字段 | 状态影响 |
| --- | --- | --- | --- |
| `player:state` | 状态/队列变化时 | 完整快照（含 epoch/requestId/revision） | 权威镜像 |
| `player:progress` | 1 Hz | positionMs/durationMs/atUnixMs/epoch | 无（位置权威源） |
| `player:track-ended` | 曲目结束 | trackId/epoch/requestId | 触发 next 决策 |
| `player:error` | 出错时 | code/message/retryable/trackId/epoch | 按分类（见 §4.6） |
| `player:device` | 设备变化 | deviceId/name/epoch | 无（反馈） |
| `player:underrun` | 欠载时 | countDelta/epoch | 无（反馈） |

---

## 4. 并发与新鲜度规则（RequestId / Epoch / Revision）

前端与后端共同遵守，防乱序/迟到事件污染：

1. **`epoch`**：引擎每次 `Load`/Seek 递增。**前端丢弃 `epoch < 当前已知 epoch` 的任何事件**（旧曲进度/状态）。
2. **`requestId`**：PlayerService 为每次用户意图命令递增。命令 ack 与随后的状态事件携带该值；**前端丢弃 `requestId < 当前已知 requestId` 的状态事件**（迟到的旧操作结果）。
3. **`revision`**：`PlaybackStateSnapshot.revision` 与 `QueueSnapshot.revision` 各自单调递增，用于同 `requestId` 下事件乱序的最终判定（`revision` 更小视为过期）。
4. **引擎内部事件**（`progress/track-ended/underrun/device`）的 `requestId` 由 PlayerService 补齐为"最近一次意图的 requestId"，`epoch` 沿用引擎值，保证前端判定一致。
5. **命令与事件的顺序**：命令 ack 先于其触发的 `player:state` 事件到达前端是常态；前端收到 ack 后可直接用 ack 快照，随后到达的事件做增量校验。
6. **丢弃规则实现位置**：前端在事件监听层统一过滤，业务组件不再各自判断（避免规则分散）。

---

## 5. 前端桥接扩展（`src/lib/ipc.ts`）

沿用现有 `IpcBridge` 模式：

- `IpcBridge` 接口新增上述 14 个 Command 方法（camelCase 命名，如 `playerGetState()`、`playerLoad(args)`）。
- `realBridge()` 中映射到 `invoke("player_get_state", ...)` 等 snake_case 命令名。
- 事件监听封装为 `listenPlayerState(cb)` 等辅助函数（或统一 `listenPlayerEvent(name, cb)`），统一做新鲜度过滤后再分发给业务组件。
- `test/mockIpc.ts` 扩展为可模拟引擎事件流（含乱序/迟到场景），供前端契约测试。

**约束**：前端不得直接 `invoke` 未在 `IpcBridge` 声明的命令；不得在组件内直接访问 `@tauri-apps/api` 绕过桥接。

---

## 6. 契约完整性结论

- 覆盖任务要求的 10 项能力：播放/暂停/恢复/停止（`player_play/pause/stop`）、加载（`player_load`）、Seek（`player_seek`）、状态查询（`player_get_state`）、当前曲与进度（快照 + `player:progress`）、队列（`player_get_queue/next/previous/set_repeat/set_shuffle`）、进度事件（`player:progress`）、错误传递（`player:error` + 命令错误）、并发与过期隔离（§4 requestId/epoch/revision）。
- 复用既有 DTO 与错误码，**无重复定义、无新增错误码**；仅新增 1 个纯组合 DTO（`PlayerStateView`）。
- 命名、时间、ID、错误格式与既有契约完全一致。
- 未覆盖（需负责人确认后决定是否纳入 M2-C 或后续阶段）：输出设备列举、队列编辑（插入/删除/清空）、队列持久化、播放历史、歌词联动。
