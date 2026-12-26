# F5-1 全阶段最终整体验收报告（Final Integration Acceptance）

- 仓库：`G:\Github-Warehouse\Lyrion`
- 验收时间：2026-12-26（+08:00）；D-1 修复后独立复审与报告闭合更新：2026-12-26（+08:00）
- 验收范围：F5-1 第一阶段（Rust QueueModel / PlayerService）、第二阶段（Tauri IPC / QueueSnapshot / Adapter）、第三阶段（QueueTab / runtime / 身份保护及未提交修改）、D-1 最小修复（`moveQueueSongToNext` 重复曲目身份）
- 执行边界：首次验收为只读；D-1 修复轮仅修改 `folia/src/components/app/player-panel/createQueueMutations.ts` 与 `src/adapters/lyrion/queueMutations.test.ts`；本轮独立复审（阶段 A）只读，阶段 B 仅运行定点测试并更新本报告。未重置/覆盖既有未提交修改，未提交、未推送，未进入 F5-2。
- 最终结论：**CONDITIONAL PASS**（D-1 已闭合；真实 Windows Tauri 桌面运行时验收仍未验证，见第 10 节）

---

## 1. 三阶段最终基线及 Git 状态

| 项目 | 实际值 |
| --- | --- |
| 仓库 | `G:\Github-Warehouse\Lyrion` |
| 分支 | `main` |
| HEAD | `a8441e531348904543002bb9a7988381ff4e9d6e`（`feat(player): add F5-1 queue edit IPC and adapter`） |
| 远端同步 | `git ls-remote origin HEAD refs/heads/main` 均为 `a8441e531348904543002bb9a7988381ff4e9d6e`；`git status -sb` 为 `## main...origin/main`（无 ahead/behind） |
| 工作区 | D-1 修复后：28 个已跟踪文件修改（`+951 / -66`）+ 7 个未跟踪测试文件 + 本报告 `docs/F5_1_FINAL_INTEGRATION_ACCEPTANCE.md`，共 36 项未提交内容；全部未提交、未推送 |
| 上一提交 | `03791bb fix(scan): harden F4-D.1 scan lifecycle concurrency` |
| 设计文档 | `docs/F5-1_QUEUE_EDIT_IPC_DESIGN.md`（已写入最终裁决，含期望 revision、校验顺序、D1、Shuffle、串行 Adapter、失败收敛等） |

各阶段代码位置：

| 阶段 | 位置 | 内容 |
| --- | --- | --- |
| 第一阶段（Rust 队列语义） | 已包含在 HEAD `a8441e5` 中 | `src-tauri/src/player/queue.rs`、`src-tauri/src/player/service.rs`、`crates/lyrion-core/src/types.rs` |
| 第二阶段（IPC / Adapter） | 已包含在 HEAD `a8441e5` 中（该提交共 21 files，+4820/-14） | `src-tauri/src/lib.rs`、`src/lib/ipc.ts`、`src/lib/types.ts`、`src/adapters/lyrion/playerAdapter.ts`、`src/test/mockIpc.ts`、`src/stores/playbackFreshness.ts`、`src/adapters/lyrion/queueEditAdapter.test.ts`、`lyrionPlaybackBridge.ts` 的部分编辑接口 |
| 第三阶段（UI 身份保护及修复） | 未提交工作区修改（28 M + 7 ??） | `folia/src/components/panelTab/QueueTab.tsx`、`folia/src/services/lyrionPlaybackRuntime.ts`、`folia/src/services/lyrionPlaybackBridge.ts`、`folia/src/stores/usePlaybackStore.ts`、`folia/src/components/app/player-panel/{createQueueMutations,usePlayerPanelModel,buildPlayerPanelModel}.ts`、`folia/src/components/UnifiedPanel.tsx`、各 playback 守卫入口、i18n locale、`vitest.config.ts`、以及 7 个新增测试文件及 3 个更新的测试文件 |
| D-1 最小修复 | 未提交工作区修改（包含在第三阶段文件中） | `folia/src/components/app/player-panel/createQueueMutations.ts`（Lyrion `moveQueueSongToNext` 身份解析与目标位置）、`src/adapters/lyrion/queueMutations.test.ts`（新增 11 项定向测试） |

跨阶段接口契约核对结论：

- `QueueItemId`：Rust `QueueItemId`（`crates/lyrion-core/src/types.rs`，serde transparent）→ `QueueSnapshot.item_ids`（`itemIds`）→ 前端 `QueueItemId` / `QueueSnapshot.itemIds` → WeakMap 元数据 `(itemIds, revision)` → QueueTab 逐行 `itemIds[index]`，契约一致。
- `QueueSnapshot.items / item_ids / current_index`：队列结构变更（增删、移动、set_queue）均在同一 `QueueModel` 方法内同步维护，快照写入路径统一通过 `QueueModel::snapshot` 或 `QueueSnapshot::empty`；每条路径均有 `item_ids.len() == items.len()` 约束与测试覆盖。
- `revision`：仅在结构/顺序实际变化时递增（删除、实际移动、set_queue、set_order、shuffle 变更等）；`from == to` 移动与位置/progress 上报不递增（见第 2 节证据）。
- `expectedRevision`：在 `QueueModel` 的 `remove_queue_item` / `move_queue_item` 入口第一步校验（`validate_expected_revision`），且这两个命令在 `PlayerService` 单线程命令循环内与队列状态共用同一个串行处理点。
- 前端权威性：`playerAdapter.ts` 使用单调 `applyFreshQueue`，编辑命令只应用 Rust 返回快照；旧 revision 快照被拒绝，同 revision 时按 `sameQueueContent` 比较 `itemIds` 等字段。
- 旧快照覆盖：`incoming.revision < freshness.queue.revision` 直接忽略；编辑返回快照若小于当前 revision 会被视为 INTERNAL 错误并触发 `syncPending` 收敛流程。

---

## 2. Rust 队列语义验收表

| # | 验收项 | 结论 | 代码与测试证据（已逐项核对断言正文） |
| --- | --- | --- | --- |
| 1 | QueueItemId 能区分重复 `track_id` | PASS | `queue.rs:222-228` `allocate_item_id` 使用单调 `next_item_id` 生成 `qi-N`，删除后不复用、不回收；`remove_at`（230-251）与 `apply_move`（271-274）同步 splice `items` 与 `item_ids`。测试：`queue_item_ids_are_unique_across_duplicates_and_reallocations`、`remove_current_item_is_rejected_by_queue_item_id_even_with_duplicates`、`shuffle_move_duplicate_track_ids_targets_queue_item_id`；`service.rs` `queue_edit_duplicate_track_ids_use_queue_item_ids`（断言重复 track 删除/移动命中指定 `qi-*`、另一同名项不受影响）。 |
| 2 | 删除非当前项后其余身份及顺序正确 | PASS | `remove_at` 同步更新 `items`、`item_ids`、`order`（retain + 后移下标减一）、`current_index` 并 `bump_revision`。测试 `remove_non_current_item_maps_indices_order_and_revision` 断言剩余项顺序、item id 序列、current_index、revision 与 D1 错误信息。 |
| 3 | 删除当前项在所有播放状态下被 D1 拒绝 | PASS | `queue.rs:180-184`：找到索引后无条件检查 `is_current_item(queue_item_id)`，返回 `CONFLICT("cannot remove the currently playing queue item")`，不检查 engine、不修改状态。`service.rs` 测试 `queue_edit_remove_current_is_rejected_in_every_playback_state` 逐一覆盖 Playing / Buffering / Paused / Stopped / Ended / Ready / Loading / Seeking / Idle / Error 等状态，断言返回错误且队列、playback（epoch/position/status/requestId）、事件日志完全不变；`queue_edit_remove_non_current_is_allowed_in_playing_paused_stopped_ended_buffering` 验证非当前项删除在播放中同样可用且不触碰 engine。 |
| 4 | 移动当前项后当前曲目身份不变 | PASS | `apply_move`（253-277，及 shuffle 分支 279-330）通过旧→新索引双射同时移动 `items`、`item_ids` 并重映射 `current_index`。测试 `move_current_item_keeps_identity_and_maps_current_index` 断言移动后 `current_index`、`item_ids[current_index]`、track 身份不变；`service.rs` `queue_edit_move_current_preserves_playback_and_does_not_touch_engine` 验证播放状态不变。 |
| 5 | 移动当前项不改变 position / epoch / playback_status，不触发音频加载或停止 | PASS | `service.rs:1267-1279` 的 `MoveQueueItem` 分支只调用 `self.queue.move_queue_item`，不调用 `EngineControl`、`next_request_id`、`complete_engine_command`、不产生 `player:*` 事件。测试 `queue_edit_move_current_preserves_playback_and_does_not_touch_engine` 断言 engine 命令记录为空、epoch/position/playback_status/player events 不变。 |
| 6 | 移动非当前项不触碰 AudioEngine | PASS | 同一分支只操作 `QueueModel`。测试 `move_non_current_item_across_current_maps_indices`、`queue_edit_remove_non_current_preserves_playback_and_does_not_touch_engine`、`queue_edit_move_current_...` 均断言 engine 命令日志为空且事件不变。 |
| 7 | Shuffle 下移动只影响未播放后缀，保留已播放前缀与当前项语义 | PASS | `queue.rs:279-330`：取 `old_order` 中 current 位置切分 `prefix_old`（含 current）与 `future_old`；移动项属于 prefix 时只重映射下标，不改动 future 相对顺序；移动未播放项时仅重排 future 并从可见前驱后插入（或末尾/队首）。测试：`shuffle_move_future_item_rewrites_unplayed_order`、`shuffle_move_current_and_played_items_preserve_prefix_and_future`、`shuffle_remove_non_current_item_preserves_played_prefix_and_future_order`、`shuffle_move_duplicate_track_ids_targets_queue_item_id`；`service.rs` `queue_edit_shuffle_remove_then_next_follows_shuffled_order`、`queue_edit_shuffle_move_then_next_loads_selected_next`、`queue_edit_shuffle_move_then_track_ended_loads_selected_next` 验证编辑后的 `next` / `TrackEnded` 实际加载曲目与顺序一致。 |
| 8 | from/to 边界、from == to、无效 QueueItemId、无效索引符合契约 | PASS | `queue.rs:195-212`：先校验 revision → 查 item（不存在返回 `NOT_FOUND("queue item not found")`）→ `to_index >= len` 返回 `VALIDATION("queue index is out of range")` → `from == to` 返回同快照且不递增 revision。`service.rs:227-246` `parse_queue_item_id`（空/空白 → `VALIDATION("queueItemId must not be empty")`）、`parse_to_index`（负数/溢出 → `VALIDATION("queue index is out of range")`）、`parse_expected_revision`（负数 → `VALIDATION("expectedRevision must be >= 0")`）；`lib.rs:676-698` 参数校验。测试：`move_noop_bounds_and_error_precedence`、`remove_errors_leave_queue_untouched`、`empty_and_single_item_boundaries_and_id_reuse`；`service.rs` `queue_edit_expected_revision_and_boundary_validation`、`queue_edit_empty_and_single_item_boundaries`；`lib.rs` 校验测试。 |
| 9 | Repeat、TrackEnded、自动推进不破坏编辑后顺序 | PASS | `service.rs` 测试：`repeat_modes_after_edits_keep_playback_control_semantics`、`repeat_all_with_shuffle_move_and_remove_keeps_wrap_semantics`、`queue_edit_repeat_modes_and_shuffle_flags_survive_edits`（重复模式/随机标志在编辑后保留）；`queue_edit_track_ended_drains_before_edit_and_stale_revision_conflicts`（先处理已到达的 TrackEnded，再用旧 revision 编辑冲突）；`queue_edit_track_ended_after_move_follows_edited_order`；`queue_edit_shuffle_move_then_track_ended_loads_selected_next`（断言实际加载下一首与期望一致）。 |
| 10 | revision 冲突明确失败，无自动覆盖或隐式重试 | PASS | `queue.rs:215-220` `validate_expected_revision` 在任何查找/修改之前返回 `CONFLICT("queue revision mismatch")`；无重试逻辑。`queue_edit_track_ended_drains_before_edit_and_stale_revision_conflicts` 验证冲突返回且队列不变。`queue_edit_position_tick_does_not_bump_queue_revision` 验证纯 position tick 不递增 revision。前端冲突路径见第 3 节（不自动重试、刷新权威状态）。 |

Rust 层小结：10 项全部通过，且断言实际检查了顺序、身份、revision、播放状态、事件与 engine 命令日志，而非只检查测试名称。

---

## 3. Tauri IPC 与 Adapter 契约验收表

| 检查项 | 结论 | 证据 |
| --- | --- | --- |
| `player_remove_queue_item` / `player_move_queue_item` 注册与签名 | PASS | `src-tauri/src/lib.rs:704-728` 两个 `#[tauri::command]`（`player_remove_queue_item(queue_item_id, expected_revision)`、`player_move_queue_item(queue_item_id, to_index, expected_revision)`），入口先调用 `validate_remove_queue_item_args` / `validate_move_queue_item_args`（676-698）再委托 `PlayerService`；`generate_handler!` 注册（约 796-797 行）及 handler 列表测试断言包含两命令；`src/lib/ipc.ts:142-150,237-247,390-393` 暴露 `playerRemoveQueueItem` / `playerMoveQueueItem`，`realBridge` 通过 `invoke("player_remove_queue_item", { queueItemId, expectedRevision })` 与 `invoke("player_move_queue_item", { queueItemId, toIndex, expectedRevision })` 调用。 |
| 所有 QueueSnapshot 返回路径 `item_ids` 与 `items` 一致 | PASS | `crates/lyrion-core/src/types.rs:762-780`：`QueueSnapshot` 含 `item_ids`，`empty()` 同步空数组；`queue.rs:410` 快照克隆 `item_ids`；`service.rs` `assert_queue_item_ids_aligned` 辅助与 `queue_snapshots_always_include_aligned_item_ids` 逐一检查 set_queue/set_next/set_previous/repeat/shuffle/move/remove 等全部返回路径；Adapter `isValidQueueSnapshot`（`playerAdapter.ts`）校验 revision 为安全整数 ≥0、数组存在、`itemIds.length === items.length`、`currentIndex` 在范围内或 null、`itemIds` 为非空且互不重复字符串。 |
| 参数错误与 ApiError 映射 | PASS | Rust 端 `VALIDATION` / `NOT_FOUND` / `CONFLICT` 与错误消息见第 2 节第 8 项；`lib.rs` 参数校验单测覆盖空/空白 `queueItemId`、负 revision、越界 `toIndex`；前端 `normalizeApiError` 保留 code/message/retryable，`queueEditAdapter.test.ts` 测试拒绝路径与错误透传。 |
| expectedRevision 冲突路径 | PASS | 冲突由 Rust 返回 `CONFLICT`；`playerAdapter.ts:660-672` 对 `CONFLICT` / `NOT_FOUND` / `VALIDATION` 不自动重试，调用 `refreshAuthoritativeAfterRejectedEdit`（564-583：先 `playerGetQueue`，失败回退 `playerGetState`，仅单调应用有效快照）；`queueEditAdapter.test.ts` "rejects conflicts without optimistic mutation, refreshes authoritative state, and never auto-retries" 断言 store 无乐观修改、权威快照被刷新、IPC 未被再次调用。 |
| Adapter 串行 Promise 链 | PASS | `playerAdapter.ts:555-562` `enqueueQueueEdit` 用 `queueEditTail.then(task, task)` 串接任务并吞掉前序 rejection 以保持后续链接；`runQueueEdit`（634-673）全部队列编辑走此链。测试 "serializes concurrent queue edits so the next command waits for the previous one" 与 "continues the edit chain after a rejected command" 验证先后顺序和拒绝后继续执行。 |
| 成功后应用 Rust 返回的完整 snapshot | PASS | `runQueueEdit`（645-658）校验返回值形状，若 `result.revision < freshness.queue.revision` 视为 `INTERNAL` 过期响应，否则 `applyFreshQueue(result)`；`applyFreshQueue`（300-313）校验合法后更新 `freshness.queue` 并以内容变化触发通知；编辑入口 `removeQueueItem` / `moveQueueItem`（766-769）只调用 `runQueueEdit`，不改 playback、不调用 load/play/pause/stop。测试 "applies authoritative QueueSnapshot returned by remove/move without touching playback" 断言队列来自返回快照且 playback 字段未变。 |
| 失败后不发生前端乐观队列修改 | PASS | `createQueueMutations` 的 Lyrion 分支只转发目标 `(queueItemId, expectedRevision)`，不调用 `setPlayQueue` / `persistLastPlaybackCache` / `refreshPrefetchAfterQueueEdit`；`queueMutations.test.ts` "does not optimistically mutate the queue when a Lyrion remove fails" 及 `queueTab.test.tsx` "does not remove a row locally when the delete handler rejects" 断言失败后 store 队列与本地数组不变。 |
| 旧 revision 快照不会覆盖新状态 | PASS | `applyFreshQueue`（300-313）：`incoming.revision < freshness.queue.revision` 返回 false 忽略；同 revision 时比较 `sameQueueContent`（含 revision/currentIndex/repeat/shuffle/长度/context/`itemIds`/items 关键字段），相同则去重，不通知。测试 "keeps monotonic queue freshness and compares itemIds when revision is equal" 覆盖更旧 revision 拒绝与同 revision 下 `itemIds` 变化被识别。 |
| syncPending 与刷新恢复逻辑 | PASS | `enterSyncPending`（627-632）在非冲突类失败（响应畸形、AUDIO_INTERNAL、超时等）设置 `syncPending = true` 与 `commandError`，触发 `reconcileSyncPending`（585-625，最多 2 次 `playerGetState`，成功后清 `syncPending`/`commandError`）；`runQueueEdit` 在 `syncPending` 时阻止新编辑并返回 `CONFLICT("Queue synchronization is pending; edit blocked until authoritative state is restored")` 并主动收敛；`refresh()`（504-529）成功后清 `syncPending` 与 `commandError`。测试："enters syncPending on malformed edit responses, blocks edits, and unlocks after convergence"、"enters syncPending on AUDIO_INTERNAL without resending and recovers via refresh"、"reconciles a timed-out edit with player_get_state without resending"、"falls back to player_get_state on refresh and leaves queue untouched when all reads fail"。 |
| 编辑命令不触发 `player_set_queue` / `engine.load` / `next_epoch` / position 重置 | PASS | Rust：`service.rs:1254-1279` 两个编辑分支不调用 `drain_engine_events`、`EngineControl`、`next_request_id`、`complete_engine_command`、不写 playback 字段；测试断言 engine 命令记录、epoch、position、playback_status、事件均不变。前端：`removeQueueItem` / `moveQueueItem` 仅经 `runQueueEdit` → IPC 编辑命令；`playerAdapter.ts` 编辑路径不调用 `load`/`play`/`pause`/`next` 或 epoch 逻辑。 |

IPC / Adapter 层小结：全部检查项通过。

---

## 4. UI / 真实 Tauri 运行时验收表

说明：下表"自动化证据"来自 vitest + jsdom + mocked Tauri IPC 的测试，仅证明前端逻辑与 Store 集成行为；**不等于真实 Windows Tauri 桌面运行时验收**。首次验收与 D-1 修复轮均未能运行可交互的真实桌面验证（原因见"真实 Tauri 桌面验收"列及第 7 节），故所有真实运行时场景均标记 **NOT VERIFIED**。

| # | 场景 | 自动化证据（mock / jsdom） | 真实 Tauri 桌面验收 | 综合 |
| --- | --- | --- | --- | --- |
| 1 | 删除非当前项，Rust 与 UI 队列同步更新 | `queueMutations.test.ts`（Lyrion 路由、无本地写入）、`queueEditAdapter.test.ts`（应用权威快照）、`queueIdentityIntegration.test.tsx`、`queueTab.test.tsx`、Rust `queue_edit_remove_non_current_preserves_playback_and_does_not_touch_engine` | NOT VERIFIED — 无真实桌面交互/端到端验证（见下） | 逻辑 PASS / 真实运行时 NOT VERIFIED |
| 2 | 当前项删除按钮禁用，且后端 D1 仍强制拒绝 | `queueTab.test.tsx` "disables delete only for the authoritative current row and explains why"；Rust `queue_edit_remove_current_is_rejected_in_every_playback_state` 与 `remove_current_item_is_rejected_by_queue_item_id_even_with_duplicates` | NOT VERIFIED | 逻辑 PASS / 真实运行时 NOT VERIFIED |
| 3 | 移动当前项后高亮位置更新、当前身份不变 | `queueTab.test.tsx` "distinguishes duplicate track ids by currentIndex and QueueItemId, including after a move"；`lyrionPlaybackRuntime.test.ts`；Rust `queue_edit_move_current_preserves_playback_and_does_not_touch_engine`。D-1 修复后 Lyrion `moveQueueSongToNext` 使用权威 `queueCurrentItem.index/itemId`（见第 8 节 D-1 修复记录与下部独立复审） | NOT VERIFIED | 逻辑 PASS（D-1 已闭合）/ 真实运行时 NOT VERIFIED |
| 4 | 两条相同 `track_id`、不同 QueueItemId 的曲目，只有真正当前项被高亮和禁删 | `queueTab.test.tsx`、`queueIdentityIntegration.test.tsx`、`lyrionQueueEditBridge.test.ts`、`lyrionPlaybackRuntime.test.ts` 证明 QueueTab 逐行 `itemId` 判断正确；D-1 修复后 `queueMutations.test.ts` 新增重复 track 用例（A1/A2、B/B1/B2）断言权威 `QueueItemId` 与 `toIndex`/`expectedRevision`（见第 8 节） | NOT VERIFIED | 逻辑 PASS（D-1 修复后）/ 真实运行时 NOT VERIFIED |
| 5 | Shuffle 开启时移动未来项，下一首实际播放顺序正确 | Rust `shuffle_move_future_item_rewrites_unplayed_order`、`queue_edit_shuffle_move_then_next_loads_selected_next`、`queue_edit_shuffle_move_then_track_ended_loads_selected_next`；Adapter `queueEditAdapter.test.ts` 权威快照应用 | NOT VERIFIED | 后端逻辑 PASS / 真实运行时 NOT VERIFIED |
| 6 | 连续执行移动、删除后，队列、当前项、下一首播放一致 | `queueEditAdapter.test.ts` 串行链与刷新恢复；`queueIdentityIntegration.test.tsx`；Rust 对应编辑序列测试；D-1 修复后重复 track 场景的「播放下一首」已按权威 QueueItemId 解析并由定点测试覆盖（见第 8 节） | NOT VERIFIED | 逻辑 PASS（D-1 修复后）/ 真实运行时 NOT VERIFIED |
| 7 | revision 冲突时 UI 不出现本地假成功，后续权威刷新可恢复 | `queueEditAdapter.test.ts` 冲突/无乐观修改/权威刷新/不重试；`queueTab.test.tsx` 拒绝不改本地；`queueMutations.test.ts` 不乐观修改 | NOT VERIFIED | 逻辑 PASS / 真实运行时 NOT VERIFIED |
| 8 | Lyrion 身份失效时 UI fail-closed，不回退到 Web 的 `currentSongKey` 逻辑 | `queueTab.test.tsx` "fails closed when Lyrion identity is invalid or pending sync and never falls back to Web logic"、"fails closed when a valid identity cannot be matched to per-row QueueItemIds"、"handles Lyrion authoritative no-current-item without Web fallback"；`playbackStoreBackstop.test.ts`；`queueIdentityIntegration.test.tsx` 直接 `setState` 交换队列 | NOT VERIFIED | 逻辑 PASS / 真实运行时 NOT VERIFIED |
| 9 | runtime 收到新 snapshot 后当前项身份恢复 | `queueTab.test.tsx` "restores the accurate row identity after a rerender from invalid to valid"；`lyrionPlaybackRuntime.test.ts` "fails closed while the adapter is not ready or sync is pending, then restores identity" | NOT VERIFIED | 逻辑 PASS / 真实运行时 NOT VERIFIED |
| 10 | Web 模式原有队列行为不回归 | `queueTab.test.tsx` "keeps Web-mode highlighting and deletion behavior keyed by song identity"；`queueMutations.test.ts` Web 路径（含新增 "keeps Web moveQueueSongToNext behavior unchanged without Lyrion identity"）；`queueEnqueueHooks.test.tsx`、`queueLocalEnqueue.test.tsx`、`queueReplaceUndoLyrion.test.ts`、`hostQueueReplaceLyrion.test.ts` 的 Web 用例；D-1 修复轮全量 163 tests 通过（本轮未重跑全量） | NOT VERIFIED | 逻辑 PASS / 真实运行时 NOT VERIFIED |

真实 Tauri 桌面验收阻塞原因（如实记录，未推断、未伪造）：

1. 仓库中现有 `target\debug\lyrion.exe` 构建时间为 `2026-12-25 16:17:24`，早于当前未提交第三阶段修改，未打包当前前端/守卫代码；直接运行它不能代表当前工作区状态。
2. 当前执行环境没有可驱动 Tauri 原生 WebView 窗口（点击、hover 操作按钮、读取渲染高亮/禁用态）及验证真实音频输出设备/播放状态的 UI 自动化手段；未启动 `tauri dev` 进行人工不可观测的 GUI 交互，也不将 jsdom/mock 测试冒充真实桌面验收。

---

## 5. 自动化测试、类型检查、构建结果

| 命令 | 结果 | 备注 |
| --- | --- | --- |
| `npx vitest run src/adapters/lyrion/queueMutations.test.ts src/adapters/lyrion/queueTab.test.tsx` | PASS（本轮实际执行） | 2026-12-26 11:12（+08:00）执行：2 test files / 25 tests 全部通过（queueMutations 15，QueueTab 10） |
| `npm test` | PASS（D-1 修复轮执行；本轮未重跑） | D-1 修复轮：26 test files / 163 tests 全部通过；首次验收时为 152 tests |
| `npm run typecheck` | PASS（首次验收与 D-1 修复轮执行；本轮未重跑） | exit 0 |
| `npm run typecheck:folia` | PASS（首次验收与 D-1 修复轮执行；本轮未重跑） | exit 0 |
| `npm run build` | PASS（首次验收与 D-1 修复轮执行；本轮未重跑） | exit 0 |
| `cargo test --workspace` | PASS（首次验收执行；本轮未重跑） | 首次验收中并行运行曾非零退出且日志被截断（原因未确认）；随后 `--no-fail-fast` 与独立干净重跑均 exit 0：240 passed，0 failed |
| `cargo fmt --all -- --check` | PASS（首次验收执行；本轮未重跑） | exit 0 |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | PASS（首次验收执行；本轮未重跑） | exit 0，无 warning/error |

未修改测试或降低检查标准。本轮按任务要求仅执行定点测试；上轮已报告通过的 `npm test`（163 tests）、`typecheck`、`typecheck:folia`、`build` 及 Rust 检查未在本轮重复执行，不冒充本轮结果。

---

## 6. GitHub CI 状态

- `gh` CLI 未登录（`You are not logged into any GitHub hosts`）；改用未认证 GitHub REST API（`curl.exe`，HTTP 200）查询 `actions/runs?head_sha=a8441e531348904543002bb9a7988381ff4e9d6e`：
  - 运行 ID：`51774054835`，workflow：`CI`，`status=completed`，`conclusion=success`
  - 时间：created `2026-12-25T10:57:27Z`，updated `2026-12-25T11:16:21Z`
  - URL：https://github.com/SorenLorn/Lyrion/actions/runs/51774054835
  - Jobs（查询 `/jobs`）：
    - `Frontend checks`：completed / success（10:57:31Z → 10:58:29Z，11 steps）
    - `Rust checks (Windows)`：completed / success（10:57:30Z → 11:16:20Z，14 steps）
- 结论：当前基线提交 `a8441e5` 的最新 GitHub CI 为 **PASS**（前端 + Windows Rust 两个 job 均成功）。
- 说明：该 CI 运行只覆盖已提交的基线 `a8441e5`（第一、二阶段）；第三阶段修改及 D-1 最小修复仍在工作区未提交，尚未被任何 CI 运行覆盖。

---

## 7. NOT VERIFIED 项及原因

| 项 | 状态 | 阻塞原因 |
| --- | --- | --- |
| 真实 Windows Tauri 桌面运行时 UI 场景 1–10（点击删除/移动/播放下一首、观察高亮/禁用态、真实音频推进与 TrackEnded） | NOT VERIFIED | 无原生桌面 UI 自动化能力驱动 Tauri WebView；仓库 `target\debug\lyrion.exe` 为 2026-12-25 16:17 的旧构建，不含当前未提交第三阶段代码；未将 jsdom + mock IPC 测试当作真实桌面验收 |
| 真实音频设备上的 position/epoch/播放状态无重置验证（场景 3/5/6 的物理播放侧） | NOT VERIFIED | 仅有 Rust 层控制线程/队列测试（及 mock engine 命令日志断言）；未连接/驱动真实音频输出做端到端播放验证 |
| 第三阶段修改及 D-1 修复（未提交）的 GitHub CI | NOT VERIFIED | 修改未提交、未推送，无法产生对应 CI 运行；已确认的 CI PASS 仅对应 `a8441e5` 基线 |

---

## 8. 已知限制与剩余风险

### D-1（阻塞性缺陷，已确认）：Lyrion 模式下重复 `track_id` 的「下一首播放」(`moveQueueSongToNext`) 命中错误当前索引

- 位置：`folia/src/components/app/player-panel/createQueueMutations.ts:139-161`（关键行 141 `const currentIndex = queueIndexOf(playQueue, currentSong)`；146-148 提前返回；152 计算 `to`；154-159 解析目标并发送移动）。
- 根因：当 `isLyrionPlaybackActive()` 为真时，`moveQueueSongToNext` 仍用 `queueIndexOf(playQueue, currentSong)`（`folia/src/utils/playbackNeighbors.ts:16-23`，按 `getPlaybackSongKey` 匹配并返回**第一次出现**的位置）计算当前索引，而不是使用权威的 `queueCurrentItem.index` / `QueueItemId`。虽然第三阶段修复已把 store 的 `queueCurrentItem` 与每行 `itemId` 元数据 `(itemIds, revision)` 建好，此 Lyrion 分支并未使用权威 currentIndex。
- 影响入口：QueueTab 行内「播放下一首」按钮（`QueueTab.tsx:183` `action: onMoveSongToNext` → `UnifiedPanel`/`buildPlayerPanelModel` → `createQueueMutations.moveQueueSongToNext`）、命令面板队列行（`CommandPaletteQueueRow.tsx:120`）、WallTools 队列浮岛（`WallToolsQueueIsland.tsx:216` → `useAppWallToolsHost.ts:74`）。
- 复现步骤（验收期间用临时 vitest 复现后已删除，无残留文件）：
  1. 注册 Lyrion bridge runtime；构造 `playQueue = [A1(id=track-a), B(id=track-b), A2(id=track-a)]`（两条相同 track id）。
  2. `rememberLyrionQueueEditMeta(playQueue, { revision: 12, itemIds: ["qi-1","qi-2","qi-3"] })`，权威 `queueCurrentItem = { index: 2, itemId: "qi-3" }`，`currentSong = A2`。
  3. 依次调用 `mutations.moveQueueSongToNext(1)`（B，期望移到当前项之后）与 `mutations.moveQueueSongToNext(2)`（当前行，期望无操作）。
  4. 实际 IPC 调用：`[["qi-3", 1, 12]]`（第 1 行被静默忽略；第 2 行把**当前项** A2 移到 index 1）。
  5. 期望 IPC 调用：`[["qi-2", 2, 12]]`（仅把 B 的 `qi-2` 移到 index 2；当前行无操作）。
  6. 代码推导核对（与上述一致）：`queueIndexOf` 返回 0（首个 `track-a`），`targetIndex = 1`；对 index 1 直接因 `index === targetIndex` 提前 return，对 index 2 得到 `to = 1` 并把 `qi-3` 交给 `moveQueueItem`——Rust 语义允许移动当前项，因此后端不会拒绝，实际会错误移动当前项。
- 影响：在 Lyrion/Tauri 模式下，重复 `track_id` 且当前项不是该 track 首次出现时，「播放下一首」会无操作或移动当前项，违反"重复 track_id 场景准确区分当前项与同名非当前项、移动命中正确队列项、连续移动/删除后下一首一致"的核心契约；Rust 队列语义本身无问题（仍准确按 QueueItemId 执行，Rust D1 仅约束删除，不拒绝移动当前项）。
- 测试缺口证据：`src/adapters/lyrion/queueMutations.test.ts:11,112-114` 将 `queueIndexOf` mock 为 `queue.indexOf(song)`（按对象身份），且 Lyrion 用例只用了 3 首互不重复歌曲（`song1/song2/song3`），因此未暴露此缺陷。
- 修复方向（本轮按边界未修改）：Lyrion 分支改用权威当前索引（`usePlaybackStore` 的 `queueCurrentItem.index`，并结合本队列 WeakMap meta 的 `itemIds`/`revision` 校验，或直接按 `itemId` 解析当前索引）计算 `targetIndex`/`to`，并补充重复 track_id 单元测试。Web 分支原有 `queueIndexOf` 行为不在 F5-1 范围。

### D-1 修复记录（2026-12-26，独立复审确认闭合）

- 修复文件：`folia/src/components/app/player-panel/createQueueMutations.ts:22,139-177`（Lyrion `moveQueueSongToNext` 分支）与 `src/adapters/lyrion/queueMutations.test.ts:100-122,140-147,330-614`（新增 11 项定向测试）。
- 修复方案：
  1. 当前项身份：Lyrion 分支不再调用 `queueIndexOf`/`currentSongKey`/`track_id`/对象首次匹配；通过 `usePlaybackStore.getState()` 读取 `queueCurrentItem.index`、`queueCurrentItem.itemId` 与 `queueIdentityStatus`，要求 `queueIdentityStatus === 'lyrion-valid'`、索引为整数、`itemId` 为非空字符串（`createQueueMutations.ts:147-159`）。
  2. 当前行对齐：`lyrionResolveQueueEditTarget(playQueue, currentIndex)` 校验当前 `playQueue` 与 WeakMap 元数据长度、revision（安全整数且 ≥0）、对应行 itemId 有效（`lyrionPlaybackBridge.ts:196-207`），并要求返回的 `queueItemId === currentItemId`（`createQueueMutations.ts:160-164`）。
  3. 目标项身份：通过用户点击行索引 `index` 调用同一 `lyrionResolveQueueEditTarget(playQueue, index)` 取该行真实 QueueItemId，并校验 `target.expectedRevision === currentTarget.expectedRevision`；不按 `track_id` 搜索目标，重复 track_id 的 A1/A2、B1/B2 通过各自行索引与 QueueItemId 区分（`createQueueMutations.ts:165-169`）。
  4. 安全拒绝与刷新：身份状态非 valid、当前索引越界/与 itemId 不一致、元数据缺失/长度不对齐/目标 QueueItemId 为空、revision 不一致时，均不发送 IPC 并调用 `showQueueChangedAndRefresh()`（提示 + `lyrionRefreshPlayback()`）；当前项与目标项 QueueItemId 相同或位于当前项/下一首槽位/边界时安全 no-op（`createQueueMutations.ts:150-175`）。
  5. 索引语义：`targetIndex = currentIndex + 1`；`to = index < targetIndex ? targetIndex - 1 : targetIndex`（`createQueueMutations.ts:172-176`），与 Web `moveQueueItemToNext`（`queueReorder.ts:27-33`）及 Rust `QueueModel::move_queue_item`/`apply_move` 的移除后插入 splice 语义一致（详见下部 A3 独立核对）。
- 修复前后行为（原复现 `[A1(track-a), B(track-b), A2(track-a)]`，revision 12，itemIds `[qi-1,qi-2,qi-3]`，权威当前 `{ index: 2, itemId: qi-3 }`）：
  - 修复前：点击 B（`moveQueueSongToNext(1)`）实际 IPC 可能为 `[["qi-3", 1, 12]]`（错误移动当前项 A2，B 被忽略），或点击当前行时移动当前项。
  - 修复后：点击 B 的 IPC 为 `[["qi-2", 2, 12]]`（仅移动 B，`fromIndex=1` 由目标 QueueItemId `qi-2` 决定，`toIndex=2`，`expectedRevision=12`）；点击当前项 A2（index 2）无 IPC、无刷新。
- 独立代码复审（阶段 A，只读）结论：**PASS**，无新 P0/P1。逐项证据：
  - **A1 当前项身份 PASS**：`createQueueMutations.ts:139-177` Lyrion 分支已完全移除 track key / `queueIndexOf` 推断；仅读 `queueCurrentItem.index/itemId` + `queueIdentityStatus`；当前行 itemId 一致性（160-164）、元数据长度/revision/itemIds 对齐（`lyrionPlaybackBridge.ts:196-207`）均校验；`lyrion-invalid`、`lyrion-none`、空/不匹配身份均 fail-closed 并刷新（150-169）。闭包 `playQueue` 与 store 最新 `queueCurrentItem` 混用的理论窗口：目标按闭包数组的行索引/meta 解析（与实际渲染给用户的数组一致），若 store 已推进到新队列而闭包仍为旧队列，旧 revision 会被 Rust `validate_expected_revision`（`queue.rs:215-220`）判为 `CONFLICT` 并由 Adapter 触发权威刷新，不会静默错误移动；无 P0/P1。
  - **A2 目标项身份 PASS**：目标通过真实行索引解析（165），非 track_id 搜索；与当前项校验同一 `expectedRevision`（166）；无效目标、缺失/空/不对齐元数据不发 IPC（165-169，测试 478-521）；重复 track_id 场景由行索引+QueueItemId 区分（测试 330-426）。入口排查：QueueTab 传入展示队列行索引，`App.tsx:2254-2256` 的 `playerDisplayQueue` 是 store `playQueue` 的 1:1 `map`（顺序/长度不变）；命令面板使用 `match.command.queueIndex`（原队列索引，`queueSongMatches.ts:32,45-46`、`CommandPaletteQueueRow.tsx:52,134`）；WallTools 通过 `matches[row]` 映射原队列索引（`WallToolsQueueIsland.tsx:113-117`、`WallToolsQueueRow.tsx:68`），`useAppWallToolsHost.ts:74` 与 `App.tsx:2198-2209` 转发到同一个 `createQueueMutations.moveQueueSongToNext`；遥控窗口使用同一 host 与原始 `playQueue` 索引（`useRemoteQueueCommands.ts:37-50`）。未发现目标行索引与展示队列不一致的路径。
  - **A3 索引语义 PASS**（实际阅读全部链路）：TS `LyrionPlaybackRuntime.moveQueueItem(queueItemId, toIndex, expectedRevision)`（`lyrionPlaybackBridge.ts:56-57,229-235`）→ runtime `adapter.moveQueueItem` 透传（`lyrionPlaybackRuntime.ts:422-424`）→ Adapter `runQueueEdit(() => bridge.playerMoveQueueItem(queueItemId, toIndex, expectedRevision))`（`playerAdapter.ts:766-769`）→ IPC `invoke("player_move_queue_item", { queueItemId, toIndex, expectedRevision })`（`ipc.ts:243-247`）→ Tauri command 接收 `to_index: i64` 并校验（`lib.rs:686-724`）→ `parse_to_index`（`service.rs:234-249`）→ `QueueModel::move_queue_item` 先校验 revision、查 QueueItemId、检查 `to_index < len`，`from == to` 返回原快照（`queue.rs:195-212`），否则 `apply_move(from, to)` 在 `items/item_ids` 上执行 `remove(from)` + `insert(to)`（`queue.rs:271-274`，即移除后最终列表下标）；Shuffle 分支 `apply_move`（`queue.rs:279-330`）沿用同一 `to` 计算未来后缀插入位置（在当前项/可见前驱后插入或队首），不改变 revision 规则。Web `moveQueueItemToNext` 使用 `target = currentIndex + 1` 与 `index < target ? target - 1 : target`（`queueReorder.ts:27-33`），与 Lyrion 分支 `172-175` 公式一致。核对特殊边界：当前项在末位时目标 index < currentIndex 得到 `to = currentIndex`（移除后插到当前项之后），有效且与 Web 一致；`lyrion-none` 下不再按 -1 推断队首，而是安全拒绝并刷新。
  - **A4 测试质量 PASS（附注）**：新增 11 项测试（`queueMutations.test.ts:330-614`）真实注册 `lyrionPlaybackRuntime` 使 `isLyrionPlaybackActive()` 为真并执行 Lyrion 分支，使用真实 `lyrionPlaybackBridge` WeakMap 元数据（未 mock 目标解析）；逐项断言 `moveQueueItem` 收到的 `[itemId, toIndex, expectedRevision]`，并断言无本地 `setPlayQueue`/persist；覆盖 `[A1,B,A2]` 当前 A2（330-353）、当前 A1 边界（355-377）、`[A1,B1,B2,A2]` 点击 B2（379-398）、同 track_id 不同 QueueItemId（400-426）、当前索引越界（428-451）、当前 itemId 不一致（453-476）、目标元数据缺失/空 id/长度不对齐（478-521）、当前项自身（523-543）、Shuffle 列表下标（545-568）、无效状态（570-598）、Web 回归（600-614）。附注（非阻断）：Shuffle 测试仅验证前端传入的 list-index `to`，Rust 实际 Shuffle 重排由既有 Rust 测试覆盖；测试中 mock 了 `usePlaybackStore.getState` 仅返回身份状态字段，属单元测试边界，未掩盖 QueueItemId 到行索引映射。
- 本轮阶段 B 实际执行：`npx vitest run src/adapters/lyrion/queueMutations.test.ts src/adapters/lyrion/queueTab.test.tsx` → 2 files / 25 tests PASS（queueMutations 15，QueueTab 10）；`npm test`（163 tests）、`typecheck`、`typecheck:folia`、`build` 为 D-1 修复轮结果，本轮按要求未重复执行。

### 已知限制 1（保留）：WallToolsQueueRow 仍用 track_id/currentSongKey 做视觉当前项识别

- `folia/src/components/wall/WallToolsQueueRow.tsx:61-87` 通过 `getPlaybackSongKey(song)` 与 `currentSongKey`/`playingSongKey` 比较决定 `isCurrent` / `isPlaying` 及是否隐藏 `play-next`/`remove` 操作。
- 影响：重复 `track_id` 时视觉选中与操作可见性可能不精确（可能把同名非当前行看作正在播放）。
- 安全边界：队列编辑最终由 `createQueueMutations` 按行 index 解析 `(queueItemId, expectedRevision)` 并交给 Rust，删除当前项始终受 Rust D1 强制拒绝；仅视觉/可点性不精确，属已知 UI 限制，未扩展修复范围。

### 已知限制 2（保留）：`lyrion-invalid` 在直接写入后保持 fail-closed，直到下一次 adapter 权威事件

- 触发：未经 `isLyrionQueueWriteBlocked()` 守卫的直接 `setPlayQueue`/`replacePlayQueue`（`usePlaybackStore.ts:185-205`）会清空 `queueCurrentItem` 并把非 web 状态置为 `lyrion-invalid`；直接 `setState({ playQueue: newArray })` 没有 WeakMap 元数据，`lyrionResolveQueueItemIds` 返回 null，同样解析为 `lyrion-invalid`。
- fail-closed 行为：`QueueTab.tsx:93-123` 及 `147-156`：`lyrion-invalid` 下所有行 `deleteLockReason = 'pendingSync'`，删除按钮禁用，`isActive = false`，绝不回退到 Web 的 `currentSongKey` 逻辑，也**不会**错误开放当前项删除；`lyrion-none`（无当前项权威快照）不锁定删除，但 Rust D1 仍后端兜底。
- 恢复机制：下一次 adapter 权威快照（runtime `sync()` 在事件/刷新后运行，`lyrionPlaybackRuntime.ts:221-248`）或 `refresh()` 会把身份恢复为 `lyrion-valid`/`lyrion-none`；受保护入口调用 `reportLyrionQueueWriteUnsupported()` 会触发 `lyrionRefreshPlayback()` 加速恢复（`lyrionPlaybackBridge.ts`）。
- 限制：若发生未守卫直接写入且之后没有新的权威事件，UI 可保持 fail-closed（所有删除禁用、无高亮）直到下次刷新/事件；不会出现错误删除。

### 其他残余风险 / 观察

- `queueMutations.test.ts` 原 mock `queueIndexOf` 与唯一曲目用例的缺口已通过 D-1 新增 11 项测试补上（见 D-1 修复记录）；新增测试仍为单元测试，不替代真实 Tauri 桌面验收。
- D-1 的 Lyrion 分支在调用时读取 store 最新 `queueCurrentItem`/`queueIdentityStatus`，而目标解析使用闭包中的 `playQueue` 与其 WeakMap 元数据；若发生 render 间竞态（结构化变更后闭包滞后），旧 revision 会由 Rust 校验拒绝并触发 Adapter 权威刷新，不会产生错误移动；该窗口无独立并发测试覆盖，作为残余风险记录。
- `lyrionResolveQueueEditTarget` 只校验被选中行 itemId 非空与元数据长度，不逐项校验整份 `itemIds` 的唯一性/非空；生产路径来自 Adapter `isValidQueueSnapshot` 校验后的快照（非空且唯一），但若未来有代码向 `rememberLyrionQueueEditMeta` 写入畸形元数据，重复 itemId 会因 `target.queueItemId === currentTarget.queueItemId` 走 no-op（安全）而非错误 IPC。
- `QueueTab` 依赖 store `playQueue` 与展示队列 `playQueue.map(applyLocalLibraryEntityDisplay)` 的 1:1 长度映射；若长度不一致，`resolveQueueIdentityView` 因 `queueItemIds.length !== queueLength` 直接 fail-closed（安全）。
- `lyrionPlaybackRuntime.pickCurrentTrack`（`lyrionPlaybackRuntime.ts:155-183`）在 `currentIndex` 与 `snapshot.trackId` 不匹配时回退 `findIndex(trackId)`，重复 track 时可能取首个匹配映射展示曲目；但 QueueTab 的当前项/锁定基于权威 `currentQueueItem.index` + `itemIds`，不依赖该回退。
- 首次并行运行 `cargo test --workspace` 曾非零退出但日志被截断，原因未确认；随后两次独立运行全部通过（240 tests）。若 CI 偶发失败需再次排查，但不影响本轮静态与重复运行结论。
- `lyrionPlaybackRuntime.ts:109` 的 `resolveQueueIdentity` 在 `sync()` 内检查 `connection !== 'ready' || syncPending` 等并 fail-closed；runtime 测试已覆盖未就绪/待同步状态。

---

## 9. 是否存在未发现的绕过路径

本轮重新核查了所有 `setPlayQueue` / `replacePlayQueue` 写入及 `setState` 写入（`git grep`）：

1. **受保护入口（Lyrion 下拒绝或经 runtime）**：`createQueueMutations`（`removeQueueSong` / `moveQueueSongToEnd` / `moveQueueSongToNext` / `moveQueueSong` 经 `lyrionResolveQueueEditTarget` 转 IPC；`setQueueOrder` / `applyQueueBatchOperation` / `addNavidromeSongsToQueue` 拒绝）、`useLibraryPlaybackController`（`handleLocalQueueAdd` 拒绝、库级/本地/Navidrome 入队守卫）、`usePlaybackQueueController`（主上下文在线入队拒绝、stage 上下文不写主队列、stage 队列请求限制、shuffle 刷新）、`createOnlineRecoveryController`、`personalFmLookahead`、`createLibraryAccountPort`、`refreshShownLocalSong`、`useLocalAlbumCoverSync`、`restorePlaybackSource`、`useStagePlaybackController`（6 处 `setPlayQueue` 均加 `!isLyrionQueueWriteBlocked()`）、`hostQueueReplace`（返回 `refused('lyrion')`）、`queueReplaceUndo`（拒绝并刷新）。对应测试：`queueEnqueueHooks.test.tsx`、`queueLocalEnqueue.test.tsx`、`queueReplaceUndoLyrion.test.ts`、`hostQueueReplaceLyrion.test.ts`、`queueMutations.test.ts`、`queueIdentityIntegration.test.tsx`。
2. **Store 兜底**：所有经 `setPlayQueue` / `replacePlayQueue` 的写入（`usePlaybackStore.ts:185-205`）无条件清空 `queueCurrentItem`，并把非 `web` 状态置为 `lyrion-invalid`；Web 模式保持 `'web'`（`playbackStoreBackstop.test.ts` 覆盖）。
3. **直接 `setState`**：全仓生产代码中写 `playQueue` / `queueCurrentItem` / `queueIdentityStatus` 的 `setState` 只有 `lyrionPlaybackRuntime.ts:221-248`（runtime 同步，先 `rememberLyrionQueueEditMeta` 再 `setState`）与 `:443`（卸载重置为 `{ queueCurrentItem: null, queueIdentityStatus: 'web' }`）。若外部直接 `usePlaybackStore.setState({ playQueue: newArray })`，新数组无 WeakMap 元数据 → `lyrionResolveQueueItemIds` 返回 null → QueueTab 解析为 `lyrion-invalid`（`queueIdentityIntegration.test.tsx` "handles ... a direct setState queue swap" 已验证 fail-closed，不会开放当前项删除）。理论上唯一可伪造身份的途径是同时用 runtime 已记住的同一数组引用并手动伪造 `queueCurrentItem`/`queueIdentityStatus`，生产代码中不存在此类调用。
4. **结论**：未发现可绕过第三阶段身份失效保护或错误开放当前项删除的直接写入路径（静态审查 + 自动化测试）；但真实 Tauri 桌面运行时全路径未验证（第 7 节），上述结论限于代码与测试证据。

---

## 10. 最终结论

**CONDITIONAL PASS**

依据：

1. **核心队列语义（Rust）通过**：QueueItemId 唯一/稳定、D1 全状态拒绝删除当前项、移动当前项不改身份/播放状态且不触碰 AudioEngine、移动非当前项不触碰 AudioEngine、Shuffle 前缀/后缀语义、边界与错误优先级、Repeat/TrackEnded 后续顺序、revision 冲突处理 — 10 项均有断言级测试与代码证据（第 2 节）。
2. **IPC / Adapter 契约通过**：命令注册与参数校验、全部快照 `item_ids`/`items` 对齐、ApiError 映射、期望 revision 冲突无乐观修改且不自动重试、串行 Promise 链、成功应用权威快照、旧 revision 不可覆盖、syncPending/刷新恢复、编辑不触发 `player_set_queue`/`engine.load`/epoch/position 变化 — 均有代码与测试证据（第 3 节）；基线 `a8441e5` 的 GitHub CI（Frontend checks + Rust checks (Windows)）已 completed/success。
3. **D-1 已闭合**：原缺陷记录保留在第 8 节；D-1 修复轮对 `createQueueMutations.ts:139-177` 做了最小修复（仅 Lyrion `moveQueueSongToNext` 身份解析与目标位置），填充 11 项定向测试；本轮阶段 A 独立只读复审结论 **PASS**、无新 P0/P1；本轮阶段 B 实际执行 `npx vitest run src/adapters/lyrion/queueMutations.test.ts src/adapters/lyrion/queueTab.test.tsx` 得到 2 files / 25 tests PASS。D-1 修复轮已报告通过（本轮未重跑）：`npm test` 26 files / 163 tests、`npm run typecheck`、`npm run typecheck:folia`、`npm run build`；首次验收已执行通过（本轮未重跑）：`cargo test --workspace`（240 passed）、`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`。
4. **仍存在 NOT VERIFIED 项**：真实 Windows Tauri 桌面运行时 UI 场景 1–10 仍为 **NOT VERIFIED**（无原生 Tauri WebView UI 自动化能力；现有 `target\debug\lyrion.exe` 为 2026-12-25 16:17 旧构建，不含当前未提交代码；不得以 jsdom/mock 测试推断通过）；真实音频设备端到端播放验证及未提交修改的 GitHub CI 同样 NOT VERIFIED（第 7 节）。
5. **结论判定**：所有可在代码与自动化测试层闭合的 F5-1 门槛（核心队列编辑语义、QueueItemId 身份一致性、D-1、D1 删除当前项保护、Shuffle 顺序、IPC 与 Adapter 同步）均有代码/测试证据且无已知阻断缺陷；原阻塞缺陷 D-1 已修复并独立复审通过。因真实 Windows Tauri 桌面运行时验收仍未执行，本报告最终结论调整为 **CONDITIONAL PASS**（条件：在具备桌面 UI/音频环境的机器上完成真实 Tauri 桌面场景验收）。
6. 本轮边界：阶段 A 只读；阶段 B 仅运行定点测试并更新本报告；未修改产品源码，未提交、未推送，未进入 F5-2。
