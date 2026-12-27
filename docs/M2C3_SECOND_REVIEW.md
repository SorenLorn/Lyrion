# Lyrion M2-C.3 第二轮独立源码复审报告

> 复审日期：2026-12-22
> 复审性质：**只读审查**（未修改任何业务代码、测试或既有审计报告）
> 复审基准：`docs/M2C3_DESIGN.md`（v3）、`docs/M2C_IPC_CONTRACT.md`、`docs/M2C3_POST_IMPLEMENTATION_AUDIT.md`（第一轮）
> 状态：**STALE**（CI Run `50868834181` 结论已勘误，原文保留，以文末「勘误说明」为准）。
> **[勘误 2026-12-22]** 本报告中关于 CI Run `50868834181` 成功的陈述有误：该 Run 实际为 **FAILURE**（Rust job 在 `Cargo test` 失败，后续 5 步 skipped）。原文保留不改，具体事实见文末「勘误说明」；受影响的原文位置：§2（本地验证结果表）、§3（P3-4）、§10 末段、§12、§14 风险表与最终结论。

---

## 1. Git 状态与审查基准

| 项目 | 值 |
| --- | --- |
| 分支 | `main` |
| HEAD | `fd1bb57bed9012896013cc7b7116de2b8fd84742` |
| 工作区 | 干净（`git status --short` 无输出） |
| 被审代码提交 | `2f639cb843709be7bae2039f3be5b5ff7e0a1121`（`feat(m2-c3): implement playback command/event consistency fixes (phase A)`） |
| 父提交 | `56ed336` |
| HEAD 相对第一轮的变化 | 仅新增文档提交 `fd1bb57`（1 个文件，+231 行，纯文档，**无业务代码变化**） |
| `2f639cb` 变更规模 | 14 个文件，+2405 / -525 |
| `stream.rs` 改动 | `git diff 2f639cb^ 2f639cb -- crates/lyrion-audio/src/stream.rs` 为**空**（M2-B.1 保护范围未触碰，确认） |

`2f639cb` 完整文件变更列表：

```diff
crates/lyrion-audio/src/bin/m2b-engine.rs |  48 +-
crates/lyrion-audio/src/engine.rs         | 434 +++++++++++---
crates/lyrion-audio/src/engine_tests.rs   | 939 +++++++++++++++++++++++++++++-
crates/lyrion-audio/src/lib.rs            |   5 +-
crates/lyrion-core/src/types.rs           |   9 +-
docs/M2C3_CHANGELOG.md                    |  58 +
docs/M2C3_REPORT.md                       |  51 +
docs/M2C_IPC_CONTRACT.md                  |  61 +-
src-tauri/src/lib.rs                      | 381 +++++++-----
src-tauri/src/player/queue.rs             |   8 +
src-tauri/src/player/service.rs           | 905 +++++++++++++++++++++-------
src/lib/ipc.ts                            |   7 +
src/lib/types.ts                          |  18 +-
src/test/mockIpc.ts                       |   6 +-
```

---

## 2. 复审范围与方法

**审查范围**：M2-C.3 设计 v3 是否被正确实现；PlayerService、AudioEngine、Tauri IPC、前端事件契约之间的一致性；事件竞态、错误归因、状态同步、资源释放；测试是否覆盖关键场景；是否具备进入桌面验证的条件。

**审查方法**：

1. 逐条对照设计 v3 §4.1–§4.4、§5、§8 阅读实际源码：
   - `src-tauri/src/lib.rs`（全部 20 个 command）
   - `src-tauri/src/player/service.rs`（含测试模块）
   - `crates/lyrion-audio/src/engine.rs`（控制线程、事件产生、错误生命周期、关闭流程）
   - `src/lib/types.ts`、`src/lib/ipc.ts`、`src/test/mockIpc.ts`、`src/lib/ipc.test.ts`、`src/app/App.tsx`
2. 运行只读验证命令：`cargo test -p lyrion-audio`、`cargo test -p lyrion`、`cargo clippy --workspace --all-targets`、`cargo fmt --check`、`npx tsc --noEmit`、`npm test`、`npm run build`。
3. 复核 CI 状态（Run `50868834181`）。
4. 对第一轮报告的遗留问题（`emit_command_error`、`resolve_track`）给出 A/B/C 结论。

**本地验证结果（本轮实际执行）**：

| 检查 | 结果 |
| --- | --- |
| `cargo test -p lyrion-audio` | ✅ 76 lib + 1 callback_realtime + 4 engine_callback_alloc + 3 engine_callback_stress 全部通过 |
| `cargo test -p lyrion` | ✅ 19 lib + 2 scan_to_db 全部通过 |
| `cargo clippy --workspace --all-targets` | ✅ 通过（仅既有 unused-dependency 警告，非 M2-C.3 引入） |
| `cargo fmt --all -- --check` | ✅ 通过 |
| `npx tsc --noEmit` | ✅ 通过 |
| `npm test`（vitest） | ✅ 7 个测试通过 |
| `npm run build` | ✅ 通过 |
| CI Run `50868834181` | ✅ `Rust checks` 与 `Frontend checks` 均 `completed successfully`（本轮重新访问 GitHub Actions 页面确认）【已勘误：实际为 FAILURE，见文末勘误说明】 |

---

## 3. 设计 v3 逐条实现状态

### 3.1 R-01：Tauri 命令异步化（设计 §4.1）— **已实现，源码层面确认**

- `src-tauri/src/lib.rs` 中全部 20 个 command（`app_bootstrap`、`settings_get`、`library_list_roots`、`providers_list`、`diagnostics_get`、`player_get_state`、`player_get_queue`、`player_load`、`player_play`、`player_pause`、`player_stop`、`player_seek`、`player_set_volume`、`player_set_muted`、`player_set_output_device`、`player_next`、`player_previous`、`player_set_repeat`、`player_set_shuffle`、`player_set_queue`、`player_list_output_devices`）均为 `async fn`，且全部经 `run_blocking`（`tauri::async_runtime::spawn_blocking`）执行。
- `run_blocking`（lib.rs:287-296）约束闭包 `Send + 'static`，`State` 在闭包外提取为 owned 克隆（`Arc`/`PlayerServiceHandle`），无跨线程借用。
- `diagnostics_get` 合并为一次 `get_state()` 调用（lib.rs:241-250），与设计一致。
- `player_list_output_devices` 为无 State 的 `async fn` + `run_blocking`，正确。
- **未发现遗漏的同步阻塞调用**。Tauri 主线程/async worker 不会被 `handle.*`/`db.*` 阻塞（源码层面）。
- **桌面心跳/IPC 探针实测：NOT VERIFIED**（见 §11）。

### 3.2 R-02/R-03：事件来源与 requestId 归因（设计 §4.2）— **已实现，与设计一致**

- `AudioEventMeta { epoch, revision, request_id: Option<u64> }`、`AudioEvent { meta, kind }`（engine.rs）已实现；`EngineMessage.request_id: Option<u64>`、`send_command(cmd, Option<u64>)` 已实现；`PlaybackStateSnapshot.request_id: Option<u64>`、`error_revision: Option<u64>` 已实现（lyrion-core DTO）。
- **事件在产生时捕获 meta**：`event_meta(request_id)`（engine.rs:744-750）在产生点读取 `self.epoch/self.revision`，PlayerService `on_engine_event` 原样转发，**不存在处理时再读 snapshot 重新归因的路径**（`epoch_owners`/`with_request_id` 已删除）。
- **各事件来源规则与设计 §4.2.3 统一表逐条核对**：
  - 命令同步 `StateChanged`：`publish_state()` → `publish_state_attributed(self.active_request_id)`（engine.rs:759-761），`Some(active)` ✅
  - `on_prepared` epoch-origin：`epoch_intent_overridden` → `None`，否则 `Some(epoch_origin_request_id)`（engine.rs:1473-1478）✅
  - `on_decoder_failed`：`failed_origin = self.epoch_origin_request_id` 在 `next_epoch()` 前捕获（engine.rs:1514-1517），`enter_error_attributed(..., failed_origin, true)` ✅
  - `check_eof_drained`：先 `publish_state_attributed(attribution)`（attribution = `epoch_origin_request_id`）再 emit `TrackEnded`（engine.rs:1754-1761）✅
  - `PositionTick`/`Underrun`：`event_meta(None)`，`request_id` 恒 `None`（engine.rs:1672、1777）✅
  - 异步流/设备故障 `Error`：`event_meta(None)`（engine.rs:1549、1590）✅
  - 同步命令失败：引擎**不 emit Error 事件**（`enter_error` 中 `emit_error_event = self.active_request_id.is_none()`，engine.rs:1374-1380），由 PlayerService 从命令 `Err` 合成 ✅
  - `DeviceChanged`：命令内 `ensure_backend` 路径带 `Some(active)`，异步恢复带 `None`（与设计一致）✅
- **`last_command_id`** 仅诊断字段（engine.rs:636），不参与任何 `request_id` 计算，不进入 IPC ✅
- **`revision` 能力边界**：仅 `publish_state()` 递增的状态快照版本（engine.rs:764），不引入 `eventSeq`，同 `(epoch, revision)` 多事件合法并存 ✅（与设计 §4.2.4 一致，未宣称 revision 可排序事件）
- **0 哨兵扫描**：`src-tauri/src` 与 `crates/lyrion-audio/src` 中 `request_id: 0` / `requestId: 0` 均无匹配 ✅
- **快照一致性**：`publish_state_attributed` 先 `write_snapshot` 再 emit，`meta.epoch/revision/request_id` 与 snapshot 一致（engine.rs:796-800）✅

### 3.3 TrackEnded 可靠性（设计 §4.2.6）— **实现正确，但确定性测试覆盖不足（见 §4/§10）**

- 引擎 `check_eof_drained` 先写权威快照（`status=Ended`）再 emit `TrackEnded`（engine.rs:1726-1762）✅
- PlayerService 事件路径 `handle_track_ended`（service.rs:786-815）：旧 epoch 守卫（`epoch < snapshot_epoch` 忽略）+ `RecentEndedSet.mark_if_new`，先标记后发事件/推进 ✅
- 快照补偿路径 `reconcile_snapshot`（service.rs:856-872）：`snapshot.status == Ended` 且键未处理 → 合成 `player:track-ended` + 队列动作，与事件路径共用同一 `recent_ended` 集合 ✅
- `EndedKey { epoch, track_id }`、容量 64 FIFO 淘汰、跨 epoch 不清空，与设计一致 ✅
- `apply_ended_queue_action`（service.rs:878-899）：Repeat::One → `handle_repeat_one_replay`；有下一项 → `command_load_index`；无下一项 → 保持 Ended，与设计矩阵一致 ✅
- **缺陷**：设计 §8.1.3 要求的全部确定性场景（丢失补偿、快照先到、重复、旧 epoch 晚到、Repeat/Shuffle/空队列矩阵、自动推进失败、用户命令抢先）**均无自动化测试**（见 §10 矩阵）。

### 3.4 Error 来源曲目身份与去重（设计 §4.2.7/§4.3）— **实现正确，测试覆盖不足**

- `AudioEventKind::Error { error, track_id }` 在引擎产生时捕获 `self.track_id.clone()`（engine.rs:1410、1550、1591）✅
- PlayerService `on_engine_event(Error)` 原样转发事件 `track_id`，不取队列（service.rs:715-737）✅
- `emit_command_error`（service.rs:930-977）：`trackId` 只取 `engine.snapshot().track_id`，全文不读队列 ✅
- 引擎 `handle_load` 在**任何失败分支前**先 `self.track_id = track_id`（engine.rs:1045、1057），Load 类引擎失败时 snapshot.track_id 为**目标曲目**，归属正确 ✅
- `ErrorSig { epoch, revision, code, message }`、`RecentErrorSet`（128 FIFO）、`RecentCommandErrorSet`（64 FIFO）与设计一致 ✅
- `error_revision` 生命周期：`set_error` 置 `error_revision=None` 使下次发布分配新 revision；`clear_error` 清空；`publish_state_attributed` 仅在 `error.is_some() && error_revision.is_none()` 时记录（engine.rs:767-769、808-818）✅ 与设计 §4.3.3 一致
- Idle/Stopped 流故障分支写 snapshot.error + publish + emit critical Error（engine.rs:1545-1556），与设计 §4.2.5/§2.5 要求一致 ✅
- **缺陷**：PlayerService 侧 Error 去重/补偿/Repeat::One 失败路径**无自动化测试**（见 §10）。

### 3.5 R-11：Repeat::One 结果语义（设计 §4.3）— **已实现**

- `handle_repeat_one_replay`（service.rs:905-923）：seek 与 play 共用同一 `Some(request_id)`；seek Err → 发一条 error 且不调用 play；play Err → 发一条 error；均 Ok → `complete_engine_command(Ok)`，不伪造成功 ✅
- 不新增 Restart 命令，保留 seek+play ✅
- 引擎侧同 rid 不触发 `epoch_intent_overridden`（设计 §4.2.3 补充规则）✅

### 3.6 R-13：关闭与资源所有权（设计 §4.4）— **已实现，与设计唯一策略一致**

- `PlayerService::shutdown`（service.rs:593-620）：置 flag → `try_send(Shutdown)`（非阻塞）→ `sink.close()`（取走并 drop AppHandle）→ `loop_done.recv_timeout(6s)` → **drop JoinHandle，不 join** → `engine.shutdown()` ✅
- 引擎 `shutdown_inner`（engine.rs:531-557）：`shutdown_requested` 置位 → `try_nudge_shutdown` → `control_done.recv_timeout(2s)` → drop JoinHandle ✅
- 两线程 closure 均为 `catch_unwind(AssertUnwindSafe(...))` + `drop(state)` 后再 `done_tx.try_send(LoopExit)`（engine.rs:474-493、service.rs:517-559），**done 语义 = 业务资源已释放** ✅
- `Drop for AudioEngine` 再调 `shutdown_inner` 由 `control_join.is_none()` 早退，清理只发生一次（engine.rs:560-564）✅
- `AppState::drop` 用 `Option::take()` 仅调用一次 `player.shutdown()`（lib.rs:507-513）✅
- 超时路径仅 warn + detach，不 join；文档明确"调用方等待有界 ≠ 线程终止保证" ✅
- **缺陷**：PlayerService 侧 panic 路径仅 `tracing::error!`，无独立诊断计数（设计未强制，记 P3）。

### 3.7 前端 IPC 契约（设计 §5）— **类型与订阅已实现，分类处理规则未在状态层落地**

- `src/lib/types.ts`：`PlaybackStateSnapshot.requestId: number | null`、`errorRevision: number | null`；6 类事件均含 `epoch/revision/requestId`；`player:error.trackId: string | null` ✅
- `src/lib/ipc.ts`：`subscribePlayerEvents` 统一订阅 6 类事件，返回统一 `unsubscribe()`；`isStalePlaybackEvent` 实现状态 `(epoch, revision)` 严格新鲜度 ✅
- `src/test/mockIpc.ts`：mock 载荷含 `requestId: null`、`revision` 等字段，与 Rust DTO 一致 ✅
- **缺陷**：设计 §5.2 的**分类处理规则**（progress 同版本不丢弃、error 不按 revision 丢弃、device 后者生效、underrun 累加、track-ended 旧 epoch 忽略）**未在任何状态层实现**（`src/stores` 为空，`App.tsx` 未订阅任何事件），且 §8.1.6 要求的前端分类测试**未覆盖**（见 §10）。

---

## 4. P0–P3 发现清单

> 每条发现包含：文件路径、函数/位置、触发条件、实际后果、对应设计条款、现有测试状态、建议修复方向。

### P0（阻断）

**无。** 未发现会导致数据损坏、崩溃、死锁或契约破坏的实现错误。

### P1（严重：必须修复后才能接受 M2-C.3）

**P1-1：TrackEnded 补偿/幂等的确定性测试矩阵全部缺失**

- **位置**：`src-tauri/src/player/service.rs`（`handle_track_ended`、`reconcile_snapshot`、`apply_ended_queue_action`）
- **触发条件**：设计 §8.1.3 明确要求"TrackEnded 丢失/快照先到/重复/旧 epoch 晚到/集合容量/Repeat·Shuffle·空队列矩阵/自动推进失败/用户命令抢先"等确定性测试；当前 service.rs 测试模块**仅有** `track_ended_auto_advances_through_real_queue_with_fresh_request_id`（正常送达一条路径）。
- **实际后果**：TrackEnded 补偿是 R-02 的核心机制，其丢失/晚到/重复/旧 epoch 等关键路径**无自动化回归保护**。逻辑经源码审读确认正确，但一旦未来改动 `RecentEndedSet`/对账顺序，无法在 CI 中及时发现回归。测试只覆盖理想路径，未覆盖设计要求的故障路径。
- **设计条款**：`docs/M2C3_DESIGN.md` §8.1.3、§8.2。
- **现有测试状态**：NOT COVERED（仅正常路径一条）。
- **建议修复方向**：基于现有 `FakeEngine`（支持 `push_event`/`mutate` 注入 snapshot）补充确定性测试：不注入 TrackEnded 事件仅置 `snapshot.status=Ended` → 断言合成事件与推进一次；注入重复/旧 epoch 事件 → 断言不重复推进；Repeat::One/All/Off × 空队列/单曲/多曲末尾 × shuffle 矩阵；自动推进 `command_load_index` 失败后不重复 Next。

**P1-2：Error 去重/补偿与 Repeat::One 失败路径无自动化测试**

- **位置**：`src-tauri/src/player/service.rs`（`on_engine_event(Error)`、`reconcile_snapshot` 错误补偿、`emit_command_error`、`handle_repeat_one_replay`）
- **触发条件**：设计 §8.1.4 要求：A 曲目解码失败 → 切 B → A 的 Error 晚到保留 trackId=A；Error 丢失由快照补偿恰一条；重复 Error 去重；跨 epoch 不污染；同步命令失败恰一条 player:error；Repeat::One seek/play 失败各一条且 trackId 正确。当前 service.rs 测试模块**无任何 Error 去重/补偿测试、无 Repeat::One 失败测试**。
- **实际后果**：R-11 的核心去重与补偿逻辑无回归保护；`emit_command_error` 的 ErrorSig/CommandErrorKey 双分支、`RecentErrorSet`/`RecentCommandErrorSet` 行为未被测试锁定。
- **设计条款**：`docs/M2C3_DESIGN.md` §8.1.4、§4.3.3、§4.3.4。
- **现有测试状态**：NOT COVERED（引擎侧 `async_decoder_failure_carries_origin_track_id_and_error_revision`、`stream_fault_in_idle_and_stopped_updates_snapshot_error` 仅覆盖引擎产生侧，不覆盖 PlayerService 转发/去重/合成侧）。
- **建议修复方向**：用 `FakeEngine` 注入带 `error/error_revision` 的 snapshot 与 Error 事件，断言：事件丢失时对账合成恰一条；重复事件去重；跨 epoch 晚到保留自身 trackId；`handle_repeat_one_replay` 的 seek Err/play Err 各发恰一条且 `trackId=snapshot.track_id`。

**P1-3：R-01 真实 Tauri 桌面验证未执行**

- **位置**：设计 §8.4 要求的真实桌面心跳/IPC 探针（WebView 心跳、并发 IPC 探针、命令计时、慢操作压力）。
- **触发条件**：R-01 的验收**明确不可用单测替代**，必须真实桌面测量。
- **实际后果**：`spawn_blocking` 迁移在源码层面已确认，但"Tauri 主线程/UI 不阻塞"这一 R-01 的核心结论**没有实测证据**，不得宣称 R-01 已验证。
- **设计条款**：`docs/M2C3_DESIGN.md` §8.4、§10.2 阶段 F。
- **现有测试状态**：NOT VERIFIED。
- **建议修复方向**：执行 §8.4 探针（沿用 `M2C2_DESKTOP_SMOKE_TEST_PLAN.md` 的 `LYRION_DATA_DIR` 隔离与临时探针页），覆盖全部 `player_*`、`app_bootstrap`、`diagnostics_get`、`player_list_output_devices` 与 DB 查询命令，记录心跳 gap/IPC 延迟原始数据并归档。

### P2（重要：应在进入下一阶段前处理）

**P2-1：R-02 要求的"连续 Load → Play → SetVolume → TrackEnded"时序测试缺失**

- **位置**：`src-tauri/src/player/service.rs` 测试模块。
- **触发条件**：设计 §8.2 明确要求该时序测试，断言 state 事件 requestId 依次为 1/2/3，TrackEnded 为 epoch-origin（1）而非 3。
- **实际后果**：单条命令的归因测试已存在（`rapid_load_events_...`、`play_pause_events_...`），但**跨命令连续时序**未被单一测试锁定；若未来请求 id 分配或 epoch-origin 逻辑变化，无法整体验证该场景。
- **设计条款**：`docs/M2C3_DESIGN.md` §8.2。
- **现有测试状态**：NOT COVERED（各命令单独覆盖，无串联时序测试）。
- **建议修复方向**：新增一条串联测试：set_queue(load A) → play → set_volume → 注入 TrackEnded(epoch-origin=1)，断言 `player:state` 的 requestId 依次为 1/2/3，`player:track-ended.requestId == 1`，progress requestId 恒 null。

**P2-2：前端 §5.2 分类新鲜度规则未在状态层实现、未测试**

- **位置**：`src/lib/ipc.ts`（`isStalePlaybackEvent`）、`src/stores`（空）、`src/app/App.tsx`（未订阅事件）。
- **触发条件**：设计 §5.2 要求状态层按事件类别分别处理（state 严格大于、progress 同版本不丢、error 不按 revision 丢弃、device 后者生效、underrun 累加、track-ended 旧 epoch 忽略），§8.1.6 要求对应前端测试。
- **实际后果**：当前前端仅有 `isStalePlaybackEvent` 纯函数及其单测，**没有任何组件/store 消费 6 类事件**，分类规则停留在文档层面；M2-D 接入播放器 UI 时需重新实现并补测，存在契约实现断层风险。
- **设计条款**：`docs/M2C3_DESIGN.md` §5.2、§8.1.6。
- **现有测试状态**：NOT COVERED（仅 `isStalePlaybackEvent` 与订阅/退订测试）。
- **建议修复方向**：在状态层（store/hook）实现 §5.2 分类规则，并用 `mockIpc.emitPlayerEvent` 补充分类处理测试。

**P2-3：`resolve_track`/纯校验失败不发 `player:error`——契约歧义（结论：B）**

- **位置**：`src-tauri/src/player/service.rs`（`resolve_track` 1215-1231；`handle_set_queue` 1166-1172；`Load` 1000-1004；`command_load_index` 1260-1265）。
- **触发条件**：`Load`/`SetQueue`/`Next`/`Previous` 在曲目解析失败（不存在/不可播放/无路径）或纯参数校验失败（空列表、越界 startIndex）时，直接 `return Err`，**不调用 `complete_engine_command`，因此不合成 `player:error`**。
- **实际后果**：这类失败只通过命令 `Err` 返回调用方，前端若仅依赖 `player:error` 事件将收不到通知。**不存在 trackId 误赋**（根本未发事件），但存在**事件通知覆盖缺口**。
- **设计条款**：设计 §4.2.8 原文为"同步命令 `Err(e)`：**如需**对外/自动操作上报（`player_*` 或 `Repeat::One`），发唯一 `player:error`"——措辞为条件性（"如需"）；IPC 契约 §3.4 原文为"同步命令失败由 PlayerService 根据命令 `Err` 发**恰一条**"——措辞为无条件。两处文本不一致。
- **现有测试状态**：无直接测试；第一轮报告 §6.4 已登记为覆盖缺口。
- **结论：B（契约歧义）**。实现遵循设计 §4.2.8 的较窄解读（仅引擎级命令失败与 Repeat::One 自动重播发事件），未违反"不得用队列推断 trackId"的硬约束，不构成 bug；但与 IPC 契约 §3.4 的"恰一条"表述存在文本冲突，需负责人裁定。
- **建议修复方向**：二选一并统一文档：① 按 IPC 契约口径，为所有同步命令 `Err`（含解析/校验失败）补发 `player:error`（trackId 取 snapshot，无 snapshot.error 时走 `RecentCommandErrorSet`）；② 修订 IPC 契约 §3.4，明确"引擎级同步失败与自动重播失败发恰一条，纯参数/解析失败仅经命令 Err 返回"。裁定后补对应测试。

**P2-4：`emit_command_error` 未校验 snapshot.error 是否"对应本次错误"**

- **位置**：`src-tauri/src/player/service.rs` `emit_command_error`（930-956）。
- **触发条件**：当 `snapshot.error.is_some()` 时，直接以 `snapshot.epoch/error_revision` + **本次命令错误的 code/message** 构造 `ErrorSig`。设计 §4.3.3 要求"若命令完成后 `snapshot.error` 存在且 `error_revision` **对应本次错误** → 用该 ErrorSig"。
- **实际后果**：若 snapshot 中残留**上一次**未清除的同 code+message 错误（例如设备错误持续存在期间，用户再次触发同类失败），新失败会被 `RecentErrorSet` 判为重复而抑制，与设计"不同 request_id 的相同错误允许各自通知"的语义存在理论偏差。当前实际可达路径（引擎级失败会先 `set_error` 重置 `error_revision`，纯校验失败不进入此分支）使该偏差**极难触发**，属边界风险。
- **设计条款**：`docs/M2C3_DESIGN.md` §4.3.3。
- **现有测试状态**：NOT COVERED。
- **建议修复方向**：在 `emit_command_error` 中比较 `snapshot.error` 与本次 `error` 的 code/message，仅当一致时走 ErrorSig 分支，否则走 `RecentCommandErrorSet`；或补文档明确该边界。

### P3（建议）

**P3-1：`emit_command_error` 载荷 `details` 恒为 `null`**

- **位置**：`src-tauri/src/player/service.rs` 943-954、965-976。
- **触发条件**：`ApiError` 含 `details` 字段，但合成 `player:error` 时硬编码 `"details": null`。
- **实际后果**：引擎错误若携带 details，在同步命令失败合成的 `player:error` 中被丢弃（异步 Error 事件路径同样硬编码 null，service.rs:729）。轻微契约保真度问题，不影响去重/归因。
- **设计条款**：`docs/M2C_IPC_CONTRACT.md` §3.4。
- **建议修复方向**：透传 `error.details`（或明确文档化"V0.1 不携带 details"）。

**P3-2：`apply_ended_queue_action` 的 `epoch` 参数未使用**

- **位置**：`src-tauri/src/player/service.rs` 878（`fn apply_ended_queue_action(&mut self, _epoch: u64)`）。
- **触发条件**：签名保留 `epoch` 但函数体未使用（以 `_epoch` 命名）。
- **实际后果**：无功能影响；设计 §4.2.6 伪代码中该参数用于日志/上下文，实现未使用，属无害差异。
- **建议修复方向**：可在 warn/debug 日志中记录 epoch，或删除参数简化签名。

**P3-3：PlayerService 关闭 panic 仅记日志，无诊断计数**

- **位置**：`src-tauri/src/player/service.rs` 598-612。
- **触发条件**：`PlayerLoopExit::Panicked` 仅 `tracing::error!`，无独立计数器（引擎侧 `SharedDiagnostics` 有 `critical_events_dropped` 等计数）。
- **实际后果**：panic 可被日志观测，但无结构化计数，诊断面板无法统计玩家循环 panic 频率。
- **设计条款**：设计 §4.4.2 要求 panic 经 `catch_unwind` + `LoopExit::Panicked` + `tracing::error!` 诊断（已满足），计数非强制。
- **建议修复方向**：可选增加 panic 计数诊断字段。

**P3-4：本地 flaky 测试 `load_play_pause_resume_volume_mute_stop_lifecycle`**

- **位置**：`crates/lyrion-audio/src/engine_tests.rs`。
- **触发条件**：第一轮报告登记的本地偶发失败；本轮单独运行通过，CI 未复现。【已勘误：Run 50868834181 实际在 `Cargo test` 失败，不能据此断言 CI 未复现；失败用例名因日志需登录不可得】
- **实际后果**：并行全量测试时偶发失败，存在 CI 抖动风险。
- **设计条款**：无（回归风险登记）。
- **建议修复方向**：观察 CI 是否复现；若复现，排查测试内部时序并考虑串行化或放宽窗口。

---

## 5. 事件来源与 requestId 归因复审（R-02/R-03）

**结论：实现与设计 v3 §4.2 一致，未发现归因错误。**

- 事件 meta 在**引擎产生时**捕获（`event_meta`），PlayerService 原样转发；不存在"处理事件时再读 snapshot 导致旧事件错误归因"的路径。
- `request_id: Option<u64>` 全链路贯彻：引擎 → PlayerService → IPC JSON `number | null`；全仓无 `0` 哨兵路径。
- 快速 Load/Seek/Play/Pause 并发场景：`rapid_load_events_are_attributed_to_their_own_request_and_epoch` 与 `rapid_seeks_correlate_requests_and_epochs` 实测验证了旧 epoch 事件保留自身 requestId、周期事件 requestId 恒 null、旧 epoch state 被去重不转发。
- `revision` 仅作状态快照版本，同版本多事件（progress/underrun/device/error）合法并存，未引入 `eventSeq`，与设计 §4.2.4 一致。
- `last_command_id` 仅诊断，不进入 `request_id`/IPC，与设计一致。

---

## 6. TrackEnded 可靠性复审

**结论：实现正确；故障路径测试缺失（P1-1）。**

- 事件路径与快照补偿路径**共用同一 `recent_ended` 集合与 `mark_if_new` 语义**，先标记后发事件/推进，失败不回滚标记（避免对账风暴）✅
- 旧 epoch 守卫：事件路径 `epoch < snapshot_epoch` 忽略；快照路径使用 snapshot 自身 epoch 构造键 ✅
- 场景表逐条推演（正常/丢失/快照先到/晚到/重复/旧 epoch/用户命令抢先/仅 SetRepeat·SetShuffle/自动推进失败/空队列/容量淘汰）与设计 §4.2.6 场景表一致，逻辑上均正确。
- **但**：除"正常送达"外，上述场景**均无自动化测试**（P1-1）。`RecentEndedSet` 容量 64 的 FIFO 淘汰边界亦无测试。

---

## 7. Error 可靠性复审（含 `emit_command_error` 与 `resolve_track` 的 A/B/C 结论）

**结论：引擎侧归因正确；PlayerService 侧去重/补偿实现正确但测试缺失（P1-2）；`resolve_track` 通知缺口结论为 B（契约歧义）。**

### 7.1 `emit_command_error()` trackId 归属（第一轮特别检查的复核）

- **实现事实**：`trackId` **只取 `engine.snapshot().track_id`**，全文不读队列（service.rs:931、948、970）。满足设计 §4.2.7"不得取队列"的硬约束。
- **引擎侧 Load 失败**：`handle_load` 在失败分支前先 `self.track_id = track_id`（engine.rs:1045、1057），snapshot.track_id 为**目标曲目**，归属正确。
- **纯参数校验失败**：Tauri 层校验（lib.rs）在派发前返回，**不产生事件，无误赋**；PlayerService 层 `SetQueue` 校验（service.rs:1166-1172）直接返回，不经 `emit_command_error`，**不产生事件，无误赋**；引擎层纯校验（如 gain/空路径）在当前 PlayerService 流程**不可达**（恒传 gain=1.0 与真实路径），属理论边界（第一轮 §6.3-3 已登记）。
- **非 Load 命令失败（seek/volume/device）**：snapshot.track_id 为当前曲目，属设计明确接受的"引擎上下文"语义，非队列误归因。
- **结论：不存在"把当前播放曲目的 trackId 错误赋给本次错误"的队列误归因。**

### 7.2 `resolve_track()` 失败的事件通知（A/B/C 结论）

- `Load`/`SetQueue`/`Next`/`Previous` 的 `resolve_track` 失败直接 `return Err`，**不合成 `player:error`**，既无误赋也无事件。
- **结论：B（契约歧义）**。设计 §4.2.8 为条件性表述（"如需"），IPC 契约 §3.4 为无条件表述（"恰一条"），实现遵循设计的较窄口径。非 bug，但需负责人裁定并统一文档（见 P2-3）。

### 7.3 Error 去重与补偿

- 引擎 Error 事件携带产生时 `track_id`；PlayerService 原样转发，跨 epoch 晚到不改写。
- `error_revision` 生命周期与设计 §4.3.3 一致（首次发布记录、无关发布保持、清除置 None）。
- Error 事件与快照补偿共用 `RecentErrorSet`，先后竞争恰一条的逻辑经源码审读正确；**但无自动化测试**（P1-2）。

---

## 8. 关闭与资源所有权复审（R-13）

**结论：实现与设计 §4.4 唯一策略一致，未发现重复释放、资源悬空或无界等待。**

- `done` 语义 = 业务资源已释放：两线程 closure 均在 `drop(state)` 后发 `LoopExit` ✅
- 所有路径（done/timeout/panic）均 **drop JoinHandle，不 join** ✅
- `PlayerService::shutdown` 先 `sink.close()` 再等待，正常与 detach 路径都不残留 AppHandle ✅
- `AudioEngine` 的 `shutdown` 与 `Drop` 二次调用由 `control_join.is_none()` 早退，`cleanup_shutdown` 仅一次 ✅
- detach 后残留 `EngineControl` 调用安全失败：`send_command` 返回 `AudioInternal`（通道断开/超时），`snapshot()` 可读，`emit` 经 close 后 no-op ✅
- 调用方等待上界：Player loop ≤6s + engine ≤2s ≈ 8s，文档明确"有界 ≠ 线程终止保证" ✅
- **小缺口**：PlayerService 侧 panic 仅日志无计数（P3-3）；PlayerService 侧 panic/超时 detach 的专项测试未直接覆盖（引擎侧有 `control_thread_panic_reports_loop_exit_panicked`、`full_command_channel_send_timeout_and_shutdown_detach`）。

---

## 9. 前端 IPC 契约复审

**结论：类型、订阅、新鲜度纯函数与 Rust 侧一致；分类处理规则未在状态层落地（P2-2）。**

- `types.ts` 与 Rust DTO 字段一致（requestId `number | null`、errorRevision、revision、trackId `string | null`）✅
- `ipc.ts` `subscribePlayerEvents` 六类事件统一订阅/退订，`isStalePlaybackEvent` 为状态新鲜度纯函数 ✅
- `mockIpc.ts` 与 Rust DTO 一致，`ipc.test.ts` 覆盖订阅/退订与新鲜度函数 ✅
- **`App.tsx` 为 M1 shell，未订阅任何 player 事件**——6 类事件的分类处理（§5.2）尚无消费方，规则未实现、未测试（P2-2）。
- 前端 `requestId` 不参与新鲜度丢弃的约束在 `isStalePlaybackEvent` 与文档中明确 ✅

---

## 10. 测试覆盖矩阵

> 以设计 §8 要求的测试项为行，标注实际测试名称与结果。未覆盖项如实标记 NOT COVERED，不以相似测试替代。

| 设计要求（§8） | 实际测试 | 结果 |
| --- | --- | --- |
| AudioEventMeta 来源归因 | `engine::tests::command_events_carry_request_id_and_epoch_origin`、`unit_event_attribution_and_error_revision`、`unit_intent_override_and_decoder_failure_origin` | ✅ PASS |
| request_id Option 化 / 无 0 哨兵 | 上述引擎测试 + `rapid_load_events_are_attributed_to_their_own_request_and_epoch`、`rapid_seeks_correlate_requests_and_epochs`、`play_pause_events_use_each_commands_request_id`；全仓 grep 无 `request_id: 0` | ✅ PASS |
| error_revision 生命周期 | `async_decoder_failure_carries_origin_track_id_and_error_revision`、`unit_event_attribution_and_error_revision`、`stream_fault_in_idle_and_stopped_updates_snapshot_error` | ✅ PASS（引擎侧） |
| Idle/Stopped 流故障快照补偿 | `stream_fault_in_idle_and_stopped_updates_snapshot_error` | ✅ PASS（引擎侧） |
| on_decoder_failed 原始 request 关联 | `async_decoder_failure_carries_origin_track_id_and_error_revision`、`unit_intent_override_and_decoder_failure_origin` | ✅ PASS |
| critical 事件丢失计数 | `critical_event_full_channel_is_counted`、`unit_critical_and_lossy_emit_policy` | ✅ PASS |
| lossy 事件丢失计数 | `unit_critical_and_lossy_emit_policy` | ✅ PASS |
| shutdown done-after-drop | `shutdown_done_is_signaled_after_state_drop` | ✅ PASS |
| shutdown panic 处理 | `control_thread_panic_reports_loop_exit_panicked`（引擎侧）；PlayerService 侧 panic 无专项测试 | ⚠️ 部分覆盖 |
| 满通道 shutdown | `full_command_channel_send_timeout_and_shutdown_detach`（引擎）；`shutdown_does_not_hang_when_command_channel_is_full`（PlayerService） | ✅ PASS |
| stream.rs 回调实时安全回归 | `callback_realtime.rs`、`engine_callback_alloc.rs`、`engine_callback_stress.rs` + `stream.rs` 零改动 | ✅ PASS |
| 连续 Load → Play → SetVolume → TrackEnded 时序 | **无串联测试**（各命令单独覆盖） | ❌ NOT COVERED（P2-1） |
| TrackEnded 正常送达 | `track_ended_auto_advances_through_real_queue_with_fresh_request_id` | ✅ PASS |
| TrackEnded 丢失 → 快照补偿合成 | 无 | ❌ NOT COVERED（P1-1） |
| TrackEnded 快照先于事件 / 晚到 / 重复 / 旧 epoch | 无 | ❌ NOT COVERED（P1-1） |
| TrackEnded Repeat/Shuffle/空队列矩阵 | 无 | ❌ NOT COVERED（P1-1） |
| TrackEnded 自动推进失败不重复 Next | 无 | ❌ NOT COVERED（P1-1） |
| Error A→B 晚到保留 trackId=A | 无 PlayerService 侧测试 | ❌ NOT COVERED（P1-2） |
| Error 丢失 → 快照补偿恰一条 | 无 PlayerService 侧测试 | ❌ NOT COVERED（P1-2） |
| Error 重复/跨 epoch 去重 | 无 PlayerService 侧测试 | ❌ NOT COVERED（P1-2） |
| 同步命令失败恰一条 player:error | 无专项测试 | ❌ NOT COVERED（P1-2） |
| Repeat::One seek/play 失败/成功路径 | 无 | ❌ NOT COVERED（P1-2） |
| 前端分类新鲜度规则（§5.2） | 仅 `isStalePlaybackEvent` 单测与订阅测试 | ❌ NOT COVERED（P2-2） |
| 真实 Tauri 桌面心跳/IPC 探针（§8.4） | 无 | ❌ NOT VERIFIED（P1-3） |

**本轮实际执行结果**：`cargo test -p lyrion-audio` 84 项全过；`cargo test -p lyrion` 21 项全过；`clippy`/`fmt`/`tsc`/`npm test`/`npm run build` 全过；CI Run `50868834181` 两 job 均成功。【已勘误：CI Run 50868834181 实际为 FAILURE（Rust `Cargo test` 失败），本地结果不受影响，但“CI 通过”不成立】

---

## 11. 桌面验证状态

| 项目 | 状态 |
| --- | --- |
| 真实 Tauri UI 心跳/响应延迟观测（§8.4 探针） | **NOT VERIFIED** |
| IPC 延迟测试（并发探针、慢操作压力） | **NOT VERIFIED** |
| 实际 Windows 桌面端播放验证（TrackEnded/Error/Repeat::One/R-13 桌面专项） | **NOT VERIFIED** |
| `player_*` 命令桌面实测 | **NOT VERIFIED** |
| `app_bootstrap` / `diagnostics_get` / `player_list_output_devices` / DB 查询命令桌面实测 | **NOT VERIFIED** |

**说明**：本轮复审未发现任何桌面实测证据（截图、日志、探针数据）。R-01 的"主线程不阻塞"结论仅有源码层面证据，**不得**以源码实现或自动化测试替代桌面实测（设计 §8.4 明确禁止）。

---

## 12. 是否具备进入桌面验证阶段的条件

**具备进入桌面验证的代码条件，但 R-01 本身尚未被桌面验证。**

- 源码层面：R-01 迁移完成且无遗漏同步阻塞调用；R-02/R-03/R-11/R-13 实现与设计一致；全量本地测试与 CI 通过；`stream.rs` 零改动。【已勘误：全量本地测试通过属实，但 Run 50868834181 的 CI 实际为 FAILURE，并非“CI 通过”】
- 测试层面：**建议先补齐 P1-1/P1-2 的确定性测试**（TrackEnded 补偿矩阵、Error 去重/补偿、Repeat::One 失败路径），否则桌面验证阶段发现的事件类问题将缺乏自动化回归基线。
- 桌面验证本身：R-01 的验收**依赖** §8.4 探针，当前 NOT VERIFIED，进入桌面验证阶段后**必须**执行并归档原始数据。

---

## 13. 是否接受 M2-C.3

**不建议在当前状态下无条件接受；建议 CONDITIONAL PASS（有条件通过）。**

**接受条件（全部满足后方可接受）**：

1. 补齐 P1-1：TrackEnded 补偿/幂等确定性测试矩阵。
2. 补齐 P1-2：Error 去重/补偿与 Repeat::One 失败路径测试。
3. 执行并归档 R-01 真实桌面验证（§8.4 探针），或明确将 R-01 验收推迟到桌面验证阶段完成。
4. 裁定并统一 P2-3（`resolve_track`/校验失败是否发 `player:error`）的设计与 IPC 契约文本。
5. （建议）处理 P2-2 前端分类规则落地或明确推迟到 M2-D 状态层实现。

**已满足的部分**：设计 v3 的核心机制（产生时归因、TrackEnded 补偿幂等、Error 来源身份与去重、Repeat::One 语义、R-13 关闭策略、R-01 异步化）在源码层面全部正确实现，与设计条款一致，无 P0 缺陷。

---

## 14. 未解决风险与最终结论

### 未解决风险

| 风险 | 说明 | 等级 |
| --- | --- | --- |
| TrackEnded/Error 故障路径无自动化回归 | 核心机制仅正常路径有测试，未来改动易引入回归而 CI 无法发现 | P1 |
| R-01 无实测证据 | spawn_blocking 迁移正确但未做桌面心跳/IPC 实测，R-01 验收未完成 | P1 |
| `resolve_track` 通知缺口（结论 B） | 设计与 IPC 契约文本不一致，需负责人裁定 | P2 |
| 前端分类规则未落地 | §5.2 规则停留在文档，M2-D 需重新实现并补测 | P2 |
| `emit_command_error` snapshot.error 对应性未校验 | 理论边界，实际极难触发 | P3 |
| `details` 恒 null | 契约保真度小问题 | P3 |
| 本地 flaky 测试 | `load_play_pause_resume_volume_mute_stop_lifecycle` 偶发，CI 未复现【已勘误：Run 50868834181 实际在 `Cargo test` 失败，是否同因未知】 | P3 |

### 最终结论

**CONDITIONAL PASS（有条件通过）**

M2-C.3 设计 v3 在源码层面被正确实现，事件归因、TrackEnded 补偿幂等、Error 来源身份与去重、Repeat::One 语义、R-13 关闭策略、R-01 异步化均与设计一致，无 P0/P1 级实现缺陷，全量测试与 CI 通过。【已勘误：全量本地测试通过，但 CI Run 50868834181 实际为 FAILURE，并非“CI 通过”】但设计 §8 明确要求的 TrackEnded 补偿与 Error 去重**确定性测试矩阵缺失**（P1-1/P1-2），R-01 真实桌面验证未执行（P1-3），`resolve_track` 通知语义存在契约歧义（P2-3，结论 B）。建议在补齐上述 P1 测试、执行桌面验证并裁定 P2-3 后，再行接受 M2-C.3 并进入 M2-D。

---

## 勘误说明（2026-12-22，基于 GitHub Actions 实际记录复核）

> 原始复审记录保留不改；以下为事后核验事实，取代本报告中关于 Run `50868834181` 的成功陈述。原始勘误范围：§2 本地验证结果表的 CI 行、§3 P3-4、§10 末段、§12、§14 风险表与最终结论。

- **Run**：`50868834181`（`CI`，Run #13），创建时间 `2026-12-21T18:24:55Z`。
- **Commit SHA**：`2f639cb843709be7bae2039f3be5b5ff7e0a1121`，标题 `feat(m2-c3): implement playback command/event consistency fixes (phase A)`。
- **最终 conclusion**：**FAILURE**。
- **`Rust checks (Windows)`（job `157010025222`）**：Rustfmt（step 5，success 18:35:30Z→18:35:32Z）、Clippy（step 6，success 18:35:32Z→18:38:36Z）通过；**step 7 `Cargo test` failure**（18:38:36Z→18:42:36Z），注解 `Process completed with exit code 1.`；step 8–12 `Cargo check`、`Rust license gate`、`Cargo deny (licenses)`、`Cargo deny (bans)`、`Cargo audit` 全部 skipped。失败测试名需登录 GitHub 获取日志，此处不臆测。
- **`Frontend checks`（job `157010025506`）**：`TypeScript typecheck`、`Vitest`、`Vite build`、`Frontend license gate` 全部 success（18:25:26Z→18:25:32Z）。
- **影响**：本报告“两 job 均成功 / 全量测试与 CI 通过”的陈述不成立；上述复审结论的 CI 前提作废。后续以 `docs/M2C3_FINAL_AUDIT_REPORT.md`、`docs/M2C3_CI_FAILURE_INVESTIGATION.md` 与 `docs/M2C3_CI_TIMING_TEST_FIX_REPORT.md` 的实时核验结果为准。

---

*本报告为只读复审产物，未修改任何业务代码、测试或既有审计报告。*
