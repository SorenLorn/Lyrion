# Lyrion M2-C.1 — 变更记录（CHANGELOG）

> 阶段：M2-C.1 Host 播放集成缺陷修复与验收
> 基线：M2-C 代码 `eeaa93b`、文档 `266b097`
> 日期：2026-12-21

---

## 1. 缺陷修复

### 1.1 队列接通（多曲目队列入口）

- 新增 IPC Command `player_set_queue`（`player_set_queue` / `PlayerServiceHandle::set_queue` / `PlayerCommand::SetQueue`），参数 `trackIds`、`context?`、`startIndex?`、`autoplay?`，返回 `PlayerStateView`。
- `QueueModel::set_items()` 正式接入（移除 `#[allow(dead_code)]`）：先解析校验全部曲目，再替换队列并设置 `currentIndex = startIndex`，然后加载起始曲目；解析/校验失败不修改既有队列。
- `player_next`、`player_previous`、`TrackEnded` 自动续播改为基于真实队列加载（`command_load_index`）。
- `player_load` 语义明确：曲目在队列中 → 移动 `currentIndex` 并保留队列；不在队列中 → 替换为单曲队列（`context.type = "single"`，`currentIndex = 0`），保证队列快照与当前播放曲目一致。
- 前端 `IpcBridge` 新增 `playerSetQueue`，`mockIpc.ts` 同步支持，新增测试覆盖。

### 1.2 Shuffle 索引错位修复

- 修复 `QueueModel::set_shuffle()` 将乱序序列中的位置写回 `current_index` 的缺陷：`current_index` 始终表示 `items` 中的原始曲目索引。
- 开启/关闭 Shuffle 均保持当前曲目身份（track ID 与 `currentIndex` 不变）；关闭后播放顺序恢复原始顺序；Next/Previous 在固定乱序序列上按 `repeat` 规则导航。
- 新增能够复现索引错位的回归测试，断言当前曲目身份与乱序导航结果。

### 1.3 RequestId 与异步事件关联重构

- 移除 `on_engine_event()` 使用全局最新 `self.request_id` 标记事件的逻辑。
- 新归因机制（无引擎 API 改动）：
  - 执行引擎命令前先排空通道中已有事件（按各自 epoch 归因）；
  - 同步引擎命令产生的事件归因到该命令的 `requestId`；
  - 异步事件通过 `epoch → requestId` 归属表（`epoch_owners`）按事件自身 epoch 归因；
  - `Error`/`DeviceChanged`/`Underrun` 按当前快照 epoch 查表，查不到时 `requestId = 0`；
  - `TrackEnded` 自动续播分配新 `requestId` 并归属新 epoch。
- `requestId` 仅对播放影响命令递增（`load/play/pause/stop/seek/set_volume/set_muted/set_output_device/next/previous/set_queue` 与自动续播）；`set_repeat`/`set_shuffle` 不递增，避免旧 `requestId` 进度事件被误判。
- 所有 `player:*` 事件载荷补齐 `requestId`。

### 1.4 前端事件订阅边界

- `src/lib/ipc.ts` 新增统一订阅入口 `subscribePlayerEvents(handlers): Promise<PlayerUnsubscribe>`，覆盖 `state` / `progress` / `trackEnded` / `error` / `device` / `underrun` 六类事件；`realBridge()` 基于 `@tauri-apps/api/event` 的 `listen` 实现，支持注册期间取消。
- 新增 `PLAYER_EVENT_NAMES`、`PlayerEventHandlers`、`PlayerUnsubscribe` 与事件载荷类型（`PlayerProgress`、`PlayerTrackEnded`、`PlayerErrorEvent`、`PlayerDeviceEvent`、`PlayerUnderrunEvent`）。
- 新增新鲜度过滤纯函数 `isStalePlaybackEvent(known, incoming)`。
- `mockIpc.ts` 新增订阅支持与 `emitPlayerEvent`，前端测试覆盖 6 类事件订阅与取消订阅。

### 1.5 音量与静音持久化

- `player_set_volume` / `player_set_muted` 在引擎设置成功后调用 `Db::save_settings` 持久化 `AudioSettings.volume/muted`。
- 持久化失败时回滚引擎状态（恢复修改前的音量/静音）并返回错误，保持内存状态与已持久化设置一致。
- 新增内存库持久化测试与只读库失败回滚测试。

### 1.6 退出流程加固

- `PlayerServiceHandle::dispatch` 由无限阻塞 `send` 改为 `send_timeout(COMMAND_SEND_TIMEOUT = 500 ms)`，通道满时快速返回 `AUDIO_INTERNAL`。
- `PlayerService` 增加共享 `shutdown_flag` 与 `loop_done` 完成信号：
  - `shutdown()` 先置位 `shutdown_flag`，非阻塞 `try_send(Shutdown)`；
  - 事件循环每轮检查退出标志（即使通道满也能退出）；
  - 最多等待 `PLAYER_LOOP_SHUTDOWN_TIMEOUT = 6 s` 的完成信号（覆盖一次在途引擎命令 ack 的 5 s + tick 200 ms），收到后正常 `join()`；
  - 超时才记录警告并 detach，随后仍调用 `AudioEngine::shutdown()` 释放音频设备（引擎自身有界等待：命令 ack ≤ 5 s + 控制线程等待 1.5 s，超时才 detach）。
- 新增正常关闭与命令通道满载关闭的回归测试。

## 2. 测试变更

- `src-tauri/src/player/queue.rs`：新增/加强 Shuffle 身份保持、乱序导航与关闭恢复测试。
- `src-tauri/src/player/service.rs`：测试支撑抽象（`EngineControl` / `EventSink`、`FakeEngine`、`RecordingSink`、`PlayGate`），新增 13 个测试（覆盖队列、Shuffle、重复模式、队列校验隔离、连续 Load、连续 Seek、旧 epoch 事件归因、RequestId 关联、音量/静音持久化与回滚、正常关闭、通道满载关闭、TrackEnded 自动续播）。
- `src/lib/ipc.test.ts`：新增 `playerSetQueue` 路由、6 类事件订阅/取消订阅、`isStalePlaybackEvent` 过滤测试。

## 3. 文档变更

- 更新 `docs/M2C_IPC_CONTRACT.md`（新增 `player_set_queue`、队列/Shuffle 语义、事件载荷 `requestId`、RequestId/Epoch/Revision 职责与归因设计、前端事件订阅接口与用法）。
- 更新 `docs/M2C_STATE_MACHINE.md`（退出流程修正、过期事件规则、M2-C.1 修订说明）。
- 更新 `docs/M2C_OPEN_DECISIONS.md`（M2-C.1 决策/实现更新、O-M2C-08 细化）。
- 新增 `docs/M2C1_REVIEW_REPORT.md`、`docs/M2C1_CHANGELOG.md`。

## 4. 约束遵守情况

- 未开始 M2-D、未实现播放器 UI。
- 未修改 M2-B.1 音频回调实时安全核心（`crates/lyrion-audio` 零改动）。
- 未新增依赖、未修改数据库 Schema。
- 未实现 Navidrome、HTTP Range、Opus。
- 未启动队列持久化、播放历史、歌词联动。
