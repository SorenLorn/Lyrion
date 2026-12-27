# F5-1 队列编辑细粒度 IPC 设计（终稿）

- 基线提交：`03791bb948afbca4f0ba5797c58c44bb0cd14ca3`（`fix(scan): harden F4-D.1 scan lifecycle concurrency`）
- 阶段：F5-1（方向 B：新增细粒度 Rust 队列编辑 IPC）
- 本轮性质：**只读设计定稿，不修改业务代码 / 测试 / 依赖 / IPC / 数据库**；不提交、不推送；不开始 F5-2
- 状态：设计决策已由负责人裁决（见 §0），本文件为实施前的最终设计基线；未运行任何新测试，未把未验证项写成 PASS（见文末「待验证项」）

---

## 0. 已批准决策与固化约束

### 0.1 已批准决策（负责人裁决，最终）

| # | 决策 | 落地位置 |
| --- | --- | --- |
| 1 | 新增 `player_remove_queue_item` 和 `player_move_queue_item` | §B |
| 2 | 复用 Rust `QueueModel` 管理队列 | §B.6、§C |
| 3 | 不使用 `player_set_queue` 整表替换做队列编辑 | §C.7 |
| 4 | 不触碰普通移动和删除操作中的 AudioEngine | §C.5、§D |
| 5 | **采用 D1：任何播放状态下都拒绝删除当前关联的队列项** | §D |
| 6 | 允许移动当前队列项，保持播放曲目、position、epoch、playback_status 不变 | §C.4、§C.5 |
| 7 | 删除非当前项允许，不能影响当前播放状态 | §C.3、§C.5 |
| 8 | Web 模式维持现有实现 | §E.6、§F |

### 0.2 必须固化的技术约束

| 约束 | 设计落点 |
| --- | --- |
| 队列项使用唯一 `QueueItemId`，不能单纯依赖 `track_id` | §B.1、§B.2、§C.1、§C.2 |
| 每个编辑命令必须携带 `expectedRevision` | §B.3、§B.4、§B.5 |
| Rust 在 `PlayerService` 串行处理过程中校验 revision 和目标队列项身份 | §B.4、§B.6、§E.1 |
| 如果目标项已经成为当前播放项，删除必须拒绝 | §D.2（D1，任何状态） |
| 实际队列结构或播放顺序发生变化时 revision 递增 | §B.5 |
| 纯播放 position 更新不递增队列 revision | §B.5、§C.5 |
| 命令返回完整权威 `QueueSnapshot` | §B.5、§B.7 |
| 旧 revision 返回明确冲突错误，不自动重试 | §B.4、§E.2、§E.4 |
| 前端命令串行化，成功后应用返回的 Rust 快照 | §E.2 |
| 快照 revision 落后时不得覆盖 store | §E.3 |
| 命令失败时不允许使用前端计算结果污染 store；必要时重新拉取 Rust 快照 | §E.2、§E.4 |

### 0.3 Shuffle 语义（已批准）

> Shuffle 开启时，移动操作必须影响**尚未播放的实际播放顺序**；**当前曲目和已经经过的播放顺序保持不变**。

具体索引映射见 §C.4.2（含 4 个演算示例）。

### 0.4 本轮相对上一版设计稿的变更

| 项 | 上一版（待裁决） | 本版（终稿） |
| --- | --- | --- |
| 队列项身份 | 纯下标定位，明确拒绝 UUID | **必须 `QueueItemId`**；下标仅作移动目标 `toIndex`；`QueueSnapshot` 新增 `itemIds` |
| `expectedRevision` | 可选（E-A/E-B 待裁决） | **强制必填**；缺失/不匹配拒绝，前端不自动重试 |
| 删除当前项 | D1/D1a/D2/D3/D4 待裁决 | **D1 已定**：任何状态拒绝，返回 `CONFLICT`，不触碰引擎 |
| 返回 DTO | D1/D2→`QueueSnapshot`，D3/D4→`PlayerStateView` | 两命令**统一返回 `QueueSnapshot`**，不返回 `PlayerStateView` |
| Shuffle 移动 | 仅下标映射（随机序列不变） | **必须改变未播放段播放顺序**，前缀（已播 + 当前）不动（§C.4.2） |
| 前端目标解析 | 捕获渲染时 revision | 新增 `QueueItemId` + `expectedRevision` 成对取自同一渲染快照（WeakMap，§E.2.3） |
| RepeatOne/RepeatAll | 提及 | 明确「普通队列编辑不改变播放控制语义」测试与论证 |
| 失败恢复 | 含可选项 | 固化：不自动重试命令；失败/不确定时只做权威快照重读；`syncPending` 阻断编辑直到收敛 |

---

## A. 当前实现与调用链（基线事实）

### A.1 Rust：`QueueModel`（`src-tauri/src/player/queue.rs`）

| 项 | 现状 | 位置 |
| --- | --- | --- |
| 字段 | `items: Vec<TrackSummary>`、`current_index: Option<u32>`（私有）、`repeat: RepeatMode`、`shuffle: bool`（私有）、`context: Option<QueueContext>`（私有）、`revision: u64`（私有）、`order: Vec<u32>`（私有） | L14-25 |
| 不变量 | `order` 是 `0..items.len()` 的排列；`current_index` 永远是 `items` 中的 **item 下标**，不是 `order` 中的位置 | L3-6、L16-24 |
| 身份 | 仅 `TrackSummary.id`；**没有条目级唯一 ID**；`set_items` 不查重，重复 track_id 合法 | L42-48、L101-106 |
| 已有方法 | `empty`、`set_items`、`set_repeat`、`set_shuffle`、`current_track*`、`current_index`、`set_current`、`find_index`、`next_index`、`previous_index`、`snapshot`、`build_order`、`bump_revision` | L27-179 |
| 删除 / 移动 | **不存在** | 全文 |
| `set_items` | 替换 `items`/`context`，重建 `order`（shuffle 则重新 Fisher-Yates），清空 `current_index`，`revision += 1` | L42-48 |
| `set_shuffle` | 切换开关并重建 `order`，保持 `current_index`，`revision += 1`；同值 return | L58-65 |
| `set_current` | 越界**静默 no-op**；成功 `revision += 1` | L93-98 |
| `next_index` / `previous_index` | 用 `current_index?` 在 `order` 找位置，再按 `repeat` 推进/回退（`repeat=one` 返回 `current_index` 自身）；`current_index=None` 返回 `None` | L109-148 |
| `snapshot` | `QueueSnapshot { revision, current_index, items, context, repeat, shuffle }`（不暴露 `order`） | L150-159 |
| 测试 | 空队列、顺序、`repeat_all`、`repeat_one`、shuffle 保持身份、shuffle 关闭恢复顺序、snapshot | L181-326 |

### A.2 Rust：`PlayerService`（`src-tauri/src/player/service.rs`）

1. **命令通道与串行化**：`PlayerServiceHandle::dispatch`（L215-226）经有界通道 `COMMAND_CHANNEL_CAPACITY = 64`（L42）、`COMMAND_SEND_TIMEOUT = 500ms`（L37）、`COMMAND_TIMEOUT = 5s`（L34）、`TICK_INTERVAL = 200ms`（L44）。`PlayerLoopState::run`（L640-656）单线程循环：`drain_engine_events()` → `reconcile_snapshot()` → `cmd_rx.recv_timeout` → 取到命令后再 `drain_engine_events(); reconcile_snapshot();` → `handle_command(command)`。**所有 `PlayerCommand` FIFO 串行，`QueueModel` 只被该线程独占访问。**
2. **命令枚举与关键处理**（`PlayerCommand` L160-206；`handle_command` L990-1168）：
   - `GetState` / `GetQueue`：只读 `engine.snapshot()`、`queue.snapshot()`。
   - `SetRepeat` / `SetShuffle`（L1145-1152）：只改 `QueueModel`，回 `QueueSnapshot`，**无引擎调用、无事件**——新命令对齐此模式。
   - `Next` / `Previous`（L1127-1144）：`queue.next_index()/previous_index()` → `command_load_index(index, request_id)`（L1264-1294）：`queue.set_current(index)`（revision+1）后 `engine.load(path, 0, true, Some(track_id), Some(request_id))`。
   - `SetQueue`（L1153-1163 → `handle_set_queue` L1170-1222）：校验空数组/`start_index` 越界；先解析全部 track（失败不改队列）；`queue.set_items` → `queue.set_current(start)` → `engine.load(path, 0, autoplay, ...)` → `complete_engine_command` → `PlayerStateView`。`start_ms` 硬编码 0，`handle_load` 会 `stop_decoder_join()`+`next_epoch()`+`reset_epoch`+`freeze_at(0)`+`status=Loading`（`crates/lyrion-audio/src/engine.rs:1008-1085`），roll 掉 position/epoch，故不能复用它做队列编辑（决策 3）。
   - `Load`（L1002-1032 → `apply_queue_for_load` L1248-1261）：曲目在队列中则 `set_current(index)`，否则替换为单曲队列（`context=single`）+ `set_current(0)`。
   - 自动切歌（`handle_track_ended` L786-815 → `apply_ended_queue_action` L878-899）：`RepeatMode::One` 若 `current_index().is_none()` 告警停在 Ended，否则重播；其他模式 `next_index()` Some → `command_load_index`（revision+1 + load）；None（repeat off 边界）保持 Ended。
3. **TrackEnded 防重（service.rs）**：`handle_track_ended` 先比 `epoch < engine.snapshot().epoch → 丢弃`；再按 `EndedKey{epoch, track_id}` 经 `RecentEndedSet.mark_if_new`（容量 64 FIFO，L62-88）去重；每个 key 至多一次 `player:track-ended` + 一次 `apply_ended_queue_action`。`reconcile_snapshot`（L856-872）发现 `status==Ended` 走同一 `recent_ended` 集合。
4. **Tauri 命令层（`src-tauri/src/lib.rs`）**：`player_set_repeat` / `player_set_shuffle`（L634-649）经 `run_blocking` 调 handle，回 `ApiResult<QueueSnapshot>`；`player_set_queue`（L651-674）校验 i64 负数/溢出为 `VALIDATION`，回 `ApiResult<PlayerStateView>`；命令注册于 `invoke_handler(tauri::generate_handler![...])`（L707-747）。Tauri v2 参数名 camelCase ↔ snake_case（JS 传 `trackIds`）。
5. **DTO（`crates/lyrion-core/src/types.rs`）**：`QueueSnapshot`（L735-757）当前字段 `revision: u64`、`current_index: Option<u32>`、`items: Vec<TrackSummary>`、`context`、`repeat`、`shuffle`，`QueueSnapshot::empty()` L747-756。`PlaybackStatus` 9 个值（L647-657）见 §D.1。

### A.3 前端：IPC 与适配器

| 文件 | 现状 |
| --- | --- |
| `src/lib/types.ts` | `QueueSnapshot` L347-354（无条目身份字段）；`PlayerStateView` L356-359；`TrackSummary` L90-107 |
| `src/lib/ipc.ts` | `IpcBridge` L86-182；`playerGetQueue` / `playerSetRepeat` / `playerSetShuffle`（→`QueueSnapshot`）/ `playerSetQueue`（→`PlayerStateView`）；`realBridge` 用 `invoke`；模块代理 `ipc`；`IPC_CONTRACT_VERSION = 1`（L50）。**无队列编辑方法** |
| `src/stores/playbackFreshness.ts` | `createEmptyQueue()` L79-88 构造无 `itemIds` 的快照（需随 DTO 更新） |
| `src/test/mockIpc.ts` | `makeQueueSnapshot()` L114-124（需补默认 itemIds）；`makeMockIpc` L130 起 |
| `src/adapters/lyrion/playerAdapter.ts` | `PlayerAdapter` L67-98；`sameQueueContent` L200-221；`applyFreshQueue` L248-260（`incoming.revision < current` 丢弃；同 revision 同内容丢弃；否则写入+notify）；`applyPlaybackSnapshot` L262-296；`applyPlayerView` L298-301；`refreshQueue` L303-330（`queueRefreshInFlight/queued` 合并）；`applyEvent` L332-347（state track 变化 / trackEnded 触发 refreshQueue）；`runCommand` L469-483（失败写 `commandError` 并抛出，不改队列）；`setRepeat`/`setShuffle` L558-569（`applyFreshQueue(queue)`）；`setQueue` L570-575（`applyPlayerView`） |
| `folia/src/services/lyrionPlaybackRuntime.ts` | `installLyrionPlaybackRuntime` L107；`mapQueue` L117-124（按 `revision + ids` 缓存成 `SongResult[]`）；`pickCurrentTrack` L126-143（按 `snapshot.trackId` 在 `queue.items` `findIndex`）；`sync()` L145-217（`playQueue` 仅 `!sameSongSequence` 时写 L180；`currentSong` 仅 key 变化时 `makeSongCurrent` L156-160；`playerState`/`isLoadingToPlay`/`duration` 等）；`runCommand` L219-226；`playSong` L278-323（`adapter.setQueue` 整表替换 + 过滤不可用）；`clearQueue` L360-362（提示不支持） |
| `folia/src/services/lyrionPlaybackBridge.ts` | `LyrionPlaybackRuntime` L38-58；`activeRuntime`/`isLyrionPlaybackActive` L69-71；`lyrion*` 转发 L73-139。**无队列删除/移动方法** |

### A.4 Folia 队列编辑现状

- 统一入口 `folia/src/components/app/player-panel/createQueueMutations.ts`（`App.tsx:985-992` 用 `useMemo` 创建，依赖 `currentSong`/`playQueue`）：
  - `updateQueueOrder(nextQueue)` L77-85：`isLyrionPlaybackActive()` 时 `showQueueEditUnsupported()` 并 return；Web 模式 `setPlayQueue` + `persistLastPlaybackCache` + `refreshPrefetchAfterQueueEdit`。
  - `removeQueueSong(index)` L87-89：`playQueue.filter` → `updateQueueOrder`（不区分当前项）。
  - `moveQueueSongToEnd(index)` L91-97：splice + push。
  - `moveQueueSongToNext(index)` L99-103：`moveQueueItemToNext(playQueue, index, queueIndexOf(playQueue, currentSong))`（`folia/src/utils/queueReorder.ts`）。
  - `moveQueueSong(from, to)` L106-110：`moveQueueItem(playQueue, from, to)`（`to` 为移除后最终下标）。
  - `applyQueueBatchOperation` L112-142：Lyrion 模式拦截；Web 模式批量 remove 跳过当前项（`folia/src/utils/queueBatchOperations.ts:28-34` `skippedCurrentCount`）。
  - `setQueueOrder` = `updateQueueOrder`（速记簿队列页）。
- 调用方：`buildPlayerPanelModel.ts` L96-98/L171-173/L260-262 透传；`UnifiedPanel.tsx` L109-118/L429-448 透传；`QueueTab.tsx` L31-46 props、L106-125 行内按钮（**当前播放行未禁用删除**）；`queueSurface.ts` L22/L47-51；`WallToolsQueueIsland.tsx` L195-222（`playNext`/`remove` 有 `!isPlayingRow` 守卫，`moveToEnd` 无）；`useAppWallToolsHost.ts` L35-38/L73-77；`useRemoteQueueCommands.ts` L15/L51-52；`usePlaybackQueueController.ts`：`shuffleQueue` L1929-1976（Lyrion 走 `lyrionToggleShuffle`）、`clearQueue` L1993-2004（Lyrion 走 `lyrionClearQueue` → 提示不支持）。

### A.5 缺口

| 层 | 缺口 |
| --- | --- |
| lyrion-core DTO | `QueueSnapshot` 无条目身份、无 `itemIds` |
| `QueueModel` | 无 `QueueItemId`、无 remove/move、无 shuffle 未来段移动规则 |
| `PlayerService` | 无对应 `PlayerCommand` / handler |
| Tauri 命令层 | 未注册两命令 |
| `ipc.ts` / `mockIpc.ts` | 无方法 |
| `playerAdapter` | 无方法、无编辑串行链、无陈旧 revision / 目标身份校验 |
| `lyrionPlaybackBridge` / `lyrionPlaybackRuntime` | 无队列编辑方法、无渲染快照 → itemId/revision 解析 |
| `createQueueMutations` | Lyrion 模式下拒绝所有编辑 |

---

## B. IPC 契约草案（终稿）

### B.1 `QueueItemId` 与 `QueueSnapshot` 的扩展

**目标**：同一 `track_id` 可出现在队列多处（`set_items` 不查重），必须为每个队列条目分配稳定、唯一、不复用的身份；命令只按 `QueueItemId` 定位，绝不按 `track_id` 或纯下标定位条目。

**提案（Rust）**：

```rust
/// 队列条目身份：不透明字符串，模型内单调递增生成、不复用、仅本队列实例有效。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct QueueItemId(pub String);
```

- 生成：`QueueModel` 持有内部计数器 `next_item_id: u64`（从 1 起）；`set_items` 为每个新条目分配 `QueueItemId(format!("qi-{n}"))`。**不复用**、**跨 `set_items` 重置不需要**（继续递增即可保证实例内全局唯一；即使重置也不会与现存快照混用，因为旧队列已整体替换）。
- 持有关系：编号属于**队列条目**，随条目移动；`set_shuffle` / `set_repeat` / `set_current` 不改变 ID；`move` 保持 ID；`remove` 永久丢弃该 ID。
- 序列化：字符串（避免 `u64` 在 JS `number` 的精度问题）；TS `export type QueueItemId = string`。

**DTO 扩展（提案，选择并行数组而非改 `items` 形状）**：

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueSnapshot {
    pub revision: u64,
    pub current_index: Option<u32>,
    pub item_ids: Vec<QueueItemId>,   // 与 items 一一对齐：item_ids[i] 是 items[i] 的队列条目身份
    pub items: Vec<TrackSummary>,
    pub context: Option<QueueContext>,
    pub repeat: RepeatMode,
    pub shuffle: bool,
}
```

- 不变量：`item_ids.len() == items.len()`；`item_ids` 内所有值互异（`set_items` 新 ID、`move` 排列、`remove` 删除都保持）。
- 选并行数组的理由：现有所有前端/后端读取 `queue.items`（`TrackSummary`）的代码零改动；不污染 `TrackSummary`（曲库元数据模型，同一曲目在曲库列表/搜索结果里不应带队列身份）；`snapshot()` 原样 `clone` 即可。
- 被否决的替代：① 在 `TrackSummary` 加 `queueItemId`（污染全局 DTO 与 DB 无关字段）；② 将 `items` 改为 `{ itemId, track }` 包装数组（改动 `QueueSnapshot` 所有消费者、`mapQueue`、`pickCurrentTrack`、测试夹具与前端 `queue.items.map(t=>t.id)`，爆炸半径最大）。
- `QueueSnapshot::empty()` 增加 `item_ids: Vec::new()`；TS `createEmptyQueue()`/`makeQueueSnapshot()` 增加 `itemIds: []`（或按传入 `items` 生成确定性默认值）。
- 兼容性：新增字段为附加字段；`player_get_queue` / `player_set_repeat` / `player_set_shuffle` / `player_set_queue` / `player_get_state` / `app_bootstrap` 返回的 `QueueSnapshot` 自动带 `itemIds`，既有命令参数与语义不变（决策 9「不修改 `player_set_queue` 既有语义」）。

### B.2 `player_remove_queue_item`

| 项 | 契约 |
| --- | --- |
| Tauri 签名 | `async fn player_remove_queue_item(state: State<'_, AppState>, queue_item_id: String, expected_revision: u64) -> ApiResult<QueueSnapshot>` |
| JS 调用（camelCase） | `invoke("player_remove_queue_item", { queueItemId, expectedRevision })`；`IpcBridge.playerRemoveQueueItem(queueItemId: QueueItemId, expectedRevision: number): Promise<QueueSnapshot>` |
| 参数 | `queueItemId`：目标条目身份（取自 `QueueSnapshot.itemIds[i]`）；`expectedRevision`：**必填**，调用方所看到的队列快照 `revision` |
| 成功返回 | 完整 `QueueSnapshot`（见 §B.7）：新 `revision = 旧 + 1`、删除后的 `items`/`itemIds`、重映射后的 `currentIndex`、`context/repeat/shuffle` 不变；**目标不是当前项时** |
| 副作用 | 只改 `QueueModel`（`items`/`item_ids`/`order`/`current_index`/`revision`）；**不调用 `EngineControl`、不调 `next_request_id`、不调 `complete_engine_command`、不写 DB、不 emit `player:error`**（与 `SetRepeat`/`SetShuffle` 一致） |
| 当前项规则 | **任何播放状态下**目标为当前关联项（`item_ids[current_index] == queueItemId`）→ `CONFLICT`，状态完全不变（决策 5 / §D） |
| 队列变空 | 只有 `current_index == None` 且删除最后一项时才可能；合法删除非当前项后 `items` 为空、`current_index=None`、`itemIds=[]` |

### B.3 `player_move_queue_item`

| 项 | 契约 |
| --- | --- |
| Tauri 签名 | `async fn player_move_queue_item(state: State<'_, AppState>, queue_item_id: String, to_index: i64, expected_revision: u64) -> ApiResult<QueueSnapshot>` |
| JS 调用（camelCase） | `invoke("player_move_queue_item", { queueItemId, toIndex, expectedRevision })`；`IpcBridge.playerMoveQueueItem(queueItemId: QueueItemId, toIndex: number, expectedRevision: number): Promise<QueueSnapshot>` |
| 参数 | `queueItemId`：被移动条目的身份；`toIndex`：该条目移动完成后的**最终 items 下标**（移除后插入语义，与 Web 模式 `moveQueueItem(from, to)` 一致，`0 <= toIndex < items.len()`）；`expectedRevision`：必填 |
| 成功返回 | 完整 `QueueSnapshot`：新 `revision = 旧 + 1`（`from == to` 时无变化、不 +1）；`items`/`itemIds` 按 splice 移动；`currentIndex` 按下标映射重算（保持当前条目身份）；shuffle 关闭时 `order = 0..n`；shuffle 开启时按 §C.4.2 更新 `order`；`context/repeat/shuffle` 不变 |
| `from == to` | 边界合法且 revision 匹配时：**no-op 成功**，原样返回当前 `QueueSnapshot`，**不 bump revision**（对齐 Web `moveQueueItem` 返回同一数组、调用方 return） |
| 副作用 | 同 §B.2：只改 `QueueModel`，不触碰引擎/事件/DB |
| 当前项移动 | 允许；当前曲目（条目对象/ID/track_id）、`position`、`epoch`、`playback_status` 全部不变（决策 6、§C.5） |

### B.4 校验顺序与错误语义（两命令统一）

顺序固定为：**① 参数形态（IPC 反序列化/数值合法）→ ② expectedRevision → ③ 目标 QueueItemId 存在 → ④（move）toIndex 边界 → ⑤（remove）当前项拒绝 → ⑥ 变更**。①–⑤ 任何失败都**不修改 `QueueModel`、不 bump revision、不触碰引擎、不 emit `player:error`**。

| 场景 | 错误码 | message（提案） | 状态影响 |
| --- | --- | --- | --- |
| `expectedRevision` 与 `queue.revision` 不相等 | `CONFLICT` | `"queue revision mismatch"` | 无；**前端不自动重试**，重读权威快照后由用户重试（§E.2.4） |
| 空队列 或 `queueItemId` 不在当前 `item_ids` 中均会落到「目标不存在」 | `NOT_FOUND` | `"queue item not found"` | 无 |
| 目标 id 存在于队列但属于重复 track_id 的其他条目 | 按目标 id 精确命中，不是错误 | — | — |
| （move）`toIndex < 0` 或 `toIndex > u32::MAX` | `VALIDATION` | `"queue index is out of range"` | 无（Tauri 包装层拦截，不进循环） |
| （move）`toIndex >= items.len()` | `VALIDATION` | `"queue index is out of range"` | 无 |
| （move）`toIndex == from_index`（校验通过后） | **非错误** | — | no-op 成功；返回原快照；revision +0 |
| （remove）目标 `queueItemId == item_ids[current_index]`，**任何播放状态** | `CONFLICT` | `"cannot remove the currently playing queue item"` | 无；不触碰引擎 |
| 空队列上的 remove / move | `NOT_FOUND`（目标不存在）；`toIndex` 边界不先于目标查找 | `"queue item not found"` | 无 |
| 通道满（500ms send 超时） | `AUDIO_INTERNAL` | `"player command channel is full"` | 无（既有 dispatch 行为） |
| 回复超时（5s）/服务已停止 | `AUDIO_INTERNAL` | 既有文案 | **结果不确定**（命令可能已执行）；走 §E.4 收敛，不重发原命令 |
| `expectedRevision` 缺失/非整数/负数 | Tauri 参数反序列化失败（未必是标准 `ApiError` DTO） | — | 前端始终传合法整数（`Number.isSafeInteger(revision) && revision >= 0`），否则禁用编辑并刷新；是否统一错误格式见 §H.1-R8 |

> 说明：`expectedRevision` 校验在目标查找之前——旧 revision 下目标 id 往往已不存在（`set_items` 重新分配 id），优先返回 `CONFLICT` 才能明确告知「队列已变」而非误导性 `NOT_FOUND`。

### B.5 revision 递增规则

| 操作 | `queue.revision` 变化 | 说明 |
| --- | --- | --- |
| `player_move_queue_item`：from ≠ to（成功） | 恰好 +1 | 一次 `bump_revision`；不得走 `set_items`/`set_current` 造成多次自增 |
| move：from == to | +0 | no-op |
| remove 非当前项（成功） | 恰好 +1 | 一次 bump |
| remove 当前项（D1 拒绝） | +0 | 校验失败 |
| 任何 `expectedRevision` 冲突 / 目标不存在 / 越界 | +0 | — |
| 既有 `set_items`（`set_queue`/`load` 替换队列）、`set_repeat`、`set_shuffle`、`set_current` | 既有规则不变（各自 +1；`set_queue` 可 +2） | 不修改既有语义 |
| 纯播放 position 更新（`player:progress` / `PositionTick`） | **+0** | `QueueModel` 完全不参与；只在 `PlaybackStateSnapshot` 上变化 |
| 引擎 `player:state`（play/pause/seek/volume 等，不改队列） | **+0** | 队列 revision 仅由 `QueueModel` 变更驱动 |

- `revision` 仍为 `u64`、`wrapping_add`（queue.rs:176-178）；前端只判相等/新旧，不做差值推断。
- 「实际队列结构或播放顺序发生变化」= `items`/`item_ids` 顺序或成员变化、`order` 变化、`current_index` 变化；全部由 `QueueModel` 方法内的 `bump_revision` 覆盖。
- 前端 `expectedRevision` 与快照 `revision` 同为 JS `number`：快照 revision 超过 `Number.MAX_SAFE_INTEGER` 时禁止编辑并要求刷新/重建会话（正常会话不可达，见 §H.1-R8）。

### B.6 Rust 内部结构（提案）

```rust
// crates/lyrion-core/src/types.rs
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct QueueItemId(pub String);

// src-tauri/src/player/queue.rs
pub(crate) struct QueueModel {
    items: ...,           // 既有
    item_ids: Vec<QueueItemId>,  // 新增：与 items 严格对齐
    next_item_id: u64,           // 新增：从 1 递增，不复用
    current_index: Option<u32>,
    order: Vec<u32>,             // 既有：固定播放顺序（排列 of item indices）
    ...
}

pub(crate) struct RemoveOutcome {
    removed: TrackSummary,
    removed_item_id: QueueItemId,
}

// 只读/查询
pub(crate) fn revision(&self) -> u64;
pub(crate) fn item_id_at(&self, index: u32) -> Option<&QueueItemId>;
pub(crate) fn find_index_by_item_id(&self, id: &QueueItemId) -> Option<u32>;
pub(crate) fn is_current_item(&self, id: &QueueItemId) -> bool; // item_ids[current_index] == id

// 变更（调用方已校验 revision / 目标存在 / 非当前项 / 边界）
pub(crate) fn remove_at(&mut self, index: u32) -> RemoveOutcome;          // 删除并重排 items/item_ids/order/current_index，revision+1
pub(crate) fn move_item(&mut self, from: u32, to: u32) -> bool;          // from==to 返回 false（无改动）；否则按 §C.4 更新并 revision+1
```

`PlayerCommand` 新增（`expected_revision: u64` 必填）：

```rust
RemoveQueueItem {
    queue_item_id: QueueItemId,
    expected_revision: u64,
    reply: Sender<ApiResult<QueueSnapshot>>,
},
MoveQueueItem {
    queue_item_id: QueueItemId,
    to_index: u32,
    expected_revision: u64,
    reply: Sender<ApiResult<QueueSnapshot>>,
},
```

- `PlayerServiceHandle::remove_queue_item(queue_item_id, expected_revision)`、`move_queue_item(queue_item_id, to_index, expected_revision)`：复用 `set_repeat`/`set_shuffle` 的 `bounded(1)` + `dispatch` + `await_reply` 写法（service.rs:330-340）。
- `lib.rs` 包装层：`queue_item_id: String` → 非空校验（空串 `VALIDATION`）→ `QueueItemId(queue_item_id)`；`to_index: i64` → 负数/`u32::try_from` 溢出 `VALIDATION`；`expected_revision: u64` 必填。`generate_handler!` 注册两命令。
- `handle_command` 新增两分支（`drain` 由 `run()` 在命令前完成，L646-649；两分支不触碰引擎、不调用 `complete_engine_command`）：
  - Remove：`queue.revision() != expected_revision` → `CONFLICT`；`find_index_by_item_id` None → `NOT_FOUND`；`is_current_item` → `CONFLICT`（D1，任何状态，只读 `QueueModel.current_index`，**不读引擎状态**）；否则 `queue.remove_at(index)` → `Ok(queue.snapshot())`。
  - Move：revision → `CONFLICT`；目标 `find_index_by_item_id` → `NOT_FOUND`；`to_index as usize >= queue.items.len()` → `VALIDATION`；`from == to` → `Ok(queue.snapshot())`（无 bump）；否则 `queue.move_item(from, to)` → `Ok(queue.snapshot())`。
- 不修改 `handle_set_queue`、`handle_load`、`apply_queue_for_load`、`command_load_index`、`apply_ended_queue_action` 的既有逻辑；仅 `set_items` 按 §B.1 分配新 `QueueItemId`（`player_set_queue` 的请求/响应语义、load 行为、revision 规则不变，响应新增 `itemIds` 字段）。

### B.7 返回完整 `QueueSnapshot` 的论证

1. **与既有命令同构**：`set_repeat`/`set_shuffle`/`get_queue` 均返回完整 `QueueSnapshot`；前端 `applyFreshQueue` 的单调 revision 合并、`sameQueueContent` 比较、runtime `mapQueue` 缓存都按完整快照设计。
2. **成功即权威、失败不污染**：完整快照使「命令成功」与「store 更新」一一对应，不需要把本地计算与增量补丁拼接（后者正是旧快照覆盖新状态的来源）。
3. **统一返回类型**：D1 下两命令不改变播放状态 → 均返回 `QueueSnapshot`（不返回 `PlayerStateView`）；前端成功路径无需额外 `player_get_queue`/`player_get_state`（避免「成功但读失败」的伪失败，见 §E.4）。
4. **体积可控**：`items` 为 `TrackSummary` 数组、`itemIds` 为短字符串数组；队列规模与 `set_repeat`/`set_shuffle` 已在每次返回的量级相同；`order` 仍不暴露。
5. **`itemIds` 必须随快照返回**：否则前端无法为渲染后的队列条目提供可在 Rust 校验的 `QueueItemId`，也构不成「渲染快照 → 命令参数」的一致三元组 `(revision, index, queueItemId)`。

---

## C. `QueueModel` 索引映射、Shuffle 语义与状态保持

### C.1 数据结构与不变量（核对 queue.rs 真实字段后）

```text
items:    Vec<TrackSummary>  // 用户可见队列列表顺序（QueueTab 显示的就是它）
item_ids: Vec<QueueItemId>   // 新增，与 items 一一对齐
order:    Vec<u32>           // 固定播放顺序，是 0..n 的排列（shuffle off 时 = 0..n）
current_index: Option<u32>   // 当前条目在 items 中的下标（不是 order 中的位置）
revision: u64
```

关键事实（原代码）：`next_index()` 先取 `current_index?`，再在 `order` 中找它的位置 `pos`，然后返回 `order[pos+1]`（RepeatOff 边界为 None / RepeatAll 回绕 / RepeatOne 返回自身）；`previous_index()` 反向同理（queue.rs:109-148）。因此 **`order[0..=pos]` 就是「已播放顺序 + 当前项」，`order[pos+1..]` 就是「尚未播放的实际播放顺序」**（`current_index == None` 时无当前项，整段 `order` 视为未播放顺序）。`items` 顺序与 `order` 顺序在 shuffle 开启时互相独立；这正是 shuffle 移动必须专门映射的原因。

### C.2 重复 `track_id` 的唯一 `QueueItemId` 表达

- 队列允许 `items[i].id == items[j].id`（i ≠ j），两者 `item_ids[i] != item_ids[j]`。
- 命令目标只认 `queueItemId`；`find_index_by_item_id` 按 `item_ids` 精确匹配，**不调用 `find_index(track_id)`**（后者返回第一个匹配，queue.rs:101-106）。
- `current_index` 的下标映射（§C.3/§C.4）与 `QueueItemId` 绑定在同一个 `items` 位置上：移动/删除后 `items'[current_index']` 与 `item_ids'[current_index']` 仍是原来的那个条目对象与 ID，不会因重复 track_id 漂移到另一个出现。
- 前端展示侧（`lyrionPlaybackRuntime.pickCurrentTrack` L130-136 目前用 `items.findIndex(id === snapshot.trackId)`）建议改为优先使用 `snapshot.currentIndex` 定位当前 `SongResult`，否则重复曲目时当前行高亮/当前曲目展示可能取到第一个重复项（属可选修正，见 §F.3）。

### C.3 删除非当前项（确定）

设目标下标 `r`（由 `queueItemId` 定位），`r != current_index`：

| 字段 | 变化 |
| --- | --- |
| `items` | `remove(r)` |
| `item_ids` | `remove(r)`（与该条目同步） |
| `current_index` | `Some(c)`：`r < c` → `Some(c - 1)`；`r > c` → `Some(c)`；`None` 保持 `None` |
| `order` | 删除值 `r`；其余元素中 `> r` 的减 1（shuffle 开启时随机序列相对顺序保持不变；关闭时仍是 `0..n-1` 恒等排列） |
| `revision` | +1（仅一次 `bump_revision`） |
| 当前条目身份 | `items'[current_index']` 与 `item_ids'[current_index']` 仍是原条目（track_id 不变） |
| `context/repeat/shuffle` | 不变 |
| 引擎 / epoch / position / status | 不变（不触碰引擎） |

- `r == current_index` 走 D1 拒绝（§D），永远不到达上述变更。
- `order` 在 shuffle 开启/关闭两种情况下都保持「`order` 是 `0..new_len` 排列」不变量。

### C.4 移动（`player_move_queue_item`）——具体索引映射

输入：`queueItemId` 定位旧下标 `from`；`toIndex` 为最终下标 `to`；校验通过后若 `from == to` 直接返回（不改、不 bump）。

设 `n = items.len()`；定义 items 列表下标映射函数 `map(i)`（旧下标 → 新下标，`0..n` 上的双射）：

```text
map(i) =
  to                    if i == from
  i - 1                 if from < i <= to        // 被移项向后移动，中间项左移
  i + 1                 if to <= i < from        // 被移项向前移动，中间项右移
  i                     otherwise
```

**步骤 1（items / item_ids / current_index）**：

1. `items`：`let item = items.remove(from); items.insert(to, item);`
2. `item_ids`：同样 `remove(from); insert(to, id)`（`QueueItemId` 跟随条目移动，不变）。
3. `current_index = current_index.map(|c| map(c))`。因为 `map` 是双射，`items'[current_index']` 与 `item_ids'[current_index']` 仍是移动前那个条目（§C.5）。

**步骤 2（`order`，按 shuffle 状态分支）**：

#### C.4.1 Shuffle 关闭（`shuffle == false`）

`order` 的语义就是 `items` 列表顺序 → 直接 `order = (0..n as u32).collect()`（恒等排列；与对旧恒等排列套 `map` 等价）。移动后播放顺序即新列表顺序；`current_index` 用步骤 1 映射。

- 示例：items `[A,B,C,D]`、current B(1)、order `[0,1,2,3]`；移动 D(3)→to 0：新 items `[D,A,B,C]`，map(0)=1,map(1)=2,map(2)=3,map(3)=0 → `current_index'=2`（B）；order=`[0,1,2,3]` 即 `[D,A,B,C]`，next 从 B(2) 到 C(3)。

#### C.4.2 Shuffle 开启（`shuffle == true`）——影响未播放段，前缀不动

先取旧状态：`old_no_current_pos = current_index.and_then(|c| order.iter().position(|&x| x == c))`（记为 `Some(pos)` 或 `None`）。

- **前缀（已播放 + 当前项）**：`prefix_old = match pos { Some(p) => order[..=p], None => [] }`
- **未播放段（未来）**：`future_old = match pos { Some(p) => order[p+1..], None => order[..] }`
- 某条目属于前缀 ⇔ 它在 `order` 中的位置 ≤ `pos`（若 `pos` 存在）。

**完整映射规则**：

```text
prefix_new = [ map(i) for i in prefix_old ]           // 顺序不变，仅下标重映射

moved_in_prefix = (old position of `from` in order) 存在且 <= pos   // pos=None 时为 false

if moved_in_prefix:
    // 移动的是当前项或已播放项：未来顺序不变（只做下标重映射）
    future_new = [ map(i) for i in future_old ]
else:
    // 被移项原本在未来段（或当前项不存在，整段都是未来）
    future_rem = [ map(i) for i in future_old if i != from ]     // 移除被移项，其余保持相对顺序

    确定要插入 future_rem 的位置 k（0..=future_rem.len()）：
      if to == n - 1:                       // 移到可见列表末尾（“置底”按钮）
          k = future_rem.len()              // 放到未来顺序的最后
      else if to == 0:                      // 移到可见列表开头
          k = 0                             // 放到未来顺序的最前
      else:
          pred_new = to - 1                 // 新可见列表中紧邻被移项之前的条目
          if pred_new 出现在 future_rem 中（位置为 q）:
              k = q + 1                     // 在实际播放顺序中插到 pred 之后
          else:
              k = 0                         // pred 是当前项或已播放项 -> 放到未来顺序最前（即“下一首”）

    future_new = future_rem[..k] ++ [to] ++ future_rem[k..]

order_new = prefix_new ++ future_new
current_index' = map(current_index)       // 若 pos 存在，断言 order_new[pos] == current_index'
```

**映射规则说明（为何这样设计）**：

1. **前缀不变**：`prefix_new` 与 `prefix_old` 一一对应（仅下标重映射）→ 已播放顺序与当前项在 `order` 中的位置 `pos` 不变 → `previous_index()` 仍沿原历史回退，当前曲目身份不变。
2. **当前项/已播放项被移动**：它留在 `order` 的 `pos` 位置（`moved_in_prefix` 分支），未来段不被扰动；满足「当前曲目和已经经过的播放顺序保持不变」（决策 6 与 shuffle 约束）。
3. **未来项被移动**：
   - `to == currentIndex + 1`（“下一首播放”）：Web 逻辑算出的 `to` 使新列表中 `to-1` 正好是当前项（若被移项在当前位置之后：`to = c+1`，当前在 `c`；若在当前之前：`to = c`，当前被挤到 `c-1`）→ `pred_new` 是当前项，不在 `future_rem` → `k = 0` → 插到未来段最前 → **下一首就是它**。
   - `to == n-1`（“置底”）：`k = future_rem.len()` → 放到未来段末尾 → **最后播放**（不依赖 pred 在随机序中的偶然位置）。
   - `to == 0`：`k = 0` → 移到最前 → **下一首播放**。
   - 一般拖动 `to`：若新位置的前一个可见条目属于未来段，则在实际播放顺序中插到它后面；若前一个是当前项/已播放项，则放在未来段最前（不能插入已播放段）。
4. **相对顺序保持**：除被移项外的未来条目在 `future_rem` 中保持原相对顺序（随机性不被重新洗牌）。
5. **边界**：`n == 1` 时 `from == to == 0` → no-op，不进入本算法；`current_index == None` 时 `prefix_old=[]`、整段按未来处理；`future_rem` 为空时 `k=0` → `future_new=[to]`。
6. **`order` 合法性**：`map` 是 `0..n` 双射、`from` 恰好出现一次且被移除后补入 `to`（`to` 也是有效下标且不在 `future_rem` 中，因为 `to != from`）→ `order_new` 仍是 `0..n` 的排列，长度 n、无重复。

**演算示例**（`items` 顺序与 `order` 顺序刻意不同）：

- **S1 基础状态**：`items=[A,B,C,D,E]`（下标 0..4），`order=[0,3,1,4,2]`（实际播放：A,D,B,E,C），`current_index=0`（A），`pos=0`，`prefix_old=[0]`，`future_old=[3,1,4,2]`。
  - **S1a 移动 E（4）到 `to=1`（“下一首”）**：`map(0)=0,map(1)=2,map(2)=3,map(3)=4,map(4)=1`；新 items `[A,E,B,C,D]`。E 在未来段 → `moved_in_prefix=false`；`future_rem = [map(3),map(1),map(2)] = [4,2,3]`；`to=1 ≠ n-1`、`≠0`；`pred_new=0`（当前项 A）不在 `future_rem` → `k=0`；`future_new=[1,4,2,3]`；`order_new=[0,1,4,2,3]` = A,E,D,B,C。**E 成为下一首，A 仍当前，D→B→C 相对顺序不变**。`current_index'=map(0)=0`。
  - **S1b 移动 B（1）到 `to=4`（“置底”）**：`map(0)=0,map(1)=4,map(2)=1,map(3)=2,map(4)=3`；新 items `[A,C,D,E,B]`。`future_rem = [map(3),map(4),map(2)] = [2,3,1]`；`to=4==n-1` → `k=3`；`future_new=[2,3,1,4]`；`order_new=[0,2,3,1,4]` = A,D,E,C,B。**B 最后播放**。`current_index'=0`（A）。
  - **S1c 移动当前项 A（0）到 `to=2`**：`map(0)=2,map(1)=0,map(2)=1,map(3)=3,map(4)=4`；新 items `[B,C,A,D,E]`。原序中 0 的位置 = 0 ≤ pos(0) → `moved_in_prefix=true`；`prefix_new=[map(0)]=[2]`；`future_new=[map(3),map(1),map(4),map(2)]=[3,0,4,1]`；`order_new=[2,3,0,4,1]` = A,D,B,E,C（下标对应新 items）。**A 仍在 order 位置 0（当前），未来段相对顺序 D,B,E,C 未变**；`current_index'=2`（`order_new[0]==2` ✓）。
  - **S1d 移动已播放项**（设 `current_index=4`（E），`order=[0,3,1,4,2]` → `pos=3`，`prefix_old=[0,3,1,4]`（A,D,B,E），`future_old=[2]`（C））。移动 A（0）到 `to=3`：`map(0)=3,map(1)=0,map(2)=1,map(3)=2,map(4)=4`；`moved_in_prefix=true`（0 在 order 位置 0 ≤ 3）→ `prefix_new=[3,2,0,4]`（A,D,B,E 顺序不变，仅下标变），`future_new=[1]`（C）；`order_new=[3,2,0,4,1]`；`current_index'=4`（E），`order_new[3]=4` ✓。已播放顺序与未来顺序均保持相对顺序。
- **S2 Shuffle 关闭**：`items=[A,B,C,D]`、current B(1)、`order=[0,1,2,3]`；移动 D(3)→0 → items `[D,A,B,C]`、`current_index'=2`（B）、`order=[0,1,2,3]`（D,A,B,C）。

### C.5 保持 `current_track_id`、`current_index`、`position`、`epoch`、`playback_status` 不变

**引擎侧**：两命令在 Rust 内只调用 `QueueModel` 方法，**不调用 `EngineControl` 任何方法**、不调用 `next_request_id()`、不调用 `complete_engine_command()`、不 emit 事件。因此：

| 字段 | 移动/删除非当前项后 | 原因 |
| --- | --- | --- |
| `current_track_id`（条目身份） | 不变 | `items`/`item_ids`/`current_index`/`order` 联合映射，当前条目对象与 `QueueItemId` 均保留 |
| `current_index` | 变为 `map(c)` | §C.3 / §C.4 步骤 1；`items'[current_index'].id` 与 `item_ids'[current_index']` 等于移动前对应值 |
| `position_ms` / `at_unix_ms` | 不变 | 引擎时钟完全未触碰；`player:progress` 继续按原锚点外推 |
| `epoch` | 不变 | 未调用 `engine.load`/`stop`（`next_epoch` 只在 load/stop 内，engine.rs:1034、1183） |
| `playback_status` / `buffering` | 不变 | 未调用 `play_status` 任何转换（`play`/`pause`/`stop`/`load` 均未调用） |
| `request_id` | 不变 | 未调用 `next_request_id()` |
| 事件 | 无新 `player:*` 事件 | 既没有引擎状态变化，也不合成 `player:error`（校验失败同样不 emit，与 `set_queue` 校验失败测试 service.rs:3189-3216 一致） |
| 队列 `revision` | +1（实际变更）；no-op/失败 +0 | §B.5 |
| 纯 position 更新 | 队列 `revision` 不增 | PositionTick 不经过 `QueueModel` |

**前端展示侧**（成功返回快照后）：`adapter.applyFreshQueue(result)`（`result.revision` 更大 → 接受）→ `notify()` → `sync()`：
- `mapQueue` 缓存 key 含 `revision` 与 ids → 重建 `SongResult[]`；`sameSongSequence` 检测顺序变化 → 仅更新 `usePlaybackStore.playQueue`。
- `pickCurrentTrack` 的 `snapshot.trackId` 未变 → `trackChanged=false` → 不调用 `makeSongCurrent`，`lyrics`/`cachedCoverUrl`/`currentLineIndex` 不被清空；`playerState`/`isLoadingToPlay`/`duration` 由未变的 playback 快照映射；`audioSettingsStore` 不变。
- 位置继续由 `adapter.getPositionSeconds()` 基于未变的 `atUnixMs` 外推。
- 若采纳 §C.2 的 `pickCurrentTrack` 修正（优先 `snapshot.currentIndex`），重复 id 场景也能正确定位当前条目。

### C.6 RepeatOne / RepeatAll 下普通队列编辑不改变播放控制语义

| 模式 | `next_index`/`previous_index` 既有规则（queue.rs:109-148） | 编辑后 |
| --- | --- | --- |
| `RepeatOne` | `next_index() == current_index`（重播当前）；`previous_index()` 同样返回当前 | 移动/删除非当前项不改 `repeat`、不改 `current_index` 指向的条目身份；`next`/`previous` 仍返回 `current_index` → 自动切歌仍 seek 0 重播当前。**调整未来 `order` 不影响 RepeatOne 的下一首语义**（因为 `next_index` 不读 `order[pos+1]`）。若删除当前项 → D1 拒绝，不出现「RepeatOne 指向已删项」问题 |
| `RepeatAll` | `next_index() = order[(pos+1) % n]`；`previous_index() = order[(pos+n-1) % n]` | 编辑后 `order` 仍为合法排列、`pos` 不变 → 回绕规则不变：未来段按 §C.4.2 调整，播到未来段末尾后回绕到 `order[0]`（已播放段开头，若存在）；删除非当前项后回绕跳过被删项。`repeat` 字段不变 |
| `RepeatOff` | 到 `order` 末尾停（Ended） | 未来段末尾仍停；删除队尾非当前项不受影响；删除当前项 D1 拒绝 |
| `shuffle` 开关 | `set_shuffle` 既有语义不变 | 移动/删除不改 `shuffle` 字段；关闭时 `order=0..n`；开启时按 §C.4.2；不重新随机 |

测试见 §G（G.2 Q12-Q15、G.4）。

### C.7 与 `player_set_queue` 的对比（不改既有语义）

| 项 | `player_set_queue`（既有，不改） | 新命令 |
| --- | --- | --- |
| 是否 `engine.load` | 是（`start_ms=0`） | 否（普通移动/删除仅 `QueueModel`） |
| epoch / position / status | 递增 / 归零 / `Loading` | 不变 |
| `order`（shuffle） | `set_items` 重新 Fisher-Yates | shuffle off → `0..n`；shuffle on → 前缀不动、未来段按 §C.4.2 |
| `QueueItemId` | `set_items` 为所有新条目分配新 ID（附加字段） | 保留被移动条目的 ID；删除丢弃目标 ID |
| `current_index` | 清空后 `set_current(start)` | 按下标映射保持当前条目 |
| 返回 | `PlayerStateView` | `QueueSnapshot` |
| DB | 逐首 `resolve_track` | 不需要 |

---

## D. 删除当前播放项：D1（已裁决）与状态迁移

### D.1 引擎状态事实（`crates/lyrion-audio/src/engine.rs`、`crates/lyrion-core/src/types.rs`）

- **F1** `PlaybackStatus` 9 值（types.rs:647-657）：`Idle / Loading / Ready / Playing / Paused / Seeking / Ended / Stopped / Error`。**Buffering 不是独立状态**：`PlaybackStateSnapshot.buffering: bool`（types.rs:670）是 `Playing` 下的子标志（`handle_play` 从 Paused 恢复且缓冲不足时 `status=Playing, buffering=true`，engine.rs:1120-1127）。
- **F2** `load`（engine.rs:1008-1085）：`stop_decoder_join()` → `next_epoch()`（epoch+1、`output_enabled=0`）→ `clock.reset_epoch(..., start_ms)` → `status=Loading` → 新解码；`on_prepared` 按 `ResumeTarget`（autoplay ? Playing : Ready）落位（L1433-1479）；文件缺失/设备失败 → `enter_error`（status=Error）。
- **F3** `stop`（engine.rs:1178-1205）：`stop_decoder_join()` → `next_epoch()` → `output_enabled=0` → `close_backend()` → `status = track_id.is_some() ? Stopped : Idle` → `clock.reset_epoch(..., 0)` + `freeze_at(0)`（position 归 0）。**不清除 `track_id`**。
- **F4** `play`（engine.rs:1087-1147）：`Ready/Paused → Playing`；`Loading/Seeking` 记录延迟意图；**`Idle/Stopped/Ended/Error` 忽略**（L1142-1145）。
- **F5** `pause`（engine.rs:1149-1176）：`Playing → Paused`；`Loading/Seeking` 改写延迟意图；其他忽略。
- **F6** Ended 产生（`check_eof_drained` engine.rs:1726-1762）：`Playing` 且 EOF 已到且渲染帧追平提交帧 → `output_enabled=0`、`freeze_at(duration)`、`status=Ended`、`publish_state()` + **emit `TrackEnded`**；Ended 快照的 `position_ms` 恒等于 `duration_ms`（`publish_state` L770-776、`snapshot()` L342-348）。
- **F7** 旧 epoch 事件被丢弃：`on_prepared`（L1434）、`on_decoder_eof`（L1482）、`on_decoder_failed`（L1498）均先查 `epoch != self.epoch → return`。
- **F8** `PlayerService` 去重：`handle_track_ended`（service.rs:786-815）先 epoch 闸（`epoch < snapshot.epoch` 丢弃），再 `RecentEndedSet` 按 `EndedKey{epoch,track_id}` 去重（容量 64 FIFO，L62-88）；`reconcile_snapshot`（L856-872）的 Ended 补偿共用同一集合；每个 ended key 至多一次 `player:track-ended` + 一次 `apply_ended_queue_action`。
- **F9** `apply_ended_queue_action`（L878-899）：`RepeatOne` 且 `current_index().is_none()` → 告警停 Ended；`RepeatOne` 否则重播当前（seek 0，同一 epoch）；其他 `next_index()` Some → `command_load_index`（`set_current` revision+1 + `engine.load(...,0,true,...)`）；None（repeat off 边界）→ 保持 Ended。

### D.2 D1 裁决：任何播放状态下删除当前关联项都拒绝

**行为定义（唯一，无状态分支）**：`player_remove_queue_item` 按 `queueItemId` 找到目标下标 `idx`；若 `queue.current_index == Some(idx)`（等价 `item_ids[current_index] == queueItemId`）→ 返回 `CONFLICT("cannot remove the currently playing queue item")`。**不读取引擎状态、不调用 `EngineControl`、不改变队列/`revision`/epoch/position/status**。

| 播放状态 | 判定依据 | 是否停止引擎 | 是否 load 下一项 | 是否自动播放 | 结果 / 迁移 |
| --- | --- | --- | --- | --- | --- |
| **Playing**（含 `buffering=true`） | `QueueModel.current_index` 指向目标条目 | 否 | 否 | 不适用 | `CONFLICT`；队列、`revision`、`playback`（含 `buffering`、`atUnixMs`、`epoch`）完全不变；原曲继续播放/继续缓冲，不中断、不归零 |
| **Paused** | 同上 | 否 | 否 | 不适用 | `CONFLICT`；保持 Paused 与 position；无变化 |
| **Stopped** | 同上（`stop` 不清队列，`current_index` 仍指向该条目） | 否 | 否 | 不适用 | `CONFLICT`；保持 Stopped（position 0、track_id 仍在）；无变化 |
| **Ended** | 同上（`current_index` 仍指向刚结束的条目） | 否 | 否 | 不适用 | `CONFLICT`；保持 Ended（position=duration）；不触发下一首、不改变 repeat 行为 |
| **Buffering**（即 `Playing && buffering==true`，F1） | 同上 | 否 | 否 | 不适用 | `CONFLICT`；`buffering` 标志、队列、epoch 全部不变；缓冲完成后仍按原状态转 Playing |
| `Loading` / `Seeking` / `Ready` / `Idle` / `Error`（补充） | 同上 | 否 | 否 | 不适用 | 一律 `CONFLICT`，无任何状态变更（D1 不按状态分支） |

**没有下一项时**：与上表相同（不涉及下一项计算；`current_index` 存在时目标必为当前项 → 拒绝；不管是否队尾）。**RepeatOne / RepeatAll / Shuffle 影响**：无（拒绝发生在任何 `order`/`repeat` 计算之前；`repeat`/`shuffle` 字段不变）。**`current_index == None`（无当前项，例如队列刚开始替换的瞬态或空队列）**：目标不可能是当前项；若目标存在按 §C.3 普通删除（此时无「当前关联项」可拒绝）；若队列空 / 目标不存在 → `NOT_FOUND`。

**非当前项删除**（§C.3）：允许，`current_index` 映射、未触碰引擎，全部播放状态不变（含 Playing/Paused/Stopped/Ended/Buffering）——测试见 §G.2 S3/S4 与 §G.4。

### D.3 被否决的候选（仅作裁决记录，不实施）

| 候选 | 简述 | 被否决理由 |
| --- | --- | --- |
| D2 脱钩 | 删条目、`current_index=None`、引擎继续播 | 破坏 `current_index` 对应播放曲目；`next/previous`、自动切歌、RepeatOne/RepeatAll 全部失效直到点播 |
| D3 删并切下一首 | 删条目 + `engine.load(next)`，回 `PlayerStateView` | 引入引擎交互、`autoplay` 意图、RepeatOne/无下一项/目标 resolve 失败与事务性等分支；决策 4 要求普通删除不触碰引擎 |
| D4 删并停止 | 删条目 + `engine.stop()` | 删一首歌中断播放（体验激进）；Stopped 下 `play` 被忽略（F4），恢复成本高 |
| D1a 按状态分流 | Playing 等拒绝、Stopped/Ended 允许 | 引入状态依赖与测试矩阵膨胀；负责人明确选择「任何状态都拒绝」 |

### D.4 TrackEnded 与删除/移动的竞争（不依赖运气）

| # | 场景 | 既有机制 + 本设计 | 结果 |
| --- | --- | --- | --- |
| C1 | TrackEnded 已入通道，删除命令后到 | `run()` 取命令前先 drain + reconcile（service.rs:646-650）：ended 先处理（可能自动切歌 → `set_current` revision+1、epoch 变化）；删除命令看到的是新队列与新 revision | 若用户携带旧 `expectedRevision` → `CONFLICT`（不删）；刷新后重试按新状态判定（旧曲目已非当前，允许删除；新当前项仍 D1 拒绝） |
| C2 | 删除命令执行中，解码线程恰好 emit TrackEnded | 引擎事件走独立通道，只能在命令之间或下一 tick 被 drain；`handle_command` 不被抢占 | 删除原子完成（D1 拒绝或普通删除）后才处理 ended；ended 的 `next_index()` 基于新队列；删除非当前项不改变 `current_index`/`order` 前缀 → 自动切歌行为一致 |
| C3 | 删除非当前项后，旧当前项自然结束 | 新队列 `current_index` 正确映射、`order` 合法 → `apply_ended_queue_action` 按新队列推进一次 | 不重复推进 |
| C4 | 事件丢失，靠快照补偿 | `reconcile_snapshot` 发现 `Ended` 用同一 `recent_ended` 集合去重 | 事件路径 + 补偿路径至多一次 |
| C5 | 同一 ended 事件重复投递 | `RecentEndedSet.mark_if_new` | 幂等 |
| C6 | 用户快速连点删除/移动 | 前端串行链 + 每次携带渲染时 `(queueItemId, expectedRevision)`；第二次携带旧 revision → `CONFLICT` | 不会误删/误移另一条目；无重复推进 |
| C7 | `RepeatOne` 重播（同 epoch `handle_repeat_one_replay`）与编辑交错 | 同一事件循环串行；编辑不改当前条目身份（D1 拒删当前，移动保持 `current_index` 指向同一 `QueueItemId`） | RepeatOne 仍 `next_index()==current_index` → 不受未来 `order` 调整影响，无额外推进 |
| C8 | 移动后 `order` 改变，ended 到达 | `next_index()` 读新 `order` 从 `pos+1` 取 | 按 §C.4.2 新未来顺序推进一次，符合 shuffle 语义 |

> 不新增任何 ended 去重结构；复用 `RecentEndedSet` 与 epoch 闸。测试用 fake engine 注入迟到/重复 TrackEnded 验证（§G.2 S12、§G.5）。

### D.5 残留待确认（不阻塞 Rust 契约）

- **UI 层**：`QueueTab` 当前播放行是否禁用删除按钮（当前所有行都显示三个按钮，QueueTab.tsx:106-125）。Rust D1 已保证拒绝；禁用属可选的体验优化（见 §F.3）。`WallToolsQueueIsland` 已有 `!isPlayingRow` 守卫（L195-222），命令面板批量删除已跳过当前项（queueBatchOperations）。
- **错误提示文案 / i18n key**：前端收到 D1 `CONFLICT` 时的提示文案，实施时再定。

---

## E. 前端一致性与快照同步

### E.1 Rust 侧串行化（已具备）

- 两命令作为 `PlayerCommand` 变体进入 `bounded(64)` 通道（`COMMAND_SEND_TIMEOUT=500ms`），由唯一 `PlayerLoopState::run` 线程逐条 `handle_command`；`QueueModel` 只被该线程独占访问，**无锁、无长临界区**。
- 与 `Next`/`SetQueue`/`SetShuffle`/自动切歌天然互斥；命令执行前 `run()` 已 drain + reconcile 引擎事件（L646-650）。
- 校验失败/`CONFLICT`/`NOT_FOUND` 均不修改状态、不 emit `player:error`；`reply.send(Err(...))` 由调用方 handle 接收并回给 Tauri/IPC。
- 通道满 / 回复超时 / 服务停止沿用既有 `AudioInternal` 语义（§B.4）。

### E.2 前端串行 Promise 链（固化）

#### E.2.1 串行链实现（链尾永不卡死）

```ts
let queueEditTail: Promise<void> = Promise.resolve();

function enqueueQueueEdit<T>(task: () => Promise<T>): Promise<T> {
  const result = queueEditTail.then(task, task);      // 前一次无论成功失败都继续
  queueEditTail = result.then(() => {}, () => {});    // 吞掉尾指针拒绝，防止链卡死
  return result;                                      // 原调用方仍收到真实 resolve/reject
}
```

- 所有队列编辑（`removeQueueItem` / `moveQueueItem`）在 `createPlayerAdapter` 内共用这一条链；队列面板、墙面工具、命令面板等所有入口共享同一 adapter 实例 → 共用同一串行器。
- 任务内通过 `runCommand` 归一化错误（写 `commandError`、notify、rethrow）；链尾只用于排序，不充当错误通道。
- 每个任务开始前若 `syncPending` 为真（见 §E.4）→ 直接 reject/拒绝执行并触发 `player_get_state` 收敛；**不在未收敛状态下发送新编辑**。

#### E.2.2 命令方法签名（adapter / runtime / bridge）

```ts
// src/adapters/lyrion/playerAdapter.ts
removeQueueItem(queueItemId: QueueItemId, expectedRevision: number): Promise<QueueSnapshot>;
moveQueueItem(queueItemId: QueueItemId, toIndex: number, expectedRevision: number): Promise<QueueSnapshot>;

// folia/src/services/lyrionPlaybackBridge.ts
interface LyrionPlaybackRuntime {
  // 既有 ...
  removeQueueItem(queueItemId: QueueItemId, expectedRevision: number): Promise<void>;
  moveQueueItem(queueItemId: QueueItemId, toIndex: number, expectedRevision: number): Promise<void>;
}
```

- adapter 方法直接 `enqueueQueueEdit(() => runCommand(async () => { const q = await bridge.playerRemoveQueueItem(queueItemId, expectedRevision); applyFreshQueue(q); return q; }))`；`moveQueueItem` 同构（`playerMoveQueueItem(queueItemId, toIndex, expectedRevision)`）。
- 成功后**只应用 Rust 返回的完整 `QueueSnapshot`**（`applyFreshQueue`）；**不做任何乐观计算、不提前写 `usePlaybackStore`/`usePlaybackState`**。
- runtime 方法用 `runCommand` 包装（失败 `reportPlaybackError` 后 rethrow）；调用方（`createQueueMutations`）用 `void ... .catch(() => {})` 避免未处理 rejection（状态提示已由 runtime/adapter 呈现）。

#### E.2.3 渲染快照 → `(queueItemId, expectedRevision)` 解析（避免陈旧下标/重复 id/双击错位）

`createQueueMutations` 的 UI 回调（`removeQueueSong(index)`、`moveQueueSongToNext(index)`、`moveQueueSongToEnd(index)`、`moveQueueSong(from, to)`）拿到的是渲染时刻的 `index` 与路由闭包捕获的 `playQueue` 数组。必须把这对参数解析为**同一渲染快照**下的 `(queueItemId, expectedRevision)`：

- runtime 维护 `const queueMetaBySongs = new WeakMap<SongResult[], { revision: number; itemIds: QueueItemId[] }>()`；在 `sync()` 末尾，对 `usePlaybackStore.getState().playQueue`（当前 store 数组）写入 `{ revision: adapterSnapshot.queue.revision, itemIds: adapterSnapshot.queue.itemIds }`：
  - 若本次同步替换了新数组（顺序变化 / `playQueue` 写入），新数组拿到当前 revision/itemIds；旧数组（仍被未重渲染的闭包持有）保留旧 revision/itemIds → 旧点击携带旧 revision → Rust `CONFLICT`，不会删错条目。
  - 若顺序未变但 revision 变化（如 `set_shuffle`、同序列 `set_queue` 重建了 itemIds），store 数组不替换，但 WeakMap 对同一数组更新为最新 revision/itemIds（索引仍一一对应）→ 点击拿到最新有效 pair。
- 提供 runtime/bridge 辅助函数 `lyrionResolveQueueEditTarget(playQueue, index): { queueItemId, expectedRevision } | null`：`meta = queueMetaBySongs.get(playQueue)`；`index` 合法且 `meta.itemIds[index]` 存在且 revision 是安全整数 → 返回；否则 `null`（调用方提示「队列已变化，请刷新」并触发刷新）。
- `createQueueMutations` Lyrion 分支：
  - `removeQueueSong(index)`：`target = lyrionResolveQueueEditTarget(playQueue, index)`；`null` → 提示并刷新；否则 `lyrionRemoveQueueItem(target.queueItemId, target.expectedRevision)`（若目标正是当前项，Rust 返回 D1 `CONFLICT` → 提示）。
  - `moveQueueSongToEnd(index)`：保留 `index < 0 || index >= playQueue.length - 1` 守卫；`to = playQueue.length - 1`；同 `moveQueueSong`。
  - `moveQueueSongToNext(index)`：保留 Web 公式算 `to`（`target = currentIndex + 1`；`index < target ? target - 1 : target`；本来在那里/是当前项 → 不操作）；`moveQueueSong(from,to)` 同。
  - `moveQueueSong(from, to)`：`from === to` 或越界 → 直接 return（不调用 IPC）；否则解析 `from` 的 target 并 `lyrionMoveQueueItem(target.queueItemId, to, target.expectedRevision)`。
  - 上述 Lyrion 分支**不调用** `setPlayQueue`/`persistLastPlaybackCache`/`refreshPrefetchAfterQueueEdit`；Web 分支保持原样（§E.6）。
- 备选（更侵入）：给 `SongResult` 增加可选 `queueItemId` 字段并由 QueueTab 直接传 id；不选，因为会扩散到全局类型与相等比较。

#### E.2.4 失败恢复策略（固化）

| 失败类型 | 处理 | 是否自动重试命令 | store 状态 |
| --- | --- | --- | --- |
| `CONFLICT`（revision 过期 / D1 删除当前项） | `runCommand` 记录 `commandError`、notify、rethrow；前端提示（D1：「无法删除正在播放的曲目」；revision：「队列已变化，请重试」）；**立即触发权威快照刷新**（`player_get_queue` 或 `player_get_state`）以对齐 revision/itemIds；**不自动重试编辑命令** | 否（禁止） | 未被前端计算污染；刷新成功后被权威快照替换 |
| `NOT_FOUND`（目标 queueItemId 不在当前队列） | 同 CONFLICT：提示并刷新权威快照，不自动重试 | 否 | 同上 |
| `VALIDATION`（toIndex 越界等） | 记录错误、提示；刷新快照（可能界面已过期） | 否 | 不变 |
| `AUDIO_INTERNAL` 超时/通道满/服务已停（**结果不确定**） | 进入 `syncPending`（§E.4）；阻断新的队列编辑；用 `player_get_state` 读取权威状态（只读重试有界）；读到后以权威快照覆盖并解锁；未读到前保持错误/同步中提示，**不得重发原编辑**（可能重复删除另一项） | 否 | 不会写入猜测结果；重读成功后收敛 |
| 命令成功但 `applyFreshQueue` 抛错 / 响应缺少 `itemIds` | 视为同步未完成：`syncPending`、提示「已提交，正在同步」而非「失败」；触发 `player_get_state` 收敛；禁止用本地计算写 store | 否（不重发已成功命令） | 由后续权威重读收敛，`revision` 单调保证不倒退 |

### E.3 快照单调、乱序与「落后不得覆盖 store」

- `applyFreshQueue(incoming)`（现有 playerAdapter.ts:248-260）：
  - `incoming.revision < freshness.queue.revision` → **丢弃**（落后快照永不覆盖 store）。
  - `incoming.revision === freshness.queue.revision` 且 `sameQueueContent` 一致 → 丢弃（无通知）。
  - `sameQueueContent` 扩展为同时比较 `itemIds` 数组（长度与逐项相等），以及既有 `revision/currentIndex/repeat/shuffle/items.length/context/各 item id+title+artistDisplay`。
  - `incoming.revision > freshness.queue.revision` → 替换并 `notify()`；`sync()` 将变化镜像到 `usePlaybackStore`。
- 乱序响应：串行链保证命令按提交顺序执行与返回；即便出现并行来源（`refreshQueue`、`player:state` 触发的 `player_get_queue`）晚到且 revision 较小，也会被 `applyFreshQueue` 丢弃。`refreshQueue` 现有的 `queueRefreshInFlight/queued` 合并保持。
- 前端**不得**因收到旧快照去改写 store / 重发命令；`getQueue()` 返回的旧快照虽返回给调用方，但 `applyFreshQueue` 拒绝应用（现有测试 playerCommands.test.ts:380-392 已锁定此行为）。
- `applyPlayerView`（`player_get_state`/`player_next` 等）同样走 `applyFreshQueue` 的 monotonic 规则。

### E.4 命令成功/失败但快照同步失败的收敛（store 不得长期落后 Rust）

**正常路径**：命令响应自带完整 `QueueSnapshot` → `applyFreshQueue` 直接应用 → 无额外读取 → 成功即权威，不存在「成功但读失败」的常规窗口。

**异常路径与收敛**：

1. **命令失败（含 `CONFLICT`/`NOT_FOUND`/`VALIDATION`）**：只做「刷新快照」（`player_get_queue` 失败时退回 `player_get_state`；或直接 `player_get_state` 同时对齐 playback）。刷新失败 → 重试读取（有界退避：例如 0ms/250ms/1s/3s，具体次数实施时定；只重试读、不重试编辑）。刷新成功 → `applyFreshQueue`/`applyPlayerView`（单调）；清 `commandError` 或保留提示直到用户下次成功操作。
2. **命令结果不确定（超时/通信错误）或成功但快照应用失败**：
   - 置 `syncPending=true`（adapter 内部状态；可暴露为 `PlayerAdapterSnapshot.syncPending: boolean` 或复用 `connection="error"` + 队列编辑阻断；字段名实施时定，**不得只 `console.warn` 后继续允许基于旧代的编辑**）。
   - 阻断新的队列编辑（`enqueueQueueEdit` 检查 `syncPending` → 直接拒绝并触发收敛）。
   - 发起 `player_get_state`（权威读）：
     - 成功 → `createFreshnessState(view)` 或按 revision 合并 `applyPlayerView(view)`（注意：`refresh()` 现有实现 L445-460 用 `createFreshnessState(view)` 整表重建；需加 token/与在途命令协调，避免在途旧响应覆盖新状态——按 revision 单调的 `applyFreshQueue` + 串行链即可；若用 `createFreshnessState`，确保没有更晚的串行任务同时写入）；清 `syncPending`、`commandError`，通知 UI 解锁，store 与 Rust 对齐。
     - 失败 → 保持 `syncPending`、显示明确「队列同步失败，请重试/重启」；继续有界只读重试；窗口重新获得焦点、adapter `start()` 重新订阅、`refresh()` 等入口也可触发收敛；**在此期间绝不保持「看似正常可编辑」的旧 store**。
3. **命令成功 + store 同步完成**：清 `syncPending`/`commandError`；队列 UI 可继续编辑。
4. **`player:state` / `player:progress` 照常处理**：它们不影响队列 `revision`；`player:state` 若导致 track 变化会触发 `refreshQueue`（现有逻辑），`applyFreshQueue` 依旧单调；与队列编辑不冲突。

### E.5 时序示意（移动当前项，shuffle on）

```text
UI: drag / 按钮 → createQueueMutations(Lyrion 分支)
  → lyrionResolveQueueEditTarget(playQueue, index)  // WeakMap → { queueItemId, expectedRevision(渲染时) }
  → runtime.moveQueueItem(queueItemId, toIndex, expectedRevision) → runCommand
    → adapter.moveQueueItem(...) → enqueueQueueEdit（串行链尾）
      → ipc.playerMoveQueueItem({ queueItemId, toIndex, expectedRevision })
        → Tauri → PlayerServiceHandle::dispatch(bounded 64)
          → PlayerLoopState::run（drain/reconcile 后）→ handle_command → MoveQueueItem
            → 校验 revision / 目标 itemId / toIndex
            → QueueModel::move_item(from, to)：items/item_ids/current_index 映射；shuffle 按 §C.4.2 更新 order；revision+1
          ← Ok(QueueSnapshot)（不触碰引擎；epoch/position/status 不变）
      ← applyFreshQueue(result)（revision 更大 → 应用；单调）→ notify() → sync()
    ← resolve；runCommand 清 commandError
  → usePlaybackStore.playQueue 更新（同一 SongResult 序列变化）；currentSong 不变（不调用 makeSongCurrent）
```

### E.6 Web 模式（决策 8）

- `isLyrionPlaybackActive()` 为 false 时：`createQueueMutations` 的 `updateQueueOrder`/`removeQueueSong`/`moveQueueSong*`/`setQueueOrder`/`applyQueueBatchOperation` 全部走原 Web 分支（`setPlayQueue` + `persistLastPlaybackCache` + `refreshPrefetchAfterQueueEdit`），**一行不改**；不调用任何新 IPC。
- `playerAdapter` / `lyrionPlaybackRuntime` 不在 Web 模式安装；新 bridge 函数在 runtime 未注册时为 no-op（与其他 `lyrion*` 一致）。
- `QueueSnapshot.itemIds` 为 Lyrion 侧 DTO；Folia 自身的 `FoliumQueueSnapshot`（`folia/src/mods/folium/contract.ts`）与此无关，不改。

---

## F. 修改文件清单与职责（实施范围）

> 上一轮批准清单曾只包含 5 个前端文件；按最终裁决（QueueItemId + 必填 expectedRevision + D1 + shuffle 映射 + 前端目标解析），以下为**完整必需清单**，实施前请按此清单确认范围。标注「可选」的项由裁决/体验决定，不影响 Rust 契约。

### F.1 Rust（必须）

| 文件 | 修改职责 |
| --- | --- |
| `crates/lyrion-core/src/types.rs` | 新增 `QueueItemId`（字符串透明 newtype，serde）；`QueueSnapshot` 增加 `item_ids: Vec<QueueItemId>`；`QueueSnapshot::empty()` 补 `item_ids: Vec::new()`；不改 `TrackSummary` / `PlaybackStatus` |
| `src-tauri/src/player/queue.rs` | `QueueModel` 增加 `item_ids`、`next_item_id`；`set_items` 分配新 ID；`snapshot` 输出 `item_ids`；新增 `revision()`、`item_id_at`、`find_index_by_item_id`、`is_current_item`；`remove_at`（§C.3，含 `item_ids`/`order`/`current_index` 映射与一次 `bump_revision`）；`move_item`（§C.4，shuffle off 恒等 / shuffle on 前缀+未来段算法，`from == to` 返回 false 不改）；单元测试 §G.1 |
| `src-tauri/src/player/service.rs` | `PlayerCommand` 增加 `RemoveQueueItem` / `MoveQueueItem`（`expected_revision: u64` 必填）；`PlayerServiceHandle::remove_queue_item` / `move_queue_item`；`handle_command` 两分支：校验顺序 §B.4、D1 拒绝、`queue` 变更、回 `QueueSnapshot`；**不调用 `EngineControl`/`next_request_id`/`complete_engine_command`**；模块内测试 §G.2（fake engine 断言无 load/stop、epoch/position/status 不变、事件为 0） |
| `src-tauri/src/lib.rs` | 两个 `#[tauri::command]`：`player_remove_queue_item(state, queue_item_id: String, expected_revision: u64)`、`player_move_queue_item(state, queue_item_id: String, to_index: i64, expected_revision: u64)`；空串/负数/溢出校验为 `VALIDATION`；`generate_handler!` 注册；现有测试不受影响 |

**不修改**：`crates/lyrion-audio/src/engine.rs`（只读核对）；`handle_set_queue`/`handle_load`/`apply_queue_for_load`/`command_load_index`/`apply_ended_queue_action` 既有逻辑（仅 `set_items` 内部新增 ID 分配）；`recent_ended` 去重逻辑。

### F.2 前端核心（必须）

| 文件 | 修改职责 |
| --- | --- |
| `src/lib/types.ts` | 新增 `export type QueueItemId = string`；`QueueSnapshot` 增加 `itemIds: QueueItemId[]` |
| `src/stores/playbackFreshness.ts` | `createEmptyQueue()` 补 `itemIds: []`（及任何队列快照构造/归一化处，需实现时核验） |
| `src/lib/ipc.ts` | `IpcBridge` 增加 `playerRemoveQueueItem(queueItemId, expectedRevision)` / `playerMoveQueueItem(queueItemId, toIndex, expectedRevision)` → `Promise<QueueSnapshot>`；`realBridge` 用 `invoke("player_remove_queue_item", { queueItemId, expectedRevision })` / `invoke("player_move_queue_item", { queueItemId, toIndex, expectedRevision })`；模块 `ipc` 代理转发 |
| `src/test/mockIpc.ts` | `makeQueueSnapshot()` 默认 `itemIds`（如 `items.map((_, i) => "qi-" + (i + 1))`）；`makeMockIpc` 增加两个新方法（默认可变状态 + 可注入 CONFLICT/NOT_FOUND/超时/旧快照）；既有测试夹具如显式构造快照需补 `itemIds`（`playerAdapter.test.ts`、`PlaybackControls.test.tsx`、`libraryRuntimeChain.test.tsx`、`playbackFreshness.test.ts`、`playerStore.test.ts` 等经 `makeQueueSnapshot` 自动兼容） |
| `src/adapters/lyrion/playerAdapter.ts` | `PlayerAdapter` 接口 + 实现两个方法；`queueEditTail` 串行链（§E.2.1）；成功 `applyFreshQueue(result)`；失败经 `runCommand` 写 `commandError` 不写队列；`sameQueueContent` 比较 `itemIds`；不自动重试命令；`syncPending`/收敛（§E.4，字段名实现时定） |
| `src/adapters/lyrion/playerCommands.test.ts` | 适配器新命令测试（§G.3）：`queueItemId`/`expectedRevision` 透传、串行化、失败不污染、旧 revision 响应丢弃、D1 CONFLICT、连续编辑 |
| `folia/src/services/lyrionPlaybackBridge.ts` | `LyrionPlaybackRuntime` 增加 `removeQueueItem(queueItemId, expectedRevision)` / `moveQueueItem(queueItemId, toIndex, expectedRevision)`；导出 `lyrionRemoveQueueItem`、`lyrionMoveQueueItem`、`lyrionResolveQueueEditTarget`（runtime 未安装时安全 no-op/返回 null） |
| `folia/src/services/lyrionPlaybackRuntime.ts` | 实现两个 runtime 方法（`runCommand` 包装，调用 adapter）；`queueMetaBySongs` WeakMap 维护与 `lyrionResolveQueueEditTarget`；`pickCurrentTrack` 可改为优先 `snapshot.currentIndex`（可选，见 §F.3）；`sync()` 维持未变时的 store 行为（`currentSong` 不清、位置不重置） |
| `folia/src/components/app/player-panel/createQueueMutations.ts` | Lyrion 分支（当前真正的拦截点）：`removeQueueSong` / `moveQueueSongToEnd` / `moveQueueSongToNext` / `moveQueueSong` 解析 `(queueItemId, expectedRevision)` 后调用 `lyrionRemoveQueueItem`/`lyrionMoveQueueItem`；不写本地 store、不持久化、不预取；`updateQueueOrder`（`setQueueOrder` 任意重排）与 `applyQueueBatchOperation` 仍保留「不支持」提示（不在 F5-1 范围，§F.4）；Web 分支原样保留 |

### F.3 Folia UI（可选 / 视裁决）

| 文件 | 修改职责 | 必要性 |
| --- | --- | --- |
| `folia/src/components/panelTab/QueueTab.tsx` | 当前播放行禁用/隐藏删除按钮（D1 下 Rust 已拒绝，UI 禁用是体验优化；也可改为按 `currentIndex` 精确高亮重复项） | 可选（D.5） |
| `folia/src/components/app/player-panel/buildPlayerPanelModel.ts` / `folia/src/components/UnifiedPanel.tsx` | 若 UI 需要传 `currentIndex`/禁用标志或按条目身份判定当前行，做透传；若仅依赖 Rust `CONFLICT` 提示，则无需修改 | 可选 |
| `folia/src/services/lyrionPlaybackRuntime.ts`（`pickCurrentTrack`） | 优先用 `snapshot.currentIndex` 识别当前条目，避免重复 `track_id` 高亮第一个 | 可选（建议） |

### F.4 明确不在本阶段修改

- `folia/src/components/app/playback/start/usePlaybackQueueController.ts`（`clearQueue` 保持提示不支持；`shuffleQueue` 已走 `lyrionToggleShuffle`）
- `src-tauri/src/player/service.rs` 的 `handle_set_queue`（决策 3/9：不改为队列编辑通道，不改既有语义）
- `crates/lyrion-audio/**`（不改 AudioEngine）
- `folia/src/utils/queueReorder.ts`、`queueBatchOperations.ts`、`WallToolsQueueIsland.tsx`、`queueSurface.ts`、速记簿等调用方：它们的回调经 `createQueueMutations` 进入 Lyrion 分支即可；若要支持 `setQueueOrder`/批量重排/清空需另开任务（§F.5）
- 数据库 schema / 设置 / 依赖 / `IPC_CONTRACT_VERSION`（新命令为附加能力，版本保持 1）

### F.5 范围较大的功能点（仍不在 F5-1）

| 功能点 | 说明 | 本阶段处理 |
| --- | --- | --- |
| 速记簿/批量重排 `setQueueOrder(nextQueue)` | 任意排列需多条 move/先算最小操作序列 | 保留「不支持」提示；另评估 |
| 命令面板批量操作 `applyQueueBatchOperation` | 多条 remove/move 串行组合 | 不接入 |
| 清空队列 | 未定义批量/清空命令 | 不接入（`clearQueue` 维持现状） |
| 新增 UI 测试落点 | `folia/vitest.config.ts` 仅 include `test/unit/**`、`test/formal/**`；根 `vitest.config.ts` include `src/**/*.test` | 实施时把 runtime/store 新测试放到根 `src/adapters/lyrion/` 或 `folia/test/unit/`，不得放入 `folia/src` 后默认不执行 |

---

## G. 自动化测试矩阵（终稿）

> 标「Rust」在 `src-tauri`/`lyrion-core` cargo test；标「TS」在根 vitest（`npm test`）。所有新用例均为**设计阶段待实现**；本轮未运行。断言同时覆盖队列快照、playback 快照、引擎调用计数、事件与 revision/epoch/position。

### G.1 `QueueModel` 单元测试（`queue.rs`）

| # | 用例 | 断言 |
| --- | --- | --- |
| Q1 | `set_items` 分配唯一 `QueueItemId`（含相同 `track_id` 的多个条目） | `item_ids.len()==items.len()`；互异；重复 track id 得到不同 `item_ids` |
| Q2 | 跨 `set_items` / `remove` / `move` 的 ID 唯一性 | 新 `set_items` 不复用旧 ID；删除后的 ID 不再出现；`move` 后同条目 ID 不变 |
| Q3 | `find_index_by_item_id` / `is_current_item` | 重复 track_id 下标 0 与 2 的 `QueueItemId` 各自精确命中；当前为下标 2 时下标 0 的 id 不是 current |
| Q4 | 删除非当前项（前于当前 / 后于当前） | `items`/`item_ids` 同步移除；`current_index` 正确映射（-1 / 不变）；`order` 删值并左移；`revision` 恰好 +1；当前条目对象与 ID 不变 |
| Q5 | 删除当前项（由服务层 D1 拒绝，队列层不提供当前项删除路径） | 验证 `QueueModel` 既有不变量：只通过非当前项 remove 操作后 current 仍指向原条目 |
| Q6 | 移动当前项向前/向后 | `items`/`item_ids` splice；`current_index' == to`；`item_ids'[current_index'] == 原 ID`、`items'[current_index']` 原对象；`revision+1`；shuffle off 时 `order==0..n`；shuffle on 时 `order[pos]` 仍为当前条目且前缀序列不变（§C.4.2 S1c） |
| Q7 | 移动非当前项跨越当前项（双向） | `current_index` 映射 `±1`；当前条目 ID 不变；`order` 合法排列 |
| Q8 | 移动重复 track_id 中的一个 | 以 `QueueItemId` 定位准确条目；另一个重复项位置正确；`current_index` 映射只追随被移动条目 |
| Q9 | `from == to` | 返回 false / 无变更：`items`、`item_ids`、`order`、`current_index`、`revision` 全不变 |
| Q10 | 移动后 `order` 仍是 `0..n` 排列（shuffle on/off） | 长度、去重、覆盖 `0..n`；所有 `order` 位置有效 |
| Q11 | **Shuffle 开启时移动未来项**（演算 S1a/S1b + 一般拖动 + `to==0` + `to==n-1`） | 逐例断言完整 `order_new`：前缀（≤pos）序列恒等（按映射）；被移项未来位置符合 §C.4.2；其余未来项相对顺序不变；`next_index`/`previous_index` 按新顺序与旧历史行为正确；不重新随机（多次编辑 `order` 不出现额外随机化） |
| Q12 | **Shuffle 开启时移动当前项**（S1c） | 当前条目仍在 `order[pos]`；前缀序列不变；未来段相对顺序不变（仅下标映射）；`current_index'=to`；`next_index`/`previous_index` 围绕当前项按原随机序继续 |
| Q13 | **Shuffle 开启时移动已播放项**（S1d） | 前缀序列不变；未来段不变；当前身份不变 |
| Q14 | **Shuffle 关闭时移动**（S2） | `order` 恒等 `0..n`；播放顺序跟随新 `items`；`current_index` 映射正确 |
| Q15 | **RepeatOne / RepeatAll 下编辑不改变播放控制语义** | `RepeatOne`：移动/删除非当前项后 `next_index()==current_index`、`previous_index()==current_index`；`RepeatAll`：移动后按新 `order` 回绕、删除非当前项后跳过被删项；`repeat`/`shuffle` 字段不变 |
| Q16 | 边界与非法：空队列、`from/to >= len`、单元素队列（`from==to==0`） | 边界安全；不 panic；调用方校验后不进入变更；`order`/`revision` 不变 |
| Q17 | 连续操作 / 参考模型对拍（随机/手写 100+ 步 move/remove，shuffle on/off、repeat 各模式） | 每步 `items`/`item_ids`/`current_index`/`order`/`revision` 与参考实现一致；不变量（`order` 排列、`item_ids` 对齐并唯一、`current` 身份）始终成立 |
| Q18 | 既有回归 | `queue.rs` 既有 7 个测试按新 `item_ids` 字段更新后全部通过；`set_items`/`set_shuffle`/`set_repeat`/`set_current` 既有语义不变 |
| Q19 | `snapshot()` | 含 `revision/current_index/item_ids/items/context/repeat/shuffle`；不暴露 `order`；`items` 与 `item_ids` 对齐 |

### G.2 `PlayerService` 命令级测试（`service.rs`，fake engine + `RecordingSink`）

| # | 用例 | 断言 |
| --- | --- | --- |
| S1 | 移动当前项（任一播放态，含 Playing） | 返回 `QueueSnapshot`：`revision`=旧+1；`currentIndex`=to；`itemIds` 保留原 ID；fake engine **`load`/`stop` 调用次数不变**；playback `epoch`/`position_ms`/`at_unix_ms`/`status`/`buffering`/`revision`/`request_id`/`duration_ms` 全不变；`sink` 无 `player:state`/`player:error`/`player:track-ended` |
| S2 | 移动非当前项（Playing、shuffle on/off） | 同 S1；`currentIndex` 映射正确；shuffle on 时下一个 `player_next` 走 §C.4.2 新未来顺序（fake engine 记录 load 的 track id） |
| S3 | 删除非当前项（Playing/Paused/Stopped/Ended/Buffering 各态） | 返回 `QueueSnapshot`（`revision`+1、条目与 itemIds 移除、`currentIndex` 映射）；playback 快照逐字段不变；无引擎调用；无事件 |
| S4 | **删除当前项 D1：Playing、Paused、Stopped、Ended、Buffering**（Buffering 构造 `status=Playing, buffering=true`） | 全部返回 `CONFLICT("cannot remove the currently playing queue item")`；`QueueModel` 逐字段不变（含 `revision`）；playback 快照与引擎调用数不变；无 `player:error` |
| S5 | 删除当前项 D1 补充状态：Ready / Loading / Seeking / Idle / Error | 同样 `CONFLICT` 且无变化 |
| S6 | **expectedRevision 过期** | 返回 `CONFLICT("queue revision mismatch")`；队列/`revision`/引擎均不变；不 emit `player:error`；目标 id 同时不存在时仍优先 `CONFLICT` |
| S7 | **expectedRevision 正确 / 缺失** | 正确时成功；缺失/非法参数被 Tauri 包装层/反序列化拒绝（命令函数层用 `u64`，单测覆盖 service 层的必填性） |
| S8 | 目标 `queueItemId` 不存在（含空队列） | `NOT_FOUND("queue item not found")`；状态不变 |
| S9 | move 的 `toIndex < 0` / `>= len` / 溢出 | `VALIDATION`（包装层处理负与溢出；服务层处理 `>= len`）；状态不变 |
| S10 | `from == to`（通过 queueItemId 找到的 from 等于 to） | 成功返回原快照；`revision` 不变；无引擎调用；若 `expectedRevision` 过期仍先 `CONFLICT` |
| S11 | 重复 track_id 的两个 QueueItemId | 删除/移动指定的第二个重复项；`currentIndex`/`item_ids` 精确；不因 `find_index(id)` 命中第一个 |
| S12 | **TrackEnded 与编辑命令竞争** | ① 先入 `TrackEnded` 再发删除（旧当前项）→ 先自动切歌（revision+1），删除因 `expectedRevision` 过期 `CONFLICT`，不重复推进；② 删除执行后注入迟到/重复 `TrackEnded`（旧 epoch）→ epoch 闸丢弃、`RecentEndedSet` 去重、`command_load_index` 仅 0 次额外调用；③ 快照补偿路径 Ended 与事件路径 Ended 共用去重，仅推进一次；④ 移动后 ended → 按新 `order` 推进一次 |
| S13 | **连续编辑** | 同一句柄连续 move/remove（携带各自前一步返回的 revision）→ 每步成功且 revision 严格递增；中途一次过期 revision → CONFLICT 且后续以刷新后 revision 可继续；状态等于顺序应用结果 |
| S14 | 并发命令（多线程同时 dispatch move/remove/get_queue） | 通道 FIFO 串行；成功响应 `revision` 严格递增且无丢更新；最终状态等于同一串行顺序结果（可用屏障/可控测试钩子确定性复现） |
| S15 | RepeatOne / RepeatAll 下普通编辑 | `repeat` 字段不变；`next_index`/`period` 行为与 §C.6 一致；D1 删除当前项仍 `CONFLICT` |
| S16 | 队列编辑不改 `player_set_queue` 既有语义 | 现有 `queue_set_queue_next_previous_and_repeat_modes`、`player_load_outside_queue_replaces_with_single_item_queue`、`set_queue_validation_failure_leaves_queue_untouched` 等回归通过；`set_queue` 响应 `queue.itemIds` 为新分配且与 `items` 对齐 |
| S17 | **纯 position 更新不递增队列 revision** | 在 PositionsTick/`player:progress` 产出期间/之后读取 `QueueSnapshot.revision` 不变；`set_repeat`/`set_shuffle`/`set_current` 既有 bump 行为保持 |

### G.3 前端适配器 / runtime 测试（TS）

| # | 用例 | 断言 |
| --- | --- | --- |
| T1 | adapter `removeQueueItem(queueItemId, expectedRevision)` 成功 | 调用 `bridge.playerRemoveQueueItem(id, rev)`；`applyFreshQueue` 接受新快照；snapshot 的 `queueItemIds`、`currentIndex`、`queue.revision` 更新；playback 投影（trackId/positionMs/epoch/state）不变 |
| T2 | adapter `moveQueueItem(queueItemId, toIndex, expectedRevision)` 成功 | 调用 `bridge.playerMoveQueueItem(id, to, rev)`；snapshot 更新；当前曲目/位置投影不变 |
| T3 | **命令失败（CONFLICT / NOT_FOUND / VALIDATION）** | adapter rethrow 归一化错误；`commandError` 设置；`queue` 快照逐字段不变（无乐观写入）；不自动重发；下一次成功清 `commandError` |
| T4 | **旧 revision 快照乱序返回** | 晚到的旧快照 `revision < current` 被 `applyFreshQueue` 丢弃，不改 store；`getQueue()` 返回旧快照也不应用（沿用并扩展现有测试） |
| T5 | **串行化 + 连续编辑** | 同 tick 发起两次编辑：bridge 只在前一次 resolve 后收到第二次调用；两次参数携带各自调用时刻解析的 `(queueItemId, expectedRevision)`；最终状态等于顺序结果 |
| T6 | **串行链失败恢复** | 第一次命令 reject 后第二次仍会执行（链尾未被 reject 卡死）；调用方各自收到正确 resolve/reject；`commandError` 正确 |
| T7 | **失败后重新拉取快照** | CONFLICT 后触发 `player_get_queue`/`player_get_state`（只读）；其返回快照按 revision 合并；未自动重试编辑命令（bridge 编辑方法调用次数不增加） |
| T8 | **命令成功但 `applyFreshQueue`/响应异常** | 进入 `syncPending`/错误态；不写前端计算值；触发权威重读；成功重读后 store 与 Rust 对齐并解锁；重读一直失败时保持同步中/错误、阻断新编辑 |
| T9 | **超时（AUDIO_INTERNAL）** | 不重发原编辑；进入收敛流程；`player_get_state` 成功后将队列/播放同步到权威并解锁；期间新编辑被阻断/拒绝 |
| T10 | **快照刷新失败** | 读取失败按有界唯一重试；store 不被本地值污染；显示明确错误；后续刷新/焦点/`start()` 入口可恢复收敛 |
| T11 | 渲染快照 → `(queueItemId, expectedRevision)` 解析 | `lyrionResolveQueueEditTarget(playQueue, index)` 对当前渲染数组返回正确 pair；旧数组闭包返回旧 revision（随后被 Rust CONFLICT）；越界/无 meta 返回 null；同序列但 revision 变化时更新为最新；重复 track_id 相邻两项返回各自不同 itemId |
| T12 | runtime 镜像 store | 成功后 `usePlaybackStore.playQueue` 顺序更新；`currentSong` 对象/key 不变、`lyrics`/`currentLineIndex` 保留；`playerState`/`duration` 不变；失败时 store 不变并提示错误 |
| T13 | 重复 track_id 当前项高亮（若实现 `pickCurrentTrack` 修正） | 队列 `[a,b,a]`、`currentIndex=2` → 当前 song 为下标 2 的 `a`；移动后跟随 `currentIndex` |
| T14 | **Web 模式回归** | `isLyrionPlaybackActive()===false`：`createQueueMutations` 仍执行 `setPlayQueue` + `persistLastPlaybackCache` + `refreshPrefetchAfterQueueEdit`；不调用任何新 IPC；Web 删除当前行仍保持原行为 |

### G.4 删除当前项 × 播放状态拒绝矩阵（结果表；S4/S5 + UI 手工 M1 对应）

| 状态 | 初始构造（fake engine） | 命令 | 预期 |
| --- | --- | --- | --- |
| Playing | `status=Playing, epoch=E, position=P, trackId=T` | remove(current itemId, rev=R) | `CONFLICT`；snapshot 全部字段不变；`epoch/position/status` 不变；无 load/stop；无事件 |
| Playing + Buffering | `status=Playing, buffering=true` | 同上 | 同上；`buffering=true` 保持 |
| Paused | `status=Paused` | 同上 | 同上；保持 Paused |
| Stopped | `status=Stopped`（`track_id` 保留） | 同上 | 同上；保持 Stopped、position 0 |
| Ended | `status=Ended`（position=duration） | 同上 | 同上；保持 Ended；不推进、不 load |
| Ready / Loading / Seeking / Idle / Error | 各对应 snapshot | 同上 | 同上（统一 D1） |
| 非当前项（对照） | 任意状态（含上面 5 态） | remove(other itemId, rev=R) | 成功 `QueueSnapshot`（R+1）；`currentIndex` 映射；playback/epoch/position/status/buffering 不变；无事件 |

### G.5 Shuffle 移动矩阵（示例与断言；Q11-Q14、S2/S11 对应）

| # | 初始 `items` / `order` / current | 操作 | 预期 `order_new`（新下标）/ 播放结果 |
| --- | --- | --- | --- |
| SH1（S1a） | `[A,B,C,D,E]` / `[0,3,1,4,2]` / current=0(A) | move E(id, to=1) | `[0,1,4,2,3]`（A,E,D,B,C）；next=E；prefix=`[0]` 不变；剩余未来 D,B,C 相对顺序不变 |
| SH2（S1b） | 同上 | move B(id, to=4) | `[0,2,3,1,4]`（A,D,E,C,B）；next=D，B 最后 |
| SH3（S1c） | 同上 | move A(current, to=2) | `[2,3,0,4,1]`（新 items `[B,C,A,D,E]`）；current_index'=2；order[pos=0]=2；future 相对 D,B,E,C 不变；epoch/position/status 不变 |
| SH4（S1d） | `order=[0,3,1,4,2]` / current=4(E)（pos=3，prefix=[0,3,1,4]） | move A(0, to=3) | `[3,2,0,4,1]`；prefix 相对顺序 A,D,B,E 不变；future=[C]；current 仍 E |
| SH5 | 同 SH1 | move C(2, to=0) | to=0 → k=0；`future_rem`=[3,2,4]（map 后）→ `order_new=[1,0,3,2,4]`（A,C,D,B,E）；当前仍 A（新下标 1，pos=0）；next=C；其余未来 D,B,E 相对顺序不变 |
| SH6 | 同 SH1 | move C(2, to=4)（置底） | `future_rem=[2,1,3]`；to=n-1 → k=3 → `order_new=[0,2,1,3,4]`（A,D,B,E,C）；next=D，C 最后 |
| SH7 | shuffle off，`[A,B,C,D]`/`[0,1,2,3]`/current=B(1) | move D(3→0) | items `[D,A,B,C]`；current_index'=2；order 仍 `[0,1,2,3]`（D,A,B,C）；next=C |
| SH8 | 重复 track_id `[x(0), y(1), x(2), z(3)]`，shuffle on | move 第二个 x（itemId2）到 0 / 删除第一个 x | 只移动/删除指定 QueueItemId 对应条目；另一个 x 位置正确；current 映射精确 |

### G.6 竞态 / 乱序 / 失败矩阵

| # | 场景 | 预期 |
| --- | --- | --- |
| R1 | TrackEnded 已到达 + 删除旧 current（携带旧 revision） | drain 后切歌（revision+1）→ `CONFLICT`；不误删新 current；不重复推进 |
| R2 | 删除非当前项后 TrackEnded/补偿 | 按新队列推进一次；去重有效；无第二次 `command_load_index` |
| R3 | 编辑命令执行期间注入迟到 TrackEnded（旧 epoch） | epoch 闸丢弃；队列不变；load 次数不变 |
| R4 | 移动后 TrackEnded | 按新 `order` 从 `pos+1` 推进一次 |
| R5 | expectedRevision 过期（S6/X19） | `CONFLICT`；无状态变更；无自动重试 |
| R6 | 连续编辑 + 快照乱序返回 | 串行链顺序提交；晚到旧快照被单调规则丢弃；store 最终等于 Rust 最新 |
| R7 | 命令失败（各错误码） | store 不被前端计算结果污染；按需重读权威快照；不重发命令 |
| R8 | 快照刷新失败 / 命令成功但快照应用失败 | 进入 syncPending、阻断编辑、只读重试后收敛；不长期落后且不假装正常（§E.4） |
| R9 | 通道满/回复超时 | `AUDIO_INTERNAL` 不确定态；不重发；`player_get_state` 收敛 |

### G.7 测试需求覆盖对照

| 审查要求 | 用例 |
| --- | --- |
| 相同 `track_id` 的多个 `QueueItemId` | Q1/Q3/Q8/Q17、S11、T11、SH8 |
| 删除当前项在 Playing、Paused、Stopped、Ended、Buffering 全部拒绝 | S4/S5、G.4 表、M1 |
| 删除非当前项保持播放状态 | S3、G.4 对照组、Q4/Q17 |
| 移动当前项和非当前项 | Q6/Q7/Q12、S1/S2、T1/T2、SH3 |
| Shuffle 开启时移动后续项 | Q11、S2、SH1/SH2/SH5/SH6 |
| RepeatOne / RepeatAll 下普通编辑不改变播放控制语义 | Q15、S15 |
| TrackEnded 与编辑命令竞争 | S12、R1–R4、C1–C8 |
| expectedRevision 过期 | S6/S10、T3/T7、R5 |
| 连续编辑和快照乱序返回 | S13/S14、T4/T5/T6、R6 |
| 命令失败和快照刷新失败 | T3/T6/T8/T9/T10、R7/R8 |
| Web 模式不回归 | T14、M3 |
| 纯 position 更新不增队列 revision | S17 |
| 既有 `player_set_queue` 语义不变 | S16（既有测试回归） |

### G.8 手工 / 集成验证（实施后）

| # | 用例 |
| --- | --- |
| M1 | Tauri 应用：本地曲库播放/暂停/停止后，队列面板对当前行删除 → 均被拒绝并提示；对非当前行删除 → 播放不中断、position 不回 0、`epoch` 不变、无异常事件 |
| M2 | Tauri 应用：Shuffle 开启后“下一首播放/置底/拖动” → 实际下一首按 §C.4.2 改变；当前曲目与已播历史不变；RepeatOne 仍重播当前；RepeatAll 仍回绕 |
| M3 | Chrome Web 模式：队列删除/移动/置底/下一首/批量/清空行为与改动前一致（无回归） |
| M4 | 快速双击删除/移动（同渲染帧）→ 第二次携带旧 revision 得到冲突提示，不误删/误移其他条目；刷新后重试正常 |
| M5 | 模拟超时/断线后恢复 → 命令不自动重发；重连后 store 与 Rust 权威快照一致 |

---

## H. 风险、兼容性与回滚

### H.1 风险

| 风险 | 说明 | 缓解 |
| --- | --- | --- |
| R1 Shuffle 未来段映射规则 | §C.4.2 对“任意拖动到中间位置”的语义是设计规则（前驱在未来段则插其后，否则未来段最前；`to==0` 最前；`to==n-1` 最后）。若产品对一般拖动有不同预期，需在实施前确认（`下一首`/`置底`/移动到开头已明确） | Q11/SH1–SH6 锁定；规则集中在 `QueueModel::move_item`，UI 不改 |
| R2 RepeatOne 下移动队列项 | `next_index()` 不读未来 `order`，移动对 RepeatOne 无影响；RepeatOne 重播走同一事件循环，不产生新 epoch | Q15/S15/C7；文档已明确「普通编辑不改变播放控制语义」 |
| R3 `QueueItemId` 生命周期 | 仅内存态、实例内唯一；`set_items`（`set_queue`、`load` 切单曲队列）会重新分配 ID，旧 ID 失效；重启后队列本就不持久化 | 前端只在渲染快照内使用 ID；过期 ID → `CONFLICT`（revision 先判）或 `NOT_FOUND`；刷新快照重取；测试 Q2/T11/S8 |
| R4 前端渲染数组 ↔ 元数据 WeakMap | 若 React 未重渲染期间 store 数组被替换，旧闭包持有旧数组 → 旧 revision 触发 CONFLICT（正确）；若顺序未变但 revision 变（`set_shuffle`/同序列 `set_queue`），WeakMap 对同一数组更新为最新 pair（索引仍对应） | T11/M4；实现时确保 `sync()` 每次运行都更新当前 store 数组条目 |
| R5 u64 → JS number 精度 | `revision` 以 JSON number 传输；超过 `Number.MAX_SAFE_INTEGER` 会失精 | 前端校验 `Number.isSafeInteger` 并禁用编辑/刷新；正常会话不可达（每次编辑 +1）；不改既有 `revision: number` 契约 |
| R6 参数反序列化错误形态 | `expected_revision: u64` 的负数/非整数在 Tauri 参数解析阶段失败，未必是标准 `ApiError` DTO | 前端只发送合法整数；若必须统一错误格式，可在命令签名改用 `i64`/字符串并在函数体校验（实施时定，见待确认） |
| R7 命令结果不确定态 | `await_reply` 5s 超时不能证明命令未执行 | 不重发；`syncPending` + `player_get_state` 收敛（§E.4）；编辑被阻断直到收敛 |
| R8 重复 track_id 展示 | `pickCurrentTrack` 目前按 `findIndex(trackId)` 取当前曲目 | 可选改为优先 `snapshot.currentIndex`（§C.2/§F.3）；不改变 Rust 契约 |
| R9 `current_index` 与引擎 `trackId` 可能不一致（既有） | 例如 `engine.load` 失败路径后；D1 判定基于 `QueueModel.current_index` | 既有行为记录；D1 只做只读判定、不碰引擎；后续阶段可单独治理 |
| R10 单次编辑 O(n) 与快照体积 | `move/remove` 复制 `items`/`item_ids`/`order`；快照含完整 `items` | 队列典型几十~几百项，与既有 `set_repeat`/`set_shuffle` 同量级；未来大队列再评估 |

### H.2 兼容性

- **现有 IPC 契约**：不修改任何既有命令的参数、返回或错误语义；`IPC_CONTRACT_VERSION` 保持 `1`（新增命令与 `QueueSnapshot.itemIds` 为附加能力；前端与后端同步发版）。
- **DTO**：`QueueSnapshot` 仅新增 `itemIds`；`TrackSummary`、`PlayerStateView`、`PlaybackStateSnapshot` 不变。
- **`player_set_queue` / `player_load` / `player_next` / `player_previous` / `set_repeat` / `set_shuffle`**：行为不变（仅 `set_items` 内部分配 `QueueItemId`，响应附带 `itemIds`）。
- **Web 模式**：`createQueueMutations` Web 分支不改；不调用新 IPC；runtime 未安装时 bridge 新函数 no-op/null。
- **Tauri 模式**：`shuffleQueue`（`lyrionToggleShuffle`）与 `clearQueue` 维持现状。
- **测试/夹具**：Rust 的 `QueueSnapshot::empty()`、TS 的 `createEmptyQueue`/`makeQueueSnapshot` 及显式字面量需补 `itemIds`（编译期即可发现）。

### H.3 回滚

1. **纯增量回滚**：新增命令与字段不改变既有路径；回滚本次提交涉及文件（§F 清单）即可，无需数据迁移（队列为内存态，无 DB schema/设置变化）。
2. **降级开关**：`createQueueMutations` 的 Lyrion 分支可恢复为 `showQueueEditUnsupported()`（一行 return），即时回到「Lyrion 不支持队列编辑」旧行为，无需回滚 Rust。
3. **验证门禁（实施/回滚后）**：`cargo test -p lyrion-core`、`cargo test -p lyrion --manifest-path src-tauri/Cargo.toml`（以实际 workspace 配置为准）、`npm test -- src/adapters/lyrion`、`npm run typecheck`、`npm run typecheck:folia`。

---

## 待验证项（实施阶段必须验证；本轮均为设计预期，未运行）

| # | 待验证项 | 验证方式 |
| --- | --- | --- |
| V1 | `QueueItemId` 在 `set_items`/`move`/`remove`/`snapshot` 全链路分配、保留、对齐与唯一性 | G.Q1–Q3、Q17、Q19；Rust 单测 |
| V2 | Shuffle 开启时移动未来项/当前项/已播放项、`to==0`/`to==n-1`/一般拖动、`next_index`/`previous_index` 与 `next` 实际行为 | G.Q6、Q10–Q14、SH1–SH8、S2；Rust + 前端 + 手工 M2 |
| V3 | `move`/`remove` 不触碰引擎：fake engine load/stop 计数为 0、epoch/position/status/buffering 不变、无 `player:*` 事件 | G.S1–S3、M1 |
| V4 | D1 在 Playing / Paused / Stopped / Ended / Buffering（及 Ready/Loading/Seeking/Idle/Error）全部 `CONFLICT` 且状态不变 | G.S4/S5、G.4、M1 |
| V5 | 删除非当前项在各播放态均成功且播放态不变、`currentIndex`/`item_ids` 映射正确 | G.S3、Q4、M1 |
| V6 | 重复 `track_id` 的多个 `QueueItemId` 精确命中（含删除/移动第二个重复项、当前项判定） | G.Q1/Q3/Q8、S11、SH8、T11 |
| V7 | `expectedRevision` 必填与校验顺序：过期 → `CONFLICT`、不存在 → `NOT_FOUND`、越界 → `VALIDATION`、`from==to` 无 bump；不自动重试 | G.S6–S10、T3/T7、R5 |
| V8 | revision 递增规则：实际结构/顺序变化 +1；no-op/失败 +0；纯 position 更新不增；既有 `set_repeat`/`set_shuffle`/`set_current` 不变 | G.S17、Q9/Q17、S16 |
| V9 | RepeatOne / RepeatAll 下编辑不改变播放控制语义 | G.Q15、S15 |
| V10 | TrackEnded × 编辑竞争、旧 epoch 丢弃、重复事件/补偿去重、无重复推进 | G.S12、R1–R4 |
| V11 | 前端串行链（失败不卡死）、陈旧 revision 不覆盖 store、乱序快照丢弃、无乐观写入 | G.T3–T7、T12、R6 |
| V12 | 命令成功但快照应用失败 / 刷新失败 / 超时不确定态的 `syncPending` 收敛与编辑阻断 | G.T8–T10、R8/R9 |
| V13 | 渲染快照 → `(queueItemId, expectedRevision)` WeakMap 解析（含旧数组闭包、同序列 revision 变化、重复 id） | G.T11、M4 |
| V14 | Web 模式全部既有队列编辑行为无回归；不触发新 IPC | G.T14、M3 |
| V15 | 既有 `player_set_queue` / `player_load` / 既有队列测试全部回归通过，`QueueSnapshot.itemIds` 为附加字段不影响旧断言（按需补字段） | G.S16、Q18、编译与测试回归 |
| V16 | 未决实施细节确认：一般拖动在 shuffle 下的 §C.4.2 规则是否符合产品预期；`expectedRevision` 参数反序列化错误格式；`QueueTab` 是否禁用当前行删除；`pickCurrentTrack` 是否改用 `currentIndex` | 负责人/实施阶段确认（§D.5、§H.1-R1/R6/R8） |

---

## 附：本轮状态声明

- 本轮**仅更新本 Markdown 设计文档**；未修改业务代码、测试代码、依赖、IPC 或数据库；未提交、未推送；未开始 F5-2。
- 所有入口均来自当前 HEAD `03791bb948afbca4f0ba5797c58c44bb0cd14ca3` 的实际源码与已读测试。
- §C.4.2 的 shuffle 索引映射与 §G 的测试矩阵为设计方案/预期断言，**未运行新测试**；不将任何未验证项标为 PASS。
