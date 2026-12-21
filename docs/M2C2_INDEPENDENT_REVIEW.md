# Lyrion M2-C.2 第一阶段 — M2-C.1 独立源码复审报告

> 阶段：M2-C.2 第一阶段（只读独立复审，不修改业务代码）
> 审查基线：本地 `d23c79d`（`main`）；代码提交 `0aa5866` / `7b145ec`；`d23c79d` 相对 `7b145ec` 仅更新 `docs/M2C1_REVIEW_REPORT.md`（8 行），业务代码未变
> GitHub Actions 基线：Run [50807743891](https://github.com/SorenLorn/Lyrion/actions/runs/50807743891)（head `7b145ec`）— `completed / success`
> 审查日期：2026-12-21
> 关联文档：`M2C1_REVIEW_REPORT.md`、`M2C1_CHANGELOG.md`、`M2C_IPC_CONTRACT.md`、`M2C_STATE_MACHINE.md`、`M2C2_DESKTOP_SMOKE_TEST_PLAN.md`

---

## 1. 审查范围与方法

### 1.1 已阅读的实际源码

- `src-tauri/src/player/queue.rs`
- `src-tauri/src/player/service.rs`
- `src-tauri/src/lib.rs`
- `src/lib/ipc.ts`、`src/lib/types.ts`、`src/lib/ipc.test.ts`、`src/test/mockIpc.ts`
- `src/app/App.tsx`、`src-tauri/tauri.conf.json`、`src-tauri/capabilities/default.json`
- `crates/lyrion-audio/src/engine.rs`（控制循环、`handle_play/pause/stop/seek`、`AudioEngineHandle::send`、`AudioEngine::shutdown`）
- `crates/lyrion-db/src/repo_scan.rs`（`load_settings`/`save_settings`）
- `src-tauri/gen/schemas/acl-manifests.json`、`capabilities.json`（权限确认）
- `C:\Users\18408\.cargo\registry\src\...\tauri-macros-2.8.1\src\lib.rs`（同步 command 线程模型文档注释）

### 1.2 本阶段实际执行的只读检查

| 检查 | 命令/方法 | 结果 |
| --- | --- | --- |
| 本地/远端提交一致性 | `git log --oneline -4`、GitHub API `/commits/main` | 本地与远端 HEAD 均为 `d23c79d`；CI run 关联 `7b145ec` |
| 工作区洁净度 | `git status --short`（复审前后） | 复审前干净；仅新增本阶段两份文档前无改动 |
| 格式检查 | `cargo fmt --all -- --check` | **EXIT=0** |
| lyrion 单元测试 | `cargo test -p lyrion --lib` | **19 passed; 0 failed** |
| CI 实际结果 | GitHub API `/actions/runs/50807743891` 与 `/jobs` | **completed / success**（Rust 14/14 steps，Frontend 11/11 steps） |
| 最新提交内容差异 | `git diff --name-only 7b145ec..HEAD` | 仅 `docs/M2C1_REVIEW_REPORT.md` |

> 说明：本阶段未重跑 `cargo clippy`、`cargo test --workspace`、`npm run build`、许可证/审计等完整门禁；这些以上述 CI Run 实际结果为准。本阶段**未执行任何真实 Tauri 桌面运行测试**。

---

## 2. 分项审查结论

### 2.1 队列

**已通过源码检查 + 已通过自动化测试：**

- `player_set_queue` 已注册于 `src-tauri/src/lib.rs` 的 `generate_handler![]`，命令签名 `(track_ids, context, start_index, autoplay)` 与前端 `ipc.playerSetQueue` 的 `{trackIds, context, startIndex, autoplay}` 对应（Tauri 2 默认 camelCase 参数映射）。
- `handle_set_queue()`（`service.rs:785-836`）先校验 `trackIds` 非空、`startIndex` 范围，再逐首 `resolve_track()`；解析/校验失败直接返回，不修改队列（自动化测试 `set_queue_validation_failure_leaves_queue_untouched` 覆盖）。
- `QueueModel::set_items()` 已正式使用，不再是 dead_code。
- `Next`/`Previous`（`service.rs:742-759`）通过 `queue.next_index()`/`previous_index()` 分派到 `command_load_index()`，基于真实队列加载。
- Repeat 行为：`Repeat::Off` 到边界返回 `None`→`NOT_FOUND` 且不加载；`Repeat::All` 循环；`Repeat::One` 的 `next_index/previous_index` 返回当前曲，`player_next/previous` 会重新加载当前曲（`command_load_index`），符合契约“不推进/重播当前”的描述。
- `TrackEnded` 自动续播（`service.rs:532-542`、`599-622`）：
  - `Repeat::All` 或队列有下一首：分配新 `requestId` 后调用 `command_load_index(index, rid)`；
  - `Repeat::Off` 队尾：不动作，由引擎暴露 `Ended`；
  - `Repeat::One`：调用 `engine.seek(0)` 再 `engine.play()` 重播当前曲。
- `player_load` 队列更新（`service.rs:651`、`862-875`）：曲目在队列内 → `set_current(index)`；不在队列内 → 替换为单曲队列（`context.type = "single"`、`currentIndex = 0`）。自动化测试 `player_load_outside_queue_replaces_with_single_item_queue` 覆盖。
- 正常情况下 `currentIndex` 指向项与 `PlaybackStateSnapshot.trackId` 一致；`Next`/`Previous`/`Load`/`SetQueue` 后保持一致。

**发现的问题（未修改，仅记录）：**

- **R-06（P2）**：`player_set_queue` 在解析/校验失败时保持原状态，但**引擎级加载失败时队列已被替换**——`service.rs:817-831` 先 `set_items` + `set_current`，再调用 `engine.load`；若 `engine.load` 返回 `AUDIO_SOURCE_NOT_FOUND`/`AUDIO_DEVICE_UNAVAILABLE`，命令返回错误但队列已经是新队列。与“队列设置失败时保持原状态”的最严格理解不符（但队列与引擎 `Error` 快照的 `trackId` 保持一致）。
- **R-07（P2）**：`Next`/`Previous` 解析阶段失败（`resolve_track` 返回错误，`service.rs:885-891`）时 `set_current(index)` 尚未执行，`currentIndex` 保持旧值；而 `M2C_OPEN_DECISIONS.md` O-M2C-09 写的是“队列保持推进（`currentIndex` 不回退），状态进入 Error”。仅在引擎 `load` 失败路径才推进 `currentIndex`，两种失败路径行为不一致；且 `TrackEnded` 自动续播在 `command_load_index` 返回解析错误时被 `let _ = ...` 静默忽略（`service.rs:616`），不会发出 `player:error`。
- **R-11（P2）**：`Repeat::One` 的 `TrackEnded` 重播依赖 `engine.seek(0)`（从 `Ended` 状态进入 `Seeking`，目标先为 `Paused`）+ `engine.play()`（在 `Seeking` 状态下改为延迟目标 `Playing`）。源码路径看起来成立（`engine.rs:977,904-908`），但 `service.rs:608-610` 用 `let _ =` 忽略 seek/play 错误，且自动化测试仅覆盖 `QueueModel` 的 `repeat_one_stays_on_current` 与假引擎场景，**没有真实引擎从 `Ended` 重播的自动化测试**；需在桌面端实测确认。

### 2.2 Shuffle

**已通过源码检查 + 已通过自动化测试：**

- `current_index` 仅表示 `items` 原始曲目索引；`set_shuffle()`（`queue.rs:58-67`）只重新生成内部 `order`，不改写 `current_index`。
- 开启/关闭 Shuffle 均保持当前曲目身份；关闭时 `order` 恢复 `0..n`。
- `next_index()`/`previous_index()`（`queue.rs:101-151`）在 `order` 中按当前位置移动，并遵守 `RepeatMode` 边界（`Repeat::Off` 边界返回 `None`，`All` 环绕，`One` 返回当前）。
- 回归测试 `shuffle_keeps_current_track_identity_and_navigates_in_shuffled_order` 验证当前曲目 ID、`currentIndex`、Next/Previous 导航、切换当前曲、关闭恢复原顺序。

**发现的问题（未修改，仅记录）：**

- **R-08（P2）**：`build_order()`（`queue.rs:153-166`）的 Fisher-Yates 洗牌随机性退化：`RandomState` 在循环外只创建一次，每次 `state.build_hasher().finish()` 对空 hasher 使用同一组固定 keys，`hash` 值每轮完全相同，`j = hash % (i + 1)` 并不是独立随机数。排列仍然是合法排列（不影响当前曲身份与导航正确性），但分布明显偏置（例如长度 4 仅能产生至多 12 种排列），并非均匀随机洗牌。需要负责人决定是否接受或后续修复。

### 2.3 RequestId / Epoch / Revision

**已通过源码检查 + 已通过自动化测试（基本路径）：**

- 已移除 `on_engine_event()` 使用全局最新 `self.request_id` 标记所有事件的旧逻辑。
- `epoch_owners: HashMap<u64, u64>`（`service.rs:451`）记录 `epoch → requestId`。
- 归因流程：
  - 循环/命令处理前调用 `drain_engine_events(None)`（`service.rs:459,464,643`等），按事件自身 `epoch` 查表；
  - 同步命令由 `complete_engine_command()`（`service.rs:586-595`）记录当前快照 `epoch` 的归属，并以 `Some(request_id)` 排空命令产生的引擎事件；
  - `StateChanged`/`PositionTick`/`TrackEnded` 带 `epoch` 时按对应 epoch 查表（`service.rs:512,521,533`）；
  - `Error`/`DeviceChanged`/`Underrun` 取当前 `engine.snapshot().epoch` 查表（`service.rs:543-580`），查不到时 `0`；
  - `TrackEnded` 自动续播分配新 `requestId`（`service.rs:606/614`）；
  - `set_repeat`/`set_shuffle` 不递增 `requestId`（`service.rs:760-767`）。
- 自动化测试覆盖：连续 Load、连续 Seek、Play/Pause、旧 epoch 事件保留旧 `requestId`（`service.rs` tests）。

**发现的问题（未修改，仅记录）：**

- **R-02（P1）— 同步命令与异步事件仍存在竞态窗口**：`complete_engine_command()` 调用 `drain_engine_events(Some(request_id))`，`on_engine_event()` 在 `attributed = Some(rid)` 时**无条件**使用该 `rid`（`service.rs:512,521,533` 等），不校验事件自身 `epoch` 是否等于该命令产生的 epoch。时序上：PlayerService 在发送命令前排空通道，但引擎控制线程在收到命令前可能先执行一轮循环顶部的解码事件/`periodic_tick`/`poll_underrun`（`engine.rs:523-547`），在这段窗口内产生的旧 epoch 异步事件会落入通道，命令返回后被 `complete_engine_command` 以新 `requestId` 排空并错误标记为新请求。即使 `epoch` 字段仍保留旧值让前端可过滤，事件载荷的 `requestId` 违反“旧请求事件不得被错误标记为最新请求”的要求。
- **R-03（P1/P2）— 无 epoch 事件归因不精确**：`AudioEvent::Error` / `DeviceChanged` / `Underrun` 不携带 `epoch`/`trackId`/`requestId`（`lyrion-audio/src/engine.rs` 的 `AudioEvent` 定义）。PlayerService 用**处理时**的 `engine.snapshot().epoch` 查表，并把它写入事件载荷的 `epoch`。若事件在通道中滞后于一次 Load/Seek（旧 epoch 事件在新命令后才被处理），会被归到新 epoch 的 owner，`epoch` 也显示为新 epoch。需负责人决定是否接受（或提出 `lyrion-audio` 最小 API 变更：为 `AudioEvent::Error/DeviceChanged/Underrun` 增加 `epoch` 字段）。
- **R-04（P2）— `epoch_owners` 无限增长与失败命令覆盖**：`epoch_owners.insert(snapshot.epoch, request_id)` 在每次引擎命令后执行，映射从不清理/裁剪，长时间运行（大量 Load/Seek/自动续播）会持续增长（每项约 16 字节 + HashMap 开销）。此外 `complete_engine_command` 在命令失败时也无条件 `insert` 当前 epoch（`service.rs:592`），例如非法 `set_volume` 或持久化失败回滚会把当前 epoch 的 owner 改写为失败命令的 `requestId`。
- **R-05（P2）— 旧 epoch 进度载荷的 trackId/duration 可能错配**：`PositionTick` 处理（`service.rs:516-530`）使用**当前** `self.queue.current_track_id()` / `current_duration_ms()` 填充载荷，而不是按事件 `epoch` 对应曲目。若快速切歌后旧 epoch 的 tick 才被处理，载荷会同时包含旧 `epoch` 与新曲 `trackId/durationMs`。前端按 `epoch` 过滤时通常丢弃，但载荷本身不自洽。
- **R-06b（P2）**：`GetState` 返回的 `playback.requestId` 被设为 `self.request_id`（最近一次发出的意图编号，`service.rs:628`），而非“产生该状态的请求”；在失败/边界命令后可能与最后一条状态事件的 `requestId` 不一致。

### 2.4 前端事件订阅

**已通过源码检查 + 已通过自动化测试：**

- `src/lib/ipc.ts:33-39` 定义 `PLAYER_EVENT_NAMES` 6 类规范事件；`realBridge().subscribePlayerEvents`（`ipc.ts:132-165`）逐一 `listen` 对应事件；`IpcBridge` 声明 `subscribePlayerEvents(handlers): Promise<PlayerUnsubscribe>`；`ipc` 对象转发；`mockIpc.ts` 实现一致的 `subscribePlayerEvents` 并提供 `emitPlayerEvent`。
- 6 类事件名与后端 `service.rs` 发出的 `player:state`/`player:progress`/`player:track-ended`/`player:error`/`player:device`/`player:underrun` 完全一致。
- 多次订阅相互独立；重复调用返回的 unsubscribe 是幂等的（`cancelled` 判断，`ipc.ts:158-163`）；取消后 `unlistens` 清空。
- `isStalePlaybackEvent()`（`ipc.ts:217-231`）按旧 epoch / 同 epoch 旧 revision 判断；前端测试覆盖 6 类事件、取消订阅、`player_set_queue` 路由与过滤函数（`npm test` 7 passed，CI 亦通过）。
- 权限：`capabilities/default.json` 使用 `core:default`，`acl-manifests.json` 显示其包含 `core:event:default`（含监听权限）。

**发现的问题（未修改，仅记录）：**

- **R-09（P2）— 注册过程中无法取消、部分失败可能泄漏监听器**：`subscribePlayerEvents` 只有在 `await Promise.all(...)` 全部完成后才返回 `unsubscribe`（`ipc.ts:148-164`），因此在注册进行中调用方拿不到取消函数；若其中某个 `listen` 失败，`Promise.all` 直接 reject，已成功注册并放入 `unlistens` 的其他监听器不会被 `unlisten()`，造成监听器泄漏（缺少 `try/catch` 或 `finally` 清理）。真实桥上“注册期间取消”的 `cancelled` 分支实际上在现有 API 下不可达。
- 接口一致性：`mockIpc` 与真实桥接均实现 `IpcBridge` 方法签名一致；mock 的订阅是同步内存集合、真实订阅异步；mock 额外提供 `emitPlayerEvent`（测试专用，不属于接口）。未发现接口不一致导致类型错误。

### 2.5 音量与静音持久化

**已通过源码检查 + 已通过自动化测试：**

- `SetVolume`（`service.rs:694-713`）/`SetMuted`（`service.rs:714-731`）在引擎设置成功后调用 `persist_audio_settings()`（读取 `load_settings` → 修改 `audio.volume`/`audio.muted` → `save_settings`，`service.rs:909-918`）。
- 持久化失败时分别调用 `engine.set_volume(previous)` / `engine.set_muted(previous)` 回滚并返回错误（`service.rs:703-708, 723-726`）。
- 自动化测试 `volume_and_mute_persist_to_settings_and_invalid_volume_is_rejected`（内存库持久化 + 非法音量拒绝不改状态）与 `volume_persistence_failure_reverts_engine_state`（只读 DB 持久化失败 → `DB_ERROR` 且引擎回滚）通过。
- 并发：`SetVolume`/`SetMuted` 在 PlayerService 单事件循环内串行执行，当前不存在 PlayerService 内部并发覆盖；`settings_get` 只读。

**发现的问题（未修改，仅记录）：**

- **R-12（P2）**：`persist_audio_settings()` 对整份 `SettingValues` JSON 做“读-改-写”，当前只有 PlayerService 写入所以安全；未来若新增设置页 Command 并发写 `save_settings`，会出现最后写入覆盖其他字段的风险（无事务/版本号/字段级更新）。此外回滚使用 `snapshot.volume as f32` 再写回，存在 f64→f32 精度截断的极小误差；回滚瞬间引擎会发出中间态 `StateChanged` 事件（同一 `requestId`），前端可能短暂看到瞬时值再恢复（最终一致）。
- 持久化失败场景的 `complete_engine_command` 仍会把当前 epoch owner 设为失败请求（见 R-04），并排空回滚产生的状态事件（均带该 `requestId`）。

### 2.6 退出流程

**已通过源码检查 + 已通过自动化测试：**

- `PlayerServiceHandle::dispatch()`（`service.rs:100-111`）使用 `send_timeout(COMMAND_SEND_TIMEOUT = 500 ms)`，满通道返回 `AUDIO_INTERNAL`。
- `PlayerService::shutdown()`（`service.rs:411-436`）：
  1. `shutdown_flag.store(true, Release)`；
  2. `try_send(Shutdown)` 非阻塞引导；
  3. `loop_done.recv_timeout(6 s)`，收到/断开视为完成，随后 `join()`；
  4. 超时才 `warn!` 并 `self.join.take()`（drop JoinHandle，detach）；
  5. 最后调用 `engine.shutdown()`。
- 事件循环 `run()`（`service.rs:457-471`）每轮检查 `shutdown_flag`，即使命令通道满也能在 tick（200 ms）或当前引擎命令返回后退出；测试 `shutdown_does_not_hang_when_command_channel_is_full` 用 `PlayGate` 占住在途命令并填满 64 容量通道，验证普通 dispatch 快速报错且 shutdown 在释放后快速返回。
- `AppState` 实现 `Drop`（`lib.rs:420-426`），取出 `Option<PlayerService>` 并调用 `shutdown()`。
- `shutdown_flag` 使用 Acquire/Release 原子操作，未发现数据竞态；`join` 在完成信号之后才调用，所有权清晰（`join.take()` 后不会二次 join）。

**发现的问题 / 尚未验证（未修改，仅记录）：**

- **R-13（P2）— 超时 detach 与引擎关闭残留风险**：
  - 若事件循环超过 6 s 未完成（例如阻塞在数据库锁或某个异常慢的引擎调用），`shutdown()` 会 detach 事件循环线程；该线程之后仍可能持有 `Arc<Db>`、`Arc<dyn EngineControl>` 等资源，直到当前调用返回并看到 `shutdown_flag` 才退出（无法强杀 Rust 线程）。这是有界退出的已知代价，非静默忽略（有 `warn!` 日志）。
  - `AudioEngine::shutdown()`（`engine.rs:423-442`）内部的 `self.handle.send(AudioCommand::Shutdown)` 先调用 `cmd_tx.send(...)`（`engine.rs:197-202`）——这是**无超时阻塞 `send`**；若引擎命令通道（容量 64）已满且控制线程未消费，`AudioEngine::shutdown()` 自身仍可能在 1.5 s 等待之前无限阻塞。该问题位于 `lyrion-audio`（M2-B 既有代码），M2-C.1 未改动。
  - `AppState::drop` 是否在真实 Tauri 桌面正常关闭时被调用，以及强制结束进程（不会执行 Drop）时的行为，属于真实桌面验证项，目前**尚未验证**。
- `PlayerService` 本身没有实现 `Drop` 兜底调用 `shutdown()`；依赖 `AppState::drop` 显式调用或 `cmd_tx` 全部释放后事件循环因 `Disconnected` 退出 + `AudioEngine` 自身的 `Drop`。若未来出现非 `AppState` 持有路径需注意。

### 2.7 Tauri Command 调用模型（重点）

**源码事实：**

- `src-tauri/src/lib.rs` 中所有 `player_*` 命令以及 `app_bootstrap`、`diagnostics_get` 均为**同步 `#[tauri::command]` 函数**（无 `async`，无 `#[tauri::command(async)]`）。
- 它们在命令体内调用 `PlayerServiceHandle` 方法，后者执行 `dispatch()`（`send_timeout` 最多 500 ms）+ `await_reply()`（`recv_timeout(COMMAND_TIMEOUT = 5 s)`）——均为**同步阻塞等待**。
- `app_bootstrap`（`lib.rs:135-152`）调用一次 `p.handle().get_state()`；`diagnostics_get`（`lib.rs:232-246`）调用 `get_state()` 最多两次（状态与设备名）。
- `player_list_output_devices()` 同步执行 CPAL 设备枚举。
- 本地拉取的 `tauri-macros-2.8.1/src/lib.rs` 文档注释明确说明：`async` 命令在异步运行时执行；**未标记 async 的同步函数默认在主线程运行**，需要 `#[tauri::command(async)]` 才不在主线程阻塞（L46-56）。

**发现的问题（未修改，仅记录）：**

- **R-01（P1）— 同步阻塞命令会占用 Tauri 主线程，可能导致 IPC 卡顿/窗口冻结/事件循环迟滞**：
  - 单个 `player_*` 命令在主线程上最多阻塞约 0.5 s（发送满）+ 5 s（ack 超时）；`app_bootstrap`/`diagnostics_get` 在 PlayerService 繁忙时最多阻塞 5 s（诊断最多两次即 10 s）。
  - 播放正常时命令通常毫秒级返回，但在引擎 `Load`/Seek 设备操作或命令通道积压时，主线程卡顿会直接影响 UI 响应与事件处理。
  - 建议（记录，不实施）：将这些 Command 改为 `#[tauri::command(async)]` 或在 `tokio::task::spawn_blocking` 中执行阻塞等待，避免占用主线程/阻塞异步运行时 worker；或把 PlayerService 交互改为真正的 async channel。需负责人纳入 M2-D 前的修复计划。

---

## 3. 契约 / 文档与实现差异（仅记录）

以下为对照 `docs/M2C_IPC_CONTRACT.md` 与实际代码发现的不一致，均未修改：

| 编号 | 契约描述 | 实际实现 | 影响 |
| --- | --- | --- | --- |
| D-01 | `player_play` 在 `Idle/Stopped/Ended/Error` 返回 `VALIDATION` | `service.rs:666-671` 未校验状态，直接调用引擎 `handle_play`；`engine.rs:910-913` 对这些状态 `Ok(())` 忽略并返回成功，快照状态不变 | 前端会收到成功 ack 而非错误；与契约不符 |
| D-02 | `player_seek` 越界（> duration）返回 `VALIDATION` | `lib.rs:306-312` 只校验负数；`engine.rs:991-994` 将目标 `min(duration)` 静默截断 | 不会返回越界错误；为钳制行为 |
| D-03 | `player_load` 曲目不可播放返回 `NOT_FOUND` | `resolve_track()`（`service.rs:848-852`）返回 `CONFLICT` | 错误码不符（`player_set_queue` 契约写 `NOT_FOUND/CONFLICT`，与此一致） |
| D-04 | O-M2C-09：`Next/Previous` 失败时队列保持推进（`currentIndex` 不回退） | 解析失败时 `currentIndex` 不推进（`service.rs:885-892`）；仅引擎 `load` 失败前已 `set_current` | 文档需按实际两种失败阶段细分或代码统一 |

---

## 4. 状态分类汇总

### 4.1 已通过源码检查

- 队列入口 `player_set_queue` 注册、参数映射、解析校验顺序、队列失败回滚（解析/校验阶段）。
- `currentIndex` 原始索引语义、Shuffle 开启/关闭身份保持与导航、Repeat 边界（基于代码审查与队列单测）。
- `epoch_owners` 基本归因流程、同步/异步基本路径、`requestId` 仅对播放影响命令递增、`set_repeat/set_shuffle` 不递增。
- 前端 6 类事件名/订阅/取消订阅/幂等取消、`isStalePlaybackEvent` 逻辑、mock 与真实接口一致性。
- 音量/静音持久化调用链与失败回滚路径、事件循环内串行化。
- `dispatch` 500 ms 有界发送、`shutdown_flag` + `try_send` + 6 s 有界等待 + 完成后 join 的所有权结构。
- Tauri 同步 command 默认在主线程执行（`tauri-macros` 文档注释证据）。

### 4.2 已通过自动化测试（本阶段实际重跑 + CI）

- 本阶段本地：`cargo fmt --all -- --check`（EXIT=0）；`cargo test -p lyrion --lib` 19 passed / 0 failed。
- CI Run [50807743891](https://github.com/SorenLorn/Lyrion/actions/runs/50807743891)（head `7b145ec`，`completed / success`）：
  - Rust checks（14/14 steps）：Rustfmt、Clippy `-D warnings`、`cargo test --workspace`、`cargo check --workspace`、Rust license gate、cargo-deny licenses、cargo-deny bans、cargo audit；
  - Frontend checks（11/11 steps）：`npm ci`、TypeScript typecheck、Vitest、Vite build、Frontend license gate。
- 既有自动化测试覆盖：队列建立/Next/Previous/重复模式、Shuffle 身份与导航、连续 Load/Seek、旧 epoch 归因（常规时序）、Play/Pause 归因、音量/静音持久化与只读库回滚、正常关闭、通道满载关闭、TrackEnded 自动续播（假引擎）、前端 6 类事件订阅与过滤。
- **未覆盖的自动化测试**：R-02 竞态窗口时序、R-03 无 epoch 事件滞后、R-04 映射增长、R-05 旧 progress 载荷错配、R-06 引擎级 `set_queue` 失败队列状态、R-07 Next 解析失败行为、R-09 注册中取消/部分失败、D-01~D-04 契约差异、真实引擎 Repeat::One 从 Ended 重播、真实 Tauri 桌面端到端。

### 4.3 已通过真实桌面测试

**无。** 本阶段未启动真实 Tauri 桌面应用，未连接真实音频设备，未做任何真实桌面端到端测试；桌面验证方案见 `M2C2_DESKTOP_SMOKE_TEST_PLAN.md`。

### 4.4 尚未验证

- 真实 Tauri 桌面启动、WebView2 渲染、真实 `invoke`/`listen` 事件链路与权限。
- 真实 WASAPI 输出、解码播放、Seek、Next/Previous、Repeat::One 从 `Ended` 重播、TrackEnded 自动续播、设备切换/设备事件、underrun 事件稳定性。
- 音量/静音持久化后重启恢复、正常退出/异常退出时 `AppState::drop → PlayerService::shutdown` 的实际执行、进程/线程/音频设备释放。
- Tauri 同步 command 在真实桌面上的卡顿程度与 R-01 影响范围。
- R-02/R-03 竞态在真实引擎异步事件流中的实际复现概率。
- M2-B.1 回调硬件实时性（延续既有 NOT VERIFIED）。

---

## 5. 发现的问题汇总（不修改，仅记录）

| 编号 | 严重度 | 位置 | 问题摘要 | 建议（供负责人决策） |
| --- | --- | --- | --- | --- |
| R-01 | **P1** | `src-tauri/src/lib.rs` 所有 command；`service.rs:100-111,411-436` | 同步阻塞命令在 Tauri 主线程执行，单次最多阻塞约 5.5 s；`app_bootstrap`/`diagnostics_get` 可阻塞更久 | M2-D UI 集成前改为 `#[tauri::command(async)]` + `spawn_blocking` 或异步通道 |
| R-02 | **P1** | `service.rs:512,521,533,586-595` | 同步命令后 `drain_engine_events(Some(rid))` 无条件标记所有事件；预排空与命令处理之间存在竞态，旧 epoch 异步事件可能被标为新 `requestId` | 归因时校验事件 `epoch` 与命令产生 epoch；或引擎事件携带 request/epoch 上下文 |
| R-03 | **P1/P2** | `service.rs:543-580`；`lyrion-audio` `AudioEvent` | `Error/DeviceChanged/Underrun` 无 epoch/track 字段，按处理时快照 epoch 近似归因，滞后事件会错标 epoch/requestId | 决策：接受近似，或对 `lyrion-audio` 做最小改动为事件增加 `epoch` |
| R-04 | P2 | `service.rs:451,592` | `epoch_owners` 无限增长；失败命令也覆盖当前 epoch owner | 清理/裁剪历史 epoch；仅在 epoch 变化或成功路径更新 |
| R-05 | P2 | `service.rs:516-530` | `player:progress` 的 `trackId/durationMs` 取当前队列而非按事件 epoch；旧 epoch tick 载荷可能错配 | 载荷按 epoch 解析曲目，或由引擎事件携带 trackId |
| R-06 | P2 | `service.rs:817-831` | `player_set_queue` 引擎级 `load` 失败时队列已被替换（解析/校验失败才会保持原状态） | 决策是否需要强一致回滚或维持现状并写入契约 |
| R-07 | P2 | `service.rs:616,885-892`；`M2C_OPEN_DECISIONS.md` | Next/Previous 解析失败不推进且 TrackEnded 自动续播解析失败被静默忽略；与 O-M2C-09 描述不完全一致 | 统一失败语义并考虑发 `player:error` 事件；修正文档 |
| R-08 | P2 | `queue.rs:153-166` | Shuffle 的 Fisher-Yates 每轮使用相同空 hash 值，随机性退化、排列分布偏置 | 后续修复随机源（需批准依赖或改进 std 用法） |
| R-09 | P2 | `src/lib/ipc.ts:132-165` | 注册过程中无法取消；部分 `listen` 失败时已注册监听器泄漏 | 增加中途取消/失败清理（`try/finally`） |
| R-10 | P2 | 契约 vs `lib.rs`/`engine.rs` | D-01 `player_play` 非法状态返回成功；D-02 seek 越界静默钳制；D-03 `player_load` 不可播放返回 `CONFLICT` 而非 `NOT_FOUND` | 负责人决定改代码或改契约 |
| R-11 | P2 | `service.rs:599-612`；`engine.rs:977,904-913` | `Repeat::One` 自动重播依赖 seek+play 且忽略错误；无真实引擎/桌面测试 | 桌面验证必测项；后续可补充真实引擎集成测试/错误上报 |
| R-12 | P2 | `service.rs:694-731,909-918`；`repo_scan.rs:276-304` | 整份设置 JSON 读改写（未来多写入者可能覆盖）；回滚 f32 精度与瞬时事件 | 后续字段级/事务化保存；当前单写入者下可接受 |
| R-13 | P2/未验证 | `service.rs:411-436`；`engine.rs:197-202,423-442`；`lib.rs:420-426` | 6 s 超时后事件循环线程 detach；`AudioEngine::shutdown` 内部 `send` 无超时，极端通道满时可能阻塞；`AppState::drop` 在真实 Tauri 关闭路径是否执行未验证 | 桌面退出测试验证；后续考虑增强引擎 shutdown 有界发送 |

**发现的 P0 问题：无。**

---

## 6. 需要负责人决策的问题

1. **R-01（P1）处理时机**：是否要求 M2-D 生产 UI 集成前先把所有同步阻塞 command 改为异步/后台线程执行？（建议：是）
2. **R-02（P1）/ R-03**：是否要求在 M2-D 前修复事件归因竞态（例如同步 drain 时按事件 epoch 校验，仅同 epoch 才使用命令 requestId）？是否接受为 `Error/DeviceChanged/Underrun` 事件在 `lyrion-audio` 做最小改动增加 `epoch` 字段（会触及 M2-B 引擎公开事件类型，但非回调核心）？
3. **R-06/R-07 失败语义**：`player_set_queue` 在引擎级加载失败时是否需要保持旧队列？`Next/Previous` 解析失败是否需要推进 `currentIndex` 并发错误事件？请统一 O-M2C-08/09 语义。
4. **R-08 Shuffle 质量**：当前退化洗牌是否可接受作为 M2-C 实现，或作为后续修复项？
5. **R-10 契约差异**：D-01/D-02/D-03 是以代码为准修订契约，还是以契约为准修复实现？
6. **R-11 Repeat::One**：是否要求补一个真实引擎（或更强假引擎）自动化测试覆盖 `Ended → seek → play` 路径？
7. **R-13 退出兜底**：是否接受 6 s 超时后的 detach 作为有界退出策略；是否需要在后续 M2 阶段改进 `AudioEngine::shutdown` 的发送为有界（当前属于 M2-B 既有代码）？

---

## 7. 最终回答

1. **M2-C.1 是否可以通过代码层验收？**
   **可以有条件通过代码层验收。** M2-C.1 要求的六项修复（队列接通、Shuffle 索引、RequestId 基本归因、前端事件订阅、音量/静音持久化、退出有界流程）在源码与自动化测试层面均成立，CI Run 50807743891 与实际重跑均通过；但独立复审发现 R-01/R-02/R-03 三项 P1（Tauri 同步 command 主线程阻塞、事件归因竞态、无 epoch 事件近似归因）以及若干 P2/契约差异，建议作为 M2-D 前的条件/改进项明确处理，不应视作“全绿无遗留”。

2. **是否具备进入真实桌面端验证的条件？**
   **具备执行真实桌面验证的工程基础，但生产 UI 无测试入口，需准备临时测试页与预置数据。** 项目已具备 Tauri 2 dev 配置、Vite 开发服务器、Rust 1.94 工具链、Windows CI 绿色构建、`core:default` 事件权限；当前 `App.tsx` 仅为 M1 外壳，无播放/扫描 UI，`tauri.conf.json` 未启用 `withGlobalTauri`，需要用临时开发测试页（调用 `src/lib/ipc.ts`）+ 预置 SQLite 曲库 + 真实音频输出设备执行 `M2C2_DESKTOP_SMOKE_TEST_PLAN.md`。

3. **是否还有阻止 M2-D 开始的 P0/P1 问题？**
   **无 P0 问题；存在 3 项 P1（R-01 主线程阻塞、R-02 事件归因竞态、R-03 无 epoch 事件归因）作为 M2-D 建议前置/早期处理项。** 其中 R-01 直接关系真实 UI 集成后的响应性与 IPC 体验，建议在 M2-D 生产 UI 接线前解决；R-02/R-03 建议在 M2-D 开始前由负责人决定修复或接受以 `epoch/revision` 为主的新鲜度策略。P2 项不阻塞 M2-D，但应登记跟踪。

4. **桌面端验证应该怎样执行？**
   按 `docs/M2C2_DESKTOP_SMOKE_TEST_PLAN.md` 执行：隔离数据目录（`LYRION_DATA_DIR`）→ 生成 3 首短 WAV + 1 首缺失文件曲目并预置 SQLite → `npm run tauri dev` 启动真实窗口 → 在临时开发测试页（Vite 提供，不进入生产 UI、不提交）调用 `ipc.playerGetState`/`playerSetQueue` 等命令并订阅 6 类事件 → 按 11 项用例逐条记录实际结果与证据（事件日志、状态快照、设置数据库、进程/日志）→ 重点实测 Repeat::One 自动重播、TrackEnded 续播、持久化重启、正常/异常退出、`AppState::drop` 行为及 R-01 主线程卡顿。本阶段不执行修改生产 UI 或业务代码的操作。
