# Lyrion M2-C — IPC 契约

> 阶段：M2-C 架构设计（契约设计，不实现）
> 修订：M2-C.1（2026-12-21）补齐 `player_set_queue`、明确 Shuffle/队列索引语义、重写 RequestId/Epoch/Revision 职责与归属规则、补充前端事件订阅入口
> 依据：现有 `TAURI_API_CONTRACT.md` 约定、`crates/lyrion-core/src/types.rs` 与 `error.rs` 实际定义
> 配套文档：`M2C_ARCHITECTURE_DESIGN.md`、`M2C_STATE_MACHINE.md`、`M2C1_REVIEW_REPORT.md`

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
- **语义**：加载为**新意图**，递增 `requestId` 与引擎 `epoch`；旧曲目音频立即静音（引擎 `Load` 已实现 Epoch 切换）。队列行为：
  - 若 `trackId` 已在当前队列中，`currentIndex` 移到该曲目，队列内容不变（新 `queue.revision`）；
  - 若 `trackId` 不在当前队列中（队列外单曲），队列被替换为只含该曲目的单曲队列（`context = { "type": "single" }`），`currentIndex = 0`，保证队列快照与当前播放曲目一致；
  - 曲目解析/校验失败（`NOT_FOUND`/`CONFLICT`）不修改队列与既有播放状态；
  - 引擎级加载失败（文件缺失/设备失败）时队列已指向本次尝试加载的曲目，与引擎 `Error` 快照的 `trackId` 保持一致。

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
- **语义**：设置音量并持久化到设置（`AudioSettings.volume`，经 `save_settings`）。非有限值或越界返回 `VALIDATION`。持久化失败时回滚引擎音量到修改前值并返回错误（`DB_ERROR` 等），保证内存状态与已持久化设置一致。

#### `player_set_muted`

- **入参**：`{ "muted": true }`（boolean，必填）
- **返回**：`PlaybackStateSnapshot`
- **语义**：设置静音，持久化到 `AudioSettings.muted`。持久化失败时回滚引擎静音状态并返回错误，保证内存状态与已持久化设置一致。

#### `player_set_output_device`

- **入参**：`{ "deviceId": "speaker-1" }` 或 `{ "deviceId": null }`（null = 系统默认）
- **返回**：`PlaybackStateSnapshot`
- **语义**：切换输出设备。引擎内部按当前状态恢复（Playing/Paused/Ready 分别恢复），期间状态可能短暂切换后由 `StateChanged` 收敛。候选设备通过 `player_list_output_devices` 获取。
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
- **语义**：开启/关闭乱序。**开启时一次性生成固定乱序播放顺序**；`currentIndex` 始终是 `items` 中的原始曲目索引（不是乱序位置），切换 shuffle 必须保持当前曲目的 `id` 不变。关闭时恢复原始顺序（`items` 顺序），当前曲目身份不变。Next/Previous 按乱序顺序导航（`repeat` 边界规则不变）。

#### `player_set_queue`

- **入参**：

```json
{
  "trackIds": ["trk_01", "trk_02", "trk_03"],
  "context": { "type": "album", "id": "alb_01" },
  "startIndex": 0,
  "autoplay": true
}
```

- `trackIds`（string[]，必填，非空）：要装入队列的曲目 ID，顺序即 `items` 顺序。
- `context`（`QueueContext | null`，可选）：队列来源上下文（如 `album`/`playlist`/`search`/`single`）。
- `startIndex`（number，可选，默认 0）：起始曲目在 `trackIds` 中的索引（即原始队列索引）。
- `autoplay`（boolean，可选，默认 true）：加载起始曲目后是否立即播放（`false` → `Ready`）。
- **返回**：`PlayerStateView`（新队列快照 + 起始曲目播放快照）。
- **错误**：`VALIDATION`（`trackIds` 为空/含空 ID、`startIndex` 越界或为负）、`NOT_FOUND`/`CONFLICT`（任一曲目不存在或不可播放）、`AUDIO_*`（引擎加载失败）。
- **语义**：这是 M2-C 建立多曲目队列的正式入口。PlayerService 先解析并校验全部曲目，再替换队列、设置 `currentIndex = startIndex`，然后加载起始曲目；解析/校验失败时**不修改**既有队列与播放状态。成功后 `player_next`/`player_previous`/`TrackEnded` 自动续播均基于该真实队列工作。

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
| `player_set_shuffle` | `player_set_shuffle` | `shuffle` | `QueueSnapshot` | 保持当前曲目身份 |
| `player_set_queue` | `player_set_queue` | `trackIds, context?, startIndex?, autoplay?` | `PlayerStateView` | 建立多曲目队列 |
| `player_list_output_devices` | `player_list_output_devices` | — | `OutputDevice[]` | 设备列举（复用 M2-A POC） |

> 未列入：`player_insert_queue`、`player_remove_queue_item`、`player_clear_queue`、`player_restore_queue` 等。队列编辑与队列持久化仍在 M2-C 范围外（见 OPEN_DECISIONS O-M2C-10）。

---

## 3. 新增 Events

所有事件由 PlayerService 发出，载荷 camelCase。前端必须按 §4 的新鲜度规则过滤。

### 3.1 `player:state`

- **触发**：播放状态发生变化（引擎 `StateChanged`）；`TrackEnded` 自动续播时也由新加载产生状态事件。
- **载荷**：`PlaybackStateSnapshot`（完整字段，含 `epoch/requestId/revision`）。
- **用途**：前端权威状态镜像。队列变更通过对应命令的返回快照（`QueueSnapshot`/`PlayerStateView`）更新，`queue.revision` 单调递增；`player_load`/`player_next`/`player_previous`/`player_set_queue` 的返回均包含或对应最新队列状态。

### 3.2 `player:progress`

- **触发**：引擎 `PositionTick`（1 Hz），仅当 `status == "playing"` 时引擎才会发出 tick；暂停/停止/缓冲/空闲时不发 `player:progress`，位置已冻结。
- **载荷**：

```json
{
  "trackId": "trk_01",
  "positionMs": 42000,
  "durationMs": 215000,
  "atUnixMs": 1770000000000,
  "epoch": 3,
  "revision": 12,
  "requestId": null
}
```

- **性能说明**：1 Hz 事件对 Tauri IPC 无压力；前端用 `atUnixMs` 与 `positionMs` 本地插值，**不得**前端自行计时替代权威位置。`requestId` 恒为 `null`（周期事件无命令来源）；同一 `(epoch, revision)` 下多个 tick 合法。

### 3.3 `player:track-ended`

- **触发**：当前曲目自然播放结束（引擎 `TrackEnded`）。
- **载荷**：

```json
{ "trackId": "trk_01", "epoch": 3, "revision": 12, "requestId": 17, "atUnixMs": 1770000000123 }
```

- **语义**：`requestId` 为该结束世代的 epoch-origin（可追溯时），否则为 `null`；`revision` 为结束状态发布版本。PlayerService 收到后按 repeat/shuffle 决策：自动 `next`（`Repeat::All/One` 或队列还有下一首）或停止（`Repeat::Off` 到队尾）。**事件先于自动 next 的状态事件发出**，前端可先展示"本曲结束"，再由 `player:state` 展示新曲。事件丢失/超时时，PlayerService 从权威 `Ended` 快照**补偿合成**同一格式事件，`(epoch, trackId)` 幂等保证同一结束最多收到一次。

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
  "revision": 12,
  "requestId": 17,
  "atUnixMs": 1770000000123
}
```

- **语义**：`trackId` 为错误产生时引擎捕获的曲目身份（可为 `null`：无活动曲目/系统错误），PlayerService **不得**用当前队列推断替换；`revision` 为错误发生时的状态发布版本（`error_revision`），`requestId` 为错误来源命令/epoch-origin 或 `null`。同步命令失败由 PlayerService 根据命令 `Err` 发**恰一条**；异步失败来自 critical `Error` 事件或快照补偿，有界去重集合保证同错误 occurrence 恰一条、真实新错误不被吞。错误分类见架构文档 §4.6。状态变更类错误同时伴随 `player:state`（status=`error`）；反馈型错误不改变状态。前端按 `code` 展示，`retryable=true` 时提供重试。

### 3.5 `player:device`

- **触发**：输出设备变化（引擎 `DeviceChanged`，含自动恢复后的实际设备）。
- **载荷**：`{ "deviceId": "speaker-1", "name": "Speakers", "epoch": 3, "revision": 12, "requestId": 17, "atUnixMs": ... }`（`requestId` 为设备命令来源时 `Some`，异步恢复为 `null`）
- **用途**：设备切换/恢复后前端刷新设备显示。

### 3.6 `player:underrun`

- **触发**：引擎 `Underrun`（缓冲不足）。
- **载荷**：`{ "countDelta": 2, "epoch": 3, "revision": 12, "requestId": null, "atUnixMs": ... }`
- **语义**：**反馈型，不改状态**。用于诊断面板；播放继续（引擎填零）。

### 3.7 事件一览表

| 事件 | 频率 | 载荷核心字段 | 状态影响 |
| --- | --- | --- | --- |
| `player:state` | 状态变化时 | 完整快照（含 epoch/requestId/revision/errorRevision） | 权威镜像 |
| `player:progress` | 1 Hz（仅 Playing） | positionMs/durationMs/atUnixMs/epoch/revision/requestId(null) | 无（位置权威源） |
| `player:track-ended` | 曲目结束 | trackId/epoch/revision/requestId | 触发 next 决策 |
| `player:error` | 出错时 | code/message/retryable/trackId/epoch/revision/requestId | 按分类（见 §4.6） |
| `player:device` | 设备变化 | deviceId/name/epoch/revision/requestId | 无（反馈） |
| `player:underrun` | 欠载时 | countDelta/epoch/revision/requestId | 无（反馈） |

---

## 4. 并发与新鲜度规则（RequestId / Epoch / Revision）

### 4.1 三者职责

| 字段 | 职责 | 递增时机 |
| --- | --- | --- |
| `epoch` | 音频世代：隔离不同 PCM 数据与旧曲事件 | 引擎每次 `Load`/Seek（含自动续播/重播）切换 Epoch |
| `requestId` | 命令归因：标识驱动本次状态变化/事件的操作（`Option<u64>`，IPC 为 `number | null`，**禁止 0 哨兵**） | PlayerService 对**播放影响命令**分配 `Some(next_request_id())`：`load/play/pause/stop/seek/set_volume/set_muted/set_output_device/next/previous/set_queue` 及 `TrackEnded` 自动续播、Repeat::One 自动重播。纯队列设置（`set_repeat`/`set_shuffle`）不递增 `requestId`（队列变化用 `queue.revision` 标识）。`null` 表示无命令来源（周期事件/系统故障/不可追溯） |
| `revision` | 同一 Epoch 内的状态发布顺序（引擎）与队列变更顺序（`queue.revision`） | 引擎 `publish_state` 每次状态发布递增；队列每次变更递增 |

### 4.2 事件归因机制（产生时来源 + 补偿对账，v3）

M2-C.1 的 `epoch_owners` 查表归因被移除。引擎在**事件产生时**携带来源信息（`AudioEventMeta { epoch, revision, request_id }`），PlayerService **原样转发，不在消费时重新归因**：

1. **产生时来源**：`StateChanged`/`TrackEnded`/`Error`/`DeviceChanged` 等事件在引擎产生时即携带 `epoch/revision/request_id/track_id`（`requestId` 为命令同步 `Some(cmd)`、epoch-origin 可追溯 `Some(origin)` 或不可追溯 `null`）。同步命令失败只返回 `Err`，引擎不再发 `Error` 事件。
2. **状态新鲜度去重**：`player:state` 按 `(epoch, revision)` 严格大于已转发版本去重；同版本/旧版本不再转发。
3. **TrackEnded 补偿对账**：PlayerService 每轮循环读取权威 `engine.snapshot()`；若 `status == Ended` 且 `(epoch, track_id)` 未处理，补偿合成一次 `player:track-ended` 并执行队列动作。旧 epoch 晚到事件（`meta.epoch < snapshot.epoch`）与重复键一律忽略。**不依赖 TrackEnded 事件一定送达**。
4. **Error 补偿对账**：快照携带 `error`/`error_revision` 时，按 `ErrorSig { epoch, error_revision, code, message }` 有界去重（容量 128，FIFO），事件丢失/超时由快照补偿合成恰一条 `player:error`；同步命令 `Err` 由 PlayerService 合成恰一条（`trackId` 取引擎快照，不得取队列）。
5. **自动续播**（`TrackEnded`）：分配新的 `requestId`，新 Epoch 由该新请求驱动；Repeat::One 重播使用同一 `Some(rid)` 执行 `seek(0)+play()`，失败发恰一条 `player:error`，不报伪成功。
6. **`player:progress` / `player:error` / `player:device` / `player:underrun`** 载荷均带 `epoch/revision/requestId`（`requestId` 按来源规则，可为 `null`）。

### 4.3 前端新鲜度与丢弃规则

前端按**事件类别**分别处理（替代统一 `isStalePlaybackEvent` 单一闸门）：

1. **`player:state`**：仅接受 `(epoch, revision)` 严格大于已知版本的状态；同版本/旧版本忽略；更新已知版本。
2. **`player:progress`**：仅拒绝旧状态上下文（`epoch < known.epoch`，或同 epoch 且 `revision < known.revision`）；**不因 revision 相等丢弃**（同版本多 tick 合法）；乱序可按 `atUnixMs` 忽略更旧 tick。
3. **`player:track-ended`**：`epoch < known.epoch` 时忽略（旧曲结束不污染新曲）；否则处理一次（后端已保证同一 `(epoch, trackId)` 至多一次，前端仍应幂等）。
4. **`player:error`**：**不按 revision 丢弃**；`epoch < known.epoch` 时不展示为当前曲目错误、不污染当前 UI（可记入诊断日志）；`epoch == known.epoch` 时按事件自身 `trackId` 归属，不强行挂到当前队列曲目；相同 `ErrorSig` 幂等展示。
5. **`player:device` / `player:underrun`**：不按 revision 丢弃；按到达顺序应用（设备后者生效、欠载累加 `countDelta`）。
6. **`requestId`**：仅用于关联展示/诊断追踪，**绝不**作为全局事件新鲜度排序/丢弃依据；**禁止 0 哨兵**（真实 id 从 1 递增，`null` 表示无来源）。
7. **队列**：以命令返回的 `QueueSnapshot`/`PlayerStateView` 为准，按 `queue.revision` 单调更新；`player:state` 不包含队列载荷。

---

## 5. 前端桥接扩展（`src/lib/ipc.ts`）

沿用现有 `IpcBridge` 模式：

- `IpcBridge` 接口新增 16 个 player Command 方法（camelCase 命名，如 `playerGetState()`、`playerLoad()`、`playerSetQueue()`、`playerListOutputDevices()`）。
- `realBridge()` 中映射到 `invoke("player_get_state", ...)` 等 snake_case 命令名。
- **统一事件订阅/取消订阅入口**：`ipc.subscribePlayerEvents(handlers): Promise<PlayerUnsubscribe>` 一次注册 6 类事件（`state`/`progress`/`trackEnded`/`error`/`device`/`underrun`，对应 `PLAYER_EVENT_NAMES`），返回的 `unsubscribe()` 取消全部监听；`realBridge()` 基于 `@tauri-apps/api/event` 的 `listen` 实现，并在批量注册完成前取消时立即 unlisten。
- **组件/后续 UI 用法**：在组件挂载或 store 初始化时调用一次，例如：

```ts
const off = await ipc.subscribePlayerEvents({
  state: (snap) => {
    if (isStalePlaybackEvent({ epoch: known.epoch, revision: known.revision }, snap)) return;
    known.lastRequestId = snap.requestId;
    // 更新权威镜像状态
  },
  progress: (p) => {
    if (isStalePlaybackEvent({ epoch: known.epoch }, p)) return;
    // 用 p.positionMs / p.atUnixMs 本地插值
  },
  trackEnded: /* ... */,
  error: /* ... */,
  device: /* ... */,
  underrun: /* ... */,
});
// 卸载时：
off();
```

- `isStalePlaybackEvent(known, incoming)` 为前端**状态上下文**新鲜度过滤纯函数（旧 epoch 或同 epoch 更小 revision 返回 `true`）；`player:state` 用 `(epoch,revision)` 严格大于接受，`player:progress` 仅拒绝旧上下文；error/device/underrun 不按 revision 丢弃（分类规则见 §4.3）。
- `test/mockIpc.ts` 扩展 `emitPlayerEvent(event, payload)` 以在测试中模拟 6 类事件（含乱序/迟到场景），供前端契约测试。

**约束**：前端不得直接 `invoke` 未在 `IpcBridge` 声明的命令；不得在组件内直接访问 `@tauri-apps/api` 绕过桥接；事件监听必须通过 `subscribePlayerEvents` 或桥接抽象完成。

---

## 6. 契约完整性结论

- 覆盖任务要求的 10 项能力：播放/暂停/恢复/停止（`player_play/pause/stop`）、加载（`player_load`）、Seek（`player_seek`）、状态查询（`player_get_state`）、当前曲与进度（快照 + `player:progress`）、队列（`player_set_queue/get_queue/next/previous/set_repeat/set_shuffle`）、进度事件（`player:progress`）、错误传递（`player:error` + 命令错误）、并发与过期隔离（§4 requestId/epoch/revision）。
- 复用既有 DTO 与错误码，**无重复定义、无新增错误码**；仅新增 1 个纯组合 DTO（`PlayerStateView`）。
- 命名、时间、ID、错误格式与既有契约完全一致。
- 未覆盖（需负责人确认后决定是否纳入 M2-C 或后续阶段）：队列编辑（插入/删除/清空）、队列持久化、播放历史、歌词联动。
