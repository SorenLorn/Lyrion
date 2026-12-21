# M2-C.3 Changelog（阶段 A：播放命令与事件一致性修复实施）

本阶段按 `docs/M2C3_DESIGN.md`（v3）实施 R-01、R-02/R-03、R-11、R-13。仅修改设计文档允许范围内的代码；`crates/lyrion-audio/src/stream.rs`（M2-B.1 回调实时安全核心）**零改动**。

## 引擎层（`crates/lyrion-audio`）

- `engine.rs`
  - `AudioEventMeta { epoch, revision, request_id: Option<u64> }`：事件在**产生时**携带来源，PlayerService 不再做消费时归因。
  - `AudioEventKind` 扩展：`PositionTick { position_ms, at_unix_ms, track_id, duration_ms }`、`TrackEnded { track_id }`、`Error { error, track_id }`（错误产生时捕获曲目身份，禁止队列推断）。
  - `EngineMessage.request_id: Option<u64>`；`send_command(cmd, Option<u64>)`，`COMMAND_SEND_TIMEOUT=500 ms`、`COMMAND_ACK_TIMEOUT=5 s`、`EVENT_CRITICAL_SEND_TIMEOUT=150 ms`、`AUDIO_CONTROL_SHUTDOWN_TIMEOUT=2 s`。
  - 事件分级投递：critical（`StateChanged`/`TrackEnded`/`Error`/`DeviceChanged`）用有界 `send_timeout`（超时计数 + `warn!`，不保证送达）；lossy（`PositionTick`/`Underrun`）用 `try_send`（满丢弃计数）。
  - `ControlState` 新增 `error_revision`、`active_request_id`、`epoch_origin_request_id`、`epoch_intent_overridden`、`last_command_id`、`shutdown_requested`；`publish_state_attributed()`、`set_error()/clear_error()`。
  - `check_eof_drained` 先写权威快照（`status=Ended`）再发 critical `TrackEnded`。
  - 同步命令失败只返回 `Err(AudioError)`，**不再发引擎 `Error` 事件**（快照携带错误，PlayerService 合成 `player:error`）。
  - 控制线程关闭：`catch_unwind` + 显式 `drop(state)` 后再发 `LoopExit`；`shutdown_inner` 等待 `done` 有界（≤2 s），**统一 drop JoinHandle，绝不 `join()`**；`try_nudge_shutdown()` 非阻塞唤醒。
  - `AudioDiagnostics`/`SharedDiagnostics` 新增 `critical_events_dropped`、`lossy_events_dropped`。
- `lib.rs`：导出 `AudioEventKind`、`AudioEventMeta` 与四个超时常量。
- `bin/m2b-engine.rs`：`describe_event` 适配 `AudioEvent { meta, kind }`。
- `engine_tests.rs`：新增/更新约 16 个测试（来源归因、异步解码失败 origin/track_id、Idle/Stopped 流故障、error_revision 生命周期、intent override、critical/lossy 策略、shutdown 语义、ack 超时、panic 上报等）。

## PlayerService（`src-tauri/src/player`）

- `service.rs`
  - `EngineControl` 全部方法携带 `request_id: Option<u64>`（PlayerService 恒 `Some`）。
  - 删除 `epoch_owners`/`request_for_epoch` 消费时归因；`drain_engine_events()` 无参；事件按 `meta` 原样转发。
  - 新增 `EndedKey { epoch, track_id }` + `RecentEndedSet`（容量 64 FIFO）：TrackEnded 统一入口 `handle_track_ended()`（旧 epoch 守卫 + `mark_if_new`，先标记后发事件/推进，失败不回滚）。
  - 新增 `reconcile_snapshot()`：每轮循环读取权威快照，补偿状态版本、`ErrorSig`（容量 128）、`Ended` 结束，不依赖 critical 事件送达。
  - 新增 `ErrorSig { epoch, revision, code, message }`、`RecentErrorSet`、`CommandErrorKey` + `RecentCommandErrorSet`（容量 64）。
  - `complete_engine_command()` 在命令 `Err` 时合成**恰一条** `player:error`（`trackId` 取引擎快照；有 `error_revision` 时共用去重集合）。
  - `apply_ended_queue_action()` + `handle_repeat_one_replay(request_id)`：Repeat::One 用同一 `Some(rid)` 执行 `seek(0)+play()`，失败发恰一条 `player:error`，不报伪成功。
  - `TauriEventSink` 改为 `Mutex<Option<AppHandle>>` + `close()`；`EventSink` trait 增加默认 `close()`。
  - PlayerService 关闭：置位 flag → 非阻塞 `Shutdown` 引导 → `sink.close()` → 有界等待 `PlayerLoopExit`（≤6 s）→ **drop JoinHandle（不 join）** → `engine.shutdown()`；loop 闭包 `catch_unwind` + drop state 后发退出信号。
- `queue.rs`：`current_track/current_track_id/current_duration_ms` 加 `#[allow(dead_code)]`（测试与后续快照同步使用，非 playback 权威源）。

## Tauri 层（`src-tauri/src/lib.rs`，R-01）

- 新增 `run_blocking<T, F>()`：`tauri::async_runtime::spawn_blocking` 包装。
- 全部 `player_*` 命令、`player_list_output_devices`、`app_bootstrap`、`diagnostics_get`、`settings_get`、`library_list_roots`、`providers_list` 改为 `async fn`；`State` 在闭包创建前提取 owned 克隆（`PlayerServiceHandle`/`Arc<Db>`/`AppHandle`/owned 参数），阻塞工作移出主线程与 async worker。
- `diagnostics_get` 将两次 `get_state()` 合并为一次，由同一 `PlayerStateView` 推导 `audio.status` 与 `device_name`。
- 移除不再使用的 `latest_active_scan` 辅助函数。

## 前端（`src/lib`、`src/test`）

- `types.ts`：`requestId: number | null` 全链路；`PlaybackStateSnapshot` 新增 `errorRevision: number | null`；`PlayerProgress`/`PlayerTrackEnded`/`PlayerErrorEvent`/`PlayerDeviceEvent`/`PlayerUnderrunEvent` 统一新增 `revision: number`。
- `ipc.ts`：`isStalePlaybackEvent` 明确为**状态上下文**新鲜度规则（§5.2），`requestId` 不用于排序/丢弃。
- `mockIpc.ts`：mock 快照 `requestId: null` + `errorRevision: null`。
- `ipc.test.ts`：事件载荷与契约一致。

## 文档

- `docs/M2C_IPC_CONTRACT.md`：事件载荷（`revision`、`requestId: number | null`）、归因机制（产生时来源 + 补偿对账）、前端分类新鲜度规则更新为 v3。
- `docs/M2C3_CHANGELOG.md`（本文件）、`docs/M2C3_REPORT.md`。

## 明确未做（阶段边界）

- 未实现队列持久化、播放历史、歌词联动。
- 未新增 `AudioCommand::Restart`、未引入 `eventSeq`、未新增第三方依赖。
- R-01 的**真实 Tauri 桌面线程验证**（设计 §8.4：UI 心跳/IPC 探针）未在本阶段执行，属后续桌面验证任务。
