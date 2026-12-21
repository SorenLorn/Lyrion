# Lyrion M2-C.3 — 播放命令与事件一致性修复设计（v3）

> 阶段：M2-C.3（仅设计，不修改业务代码）
> 修订：v3 — 基于当前仓库源码与架构审查修订：
> R-02 TrackEnded 可靠性与补偿对账幂等；R-11 Error 来源曲目身份；R-11 Error 去重策略（有界近期集合 + error revision）；
> R-13 线程退出/JoinHandle 统一策略与资源所有权；R-02 `EngineMessage.request_id: Option<u64>` 全链路统一（禁用 0 哨兵）
> 基线：本地/远端 HEAD `d23c79d`（业务代码与 M2-C.1 通过 CI 的 `7b145ec` 一致）
> 依据：M2-C.2 独立复审 R-01/R-02/R-03/R-11/R-13 与当前实际源码
> 状态：等待架构审查批准；本阶段不实施，不提交

---

## 1. 设计目标与约束

### 1.1 目标

| 编号 | 问题 | 设计目标 |
| --- | --- | --- |
| R-01 | Tauri 同步命令阻塞主线程/等待 PlayerService ack | 阻塞操作移至 `spawn_blocking`；正确处理 `State` 生命周期；真实桌面 UI 心跳/IPC 探针实测 |
| R-02 | 事件按消费时间归因；TrackEnded 依赖事件送达；requestId 用 0 哨兵 | 事件产生时记录不可变来源；`Option<u64>` 全链路；TrackEnded 不依赖送达，基于权威快照补偿 + `(epoch, trackId)` 幂等最多推进一次 |
| R-03 | `Error/DeviceChanged/Underrun` 无 epoch，处理时推断 | 全部事件产生时携带真实 `epoch`/`revision`；Error 同时携带产生时 `track_id`；与 R-02 统一 |
| R-11 | `Repeat::One` 忽略失败；Error 来源曲目错配；去重不可靠 | 保留 `Ended → Seeking → Playing`；区分提交/Prepared/Playing/异步失败；错误携带 trackId；有界近期去重集合（含 revision）+ 快照补偿，不吞新错误、不重复 |
| R-13 | 发送无界阻塞；shutdown/join/detach 表述不一致；资源所有权不清 | 发送/ack/退出等待分别有界；`done` = 业务资源已释放；统一 JoinHandle 处置与 panic 诊断；明确 detach 残留对象与安全失败；区分调用方等待有界与线程终止 |

### 1.2 必须遵守的约束与保留原则

1. Rust 是唯一权威播放状态源；前端不推断 Rust 未提供的状态。
2. **不修改 M2-B.1 已验收实时回调核心**：`crates/lyrion-audio/src/stream.rs` 不改；`lyrion-audio` 改动仅限控制线程（`ControlState`/事件构造/命令通道/shutdown），不触碰 CPAL callback 路径。
3. 保留 `AudioEventMeta` 统一事件 envelope；**删除**基于消费时刻猜测来源的 `epoch_owners` 机制。
4. `epoch` 表示播放世代；`revision` 是**状态快照版本**（仅 `publish_state` 递增），不是事件序号；当前**不引入 `eventSeq`**（理由见 §4.2.4），同 revision 多事件合法并给出前端处理规则。
5. 前端状态新鲜度过滤以 `(epoch, revision)` 为依据；`requestId` 可追溯来源关联，**不作为全局新鲜度排序闸门**。
6. `Repeat::One` 保留 `Ended → Seeking → Playing` 路径，**不新增 `Restart` 命令**（保留备选说明但不采用）。
7. R-01 采用阻塞迁移 `spawn_blocking`，并保留真实 Tauri 桌面 UI 心跳/延迟验证（§8.4）。
8. 不新增依赖；不改 DB Schema；不改生产 UI；不开始 M2-D/Opus/Navidrome/HTTP Range。
9. 无法由当前源码确认的行为必须标注 **【待源码验证】**；不得把推断写成已实现。
10. `request_id` 全链路使用 `Option<u64>`：**禁止用 `0` 表示 None**（命令、事件、快照、IPC 一致）。

---

## 2. 当前源码核对结果

> 以下均为在 HEAD `d23c79d` 实际阅读确认的源码事实；带【待源码验证】者需实施前进一步核对/实测。

### 2.1 `crates/lyrion-audio/src/engine.rs`（控制线程；回调核心在 `stream.rs`）

| 位置 | 实际确认的行为 |
| --- | --- |
| `AudioEvent`（L92-112） | `StateChanged(PlaybackStateSnapshot)`、`PositionTick{position_ms,at_unix_ms,epoch}`、`TrackEnded{track_id,epoch}`、`Error(AudioError)`、`DeviceChanged{device_id,name}`、`Underrun{count_delta}`；**Error/DeviceChanged/Underrun 无 epoch/track_id；Error 无 track_id** |
| `EngineMessage`（L178-181） | `{command, reply}`；无 request_id；命令通道 `COMMAND_CHANNEL_CAPACITY=64`（L52,338） |
| `AudioEngineHandle::send`（L194-214） | `cmd_tx.send(...)` **无超时阻塞**；回复 `recv_timeout(5s)`；超时返 `AudioInternal`，但命令仍可能迟到执行 |
| `ControlState` 字段（L479-520） | 有 `status/buffering/track_id/source_path/duration_ms/epoch/revision/error` 等；`epoch` 由 `next_epoch()`（L604-612）递增；`revision` 在 `publish_state()`（L573-602）每次 `saturating_add(1)`，`PlaybackStateSnapshot.request_id` 恒为 `0`（L590） |
| `emit()`（L560-564） | `event_tx.try_send(...)`；通道满直接丢弃并仅 `events_dropped+=1`，**Error/TrackEnded 等均可能静默丢弃** |
| `run()`（L523-549） | 每轮先 `retire_consumers`、`poll_stream_errors`、处理 `decoder_rx`、`poll_underrun`、`check_buffering`、`check_eof_drained`、`check_callback_ack_timeout`、`periodic_tick`，再 `cmd_rx.recv_timeout(10ms)` 处理一条命令；命令 handler 内先 emit 再 `reply.try_send` |
| `shutdown_inner()`（L423-442）与 `Drop for AudioEngine`（L445+） | 现状先 `handle.send(AudioCommand::Shutdown)`（无界 send + ≤5s ack），再 `control_done.recv_timeout(1500ms)`，成功才 `join()`、超时才 detach；`control_join.is_none()` 提供二次调用早退；closure（L381-387）是 `state.run(); done_tx.try_send(())`，**state 在 done 之后才 drop** |
| `handle_load`（L763-858） | 文件缺失/设备打开失败时先设置 `self.track_id = track_id`，再 `enter_error` 并返回 `Err`；成功后 `start_decoder_epoch` |
| `handle_play`（L860-915） | `Playing/Ready/Paused` 正常；`Loading/Seeking` 仅修改延迟 `target/last_intent`；`Ended/Idle/Stopped/Error` 打印 debug 后返回 `Ok(())`（不改变状态） |
| `handle_stop`（L943-970） | `next_epoch()`、关闭后端、清 error、重置位置；**保留 `track_id`**（若存在则 status=Stopped） |
| `handle_seek`（L972-1136） | `Ended` plan=`Paused`；preflight 失败：`AudioSeekUnsupported` 分支设置 `error`、`publish_state`、`emit(Error)` 并返回 Err；其它 preflight 失败 `enter_error`；成功时 `next_epoch` 等 |
| `on_prepared`（L1176-1217） | 校验 epoch/awaiting 后按 `target` 切 Playing/Paused/Ready，清 `error`、发布状态 |
| `on_decoder_failed`（L1235-1261） | epoch 不等于当前则忽略；否则计算 fallback、`stop_decoder_join()`、**`next_epoch()`（L1253）**、再 `enter_error`（Error 状态/事件在递增后的 epoch） |
| `enter_error`（L1138-1159） | 冻结时钟、status=Error、`error=Some`、`publish_state()` 再 `emit(Error)`；不修改 `track_id` |
| `poll_stream_errors`/`handle_stream_fault`（L1263-1352） | 故障处理：无重试/恢复失败 path 会 `next_epoch`、`enter_error`；`Idle/Stopped` 分支直接 `emit(Error)` **不 publish_state、不改 snapshot.error**（L1280-1283） |
| `check_eof_drained`（L1445-1478） | 渲染完 pushed 后冻结位置、status=Ended、`publish_state()`（写 snapshot 含 Ended）→ `emit(TrackEnded)`；先写快照再发事件 |
| `periodic_tick`（L1480-1498） | 仅 `Playing` 时每 1s 生成 `PositionTick`，携带 `self.epoch`、时钟位置；不递增 revision |
| `poll_underrun`（L1386-1418） | 欠载差分、必要时冻结时钟并 `emit(Underrun)`；不递增 revision |
| `ensure_backend`（L652-698） | 打开/切换后端成功后 `emit(DeviceChanged)`；可由命令 handler 或异步故障恢复调用 |
| `on_prepared`/`on_decoder_eof`/`on_decoder_failed` 的 epoch 校验 | 旧 decoder epoch 的 Prepared/Failed/Eof 在控制线程被忽略（L1177/1220/1236） |

### 2.2 `src-tauri/src/player/service.rs`

| 位置 | 实际确认的行为 |
| --- | --- |
| `PlayerServiceHandle`（L74-212） | `dispatch` 使用 `send_timeout(500ms)` + `await_reply` `recv_timeout(5s)`；提供全部命令同步方法（`EngineControl` 当前无 request_id 参数） |
| `PlayerService::shutdown`（L400-437） | 置 `shutdown_flag=true`、`try_send(Shutdown)`、等 `loop_done` ≤6s；收到才 `join`，超时 warn+detach；之后 `engine.shutdown()`；closure（L365-392）是 `state.run(); done_tx.try_send(())`，**state 在 done 后 drop** |
| `PlayerLoopState`（L439-454） | 持有 `Arc<dyn EngineControl>`、`engine_events`、`cmd_rx`、`Arc<Db>`、`queue`、`Arc<dyn EventSink>`、`request_id`、`epoch_owners`、`shutdown`、`shutdown_flag` |
| `run()`（L457-471） | 先 `drain_engine_events(None)`；`recv_timeout(200ms)` 收到命令后再 drain 一次并处理；**无快照对账、无 TrackEnded 补偿** |
| `on_engine_event`/`complete_engine_command`（L503-595） | `attributed: Option<u64>` 存在时无条件用当前命令 requestId 覆盖事件（不校验 epoch）；`epoch_owners.insert(snapshot.epoch, request_id)` 无界；`Error/DeviceChanged/Underrun` 用处理时 `engine.snapshot().epoch` 查表，payload `trackId` 取当前队列 `current_track_id()`；`StateChanged` 被 `with_request_id` 覆写 |
| `auto_advance_after_ended`（L599-622） | `Repeat::One`：`let _ = engine.seek(0); let _ = engine.play(); let _ = complete_engine_command(rid, Ok(()))`，忽略错误并伪报成功；其它分支 `command_load_index(index, requestId)`；`TrackEnded` 事件是唯一触发点 |
| `handle_command`（L624-783） | 各命令调用引擎并 `complete_engine_command`；`GetState` 返回 `with_request_id(snapshot, self.request_id)`（不是产生状态命令 id）；`SetRepeat/SetShuffle` 不递增 requestId |
| `wait`/错误 | 无快照对账、无错误去重集合；对旧 Error 事件直接用当前队列 trackId |
| 测试 | `service.rs` tests 使用 `FakeEngine`/`RecordingSink`/`PlayGate` 覆盖 19 项中的 11 项（队列/连续 Load/Seek/旧 epoch 归因基本路径/持久化/关闭等）；**无 TrackEnded 丢失补偿、Error 迟到/重复/跨 epoch、关闭资源顺序/panic/JoinHandle 测试** |

### 2.3 `src-tauri/src/lib.rs` 与前端

| 位置 | 实际确认的行为 |
| --- | --- |
| `lib.rs`（L125-411） | 所有 command 均为同步 `#[tauri::command] fn`；`player_*` 同步阻塞 `PlayerServiceHandle`；`app_bootstrap` 调一次 `get_state()`；`diagnostics_get` 调 `get_state()` 两次；`player_list_output_devices` 同步 CPAL 枚举 |
| `tauri-macros-2.8.1/src/lib.rs:46-56` | 文档明确：未标记 `async` 的同步命令默认在主线程运行；`#[tauri::command(async)]` 才移到异步运行时 |
| `src/lib/ipc.ts` | 有 `PLAYER_EVENT_NAMES` 6 类与 `subscribePlayerEvents`（`Promise.all` 注册，返回幂等 `unsubscribe`）；`isStalePlaybackEvent` 仅比较 `epoch` 与可选 `revision`；无分类前端处理规则 |
| `src/lib/types.ts` / `mockIpc.ts` | `requestId: number`、事件载荷无 `revision`（除 state）；`mock.emitPlayerEvent` 供测试 |
| `capabilities/default.json` + `acl-manifests.json` | `core:default` 包含 `core:event:default` 监听权限；`tauri.conf.json` 未启用 `withGlobalTauri` |
| `App.tsx` | 仅 M1 外壳，无播放/扫描 UI |

### 2.4 `crates/lyrion-audio/src/stream.rs`（保护范围）

- M2-B.1 回调安全核心（`CallbackState`、pending/retired ring、overflow、held_new）已验收；本设计**不修改**，仅回归测试与 diff 审查。

### 2.5 待源码验证清单（不得当作已确认）

1. `TauriEventSink` 的 `AppHandle` 在 Tauri runtime 已关闭后调用 `emit` 的行为（是否安全返回错误/是否阻塞/是否延迟资源回收）——设计用 `close()` 避免 shutdown 后继续 emit，但运行时关闭后的细节【待源码验证】。
2. 真实桌面验证中“必须经 Tauri 主线程执行的轻量探针 API”是否存在及具体调用方式（WebView JS 定时器可能与 Rust 主线程分离；需并发 IPC 探针 + 可选主线程 API）【待源码验证】。
3. `on_decoder_failed` 在 `next_epoch()` 之后 `enter_error` 的最终 epoch 语义与错误 origin 捕获实现细节（源码已确认先 bump，但契约/测试需锁定）【待源码验证（实现时核对）】。
4. `handle_stream_fault` 在 `Idle/Stopped` 直接 `emit(Error)` 无 snapshot 变化分支：改为同时记录 error/error_revision 并 publish_state 的可行性与影响【待源码验证（实施前审计）】。
5. 引擎所有 `self.error = Some/None` 赋值点是否完整覆盖 `error_revision` 维护（如 `handle_set_volume`/`handle_set_muted` 清 error、`handle_seek` preflight 设置 error 等）【待源码验证（实施前审计全部调用点）】。
6. `std::panic::catch_unwind` 放在线程 closure 内捕获并回报 panic 的具体 `ControlState/PlayerLoopState` `UnwindSafe` 适配（用 `AssertUnwindSafe`）与 drop 顺序在目标 Rust 1.94 下的行为（标准库特性，但需测试验证）【待源码验证（测试）】。
7. 4 个 `ErrorSig`/`ended` 相关集合容量与长期会话内存/淘汰策略在真实负载下的表现（当前为设计估算）。

---

## 3. 根因分析

### 3.1 R-01

Tauri 同步 command 默认在主线程运行（§2.3）。`player_*` 同步阻塞 0.5 s 发送 + 5 s ack；`app_bootstrap`/`diagnostics_get` 同步 `get_state()`（诊断两次最多 10 s）；设备枚举同步 CPAL。仅改为 `async fn` 仍会在 async worker 上阻塞，必须 `spawn_blocking` 并用真实桌面测量验证。

### 3.2 R-02 / R-03（事件来源 + TrackEnded 可靠 + requestId 类型）

- 消费时归因（`attributed`/`epoch_owners`/处理时 snapshot）产生竞态与错标；无 epoch 的 Error/Device/Underrun 滞后即错。
- **TrackEnded 可靠性**：引擎事件通道满时 `try_send` 静默丢弃（`engine.rs:560-564`），即使升级为 critical `send_timeout` 仍可能超时丢失；当前 PlayerService 只在 `on_engine_event(TrackEnded)` 触发自动续播，事件丢失将导致自动续播永久不触发（停在 `Ended`）。需要基于权威快照（`status=Ended` + `epoch` + `track_id`）的补偿对账与幂等机制，事件送达不再是自动续播的必要条件。
- **Error 来源曲目身份**：`AudioEvent::Error(AudioError)` 无 track_id；PlayerService 用当前队列 `current_track_id()` 标记 `player:error`。若 A 曲目解码失败的错误晚到而队列已切换到 B，会把 A 的错误标到 B 上（污染 UI/错误归属）。
- **Error 去重**：单个 `last_announced_error` + `(epoch, code, message)` 不足以覆盖 Error 事件与 snapshot 补偿交错、同错误重复到达、不同 revision 错误共存、跨 epoch 延迟到达。
- **request_id 表示混用**：`EngineMessage.request_id: u64` 用 0 哨兵 vs `AudioEventMeta.request_id: Option<u64>` 不一致，容易在转换/测试中误把 0 当真实 id。

### 3.3 R-11

`Repeat::One` 自动重播结果被 `let _ =` 丢弃并调用 `complete_engine_command(..., Ok(()))` 伪报成功；需要区分命令提交成功、Prepared 成功、最终 Playing、异步失败；需要错误可靠通知/去重/补偿规则，不能假定 Error 事件一定送达。

### 3.4 R-13

`AudioEngineHandle::send` 入队无界；`shutdown_inner` 先走无界 `send(Shutdown)` 再等 done；`done` 在状态 drop 之前发送；`join()` 无超时；文档中 join/detach 策略前后不一；detach 后残留线程持有对象（含 `AppHandle`）与 `AudioEngine::shutdown` 并发时的行为未明确；调用方等待有界与后台线程真正终止未区分。

---

## 4. 推荐方案与备选方案

### 4.1 R-01：Tauri 命令改为 `async fn` + `spawn_blocking`（保留）

#### 4.1.1 方案比较

| 方案 | 做法 | 评价 |
| --- | --- | --- |
| A（推荐） | `async fn` command：从 `State` 提取 `'static + Send` 克隆（`PlayerServiceHandle`/`Arc<Db>`/`AppHandle`/owned 参数）→ `tauri::async_runtime::spawn_blocking(move || ...).await` | 主线程与 async worker 均不阻塞；解决 `State` 生命周期；无新依赖 |
| B | 同步 `fn` + `#[tauri::command(async)]` | 移出主线程但仍在 tokio worker 同步阻塞，慢命令可耗尽 worker；不推荐作为最终方案 |
| C | PlayerService 全 async（tokio oneshot/channel） | 长期更干净但重构范围大；后续演进 |
| D | 每 command 自建线程/专用池 | 线程数不可控；不推荐 |

#### 4.1.2 推荐实现结构

```rust
async fn run_blocking<T, F>(f: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> ApiResult<T> + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(result) => result,
        Err(_) => Err(ApiError::internal("blocking task failed or was cancelled")),
    }
}

#[tauri::command]
async fn player_play(state: State<'_, AppState>) -> ApiResult<PlaybackStateSnapshot> {
    let handle = player_handle(&state)?; // Clone + Send + Sync + 'static
    run_blocking(move || handle.play()).await
}
```

- 所有 `player_*` 命令、`player_list_output_devices`、`app_bootstrap`、`diagnostics_get`、`settings_get`、`library_list_roots`、`providers_list` 均采用 `async fn` + `run_blocking`。
- `State<'_, AppState>` 不满足 `'static`，必须在 `.await`/闭包创建前提取 owned 克隆；闭包不引用 `state`；返回 `T` 为 owned DTO（`Send + 'static`）。
- `diagnostics_get` 将当前两次 `get_state()` 合并为一次，由同一 `PlayerStateView` 推导 `audio.status` 与 `device_name`。
- `run_blocking` 不改变超时语义（`PlayerServiceHandle` 发送 500 ms + ack 5 s 仍有效）；await blocking task 不占 async worker。
- `State` 提取与闭包内逻辑拆分可测试；**R-01 验收必须包含 §8.4 的真实 Tauri 桌面线程验证（UI 心跳/IPC 探针），不能只靠 `run_blocking` 单测**。
- 备选 B 仅可作为过渡；方案 C 后续演进；无新增依赖。

---

### 4.2 R-02 / R-03（v3）：产生时来源 + TrackEnded 补偿幂等 + Error 曲目身份 + Option requestId

#### 4.2.1 核心决策

1. **事件产生时记录不可变元数据** `AudioEventMeta { epoch, revision, request_id: Option<u64> }`（`AudioEvent` envelope 保留）；PlayerService 只读转发，不再按消费时间推断/改写。
2. **`Option<u64>` 全链路统一，禁止 0 哨兵**：
   - `EngineMessage.request_id: Option<u64>`、`AudioEngineHandle::send_command(command, request_id: Option<u64>)`；
   - `AudioEventMeta.request_id: Option<u64>`、`PlaybackStateSnapshot.request_id: Option<u64>`；
   - IPC JSON `requestId: number | null`；PlayerService 分配的 id 从 1 递增（`Some(1)`, `Some(2)`...）；无归因/无可追溯来源为 `None`/`null`。
   - 既有 `AudioEngineHandle::load/play/...` 便捷方法可保留并调用 `send_command(command, None)`（兼容测试/直接调用者）；PlayerService 对所有播放影响命令传入 `Some(request_id)`。
3. **严格区分来源类别（仅可追溯事件才带 `request_id`）**：
   - **命令同步事件**：命令 handler 执行期间产生 → `Some(active_request_id)`；
   - **epoch-origin 异步事件**：由某命令创建解码 epoch 的 Prepared/Failed/EOF/`TrackEnded` 等 → `Some(epoch_origin_request_id)`；若该 epoch 的延迟意图被**不同 requestId** 的命令覆盖，导致最终状态由多条命令决定 → `StateChanged` 保守 `None`（同 requestId 的自动重播 seek+play 不算覆盖）；
   - **周期/系统/不可追溯异步事件**（`PositionTick`、`Underrun`、流/设备故障/自动恢复、缓冲恢复等）→ **`None`**，绝不伪装为最近命令触发。
   - `last_command_id` 若保留仅作引擎内部诊断（日志/`AudioDiagnostics`），不得填入 `request_id` 或进入 IPC 事件。
4. **`TrackEnded` 不再依赖事件送达**：引擎 `check_eof_drained` 先写权威快照（`status=Ended, epoch, track_id, revision`）再 emit；PlayerService 每轮事件循环读取 `engine.snapshot()` 做补偿对账，以 `(epoch, track_id)` 作为结束幂等键，保证同一曲目结束最多推进一次队列、最多发出一次 `player:track-ended`（含合成），正常/丢失/重复/晚到/旧 epoch 均正确（§4.2.6）。
5. **`Error` 在引擎产生时捕获 `track_id`**：Error 事件载荷包含 `epoch, revision, request_id: Option<u64>, track_id: Option<String>, code, message...`；PlayerService 必须转发事件产生时捕获的 `track_id`，不得从当前队列推断（§4.2.7）。
6. **`revision` 仅是状态快照版本**（`publish_state()` 递增）；不引入 `eventSeq`；同 `(epoch, revision)` 允许多个非状态事件并存（§4.2.4）。新增 `PlaybackStateSnapshot.error_revision: Option<u64>` 记录错误发生对应 revision（§4.3.3），用于快照补偿与 Error 去重精确对齐。
7. **事件通道投递分级**：critical（`StateChanged`/`TrackEnded`/`Error`/`DeviceChanged`）使用有界 `send_timeout`（超时计数 + warn，不保证送达）；lossy（`PositionTick`/`Underrun`）沿用 `try_send`（丢弃计数）。**任何关键信息都不以事件送达为唯一依据**：状态/错误由 `snapshot` 对账兜底；TrackEnded 由 `Ended` 快照对账兜底。
8. **同步命令失败不走引擎 Error 事件**：命令 `Err(AudioError)` 由 reply 返回为权威；PlayerService 发唯一 `player:error`（若状态改变，引擎可发 `StateChanged(Error)` 含 snapshot.error）。异步失败（解码失败、流/设备故障、恢复失败）发 critical `Error` 事件 + 写 snapshot.error/error_revision。
9. **`epoch_owners` 机制删除**；PlayerService 不据消费时间改事件 meta。
10. **不修改 `stream.rs` 回调核心**。

#### 4.2.2 数据结构与接口（`crates/lyrion-audio/src/engine.rs`、`lyrion-core`）

```rust
// engine.rs（控制线程）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioEventMeta {
    pub epoch: u64,
    pub revision: u64,             // 状态快照版本（产生时最新 publish_state revision）
    pub request_id: Option<u64>,   // 仅可追溯来源时 Some；周期/系统/不可追溯为 None
}

#[derive(Debug, Clone)]
pub struct AudioEvent {
    pub meta: AudioEventMeta,
    pub kind: AudioEventKind,
}

#[derive(Debug, Clone)]
pub enum AudioEventKind {
    StateChanged(PlaybackStateSnapshot),
    PositionTick {
        position_ms: u64,
        at_unix_ms: i64,
        track_id: Option<String>,   // 产生时 self.track_id 捕获（R-05）
        duration_ms: Option<u64>,
    },
    TrackEnded {
        track_id: Option<String>,   // 产生时 self.track_id 捕获
    },
    Error {
        error: AudioError,
        track_id: Option<String>,   // 产生时 self.track_id 捕获（R-11 来源身份）
    },
    DeviceChanged {
        device_id: Option<String>,
        name: String,
    },
    Underrun {
        count_delta: u32,
    },
}

// 命令通道：request_id 为 Option<u64>，禁止 0 哨兵
struct EngineMessage {
    command: AudioCommand,
    request_id: Option<u64>,
    reply: Sender<Result<(), AudioError>>,
}

impl AudioEngineHandle {
    pub fn send_command(
        &self,
        command: AudioCommand,
        request_id: Option<u64>,
    ) -> Result<(), AudioError>;
    // 既有 load/play/... 委托 send_command(command, None)
}
```

`lyrion-core` DTO 调整（纯字段扩展/类型调整，不改 DB Schema）：

```rust
pub struct PlaybackStateSnapshot {
    // ... 既有字段 ...
    pub request_id: Option<u64>,       // 替代 u64；None=无归因来源；JSON null
    pub error_revision: Option<u64>,   // 错误发生（error 首次置位并发布）的 revision；无错误/已清除为 None
    // ... 既有字段 ...
}
```

- `PlaybackStateSnapshot.request_id` 由 `publish_state()` 按 §4.2.3 规则写入（命令同步 `Some(active)`；epoch-origin 可追溯 `Some(origin)` 或 `None`；周期/系统 `None`）；`StateChanged(snapshot).meta.request_id == snapshot.request_id`。
- `error_revision`：当引擎新置位 `self.error` 并在紧邻的 `publish_state()` 中发布错误时，记录该次发布的 `revision`；若之后 `self.error` 保持不变又被无关 `publish_state` 携带，`error_revision` 保持不变；当 `self.error` 被清为 `None` 时 `error_revision = None`。**实施前需审计所有 `self.error` 赋值/清理点（§2.5【待源码验证】）**。若负责人不批准新增 `error_revision` 字段，则回退方案见 §4.3.3（快照错误身份补充跟踪），但推荐新增该字段以保持 `ErrorSig` 精确一致。

#### 4.2.3 各事件来源归因规则（统一表）

> `epoch` 一律取事件**产生时** `ControlState.epoch`；`revision` 取产生时最新 `ControlState.revision`。`request_id` 列指 `meta.request_id: Option<u64>`。

| 事件 | 产生场景（源码） | `request_id` | `epoch`/`revision` | `track_id` 与备注 |
| --- | --- | --- | --- | --- |
| `StateChanged` 命令同步 | 命令 handler 内 `publish_state()`（Load/Seek/Play/Pause/Stop/SetVolume/SetMuted/SetOutputDevice 等） | `Some(active_request_id)` | 当时 `self.epoch`/新 `revision` | snapshot.track_id；snapshot.request_id 同步写入 |
| `StateChanged` `on_prepared`（epoch-origin） | `engine.rs:1176-1217` | 无覆盖：`Some(epoch_origin_request_id)`；被**不同 requestId** 命令在 Loading/Seeking 覆盖延迟意图（`epoch_intent_overridden`）：`None`；同 requestId（自动重播 seek+play）不算覆盖 | 当时 epoch/新 revision | `on_prepared` 清 error/error_revision |
| `StateChanged` `on_decoder_failed`（epoch-origin 失败） | `engine.rs:1235-1261`（`next_epoch()` 在 L1253 先执行） | `Some(失败 epoch 的 epoch_origin_request_id)`（bump 前捕获）；否则 `None` | `meta.epoch` 取产生时 `self.epoch`（bump 后，与 snapshot 一致）；新 revision | 先 `enter_error` 发布 Error；Error 事件与状态同一 epoch/origin；详见 §2.5【待源码验证】 |
| `StateChanged` `check_eof_drained`（Ended） | `engine.rs:1445-1478` | `Some(epoch_origin_request_id)`（该 epoch 创建命令）；否则 `None` | 当时 epoch/新 revision | 先写 snapshot(Ended) 再 emit TrackEnded |
| `StateChanged` 系统/周期（`check_buffering`、恢复、缓冲冻结等） | `engine.rs` 控制循环异步路径 | `None` | 当时 epoch/新 revision | 非命令因果 |
| `TrackEnded` | `check_eof_drained`（L1474） | `Some(epoch_origin_request_id)`（epoch 创建命令）；无则 `None` | 当时 epoch/revision | `track_id = self.track_id.clone()`；丢失由快照对账补偿（§4.2.6） |
| `PositionTick` | `periodic_tick`（L1480-1498） | **`None`** | 当时 epoch/最新 revision | 捕获 `track_id/duration_ms`；同 revision 多次 tick 合法 |
| `Underrun` | `poll_underrun`（L1386-1418） | **`None`** | 当时 epoch/最新 revision | 非命令因果 |
| `Error` 异步解码失败 | `on_decoder_failed` → `enter_error`（L1235-1261） | `Some(失败 epoch 的 epoch_origin_request_id)`（bump 前捕获）；否则 `None` | bump 后当时 epoch/错误发布 revision（`snapshot.error_revision` 一致） | `track_id = self.track_id.clone()` 产生时捕获（Some 当前曲目） |
| `Error` 异步流/设备/恢复失败 | `poll_stream_errors` → `handle_stream_fault`（L1263-1352）含 `Idle/Stopped` 分支 | **`None`**（系统故障） | 当时 epoch/revision | `track_id = self.track_id.clone()`；无活动曲目为 `None`；`Idle/Stopped` 分支需补 snapshot.error/error_revision（§2.5【待源码验证】） |
| `Error` 同步命令失败 | 如 `handle_load` 文件缺失/设备失败、`handle_seek` preflight、`handle_set_output_device` | **引擎不 emit `AudioEventKind::Error`**；PlayerService 由命令 `Err` 发 `player:error`，`Some(该命令 request_id)` | snapshot 当时 epoch/revision；优先 `snapshot.error_revision` 作为去重 revision | `track_id` 取命令完成后 `engine.snapshot().track_id`（引擎在失败路径已设置目标曲目），不得用队列推断；若 snapshot.track_id None 则 None |
| `DeviceChanged` 命令内 | 命令 handler 调 `ensure_backend`（L693-696） | `Some(active_request_id)` | 当时 epoch/revision | — |
| `DeviceChanged` 异步恢复 | `poll_stream_errors` 恢复路径 `ensure_backend` | **`None`** | 当时 epoch/revision | — |

补充：

- `epoch_origin_request_id`：仅由“启动解码 epoch”的命令（Load/Seek/Restart 若未来新增；本设计无 Restart）设置 `Some(request_id)`；由 `Stop`/清理/故障导致的 `next_epoch` 设为 `None`；新命令创建新 epoch 时覆盖并重置 `epoch_intent_overridden=false`。
- `epoch_intent_overridden`：仅当 `Loading`/`Seeking` 状态下收到 Play/Pause 修改 `target/last_intent` 且其 `request_id != epoch_origin_request_id` 时置 `true`；`on_prepared` 的 `StateChanged` 若为 true 则 `request_id=None`；同 requestId（Repeat::One 自动重播的 seek+play）不置位。
- `last_command_id: Option<u64>` 若保留仅用于内部日志/诊断，不参与任何 `request_id` 计算，不进入 IPC。
- `error_revision` 与 `revision`：Error 事件 `meta.revision` 应与该错误首次发布的 `error_revision` 一致；当错误保持不被清除时，后续无关状态发布不会改变 `error_revision`（见 §4.3.3）。

#### 4.2.4 `revision` 能力边界与事件顺序（保留并明确）

- `revision` 是 `publish_state()` 的**状态快照版本**（全局递增，不按 epoch 重置，`engine.rs:573-602`）；不是事件序号，不能对同版本多个事件排序。
- **同 `(epoch, revision)` 合法并存**：多个 `PositionTick`（状态不变期间连续 1 Hz tick）、多个 `Underrun`、`DeviceChanged`（可能不发布状态）、`Error`（错误未清且无新状态发布时/与状态同版本）、单个 `StateChanged`（每次发布唯一 revision）。`TrackEnded` 与对应 `StateChanged(Ended)` 同一 revision。
- **不引入 `eventSeq`**：事件由单一引擎控制线程按产生顺序写入单个 FIFO 通道，PlayerService 单事件循环按 FIFO 转发；丢弃/补偿路径无全序，无需跨类型总序；进度用 `atUnixMs/positionMs`、设备按到达顺序、underrun 累加、错误用去重集合；若未来需要回放总序再独立设计。**不宣称 revision 能解决事件顺序问题。**
- 前端分类处理规则见 §5.2；后端不依赖前端丢弃来修正归因。

#### 4.2.5 引擎内部状态、事件投递与错误/状态兜底

1. **`ControlState` 新增**：`active_request_id: Option<u64>`（handler 期间为 `Some(message.request_id)`，结束清空）；`epoch_origin_request_id: Option<u64>`；`epoch_intent_overridden: bool`；`error_revision: Option<u64>`（与 snapshot 同步维护）；可选 `last_command_id: Option<u64>`（仅诊断）。
2. **`emit` 分级**：
   - critical：`StateChanged`/`TrackEnded`/`Error`/`DeviceChanged` → `send_timeout(EVENT_CRITICAL_SEND_TIMEOUT)`（建议 100–200 ms）；超时/满递增 `critical_events_dropped` 并 `warn!`；不阻塞永久。**送达仍不保证**。
   - lossy：`PositionTick`/`Underrun` → `try_send`，满丢弃并递增 `lossy_events_dropped`。
   - 该改动仅在控制线程，不触碰 `stream.rs` 回调路径。
3. **`publish_state()`**：`revision += 1`；构造 snapshot 时写入按 §4.2.3 规则的 `request_id: Option<u64>`、`error_revision`；先 `write_snapshot`（RwLock 直写，不依赖事件通道）再 `emit(StateChanged)`。
4. **同步命令失败**：引擎只返回 `Err(AudioError)`（若状态改变仍发布 `StateChanged(error)` 并可写 snapshot.error/error_revision）；**不再 emit Error 事件**。异步失败继续发 critical Error。
5. **快照对账（补偿，不是常规归因路径）**：PlayerService 每轮循环（至少 200 ms tick 唤醒时；也在处理事件/命令前后）读取 `engine.snapshot()`：
   - **状态对账**：若 `(snapshot.epoch, snapshot.revision)` 新于已转发状态（或 epoch 更新），补发 `player:state`（meta 来自 snapshot）；按 (epoch,revision) 跳过同版本/旧版本；避免重复。
   - **错误对账**：见 §4.3.3（recent 去重集合 + `error_revision`）。
   - **TrackEnded 对账**：见 §4.2.6（`status == Ended` + `(epoch,track_id)` 幂等）。
   - 对账获取 snapshot 安全（RwLock 读）；即使 critical 事件丢失/超时，状态/错误/结束仍可发现。
6. **快照一致性**：`StateChanged` 事件的 snapshot 与 `write_snapshot` 内容一致；`meta.epoch/revision` 与该 snapshot 一致；`meta.request_id == snapshot.request_id`（实现与测试锁定）。

#### 4.2.6 TrackEnded 可靠性、补偿对账与幂等（v3 新增核心设计）

**职责划分（三者不可互相替代）**：

| 机制 | 承担的职责 | 不承担的职责 |
| --- | --- | --- |
| 有界重试/背压（critical `send_timeout`） | 在事件通道短暂拥塞时等待 PlayerService 消费（≤100–200 ms），降低丢失概率；超时计数 `critical_events_dropped` + `warn!` | **不保证送达**；不能作为自动续播的唯一依据 |
| 补偿对账（快照轮询） | PlayerService 每轮读取权威 `engine.snapshot()`；发现 `status == Ended` 且尚未处理时触发同一结束处理逻辑（含合成 `player:track-ended`） | 不靠猜测事件；不依赖 TrackEnded 事件送达 |
| 幂等键 `(epoch, track_id)` + 近期集合 + 旧 epoch 守卫 | 正常送达/丢失/重复/晚到/快照先到等所有路径下，**最多发出一次 `player:track-ended`、最多推进一次队列** | 不吞掉下一首正常结束（新 epoch 新键） |

**权威结束信息**：`check_eof_drained`（`engine.rs:1445-1478`）先 `publish_state()`（`write_snapshot` 写入 `status=Ended`, `epoch`, `track_id`, `revision`, `request_id`）再 `emit(TrackEnded)`。因此快照本身是结束的权威来源，事件只是通知。

**结束标识与幂等集合**：

```rust
/// 同一曲目结束的唯一标识：epoch 区分每次 Load/Seek/自动重播产生的播放世代，
/// track_id 防止误用/未来同 epoch 多次结束（Repeat::One 重播会递增 epoch）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct EndedKey {
    epoch: u64,
    track_id: Option<String>,
}

const RECENT_ENDED_CAPACITY: usize = 64;

struct RecentEndedSet {
    order: std::collections::VecDeque<EndedKey>,
    set: std::collections::HashSet<EndedKey>,
}

impl RecentEndedSet {
    /// 返回 true 表示此前未处理过（新结束），false 表示重复。
    fn mark_if_new(&mut self, key: EndedKey) -> bool {
        if self.set.contains(&key) { return false; }
        if self.order.len() == RECENT_ENDED_CAPACITY {
            if let Some(old) = self.order.pop_front() { self.set.remove(&old); }
        }
        self.order.push_back(key.clone());
        self.set.insert(key);
        true
    }
}
```

- 容量 `64`（可调；每项仅 epoch + 可选短 id，内存有界）；FIFO 先进先出淘汰；跨 epoch 保留直至被淘汰（保证刚结束曲目的晚到重复仍被识别）；**不因 epoch 变化整表清空**。
- 旧 epoch 守卫是首要防线：任何已处理的 TrackEnded/Ended 快照若 `epoch < 当前权威 engine.snapshot().epoch` 一律忽略（即使用户命令/自动续播已进入新 epoch，队列已被用户操作推进，绝不再重复 Next）。
- 标记时机：**先** `mark_if_new` 成功（置为已处理）并记录，再发出 `player:track-ended` / 执行队列推进；**即使推进失败也不回滚该标记**（避免每轮对账重复尝试 Next 形成风暴/重复错误）。

**检测路径与循环顺序**：

PlayerService 事件循环每轮：

```text
loop {
    drain_engine_events();          // 按 meta 转发事件；TrackEnded 进入统一结束处理
    reconcile_snapshot();           // 读取 engine.snapshot(): 状态/错误/TrackEnded 补偿
    match cmd_rx.recv_timeout(200ms) {
        Ok(cmd) => { drain_engine_events(); reconcile_snapshot(); handle_command(cmd); }
        Err(Timeout) => {}
        Err(Disconnected) => break,
    }
}
```

`reconcile_snapshot()` 的 TrackEnded 部分：

```rust
let snapshot = self.engine.snapshot();
if snapshot.status == PlaybackStatus::Ended {
    // 仅对当前权威 epoch 的 Ended 快照处理；epoch 由 snapshot 自身给出。
    let key = EndedKey { epoch: snapshot.epoch, track_id: snapshot.track_id.clone() };
    if self.recent_ended.mark_if_new(key) {
        // 补发一次 player:track-ended（meta 来自 snapshot: epoch/revision/request_id）
        self.emit_synthesized_track_ended(&snapshot);
        self.apply_ended_queue_action(snapshot.epoch, snapshot.track_id);
    }
}
```

`on_engine_event(TrackEnded { track_id, meta })` 同样调用统一入口：

```text
if meta.epoch < self.last_seen_snapshot_epoch { return; }   // 旧 epoch 晚到：忽略
key = EndedKey { epoch: meta.epoch, track_id: track_id.clone() };
if !self.recent_ended.mark_if_new(key) { return; }          // 重复/已补偿：忽略
emit player:track-ended{meta, trackId: track_id};           // 仅此一次
apply_ended_queue_action(meta.epoch, track_id);
```

> 说明：`last_seen_snapshot_epoch`/当前 epoch 取自 `engine.snapshot().epoch`；若事件 `meta.epoch < snapshot.epoch` 视为旧 epoch 晚到直接忽略。事件 `meta.epoch == snapshot.epoch` 正常处理。若事件先到而稍后快照进入新 epoch（用户命令抢先），后续对账看到新 epoch 不会对旧 Ended 动作。若快照对账先处理并合成事件/推进队列，新 epoch 已加载后旧 TrackEnded 晚到：`meta.epoch < snapshot.epoch` 且 `RecentEndedSet` 命中 → 双重忽略。

**全部场景处理表**：

| 场景 | 检测/处理 | `player:track-ended` 次数 | 队列推进次数 |
| --- | --- | --- | --- |
| TrackEnded 正常送达 | 事件入口 `mark_if_new`=true → 转发事件 → 队列动作 | 1 | ≤1（按 repeat/队列规则） |
| TrackEnded 发送超时/丢失 | 循环对账发现 `snapshot.status == Ended` → `mark_if_new`=true → 合成事件 → 队列动作 | 1（合成） | ≤1 |
| 快照先于 TrackEnded 被观察到 | 对账先处理（合成事件、推进队列/新 epoch）；晚到事件 `epoch < snapshot.epoch` 或 `mark_if_new`=false | 1 | ≤1 |
| TrackEnded 晚于补偿对账到达 | 同上：key 已存在（或 epoch 已旧）→ 忽略 | 不增发 | 不重复 |
| 重复收到同一 TrackEnded | `mark_if_new`=false → 忽略 | 不增发 | 不重复 |
| 旧 epoch TrackEnded 晚到 | `meta.epoch < snapshot.epoch` 忽略；即使集合已淘汰也由 epoch 守卫阻止 | 不增发 | 不重复 |
| 用户命令（Next/Load/Stop/Seek）抢先使 epoch 前进 | 旧 Ended 快照/事件 epoch 过期被忽略；用户命令已经推进一次 | 可能已发 1 次（若事件先到）；不会额外 Next | 不再自动推进 |
| 仅队列设置（SetRepeat/SetShuffle）晚于 Ended | 不改 epoch；下轮对账仍发现 Ended；按**当时最新** repeat/shuffle 决策一次 | 1 | ≤1 |
| 自动推进加载/解析失败 | 标记已消费；不重试 Next loop；返回错误/错误事件按现有/§4.3 规则 | 1 | 0（失败） |
| 空队列/`current_index=None` | 记录已处理；无 Next；保持 Ended；日志 warn | 1（若观察到 ended） | 0 |
| 集合容量 64 已满 | FIFO 淘汰最旧；当前重复仍在集合；被淘汰的旧 epoch 由 epoch 守卫拦截 | — | — |

**结束后的队列行为矩阵**（`apply_ended_queue_action`，基于现有 `QueueModel` 语义）：

| 队列形态 | Repeat::Off | Repeat::All | Repeat::One |
| --- | --- | --- | --- |
| 空队列 / `current_index=None` | 不推进，保持 Ended，warn | 同 Off（无可播项） | 同 Off（无当前曲可重播） |
| 单曲队列 | 不推进（next_index=None），保持 Ended | `next_index=0` → 重新加载同曲（新 epoch）一次 | 走 R-11：`seek(0)+play()` 新 requestId/新 epoch 重播一次 |
| 多曲队列非末尾 | `next_index` → 加载下一首（新 epoch） | 加载下一首 | 重播当前曲（新 epoch） |
| 多曲队列末尾 | `next_index=None` → 不推进，保持 Ended | 环绕到首曲（新 epoch） | 重播当前曲（新 epoch） |
| 多曲 Shuffle 开启 | 按 `queue.order` 的下一项；到乱序末尾不推进 | 按 `queue.order` 环绕 | 重播当前曲（不受 shuffle 顺序影响） |

- 新 epoch 产生新 `(epoch, track_id)` 键：同一曲目再次结束（如 Repeat::One/All/单曲 All）使用新 epoch，允许再次推进一次。
- 幂等只约束“同一 `(epoch, track_id)` 最多一次”；不是“同一 trackId 永远不能再次结束”。
- `Repeat::One` 失败不会触发二次结束动作（key 已消费；R-11 规则保证错误上报且不报成功）。

#### 4.2.7 Error 来源曲目身份（v3 新增）

**问题**：`AudioEventKind::Error` 改携带 `track_id: Option<String>`，在**引擎产生错误时**捕获 `self.track_id.clone()`；PlayerService 必须原样转发，禁止使用 `queue.current_track_id()` 填充。

**`player:error` 载荷字段（契约）**：

```json
{
  "epoch": 3,
  "revision": 12,
  "requestId": 17,
  "trackId": "trk_A",
  "code": "AUDIO_DECODE_FAILED",
  "message": "…",
  "retryable": false,
  "details": null,
  "atUnixMs": 1770000000123
}
```

- `requestId: number | null`（`Option<u64>`）、`trackId: string | null`（`Option<String>`）、`epoch`/`revision` 均为产生时值。
- `trackId` 可为 `None/null` 的场景（必须明确，不允许用队列推断补全）：
  1. 无活动曲目（引擎 `self.track_id == None`，如 `Idle`/从未 Load/未设置曲目时发生设备或流错误）；
  2. 引擎级无曲目内部错误；
  3. 未来不针对具体曲目的系统错误。
- 若引擎处于 `Stopped`（`handle_stop` 保留 `track_id`，`engine.rs:943-970`）发生设备/流错误，`track_id` 为引擎保留的上下文（`Some(last_track)`）；这表示错误产生时的引擎上下文，不宣称该曲目正在播放；前端应结合 `player:state.status` 与错误码展示，不将其当作活动播放中的失败归因。

**各来源捕获规则**：

| 错误来源 | 捕获点 | `track_id` 规则 | `request_id` 规则 |
| --- | --- | --- | --- |
| 同步 Load 失败（文件缺失/设备失败） | 引擎 `handle_load` 已先设 `self.track_id = track_id` 再失败；PlayerService 由命令 `Err` 合成 `player:error` | 取命令完成后 `engine.snapshot().track_id`（即尝试加载目标曲目 `Some(track)`），不得取队列 | `Some(该命令 request_id)` |
| 同步 Seek 失败 | `handle_seek`（Ended 重播/手动 seek）；`snapshot.track_id` 仍为当前引擎曲目 | `engine.snapshot().track_id`（通常为当前曲目；无则 None） | `Some(该命令 request_id)` |
| 同步 SetOutputDevice 失败 | 命令失败路径；`self.track_id` 为当前曲目或 None | `engine.snapshot().track_id` | `Some(该命令 request_id)` |
| 异步解码失败（Prepared/Failed） | `on_decoder_failed` → `enter_error`；`self.track_id` 是失败 epoch 的曲目（在 bump 前后不变） | `self.track_id.clone()`（应为失败曲目；若因异常 None 则 None） | `Some(失败 epoch origin)`（§4.2.3）；否则 None |
| 异步流/设备/恢复失败 | `poll_stream_errors`/`handle_stream_fault`（含 Idle/Stopped） | `self.track_id.clone()`；无活动曲目（Idle/None）→ None | `None`（系统故障） |
| 无活动曲目时的设备错误 | `handle_stream_fault` Idle 分支（L1280-1283） | `self.track_id` 为 `None` → `track_id=None` | `None` |

**旧 epoch 错误晚到处理**：

- 引擎事件保留产生时 `epoch/track_id/revision/request_id`；PlayerService 原样转发，不改写为当前队列曲目，不因错误事件改变队列/当前曲状态；错误对账只处理 `(epoch, severity)` 更新的快照，不让旧 snapshot 覆盖新状态。
- 前端：`player:error.epoch < knownEpoch` 时**不得**把该错误展示为当前曲目的错误/污染当前曲目 UI（可写入诊断日志）；`epoch` 匹配但 `trackId` 与当前曲目不一致（例如已切歌且 epoch 未变？通常切歌会增 epoch）也按事件自身 `trackId` 归属，不强行挂到当前曲目。
- 测试场景：A 曲目解码失败，随后切到 B（epoch 增加），A 的 Error 事件晚到：`player:error` 携带 A 的 epoch/trackId=A；前端按 epoch 丢弃对 B UI 的污染；B 的状态不受旧 Error/snapshot 对账影响。

#### 4.2.8 PlayerService 侧调整（v3）

- 删除 `epoch_owners`、`request_for_epoch`、`drain_engine_events(attributed)` 归因与 `with_request_id` 覆写。
- `drain_engine_events()` 只 `try_recv` → `on_engine_event(event)`；所有 `player:*` 载荷使用 `meta.epoch/revision/request_id` 与事件自身 `track_id`（Error/TrackEnded/PositionTick）。
- `on_engine_event`：
  - `StateChanged(snapshot)`：按 `(epoch,revision)` 状态新鲜度去重后转发 `player:state`（snapshot 原样；`request_id: Option`）；同时执行错误对账/结束对账检查（见 §4.2.5/4.2.6/4.3）。
  - `PositionTick`：payload 使用事件 `track_id/duration_ms/position_ms/at_unix_ms`，`epoch/revision/requestId=meta.request_id`（None→null）。
  - `TrackEnded`：走 §4.2.6 统一入口（旧 epoch 守卫 + `mark_if_new`；事件先到路径发事件一次 + 队列动作）。
  - `Error { error, track_id }`：`player:error` 使用事件 `track_id`（不取队列）与 meta；经 §4.3.3 去重集合后转发一次。
  - `DeviceChanged`/`Underrun`：payload 使用 meta（`request_id` 多为 None）+ 产生时值。
- 同步命令 `Err(e)`：如需对外/自动操作上报（`player_*` 或 `Repeat::One`），发唯一 `player:error`：`requestId=Some(该命令 rid)`、`epoch/revision` 取命令完成后快照（error 去重 revision 优先 `snapshot.error_revision`，见 §4.3.3）、`trackId=engine.snapshot().track_id`（不得取队列）、`code/message/retryable` 来自 `AudioError`；经 §4.3.3 去重集合记录。
- **`reconcile_snapshot()`**（每轮循环调用）：
  1. 读取 `snapshot = engine.snapshot()`；
  2. 若 `(snapshot.epoch, snapshot.revision)` 新于已转发状态（且不被视为旧状态）→ 转发/合成 `player:state`（meta 来自 snapshot），更新状态记录；
  3. 错误对账（§4.3.3）：若 `snapshot.error` 存在且（按 `error_revision` + 去重集合）未广播 → 合成 `player:error`（trackId=snapshot.track_id，requestId=snapshot.request_id，revision=snapshot.error_revision.unwrap_or(snapshot.revision)）；
  4. 结束对账（§4.2.6）：`snapshot.status == Ended` 且键未处理 → 合成 `player:track-ended` + 队列动作。
- `GetState`：返回 `engine.snapshot()`（`request_id: Option`，不是本次查询 id）；命令 ack 不覆盖 snapshot。
- `request_id` 分配：PlayerService 对播放影响命令（含 `SetQueue/Next/Previous/Load/Seek/Play/Pause/Stop/SetVolume/SetMuted/SetOutputDevice`、自动续播、Repeat::One 自动重播）分配 `Some(next_request_id())`（`u64` 从 1 递增）；`SetRepeat/SetShuffle` 不递增（队列由 `queue.revision` 标识）；所有传给引擎的 `EngineControl` 方法携带 `Option<u64>`（PlayerService 恒 `Some`；直接使用引擎句柄的调用方/旧测试可 `None`）。
- 供后续阶段不改的既有语义：队列导航/Shuffle/持久化/关闭标志保留；本文聚焦来源/补偿/错误/退出设计。

#### 4.2.9 `PositionTick` 的 trackId/duration（保留）

`AudioEventKind::PositionTick` 增加 `track_id: Option<String>` 与 `duration_ms: Option<u64>`，在 `periodic_tick()` 产生时捕获；PlayerService 直接用事件字段，避免旧 epoch tick 错配当前队列。`request_id` 恒 `None`。

#### 4.2.10 时序图

**A. 事件来源 + 连续 Load → Play → SetVolume → TrackEnded**

```mermaid
sequenceDiagram
    participant FE as 前端
    participant P as PlayerService
    participant E as AudioEngine 控制线程
    participant CH as engine event channel

    FE->>P: player_load(A) (requestId=Some(1))
    P->>E: send_command(Load A, Some(1))
    E->>E: active=Some(1); start_decoder_epoch: epoch=1, origin=Some(1)
    E->>CH: StateChanged{meta{epoch=1, rev=1, request_id=Some(1)}}
    P-->>FE: player:state{epoch=1, revision=1, requestId=1}

    FE->>P: player_play() (requestId=Some(2))
    P->>E: send_command(Play, Some(2))
    E->>CH: StateChanged{meta{epoch=1, rev=2, request_id=Some(2)}, status=playing}
    Note over E: periodic tick: meta{epoch=1, rev=2, request_id=None}
    E->>CH: PositionTick{trackId=A, request_id=None}

    FE->>P: player_set_volume(0.5) (requestId=Some(3))
    P->>E: send_command(SetVolume, Some(3))
    E->>CH: StateChanged{meta{epoch=1, rev=3, request_id=Some(3)}}

    Note over E: EOF: publish_state(Ended, rev=4, request_id=Some(1)) -> emit TrackEnded
    E->>CH: StateChanged{meta{epoch=1, rev=4, request_id=Some(1)}, status=ended}
    E->>CH: TrackEnded{meta{epoch=1, rev=4, request_id=Some(1)}, trackId=A}
    P-->>FE: player:track-ended{epoch=1, revision=4, requestId=1, trackId=A}
    Note over P: 断言：TrackEnded.requestId=1（epoch 创建命令），不是 SetVolume 的 3
```

**B. TrackEnded 丢失 → 快照补偿对账 → 晚到事件去重**

```mermaid
sequenceDiagram
    participant FE as 前端
    participant P as PlayerService
    participant E as AudioEngine
    participant CH as event channel (critical send timeout)

    E->>E: check_eof_drained: write_snapshot(status=Ended, epoch=E1, rev=R, trackId=A)
    E--xCH: TrackEnded 发送超时/丢失（critical_events_dropped++）
    Note over P: 下一轮循环 reconcile_snapshot()
    P->>E: engine.snapshot() -> {status: Ended, epoch: E1, trackId: A, revision: R}
    P->>P: EndedKey(E1,A).mark_if_new == true
    P-->>FE: 合成 player:track-ended{epoch:E1, revision:R, requestId:..., trackId:A}
    P->>P: apply_ended_queue_action（按 Repeat/Shuffle/队列规则，最多一次）
    P->>E: Load B / repeat-one seek+play（新 requestId, 新 epoch E2）
    Note over CH: 迟到的 TrackEnded(E1,A) 到达
    P->>P: event.epoch < snapshot.epoch 且/或 key 已处理 -> 忽略
    Note over P: 无第二次 track-ended、无第二次 Next
```

**C. Error 来源曲目与晚到错误**

```mermaid
sequenceDiagram
    participant E as AudioEngine
    participant CH as event channel
    participant P as PlayerService
    participant FE as 前端

    Note over E: epoch=1 曲目 A 解码失败
    E->>E: enter_error: write_snapshot(status=error, epoch=E2, error=A_err, error_revision=R_err, track_id=A)
    E->>CH: StateChanged(Error){meta{epoch=E2, rev=R_err, request_id=Some(1)}, trackId=A}
    E->>CH: Error{meta{epoch=E2, rev=R_err, request_id=Some(1)}, trackId=A, code=..., message=...}
    Note over P: 用户已 Load B（epoch=E3）
    P->>FE: 旧 Error 事件原样转发：epoch=E2, trackId=A, requestId=Some(1)
    Note over FE: epoch < knownEpoch(E3) -> 不污染 B 的 UI/错误状态（可记录诊断）
    Note over P: snapshot 对账只接受 (epoch,revision) 更新者，旧错误快照不覆盖 B 状态
```

---

### 4.3 R-11：Repeat::One 结果语义、错误来源与去重策略（v3）

#### 4.3.1 四个语义阶段（保留并强化）

| 阶段 | 含义 | 观察方式 | 是否等于“成功播放” |
| --- | --- | --- | --- |
| ① 命令提交成功 | `seek_with_id(0, Some(rid))` / `play_with_id(Some(rid))` 的引擎 reply 返回 `Ok`，表示控制线程已接受/延迟意图已登记 | 命令 `Result` | **否** |
| ② Prepared 成功 | `DecoderEvent::Prepared{epoch}` 且 epoch 当前，`on_prepared` 按 `target` 切状态（可能 Playing/Ready/Paused），发布新 revision | `player:state`（revision 增） | 过渡完成；可能仍 `buffering` |
| ③ 最终 Playing | `status=playing` 且 `buffering=false`（或从 `buffering=true` 经 `check_buffering` 转 false），后续产生 progress | `player:state` + progress | 是（权威判定） |
| ④ 异步解码失败 | `on_decoder_failed` 命中当前 epoch → `enter_error` 发布 Error 状态 + critical Error 事件（或快照补偿发现） | `player:state(error)` + 恰一条 `player:error` | 否；不回滚①，不自动重试 |

**Repeat::One 不发送伪造成功事件/不把 ① 当 ③**；只通过 `player:state` 呈现引擎权威状态。

#### 4.3.2 推荐方案（保留 `Ended → Seeking → Playing`，不新增 Restart）

- `auto_advance_after_ended()` 的 `RepeatMode::One` 走 `handle_repeat_one_replay(request_id)`：
  1. `queue.current_index()` 为 `None`：不调用引擎，记录 warn/返回错误（内部操作不重复发事件）。
  2. 分配新 `Some(rid)`（整个自动重播共用）；`seek_result = engine.seek_with_id(0, Some(rid))`。
     - **Err**：不调用 `play()`；不推进队列；按 §4.3.3 同步命令失败规则发**恰一条** `player:error`（`requestId=Some(rid)`；`epoch/revision` 按错误签名规则取自引擎快照；`trackId` 取 `engine.snapshot().track_id` 而不是队列）；记录 warn；状态由引擎权威发布（`ended`+error 或 `error`）。
  3. **Ok**：`play_result = engine.play_with_id(Some(rid))`（同一 rid，因此 `epoch_intent_overridden` 不置位，`on_prepared` 状态 `request_id=Some(rid)`）。
     - **Err**：同上发恰一条 `player:error`，不报成功；状态以引擎快照为准。
     - **Ok**：提交成功；等待 ②/③/④；不再额外发成功事件。
  4. Prepared 失败（④）：引擎 `on_decoder_failed` 发 `StateChanged(Error)`（写 snapshot.error/error_revision、`request_id=Some(rid)`、`track_id=失败曲目`）+ critical `Error`（同 signature/`track_id`）；PlayerService 通过 §4.3.3 去重后转发恰一条 `player:error`；即便 Error 事件丢失，快照对账仍能发现；不重试；`EndedKey` 已由触发的 TrackEnded/补偿消费（§4.2.6），不会再次触发。
- 不做自动下一首/清队列；失败后状态/队列保持当前曲。

#### 4.3.3 Error 事件与 snapshot.error 的关系、ErrorSig 与有界去重集合（v3 重设计）

**目标**：同一错误发生最多通知一次；Error 事件丢失时快照补偿能发现；Error 事件晚到/重复不重复通知；真正的**新错误**（新 occurrence、清除后再次发生、不同命令的独立失败）不被吞掉。

**1. `ErrorSig` 定义与 `error_revision`**：

推荐在 `PlaybackStateSnapshot` 新增 `error_revision: Option<u64>`，并在引擎维护：

- 错误首次置位（`enter_error`/preflight 设置 error/异步故障）并 `publish_state()` 时：先 `revision += 1`，将 `self.error_revision = Some(self.revision)`，snapshot 写入 `error: Some(...)`、`error_revision: Some(revision)`、`request_id` 按来源规则。
- 若 `self.error` 未清除、后续其他无关状态发布（如 Pause/SetVolume 等）携带同一个 error：`snapshot.error` 仍 Some，但 **`error_revision` 保持错误发生时的 revision 不变**。
- `self.error` 清为 None 时同步 `error_revision = None`。
- `Error` 事件的 `meta.revision` = 该错误发生发布时的 revision（与 `error_revision` 一致）。

统一错误签名：

```rust
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ErrorSig {
    epoch: u64,           // 产生时 epoch
    revision: u64,        // 错误发生 revision（Error 事件 meta.revision / snapshot.error_revision）
    code: ApiErrorCode,
    message: String,
}
```

- **Error 事件**：`ErrorSig { epoch: meta.epoch, revision: meta.revision, code, message }`。
- **快照对账**：仅当 `snapshot.error_revision` 为 Some 时，用 `ErrorSig { epoch: snapshot.epoch, revision: error_revision, code, message }`；若因迁移暂未引入 `error_revision`（回退方案），按 §4.3.3 末尾说明。
- **同步命令 Err**：若命令完成后 `snapshot.error` 存在且 `error_revision` 对应本次错误 → 用该 `ErrorSig`（与快照对账一致）；若命令错误未写入 snapshot.error（纯校验/解析失败/无状态变化）→ 不进入引擎错误签名集合，改由 **命令错误去重** 处理（见下）。

**2. 有界近期去重集合 `RecentErrorSet`（不是单个 `last_announced_error`）**：

```rust
const RECENT_ERROR_CAPACITY: usize = 128;

struct RecentErrorSet {
    order: std::collections::VecDeque<ErrorSig>, // 插入顺序（FIFO 淘汰）
    set: std::collections::HashSet<ErrorSig>,
}

impl RecentErrorSet {
    /// 返回 true 表示新签名（本次应通知）；false 表示近期已通知（重复）。
    fn mark_if_new(&mut self, sig: ErrorSig) -> bool {
        if self.set.contains(&sig) { return false; }
        if self.order.len() == RECENT_ERROR_CAPACITY {
            if let Some(old) = self.order.pop_front() { self.set.remove(&old); }
        }
        self.order.push_back(sig.clone());
        self.set.insert(sig);
        true
    }
}
```

- **最大容量**：128（可调；每条含 epoch/revision/枚举/短消息，内存有界）。
- **插入与淘汰**：仅在通知错误时插入；满时按 FIFO 淘汰最旧；不因集合满丢弃新错误（淘汰最旧后插入新）。
- **清理时机**：仅在新增且满时淘汰；**跨 epoch 不清空整表**（保留旧 epoch 近期的签名以拦截迟到重复；旧 epoch 事件在 PlayerService/前端另有 epoch 守卫，不依赖集合清空）；PlayerService 重启时自然清空。
- **同错误新 revision**：
  - 引擎产生**新的错误 occurrence**（新的 `error_revision`/事件 meta.revision）→ `ErrorSig` 不同 → **允许重新通知**（真实新错误）。
  - 仅快照携带**未变化的旧错误**经过无关 `publish_state`（revision 变了但 `error_revision` 未变）→ ErrorSig 的 revision 仍为 `error_revision` → **不会**被误判为新错误重复通知。
  - `self.error` 清除后同一错误再次发生 → 新 `error_revision`（且 error 从 None→Some）→ 新签名 → 允许通知。
- **同步命令失败（无 engine Error 事件）**：
  - 每个 `PlayerCommand` 只被 PlayerService 事件循环处理一次；成功/失败路径各发一次结果。对需要发 `player:error` 的命令失败，PlayerService 用 `ErrorSig`（若引擎发布了 snapshot error，则用其 error_revision；并与快照对账共享去重）或对无 snapshot error 的纯错误使用独立有界集合 `RecentCommandErrorSet { request_id: u64, code, message }`（容量 64，FIFO）做**同一请求内防重复**；**不同 request_id 的相同错误允许各自通知**，避免重复相同失败被错误吞掉。
  - 实现前需确认所有命令失败路径中哪些会写 snapshot.error/error_revision；未写 snapshot.error 的走命令错误直接发送一次（无快照补偿源，故无重复）。

**3. Error 事件与 snapshot.error 的协作流程**：

| 情形 | 处理 | 结果 |
| --- | --- | --- |
| 引擎 Error 事件到达（正常） | 计算 ErrorSig；`recent_errors.mark_if_new(sig)`；若 true → 转发 `player:error`（meta + `track_id`） | 1 条 |
| Error 事件到达后又从快照对账读到同错误 | 对账计算相同 ErrorSig（`error_revision` 相同）→ 集合已含 → 跳过 | 不重复 |
| 快照对账先发现错误（Error 事件丢失/超时） | 对账用 `error_revision` 计算 ErrorSig → 未含 → 合成 `player:error`（meta 来自 snapshot：epoch、revision=error_revision、request_id=snapshot.request_id、track_id=snapshot.track_id）并插入 | 1 条（补偿） |
| 补偿后迟到的 Error 事件 | 同 ErrorSig 已在集合 → 跳过（不重复） | 不重复 |
| 同一错误事件重复到达 | `mark_if_new` false → 跳过 | 不重复 |
| 同错误在**新 error_revision**（新 occurrence）再次发生 | 新 ErrorSig → 通知 | 允许再次通知 |
| 快照仅携带旧 error 到新无关 revision | `error_revision` 未变 → ErrorSig 相同 → 不重复 | 不重复 |
| error 清除后相同错误再次出现 | `error_revision` 更新且 error 重新置位 → 新 ErrorSig → 通知 | 允许 |
| 同步命令失败（引擎不 emit Error） | PlayerService 从 Err 合成一次 `player:error`；若引擎已发布 snapshot.error 则使用其 ErrorSig 并插入集合；否则用命令错误去重（request_id） | 恰 1 条 |
| 跨 epoch 延迟 Error | 签名含 epoch，旧 epoch 与新 epoch 分离；PlayerService 原样转发；是否展示由前端按 epoch 判定（§5.2） | 不污染新 epoch UI |

**4. 回退方案（若负责人不批准新增 snapshot.error_revision）**：

- PlayerService 维护 `last_snapshot_error_identity: Option<(epoch, code, message, first_observed_revision)>` 与 `last_snapshot_error_revision`：只有 `snapshot.error` 从 None→Some 或 `(epoch, code, message)` 变化时才视为新错误；同一错误持续存在不因 snapshot.revision 变化重复；但无法区分“同 code/message 的新 occurrence 在 error 未清除期间”与“旧错误被携带”，且 Error 事件晚到与快照已补偿在不同 revision 时需更复杂的辅助规则。**因此推荐引入 `error_revision`**，回退方案列为架构审查备选并标记风险。

#### 4.3.4 失败场景矩阵（v3 更新）

| 场景 | 结果/状态 | PlayerService 行为 | `player:error` 与签名 | 队列/结束幂等 |
| --- | --- | --- | --- | --- |
| seek 失败（如 `AUDIO_SEEK_UNSUPPORTED`/设备错） | 命令 `Err`；引擎不做同步 Error 事件；状态可能 `ended`+error 或 `error`（以 snapshot 为准） | 不发 play；发一条 error；warn；不报成功 | 1 条；`requestId=Some(rid)`；`trackId=snapshot.track_id`；ErrorSig 按 snapshot/revision | `currentIndex` 不变；EndedKey 已消费不重试 |
| seek Ok，play 失败 | 命令 `Err`；状态以 snapshot | 发一条 error；不报成功 | 1 条；同上 | 队列不变 |
| Prepared 失败（Error 事件到达） | `on_decoder_failed` → Error 状态 + critical Error（`track_id=失败曲`、`request_id=Some(rid)`、`error_revision`） | 状态转发 + ErrorSig 去重后发 1 条 | 1 条；`trackId=A` | 队列不变；不重试 |
| Prepared 失败且 Error 事件丢失/超时 | snapshot 已写 error/error_revision/status=Error | 快照对账用 error_revision 补偿发 1 条；若之前事件已发则跳过 | 1 条 | 同上 |
| Error 事件与快照对账竞争（任意先后） | — | 先到者插入 ErrorSig，后者跳过 | 恰 1 条 | — |
| Prepared 成功 → 最终 Playing | `on_prepared` 状态发布；可能 `buffering` | 仅转发状态；无成功事件 | 0 条 | — |
| 命令成功但 decoder 随后失败 | ④ 异步失败 | 错误事件/快照补偿；不重试 | 1 条 | EndedKey 不重复触发 |
| 错误清除后再次相同错误于新 revision | 新 error_revision | `ErrorSig` 不同 → 允许通知 | 1 条（新） | — |

#### 4.3.5 备选方案（保留说明，不采用）

- 备选 A（引擎新增 `AudioCommand::Restart`）可原子完成，但本设计**维持不新增 Restart 命令**，保留 `seek+play`（同一 `Some(rid)`）路径。
- 备选 B（仅日志不合成错误）不满足错误传递；不采用。

---

### 4.4 R-13：发送/关闭边界、done 语义、JoinHandle 策略与资源所有权（v3 统一）

#### 4.4.1 三类等待与调用方时间上界

| 等待类别 | 现状 | 设计 | 调用方等待上界 |
| --- | --- | --- | --- |
| ① 命令入队（send） | `cmd_tx.send` 无界（容量 64） | `send_timeout(COMMAND_SEND_TIMEOUT = 500 ms)`；超时返 `AudioError::internal("audio command channel is full")`；**shutdown 不经命令通道** | ≤ 500 ms |
| ② 命令 ack | `recv_timeout(5 s)`；超时后命令可能迟到执行 | 保留 `COMMAND_ACK_TIMEOUT = 5 s`；文档明确“ack 超时不取消命令、结果不确定” | ①+② ≤ 5.5 s（单次 `send_command`） |
| ③ 线程完成等待（done） | `shutdown_inner` 先无界 `send(Shutdown)` + ack 5 s，再 `control_done.recv_timeout(1500ms)` + `join()` | 共享 `shutdown_requested: Arc<AtomicBool>`；不下发普通命令；等待 `done` 通道 ≤ `AUDIO_CONTROL_SHUTDOWN_TIMEOUT = 2000 ms`（引擎） / `PLAYER_LOOP_SHUTDOWN_TIMEOUT = 6000 ms`（Player loop）；**不调用无超时 `join()`**（策略见 §4.4.2） | Player loop ≤ 6 s；engine ≤ 2 s；串联最坏 ≈ 8 s |

- **ack 超时/迟到执行**：`send_command` 可能返回 `AudioInternal` 而命令随后仍被执行；返回值不保证未执行。事件携带的 `request_id: Option` 可关联迟到结果。本阶段不引入取消 token。
- **调用方等待时间有界 ≠ 后台线程实际终止**（§4.4.5 明确）。

#### 4.4.2 统一策略：`done` 语义、JoinHandle 处置与 panic 诊断（全文档唯一策略）

**决策（唯一策略）**：

1. **`done` 语义 = 业务资源已释放完成**（不只是循环结束）。两个线程 closure 都遵循：
   ```rust
   let outcome = std::panic::catch_unwind(AssertUnwindSafe(move || {
       // 业务状态全部在闭包内创建/持有
       let mut state = ...;
       state.run(...);          // 引擎：内部执行 cleanup_shutdown()
       cleanup_best_effort(...); // 如需要
       drop(state);             // 显式释放 Arc/decoder/backend/handles 等全部业务资源
   }));
   let exit = match outcome {
       Ok(()) => LoopExit::Done,
       Err(payload) => {
           let msg = panic_message(payload);
           tracing::error!(panic = %msg, "player/audio loop thread panicked");
           LoopExit::Panicked(msg)
       }
   };
   let _ = done_tx.try_send(exit); // done 通道 bounded(1)
   ```
   - 业务状态在 `catch_unwind` 闭包内定义；正常或 panic unwind 都会在闭包返回前 `drop`；因此 **`done` 发出时业务资源已释放**。
   - **panic 诊断**：`catch_unwind` 捕获 panic，立即 `tracing::error!`（不依赖接收方）并通过 `LoopExit::Panicked(String)` 发送；即使接收方已超时丢弃，日志仍保留 panic 信息。默认 panic hook 仍输出到 stderr（测试可见）。
2. **禁止在 `done` 后同步调用无超时的 `join()`**。收到 `done`（`Done` 或 `Panicked`）后：
   - `Done`：业务资源已释放，仅剩 OS 线程栈回收；**直接 `drop(JoinHandle)`（不 join）**，让 OS 回收线程；不调用 `join()`，避免无界等待。
   - `Panicked(msg)`：`tracing::error!` 已在线程内记录 panic 信息；接收方收到 `LoopExit::Panicked` 后可再上报诊断/计数，然后 `drop(JoinHandle)`；不调用 `join()`。
   - **为什么安全**：done 在闭包 `drop(state)` 之后发送，资源不再由线程持有（除无业务含义的栈帧）；JoinHandle 丢弃不会泄露业务资源；不存在二次释放（见 §4.4.6）；线程很快返回。
3. **超时未收到 `done`**：
   - `warn!("... did not finish within {} ms; detaching", timeout)`，记录计数/诊断；**drop JoinHandle（detach）**；继续后续步骤（PlayerService 仍调用 `engine.shutdown()`）。
   - 残留线程以后退出/panic 时：其 `done_tx.try_send` 失败被忽略；panic 仍由 `catch_unwind` + `tracing::error!` 记录（panic hook 亦输出），不静默。
4. **JoinHandle 最终处置统一**：**所有路径（done 或 timeout）最终都是 `drop(JoinHandle)`，绝不调用 `join()`**。done 路径在业务资源已释放后丢弃；timeout 路径在告警后丢弃（detach）。本设计全文（含时序图、资源表、验收标准）统一采用该策略，不存在“收到 done 后 join()”的分支。
5. **`done` 通道错误**：`done_tx`/`control_done` 为 `bounded(1)`；接收方已丢弃（例如超时后 self 已释放）时 `try_send` 失败无害。控制线程若在 `catch_unwind` 之外（如栈溢出/abort）终止不会发送 done，调用方走超时分支并告警。

#### 4.4.3 引擎控制线程关闭流程

1. `AudioEngine::start_with_factory` 创建 `shutdown_requested: Arc<AtomicBool>`（保存在 `AudioEngine` 并传入 `ControlState`）。
2. `run()` 每轮顶部检查 `shutdown_requested.load(Acquire)`；`cmd_rx.recv_timeout(CONTROL_POLL_INTERVAL = 10 ms)` 醒来后若 flag 已置位或收到 `AudioCommand::Shutdown` 退出；在 handler 中阻塞时等待 handler 返回后立刻看到 flag，**不再消费通道积压命令**；退出前 `cleanup_shutdown()`（`engine.rs:552-558`：停解码、next_epoch、retire、关闭后端）。
3. closure 按 §4.4.2 统一结构：`state.run()` → `drop(state)` → `catch_unwind` 结果 → `LoopExit` → `control_done`。
4. `AudioEngine::shutdown_inner`：
   ```rust
   self.shutdown_requested.store(true, Ordering::Release);
   let _ = self.handle.try_nudge_shutdown(); // 可选非阻塞唤醒（try_send Shutdown，满/断忽略）
   match self.control_done.recv_timeout(AUDIO_CONTROL_SHUTDOWN_TIMEOUT) {
       Ok(LoopExit::Done) => { /* 资源已释放；drop JoinHandle，不 join */ }
       Ok(LoopExit::Panicked(msg)) => { tracing::error!(panic=%msg, "audio control thread panicked"); }
       Err(RecvTimeoutError::Timeout) => { warn!("audio control thread did not finish within ... ms; detaching"); }
       Err(RecvTimeoutError::Disconnected) => { warn!("audio control thread done channel disconnected"); }
   }
   let _ = self.control_join.take(); // 统一 drop JoinHandle（不 join）
   ```
   - `AudioEngine::shutdown(self)` 消费 self；`Drop for AudioEngine` 再次调用 `shutdown_inner` 时由 `control_join.is_none()`/`shutdown_started` 标志早退，清理只发生一次。
   - 不再通过命令通道发送 `Shutdown` 依赖通道空位（保留 `AudioCommand::Shutdown` 协议兼容；唤醒用 `try_send` 失败忽略）。

#### 4.4.4 PlayerService 关闭流程（与 TauriEventSink.close 时机）

```rust
pub fn shutdown(mut self) {
    self.shutdown_flag.store(true, Ordering::Release);
    let _ = self.handle.cmd_tx.try_send(PlayerCommand::Shutdown); // 非阻塞引导，满/断忽略
    self.sink.close(); // 立即取走并 drop AppHandle；此后残留 emit 为 no-op
    match self.loop_done.recv_timeout(PLAYER_LOOP_SHUTDOWN_TIMEOUT) {
        Ok(LoopExit::Done) => { /* 资源已释放 */ }
        Ok(LoopExit::Panicked(msg)) => { tracing::error!(panic=%msg, "player loop panicked"); }
        Err(Timeout) => { tracing::warn!(... "player loop did not finish ...; detaching"); }
        Err(Disconnected) => { tracing::warn!("player loop done channel disconnected"); }
    }
    let _ = self.join.take(); // 统一 drop JoinHandle（不 join）
    if let Some(engine) = self.engine.take() {
        engine.shutdown(); // 内部同样：flag + done 有界等待 + drop handle
    }
}
```

- **`TauriEventSink::close()` 调用时机与目的**：在置位 `shutdown_flag` / `try_send` 后、**等待 `loop_done` 之前**调用；`TauriEventSink` 内部为 `Mutex<Option<AppHandle>>`，`close()` 取走 `Option` 并 drop `AppHandle`；`emit()` 在 `None` 时直接 no-op。目的：正常与超时 detach 两种路径下都立即释放 `AppHandle`，避免残留线程长期持有 Tauri 句柄或在 runtime 关闭后继续 emit【运行时关闭后 emit 细节待源码验证】。PlayerService closure 使用 §4.4.2 统一 `catch_unwind` + drop state 再 done 结构。
- **PlayerService loop 循环检查**：`while !self.shutdown && !shutdown_flag.load(Acquire)`，每轮 drain/reconcile/recv_timeout；flag 置位后空闲 ≤200 ms 退出；在途命令等待最多 0.5 s send + 5 s ack。

#### 4.4.5 资源所有权与 detach 后的行为（v3 明确）

**正常 `LoopExit::Done` 路径**：

- Player loop closure 在发 done 前已 `drop(PlayerLoopState)`：释放 `Arc<dyn EngineControl>`（生产 `Arc<AudioEngineHandle>` 克隆）、`Receiver<AudioEvent>`、`Receiver<PlayerCommand>`、`Arc<Db>`、`QueueModel`、`Arc<dyn EventSink>`、`shutdown_flag` 克隆、`RecentEndedSet`/`RecentErrorSet`。
- `TauriEventSink.close()` 已在 shutdown 开头取走并 drop `AppHandle`。
- 引擎控制线程在发 `control_done` 前已 `drop(ControlState)`：decoder handle、`backend`（已 `close`）、`Arc<StreamShared>`、`snapshot` RwLock、diagnostics 等。
- JoinHandle 按 §4.4.2 被 drop（不 join），无业务资源残留。

**超时 detach 路径（仍有线程阻塞）**：

| 线程 | 仍持有的对象 | 后续行为与安全性 |
| --- | --- | --- |
| PlayerService 事件循环线程（`PlayerLoopState`） | `Arc<dyn EngineControl>`（`AudioEngineHandle` 克隆：`Sender<EngineMessage>`、`Arc<RwLock<snapshot>>`、`Arc<StreamShared>`、`Arc<SharedDiagnostics>`）；`Receiver<AudioEvent>`；`Receiver<PlayerCommand>`；`Arc<Db>`（SQLite 连接）；`QueueModel`；`Arc<dyn EventSink>`（`TauriEventSink` 已 close → 内部无 `AppHandle`）；recent 集合；`shutdown_flag` 克隆 | `shutdown_flag` 已 true；当前阻塞调用（DB 锁/引擎 ack `recv_timeout(5s)`/emit 已 no-op）返回后下一轮循环退出并 drop 这些对象。`Arc<Db>` 保活 SQLite（不悬空，关闭延后）。若线程长时间卡在 DB 锁，资源释放延后。 |
| AudioEngine 控制线程（若 2 s 超时 detach） | `ControlState`：decoder handle、backend（可能正在 OS open/close 中）、`Arc<StreamShared>`、`Arc<RwLock snapshot>`、diagnostics 等 | 阻塞的 OS/CPAL 调用返回后（或 400 ms recovery backoff 结束）继续 `cleanup_shutdown()`、drop state、发 control_done（接收端已丢则忽略）并退出；无二次关闭（仅自身负责 backend/decoder）。 |

**AudioEngine shutdown 后残留 `EngineControl` 调用**：

- `send_command`：控制线程已退出 → `cmd_tx.send_timeout` 立即 `Disconnected` → 返回 `AudioError::AudioInternal("audio control thread is not running")`；若控制线程 detach 但尚未退出，最多等待 `COMMAND_SEND_TIMEOUT(500ms) + COMMAND_ACK_TIMEOUT(5s)` 后返回 `AudioInternal`（可能迟到执行，但 shutdown flag 使控制线程处理完后退出；不会 panic）。**安全失败**。
- `snapshot()`：读 `Arc<RwLock>` 安全返回最后快照，不 panic；残留线程据此对账不会越界/悬空。
- `engine_events`：通道最终 `Disconnected`；`reconcile` 的 `snapshot()` 仍可读。
- `TauriEventSink.emit`：close 后 no-op，不触碰 Tauri句柄。
- **无资源悬空/无 double free**：所有共享对象为 `Arc`/channel/`Atomic`/`Mutex`，引用计数保活。

**重复 shutdown / 重复释放**：

- `PlayerService::shutdown(self)` 消费 self；`AppState::drop` 用 `Option::take()` 只取一次；不存在二次调用同一对象。若未来为 panic 路径添加 `Drop for PlayerService` 兜底，必须内部使用 `Option` 保证幂等并复用同一流程。
- `AudioEngine::shutdown(self)` 后 `Drop` 再调 `shutdown_inner`：通过 `control_join.is_none()`（或等价的 `shutdown_started` 标志）早退；`cleanup_shutdown` 只由控制线程执行一次；`control_done` 只发送一次；无重复 `close_backend`/decoder join。
- `PlayerLoopState`/`ControlState` 只被所属线程 drop 一次；detach 路径 drop JoinHandle 不触发线程第二次清理。
- 测试用 drop 探针/计数验证“done 先于资源 drop”被修复与上述幂等性（§8.1）。

**调用方等待有界 vs 后台线程真正终止**：

- 调用方在 `shutdown()` 的等待上界：Player loop ≤6 s 后若未 done 即 detach 并进入 engine 阶段；engine ≤2 s 后若未 done 即 detach 并返回；**总调用方返回上界约 8 s**（done 路径实际通常 <500 ms）。`done` 后不 join，所以不会出现额外无界 join。
- 若控制线程/Player loop 正阻塞在无超时的 OS 调用（CPAL 设备打开/关闭等）或长期 DB 锁，**后台线程实际终止时间无法从 Rust 层强制上界**；调用方已返回，残留线程在上述对象释放后最终退出；文档不得宣称“线程必然在 8 s 内终止”，只宣称“调用方等待有界 + 超时告警 + 残留对象明确”。

#### 4.4.6 关闭时序图（唯一版本，与正文一致）

```mermaid
sequenceDiagram
    participant App as AppState::drop
    participant P as PlayerService::shutdown
    participant L as PlayerService loop
    participant E as AudioEngine::shutdown
    participant C as AudioEngine control thread

    App->>P: shutdown()
    P->>P: shutdown_flag = true
    P->>L: try_send(Shutdown)（非阻塞，满忽略）
    P->>P: sink.close()：取走并 drop AppHandle（emit 变 no-op）
    alt loop 在 6s 内发 done
        L->>L: run() 返回 -> drop(state) -> catch_unwind 结果 -> done_tx.try_send(LoopExit)
        L-->>P: loop_done = Done / Panicked(msg)
        P->>P: 记录 panic（如有）；drop(JoinHandle)（不 join）
    else 6s 超时
        P->>P: warn；drop(JoinHandle)（detach）
        Note over L: 仍持有 EngineControl/Arc<Db> 等；flag=true，阻塞返回后自退（资源随后 drop）
    end
    P->>E: engine.shutdown()
    E->>E: shutdown_requested = true
    E->>C: try_nudge（可选，非阻塞）
    alt control 在 2s 内发 done
        C->>C: cleanup_shutdown -> drop(state) -> done_tx.try_send(LoopExit)
        C-->>E: control_done = Done / Panicked(msg)
        E->>E: 记录 panic（如有）；drop(JoinHandle)（不 join）
    else 2s 超时
        E->>E: warn；drop(JoinHandle)（detach）
        Note over C: OS 阻塞返回后 cleanup/drop(state) 并退出
    end
    App->>App: 继续退出
```

#### 4.4.7 被拒绝的备选

- **done 后同步 `join()`**：std `JoinHandle::join` 无超时；即使 done 表示资源已释放，线程退出调度不可控；与“调用方等待有界”冲突。统一采用 drop JoinHandle + catch_unwind 诊断，拒绝 join。
- **让 `shutdown()` 无限等待线程退出**：应用退出可能永久卡死；拒绝。
- **无条件 detach 隐藏资源释放**：本策略在 done 前显式 `drop(state)`，超时才告警 detach，不是无条件；拒绝无告警 detach。

---

## 5. IPC 契约变化评估（v3）

**Command 名称/入参/返回值不变**（R-01 仅线程模型变化；R-11/R-13 不新增命令；`PlayerStateView`/`QueueSnapshot` 结构不变）。事件与快照字段调整如下（实施时同步 `docs/M2C_IPC_CONTRACT.md`、`src/lib/types.ts`、`src/lib/ipc.ts`、`src/test/mockIpc.ts` 与测试）：

### 5.1 字段与语义

1. **`requestId: number | null`（`Option<u64>`）全链路统一**：
   - `EngineMessage.request_id: Option<u64>`；`AudioEventMeta.request_id: Option<u64>`；`PlaybackStateSnapshot.request_id: Option<u64>`；IPC JSON 为 `number | null`；**禁止 0 哨兵**（真实 id 从 1 递增，`null` 表示无/不可追溯）。
   - `player:*` 事件：`state`（snapshot 自带）、`track-ended`、`error`、`progress`、`device`、`underrun` 的 `requestId` 均为 `number | null`，语义严格按 §4.2.3：命令同步 `Some(cmd)`；epoch-origin 可追溯 `Some(origin)` 或不可唯一追溯 `null`；周期/系统/不可追溯 `null`。
   - 前端接收 `requestId` 仅用于关联展示/诊断追踪，**绝不作为全局事件新鲜度排序/丢弃依据**。
2. **`revision: number`**：全部事件载荷统一携带（`state` 已有；`progress`/`track-ended`/`error`/`device`/`underrun` 新增）。语义为“事件产生时最新状态快照版本（`publish_state` 版本）”，**不是事件序号**；同 `(epoch, revision)` 多事件合法（§4.2.4）。
3. **`PlaybackStateSnapshot`**：
   - `requestId: number | null`（产生该快照的来源命令/epoch-origin 或 null；`GetState`/命令 ack 不覆盖，不是查询 id）；
   - 新增 `errorRevision: number | null`（`error_revision: Option<u64>`，错误发生 revision；无错误/清除为 null；错误持续但无关状态发布时保持不变；与 `error` 成对出现）；
   - 其余字段不变。
4. **`player:track-ended`**：
   - 载荷：`{ trackId: string | null, epoch: number, revision: number, requestId: number | null, atUnixMs: number }`；
   - 正常由引擎事件转发；若事件丢失/超时，PlayerService 从权威 `Ended` 快照**补偿合成**同一事件格式（`trackId=snapshot.trackId`、`requestId=snapshot.requestId`、`revision=snapshot.revision`、`epoch=snapshot.epoch`）；`(epoch, trackId)` 幂等保证同一结束最多收到一次该事件。
5. **`player:error`**：
   - 载荷字段：`epoch: number`, `revision: number`, `requestId: number | null`, `trackId: string | null`, `code`, `message`, `retryable`, `details`, `atUnixMs`；
   - `trackId` 为错误产生时引擎捕获的曲目身份（可为 null：无活动曲目/系统错误）；PlayerService 不得用当前队列推断替换；
   - 同步命令失败由 PlayerService 根据命令 `Err` 发一条（`requestId=Some(命令 id)`，`trackId=snapshot.trackId`）；异步失败来自 critical `Error` 事件或快照补偿；有界去重集合保证同错误 occurrence 恰一条、真实新错误不被吞（§4.3.3）。
6. **`player:progress`**：`trackId/durationMs` 为事件产生时引擎捕获值（§4.2.9）；`requestId` 通常 `null`；`revision` 为产生时状态版本；同 `(epoch,revision)` 多个 tick 合法。
7. **`player:device`/`player:underrun`**：`epoch/revision/requestId` 按 meta（设备命令同步可 `Some`；异步恢复/欠载为 `null`）；`countDelta`/`deviceId`/`name` 不变。
8. **`Repeat::One` 自动重播**：不报伪成功；成功由 `player:state(playing)`/progress 观察；失败由恰一条 `player:error` + 引擎权威状态观察；不新增命令/错误码（复用 `AUDIO_*`/`Validation`/`DB_ERROR` 等既有 `ApiErrorCode`）。
9. **R-01/R-13**：无 IPC 字段变化；错误码沿用 `AUDIO_INTERNAL`（通道满/ack 超时）；文档明确“ack 超时不取消命令、结果不确定；调用方等待有界 ≠ 线程终止保证”。

### 5.2 前端分类新鲜度与处理规则（替代统一 `isStalePlaybackEvent` 单一用法）

| 事件 | 新鲜度/处理规则 | 同 `(epoch, revision)` 多事件 |
| --- | --- | --- |
| `player:state` | 接受条件：`epoch > known.epoch` 或（`epoch == known.epoch && revision > known.revision`）；否则忽略（同版本/旧版本忽略）；更新 `known=(epoch,revision)` | 每个 revision 仅一个状态；重复忽略 |
| `player:progress` | 只拒绝旧状态上下文：`epoch < known.epoch` 或（同 epoch 且 `revision < known.revision`）；**不因 revision 相等丢弃**；使用 `atUnixMs/positionMs` 插值（若乱序可按 `atUnixMs` 忽略更旧 tick） | 合法：多个 tick 共享同一 `(epoch,revision)` |
| `player:track-ended` | 若 `epoch < known.epoch` 忽略（旧曲结束不污染新曲）；否则处理一次（后端已保证同一 `(epoch,trackId)` 至多一次，前端仍应幂等） | 同版本一个结束事件 |
| `player:error` | **不按 revision 丢弃**；`epoch < known.epoch` 时不展示为当前曲目错误、不污染当前 UI 错误状态（可记入诊断日志）；`epoch == known.epoch` 时按事件自身 `trackId` 归属，不强行挂到当前队列曲目；相同 `ErrorSig` 幂等展示 | 允许不同错误同版本并存；相同错误后端已去重，前端幂等 |
| `player:device` | 不按 revision 丢弃；按到达顺序应用最新设备（设备变化可无状态发布） | 同版本多次按到达顺序后者生效 |
| `player:underrun` | 不按 revision 丢弃；累加 `countDelta` | 同版本多条按到达顺序累加 |

- `requestId` 在载荷中保留用于关联/调试；前端不以其排序/丢弃。
- 更新 `isStalePlaybackEvent` 为**仅状态新鲜度**函数（state 用 `(epoch,revision)` 严格大于；进度用旧上下文拒绝规则），另在状态层实现上述分类处理与测试；不得用“丢弃所有旧事件”掩盖后端归因问题。
- **不引入 `eventSeq`**（理由见 §4.2.4）；若未来有总序/回放需求再单独设计。

---

## 6. 命令与事件时序图（汇总）

> 事件来源、TrackEnded 补偿、Error 晚到、关闭时序分别见 §4.2.10、§4.2.6、§4.2.7、§4.4.6；此处补充 R-01 与 Repeat::One/错误去重汇总。

### 6.1 R-01：异步 Command offload 与桌面探针

```mermaid
sequenceDiagram
    participant W as WebView 页面
    participant T as Tauri 运行时
    participant C as async player_* Command
    participant B as spawn_blocking 线程
    participant P as PlayerService 事件循环
    participant E as AudioEngine

    W->>T: invoke("player_play")
    T->>C: 在异步运行时执行 async fn
    C->>C: 提取 PlayerServiceHandle（clone）
    C->>B: tauri::async_runtime::spawn_blocking(move || handle.play())
    Note over W,T: 主线程与 async worker 不被阻塞
    B->>P: dispatch(PlayerCommand::Play)（send_timeout 500ms）
    P->>E: send_command(Play, Some(request_id))
    E-->>P: ack
    P-->>B: reply (PlaybackStateSnapshot)
    B-->>C: ApiResult
    C-->>T: reply
    T-->>W: Promise resolve
    Note over W: 并发运行 WebView 心跳 + IPC 探针（§8.4）；<br/>记录 rAF/setInterval 间隔、探针延迟、命令耗时
```

### 6.2 R-11：Repeat::One 自动重播（Option request_id + 错误去重/补偿）

```mermaid
sequenceDiagram
    participant E as AudioEngine
    participant CH as event channel
    participant P as PlayerService
    participant FE as 前端

    E-->>P: TrackEnded{meta{epoch=E1, rev=R1, request_id=Some(1)}, trackId=A}
    P-->>FE: player:track-ended{epoch=E1, revision=R1, requestId=1, trackId=A}
    P->>P: Repeat::One -> rid=next_request_id()=Some(4)
    P->>E: seek_with_id(0, Some(4))
    alt seek Err(e)
        E-->>P: Err(e)（同步失败：引擎不发 Error 事件）
        P->>P: ErrorSig(epoch, rev=snapshot.errorRevision/rev, code, msg) 检查；发唯一 player:error{requestId=Some(4), trackId=snapshot.trackId}
        Note over P: 不调用 play；不推进队列；不伪造成功
        P-->>FE: player:error / player:state（引擎权威状态）
    else seek Ok
        E->>E: epoch=E2, epoch_origin_request_id=Some(4); StateChanged(Seeking, request_id=Some(4))
        P->>E: play_with_id(Some(4))（同 rid，不触发 intent override）
        alt play Err(e)
            E-->>P: Err(e)
            P-->>FE: player:error{requestId=Some(4)}（恰一条）
        else play Ok
            E->>E: on_prepared -> StateChanged(Playing, epoch=E2, request_id=Some(4))
            P-->>FE: player:state(playing, epoch=E2, revision, requestId=4)
            Note over E: 若 on_decoder_failed：写 snapshot(error, error_revision) + StateChanged(Error) + critical Error（trackId=A, request_id=Some(4)）
            E-->>CH: StateChanged(Error) / Error（可能丢失）
            P->>P: 事件与快照对账共用 ErrorSig(epoch,error_revision,code,msg)；RecentErrorSet 去重 → 恰 1 条 player:error
            P-->>FE: player:error{epoch, revision=errorRevision, requestId=4, trackId=A}
        end
    end
```

### 6.3 Error 事件 / 快照补偿去重流程

```mermaid
flowchart TD
    A[错误发生: 引擎 enter_error/异步故障] --> B[引擎设置 error + error_revision<br/>publish_state 写 snapshot]
    B --> C{错误来源?}
    C -->|异步: decoder/stream/device| D[emit critical Error<br/>meta.request_id 可追溯或 null<br/>track_id 产生时捕获]
    C -->|同步命令失败| E[不 emit Error; reply Err<br/>PlayerService 由 Err 合成一次]
    D --> F[PlayerService 计算 ErrorSig<br/>epoch, revision=meta.revision, code, message]
    E --> G{snapshot.error 已发布?}
    G -->|是: 使用 errorRevision 的 ErrorSig| F
    G -->|否: 纯校验/解析错误| H[RecentCommandErrorSet(request_id,code,msg)<br/>发一次 player:error]
    F --> I{RecentErrorSet.mark_if_new?}
    I -->|false 已通知| J[跳过, 不重复]
    I -->|true 新| K[转发/合成 player:error<br/>trackId=事件/snapshot 产生时值]
    K --> L[快照对账: snapshot.error Some<br/>用 errorRevision 构造同 ErrorSig]
    L --> M{已在集合?}
    M -->|是| N[跳过]
    M -->|否| O[补偿合成 player:error 一次<br/>并记录]
    O --> P[迟到的 Error 事件到达: 同 ErrorSig 已在集合 → 跳过]
```

---

## 7. 修改文件清单（预计，实施阶段）

| 文件 | 变更内容 | 对应问题 |
| --- | --- | --- |
| `crates/lyrion-audio/src/engine.rs` | `AudioEventMeta{epoch,revision,request_id: Option<u64>}` + `AudioEvent{meta,kind}`；`Error{error, track_id}`、`PositionTick{track_id,duration_ms}`；`EngineMessage.request_id: Option<u64>` + `send_command(cmd, Option<u64>)`（既有方法委托 None）；`ControlState` `active_request_id: Option`、`epoch_origin_request_id: Option`、`epoch_intent_overridden`、`error_revision: Option`（+ 全部 error 赋值点维护）、`last_command_id: Option`（仅诊断）；按 §4.2.3 更新全部 emit 点；`on_decoder_failed` bump 前捕获失败 epoch origin；同步命令失败不 emit Error；critical `send_timeout`/lossy `try_send` + 计数；`PositionTick` 捕获 trackId/duration；`send_command` `send_timeout`；`shutdown_requested` 标志 + 循环检查；线程 closure `catch_unwind` + drop state + `LoopExit` done；`shutdown_inner` 统一策略（不 join、drop JoinHandle）；`cleanup_shutdown` 保持一次；**不触碰 `stream.rs`** | R-02、R-03、R-11、R-13、R-05 |
| `crates/lyrion-audio/src/engine_tests.rs`（及 `testing.rs` 若需） | 更新事件构造/匹配；新增 provenance、TrackEnded 丢失/晚到/重复、Error track_id/去重/跨 epoch、Option request_id、critical/lossy、shutdown/done/panic/资源释放顺序测试；既有测试回归 | R-02、R-03、R-11、R-13 |
| `crates/lyrion-audio/src/decoder.rs` | 不修改（DecoderEvent 仍由控制线程 epoch 校验） | — |
| `crates/lyrion-core/src/types.rs` | `PlaybackStateSnapshot.request_id: Option<u64>`；新增 `error_revision: Option<u64>`；纯 DTO 变更，不改 DB Schema | IPC 契约 |
| `src-tauri/src/player/service.rs` | `EngineControl` 方法接收 `Option<u64>` 并传递；删除 `epoch_owners`/消费时归因/`with_request_id` 覆写；事件按 meta/track_id 转发；`RecentEndedSet`（容量 64）+ EndedKey + `reconcile_snapshot()`（state/error/TrackEnded 补偿，含合成 track-ended）；`RecentErrorSet`（容量 128，ErrorSig=(epoch,revision=errorRevision,code,message)）+ `RecentCommandErrorSet`；同步命令 Err 唯一错误合成；Repeat::One 显式 Result/错误；`GetState` 透传；`TauriEventSink` `Mutex<Option<AppHandle>>` + `close()`；closure `catch_unwind` + drop state + `LoopExit`；shutdown 统一 drop JoinHandle 不 join | R-02、R-03、R-11、R-13 |
| `src-tauri/src/lib.rs` | `run_blocking` helper；全部 command 改 `async fn`（player_*、list_output_devices、app_bootstrap、diagnostics_get、settings_get、library_list_roots、providers_list）；`State` owned 提取；`diagnostics_get` 合并一次 `get_state()` | R-01 |
| `src/lib/types.ts` | `PlaybackStateSnapshot.requestId: number | null`、`errorRevision: number | null`；所有事件 `requestId: number | null`、`revision: number`；`player:error.trackId: string | null` | IPC 契约 |
| `src/lib/ipc.ts` / `src/lib/ipc.test.ts` | `isStalePlaybackEvent` 改为状态 `(epoch,revision)` 严格新鲜度；按 §5.2 分类处理规则更新测试/说明；订阅接口保持 6 类 | 前端新鲜度 |
| `src/test/mockIpc.ts` | mock 事件载荷补 `revision`/nullable `requestId`/`trackId`/`errorRevision` | 测试 |
| `src-tauri/Cargo.toml` | 无新增依赖（tauri 提供 async_runtime；tokio 已在依赖；catch_unwind/VecDeque/HashSet 为 std） | — |
| `crates/lyrion-audio/src/stream.rs` | **不修改**（M2-B.1 实时回调核心）；仅回归测试与 diff 审查 | 约束 |
| 文档 | `docs/M2C_IPC_CONTRACT.md`、`docs/M2C_STATE_MACHINE.md`、`docs/M2C_OPEN_DECISIONS.md`、`docs/M2C2_DESKTOP_SMOKE_TEST_PLAN.md`（实施阶段更新）、`docs/M2C3_CHANGELOG.md`、`docs/M2C3_REPORT.md`；**本轮仅修改 `docs/M2C3_DESIGN.md`** | 文档 |

> 注：本设计保留 `Repeat::One` 的 seek+play 路径，不新增 `AudioCommand::Restart`；不引入 `eventSeq`；无新增第三方依赖。

---

## 8. 测试方案（必须新增/调整）

### 8.1 单元测试

1. **R-01 helper / 命令逻辑**：
   - `run_blocking` 在非调用线程执行（`ThreadId` 对比）；Ok/Err 透传；JoinError → `ApiError::INTERNAL`；
   - 提取 `app_bootstrap`/`diagnostics_get` 纯逻辑可测函数；断言 `diagnostics_get` 只调用一次 `get_state()`；
   - 静态检查：`#[tauri::command] async fn` 内不得直接阻塞调用 `handle.*`/`db.*`（须在 `run_blocking` 闭包内）。
2. **R-02/R-03 事件来源与 `Option<u64>`（`engine_tests.rs`）**：
   - 同步命令事件 `meta.request_id == Some(传入 id)`；`snapshot.request_id == meta.request_id`；
   - 周期/系统事件 `request_id == None`：`PositionTick`、`Underrun`、异步 `DeviceChanged`、流/恢复 `Error`、缓冲恢复 `StateChanged`；
   - epoch-origin：Load/Seek 后 `on_prepared`、`on_decoder_failed`、`TrackEnded` 的 `request_id == Some(epoch origin)`；不同 requestId 覆盖延迟意图 → `on_prepared` 的 `StateChanged.request_id == None`；同 requestId（seek+play 自动重播）不置 override；
   - `EngineMessage.request_id`/`send_command(..., Option<u64>)` 透传；`None` 不转成 0；既有便捷方法默认 `None`；所有事件/快照/IPC 转换路径无 0 哨兵；
   - `Error`/`DeviceChanged`/`Underrun` 产生时真实 epoch；`on_decoder_failed` bump 前捕获 origin；`PositionTick` 捕获 trackId/duration；
   - `error_revision` 维护：错误首次发布设置；无关 `publish_state` 携带旧 error 时保持不变；error 清除变 None；新错误新 revision；
   - critical `send_timeout` 与 lossy `try_send` 满通道行为与计数；
   - 同 `(epoch, revision)` 多 tick/underrun/device 合法并存，revision 不因非状态事件递增。
3. **TrackEnded 补偿与幂等（确定性测试，FakeEngine 支持指定 snapshot 与事件投放）**：
   - 正常送达 → `player:track-ended` 1 次、队列推进 1 次；
   - TrackEnded 丢失（不注入事件）→ 下一轮 `reconcile_snapshot()` 从 `snapshot.status=Ended` 发现，合成 track-ended 1 次、推进 1 次；
   - 快照先于事件被观察到 → 对账先处理；随后迟到 TrackEnded 被 epoch/集合忽略；
   - TrackEnded 先到、对账重复观察 Ended → `RecentEndedSet` 阻止第二次；
   - 重复同一 TrackEnded 事件 → 仅一次；
   - 旧 epoch TrackEnded 晚到（当前 snapshot.epoch 已增）→ 忽略；即使 `RecentEndedSet` 已淘汰该旧键仍被 epoch 守卫阻止；
   - 集合容量 64 FIFO 淘汰行为；跨 epoch 保留/淘汰边界；
   - **Repeat/Shuffle/队列矩阵**（正常与丢失两条路径分别测）：空队列/`current_index=None`、单曲队列、多曲非末尾、多曲末尾 × `Repeat::Off/All/One` + `shuffle on/off`；断言 `next` 最多一次、`Repeat::One` 走 seek+play 且仅一次、单曲 All 重载同曲新 epoch、空队列不推进；
   - 自动推进解析/加载失败：EndedKey 已消费 → 不重复 Next/不重复错误风暴；
   - 用户命令（Next/Load/Stop/Seek）在 Ended 后、对账前使 epoch 前进 → 旧 Ended 不再触发自动推进（不双 Next）；
   - 仅 `SetRepeat/SetShuffle` 不改变 epoch → 下轮对账仍按最新 repeat/shuffle 决策一次。
4. **R-11 Error 来源身份与去重（`service.rs` + `engine_tests.rs`）**：
   - 引擎 Error 产生时捕获 `track_id`：Load 失败=目标曲；Seek/解码失败=当前曲；Idle 无活动曲目= None；
   - **A 曲目解码失败 → 切到 B → A 的 Error 晚到**：`player:error` 保留 `trackId=A`、`epoch=E_A`、`revision=errorRev_A`；PlayerService 不使用队列 B 填充；快照对账不接受旧 epoch A 状态覆盖 B；前端 `epoch < knownEpoch` 不污染 B UI；
   - 无活动曲目设备错误：`trackId=null`、`requestId=null`、`epoch/revision` 为产生时；
   - Error 重复到达（同 ErrorSig）→ 仅 1 条；
   - Error 事件丢失（不注入）但 snapshot.error/error_revision 存在 → 对账补偿恰 1 条；
   - 事件与快照先后任意顺序/竞争 → 恰 1 条；
   - 同错误在**新 error_revision** 再次发生 → 允许再次通知；快照仅携带旧 error 经无关 revision → 不重复；error 清除后再次出现 → 通知；
   - 跨 epoch 相同 code/message → ErrorSig 不同；旧 epoch 错误不污染新 epoch；
   - 有界 `RecentErrorSet` 容量 128 FIFO 淘汰：插入第 129 条淘汰最旧；已淘汰签名再次出现按新错误处理（受 epoch/error_revision 约束）；真实新错误不被吞；
   - 同步命令失败：引擎不 emit Error 事件；PlayerService 由 Err 发 1 条；若引擎同时发布 snapshot.error 则签名匹配快照对账不重复；纯校验/解析失败（无 snapshot error）不同 request_id 的相同错误各自通知；同一 request_id 防重复；
   - `Repeat::One` 全路径：seek Err（不 play、不推进、1 条 error、trackId 正确）、play Err、Prepared 失败（事件到达/丢失补偿/重复/先后顺序）、成功路径 `Ended→Seeking→Playing` 且 requestId 一致。
5. **R-13 关闭与资源所有权（`engine_tests.rs` + `service.rs`）**：
   - 满通道（64）+ 控制线程阻塞：`send_command` 在 `COMMAND_SEND_TIMEOUT` 内返回 `AudioInternal`；
   - ack 超时返回 `AudioInternal`（可测试缩短常量）；迟到事件保留原 meta；
   - 满通道/阻塞下 `shutdown` 在 `AUDIO_CONTROL_SHUTDOWN_TIMEOUT + margin` 内返回并 warn；释放后线程最终退出；
   - 空闲 shutdown 快速完成；**done-after-drop 顺序**：drop 探针/弱引用计数断言收到 `LoopExit::Done` 时 `ControlState`/`PlayerLoopState` 已 drop；
   - **不调用 join**：验证 done 后 JoinHandle 被 drop；线程正常返回；不阻塞调用方；
   - **panic 诊断**：测试 fake loop panic → `catch_unwind` 捕获、`LoopExit::Panicked(msg)` 发送且 `tracing::error!` 记录；状态 drop；不依赖 join；
   - 超时 detach：用阻塞 fake 引擎/DB 卡住循环，`shutdown` 在 6 s/2 s 界内返回并 warn；释放后残留线程退出、对象 drop；`AudioEngine` 控制线程 detach 同理；
   - `AudioEngine::shutdown` 后残留 `EngineControl`：`send_command` 返回 `Disconnected`/`AudioInternal` 而非 panic；`snapshot()` 可读；`emit` 经 close 后 no-op；
   - 重复 shutdown/释放：`AudioEngine` `shutdown` + Drop 二次调用早退；`cleanup_shutdown` 仅一次（计数）；`PlayerService` 通过 `AppState Option::take` 仅一次；无 double free；
   - `TauriEventSink.close()` 在 shutdown 开始时取走 `AppHandle`（测试 sink 断言 `emit` no-op 与 `AppHandle` drop 探针）。
6. **前端（`ipc.test.ts`）**：
   - 新载荷类型：`requestId: number | null`、`revision`、`errorRevision`、`trackId: string | null`；
   - `player:state` 只接受更大 `(epoch,revision)`；同版本/旧版本忽略；
   - `player:progress` 同 `(epoch,revision)` 多条接受；旧 revision（< known）拒绝；`atUnixMs` 插值；
   - `player:error`/`device`/`underrun` 不按 revision 丢弃；device 后者覆盖；underrun 累加；error 幂等；旧 epoch error 不污染当前曲 UI；
   - `player:track-ended` 旧 epoch 忽略；同 epoch 处理一次；
   - 6 类事件订阅/取消订阅回归；`requestId` 不参与新鲜度丢弃。

### 8.2 竞态 / 时序确定性测试

- **连续 Load → Play → SetVolume → TrackEnded**：断言 state 事件 requestId 依次为 1/2/3；ticks 为 `null`；TrackEnded 为 1（epoch origin），不是 3；revision 变化符合状态发布；
- **旧事件交错**：命令前/中/后注入旧 meta 事件（state/progress/error/track-ended），断言 PlayerService 不改写 meta/track_id，不出现旧 epoch 新 requestId 或周期事件非 null；
- **TrackEnded 丢失/补偿/晚到/重复**：见 §8.1.3；额外测对账与事件并发交错（在 drain 与 reconcile 之间插入快照变化）；
- **Error 事件与快照补偿竞争**：Error 先于/晚于 reconcile、Error 重复、Error 丢失、跨 epoch 晚到；恰一条错误且 trackId 正确；
- **关闭竞态**：满通道 + 在途命令 + 事件持续产生时触发 PlayerService/engine shutdown；断言调用方上界、done 顺序、无 join、超时仅 detach+warn、残留调用安全失败、幂等；
- **Repeat::One 与并发命令**：重播 seek/play 失败/成功同时插入用户命令，断言旧重播事件不标新 id、EndedKey 不重复推进。

### 8.3 集成测试（Rust，真实引擎控制逻辑/假 backend）

- `PlayerService` + 真实 `AudioEngine`（假 backend）驱动 `set_queue → next/previous → repeat one → ended`；验证 `Ended → Seeking → Playing` 延迟目标、Prepared 失败→Error/error_revision、共享 Some(request_id) 传递、EndedKey 幂等；
- 验证 `EngineControl` 生产适配层 Option request_id 透传；`GetState` 透传快照（request_id Option）；
- 验证快照对账（状态/错误/结束）与事件转发协作；`stream.rs` 零改动且回调安全测试全部通过。

### 8.4 真实 Tauri 桌面验证（R-01 必测；不可用单测替代）

**原则**：`run_blocking` 单测只证明闭包在线程池执行，不能证明 Tauri 主线程/UI 不阻塞；必须真实桌面测量并保存原始数据。

**环境/探针**（临时 dev 测试页，不进入生产 UI、不提交）：

1. 沿用 `M2C2_DESKTOP_SMOKE_TEST_PLAN.md` 的 `LYRION_DATA_DIR` 隔离、预置曲库、临时 `smoke.html`/`src/dev/playerSmoke.ts`。
2. 页面内置三类探针同时运行：
   - **WebView 心跳**：`requestAnimationFrame` 间隔 + `setInterval(20ms)` 实际间隔；记录 max/p95 与时间戳、当时命令；
   - **并发 IPC 探针**：每 25–50 ms 调用轻量只读命令（`settings_get` 或 `player_get_state`），记录响应延迟/缺失窗口；
   - **命令计时**：每次 `await ipc.*` 的 `performance.now()` 耗时、结果/错误、并发数。
   - 可选主线程探针：若源码确认存在必须经 Tauri 主线程的 API（如窗口设置），以其延迟作为主线程活性证据；未确认前不得宣称有效【待源码验证】。
3. **覆盖范围（逐类执行并记录）**：全部 `player_*` 命令、`app_bootstrap`、`diagnostics_get`、`player_list_output_devices`、DB 查询命令（`settings_get`/`library_list_roots`/`providers_list`）。
4. **执行模式（每类）**：空闲 5 s 基线；单命令连续 N=20；并发突发 8–16 个混合命令；慢操作压力（`player_set_queue` 传 1000–2000 个重复有效 trackIds 放大 DB 解析；并发 8 个慢命令测 `spawn_blocking` 池）；每个场景重复 3 次，记录 OS/CPU/内存/WebView2 版本。
5. **判定（阈值在实测基线后校准并写入报告，本阶段不宣称已通过）**：命令执行期间 WebView 心跳最大 gap ≤ 基线 + 50 ms（或 ≤100 ms）；IPC 探针 p95 ≤100 ms、max ≤300 ms；并发慢命令期间独立只读命令仍响应（无池饥饿）；与修复前 `d23c79d` 基线相同场景对比，若修复前存在明显阻塞 gap 而修复后消失，作为 R-01 实测证据；任一家族出现主线程阻塞特征或饥饿则 R-01 不通过。
6. **其他桌面验收**：TrackEnded 正常/丢失补偿（真实曲目结束、关闭/阻塞事件路径难以直接注入，至少验证正常结束+重复触发保护）；A 曲目失败（缺失/损坏文件）切到 B 后错误 trackId 仍为 A；Repeat::One 成功与失败（损坏/不支持 seek 文件）；正常/强制/并发退出及 detach 警告观察；音量/静音重启持久化；6 类事件订阅/取消订阅。**未执行前一律标记“尚未验证”。**

---

## 9. 回归测试范围

- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`cargo check --workspace`
- `npx tsc --noEmit`、`npm test -- --run`、`npm run build`
- 许可证：`node scripts/check-licenses.mjs`、`node scripts/check-rust-licenses.mjs`、`cargo deny check licenses`、`cargo deny check bans`；`cargo audit`
- 既有 M2-C/M2-C.1：队列（set_queue/next/prev/repeat/shuffle/load 单曲/自动续播）、音量/静音持久化与失败回滚、PlayerService 正常/满通道关闭、前端 6 类订阅/取消订阅/旧事件过滤
- 新契约：Option requestId 全链路、revision 能力边界/同版本多事件、error_revision/ErrorSig/RecentErrorSet、TrackEnded 补偿幂等、Repeat::One 全路径、R-13 done/JoinHandle/panic/detach 资源
- 确认 `crates/lyrion-audio/src/stream.rs` 无改动及 M2-B.1 回调安全测试全部通过
- 真实 Tauri 桌面验证（§8.4 + `M2C2_DESKTOP_SMOKE_TEST_PLAN.md`）结果与证据归档

---

## 10. 风险与迁移步骤

### 10.1 风险与边界

| 风险 | 影响 | 缓解/验证 |
| --- | --- | --- |
| `AudioEvent` 公开类型/envelope 与 `Error` 字段变更 | 引擎测试与 `src-tauri` 消费方需同步修改 | workspace 一次性迁移；编译期强制所有 match；不保留双路径 |
| `requestId: Option<u64>` / `errorRevision` DTO 变更 | core DTO/前端类型/测试/契约多文件迁移 | 全量更新 types/mock/测试；禁止 0 哨兵；契约示例同步 |
| `revision` 被误当事件序号 | 前端错误丢弃同版本 progress/device/underrun | §4.2.4/§5.2 分类规则 + 前端测试；不引入 eventSeq 的理由明确 |
| TrackEnded 补偿对账循环依赖 snapshot 轮询频率（≤200ms） | 事件丢失后自动续播最多延迟约 200ms；引擎完全卡死时无法发现 | 明确 200ms tick 延迟为可接受设计；引擎控制线程若死锁则无法补偿（列为限制）；不依赖事件送达 |
| `EndedKey` 集合容量 64 / `RecentErrorSet` 容量 128 | 极端大量结束/错误后旧条目淘汰 | FIFO 淘汰 + 旧 epoch 守卫 + error_revision/epoch 守卫；内存有界；测试淘汰边界 |
| `error_revision` 维护遗漏（某 error 设置/清除路径未同步） | 快照错误签名错误导致重复/漏报 | §2.5【待源码验证】实施前审计所有 `self.error` 赋值点；单元测试覆盖每条路径；回退方案见 §4.3.3 |
| Idle/Stopped 流故障无 snapshot.error 变化 | 该分支 Error 事件丢失后快照对账无法发现 | 设计要求该分支写 error/error_revision 并 publish_state；【待源码验证】实施前审计；critical send_timeout 降低概率 |
| critical `send_timeout` 短暂阻塞控制线程（100–200 ms） | 通道满时延迟命令/关闭 | 有界且仅 critical；计数/告警；不触碰实时回调；测试满通道 |
| `on_decoder_failed` bump 后 epoch 与失败 origin 语义 | 归因/error_revision/快照 epoch 不一致风险 | bump 前捕获 origin；测试锁定；【待源码验证】 |
| `RecentErrorSet`/`RecentEndedSet`/对账逻辑复杂 | 重复或漏发 | 确定性测试覆盖全部场景矩阵；去重先插入后发送语义明确 |
| 同步命令失败不 emit Error 事件 | 既有引擎测试/消费者预期变化 | 同步更新测试/契约；PlayerService 统一从 Err 合成；防重复测试 |
| `done` 后不 join 的假设：done 在 drop(state) 后发送、线程随后返回 | 若 drop(state) 本身阻塞（如 backend close 在 OS 调用中），done 延后 → 走超时 detach | cleanup_shutdown 在 drop 前执行并可能阻塞（OS）；超时分支 warn/detach；不宣称线程终止有界 |
| `catch_unwind` 捕获 panic 依赖 `AssertUnwindSafe` | 理论上下文中不健全状态被观察；但状态随即 drop | 闭包内状态在 catch 后不再使用；panic 日志/`LoopExit::Panicked`；【待源码验证（测试）】 |
| 超时 detach 线程持有 `Arc<Db>`、`Arc<EngineControl>`、sink 等 | 资源释放延后；DB 连接保持 | `TauriEventSink.close()` 立即释放 AppHandle；Arc 保活不悬空；残留 EngineControl 安全失败；调用方上界 ≠ 线程终止 |
| `AppHandle` 在 runtime 关闭后 emit 行为未知 | 若未 close 可能错误/阻塞 | shutdown 开头立即 `sink.close()` 后 emit no-op；细节【待源码验证】 |
| OS 阻塞调用（CPAL 打开/关闭等）不可中断 | 控制线程 detach 后可能延迟退出 | 调用方 2 s 有界返回 + warn；文档明确限制；桌面退出实测记录 |
| `spawn_blocking` 池压力 | 极端并发慢命令排队 | §8.4 并发压测；命令超时；不新增依赖 |
| 误触 M2-B.1 回调核心 | 实时安全验收风险 | `stream.rs` 零改动；diff + 回调安全测试回归；仅控制线程改动 |

### 10.2 实施步骤与每步验收标准（保留 A→F 顺序并细化）

1. **阶段 A：引擎事件来源/错误/结束/发送关闭基础（R-02/R-03/R-11 基础 + R-13 引擎侧）**
   - 内容：`AudioEventMeta{epoch,revision,request_id: Option<u64>}`/`AudioEventKind`（Error track_id、PositionTick trackId/duration）；`EngineMessage.request_id: Option<u64>`/`send_command`；`ControlState` `active_request_id: Option`、`epoch_origin_request_id: Option`、`epoch_intent_overridden`、`error_revision`、`last_command_id` 诊断；按 §4.2.3 更新 emit 点；同步失败不 emit Error；critical `send_timeout`/lossy `try_send` + 计数；`send_timeout` 入队；`shutdown_requested` 标志、closure `catch_unwind` + drop state + `LoopExit` done、`shutdown_inner` 统一不 join/drop handle；`cleanup_shutdown` 一次。
   - **验收标准**：`cargo test -p lyrion-audio` 全部通过（含既有回调安全测试）；新增 provenance/Option requestId/error_revision/critical-lossy/done-after-drop/panic/满通道 shutdown 测试通过；`stream.rs` 在 `git diff` 中无改动；无 `0` 哨兵路径（grep/测试）。
2. **阶段 B：PlayerService 来源/补偿/错误去重 + core DTO + 前端契约（R-02/R-03/R-11 基础）**
   - 内容：删除 `epoch_owners`/消费时归因/`with_request_id`；`EngineControl` Option request_id；事件按 meta/track_id 转发；`RecentEndedSet` + `reconcile_snapshot()`（state/error/TrackEnded 补偿 + 合成 track-ended）；`RecentErrorSet`/`RecentCommandErrorSet`；同步命令 Err 唯一错误；`lyrion-core` `request_id: Option`、`error_revision`；前端 types/ipc 分类新鲜度/mock/测试；更新 IPC 契约文档。
   - **验收标准**：`cargo test -p lyrion` 新增 TrackEnded 丢失/晚到/重复/旧 epoch、Error A→B 晚到/无活动曲目/丢失补偿/重复/跨 epoch、连续 Load→Play→SetVolume→TrackEnded 测试通过；`npx tsc --noEmit`、`npm test -- --run` 通过；无 `epoch_owners`/消费时归因残留；契约文档与代码一致。
3. **阶段 C：Repeat::One 显式错误语义（R-11）**
   - 内容：`handle_repeat_one_replay` Result 处理、共享 `Some(rid)`、失败不报成功、错误合成/去重、Prepared 失败/丢失补偿、EndedKey 不重复触发；保留 seek+play 不新增 Restart。
   - **验收标准**：seek Err/play Err/Prepared 失败（事件到达/丢失/重复）/成功路径测试全过；恰一条 `player:error` 且 `trackId` 正确；无伪成功/无自动重试；队列 `currentIndex` 不变。
4. **阶段 D：R-13 关闭与资源所有权收口（PlayerService 侧）**
   - 内容：`PlayerService::shutdown` 统一流程（flag、try_send、`sink.close()`、done 等待、drop JoinHandle 不 join、engine shutdown）；closure `catch_unwind`+drop state+LoopExit；`TauriEventSink::close()`；常量/文档上界统一。
   - **验收标准**：满通道/在途命令/超时 detach/正常 done/panic 捕获/drop-after-done/残留 EngineControl 安全失败/重复 shutdown 测试通过；调用方返回上界测试（正常 <2s、满通道/阻塞 ≤ 界）通过；全文档/代码无 join-after-done 表述。
5. **阶段 E：R-01 Tauri 异步命令**
   - 内容：`run_blocking`；全部 command 改 `async fn`（player_*、list_output_devices、app_bootstrap、diagnostics_get、settings_get、library_list_roots、providers_list）；`State` owned 提取；`diagnostics_get` 合并一次 `get_state()`。
   - **验收标准**：helper/命令逻辑单元测试通过；静态检查无 async 命令内直接阻塞；`cargo fmt/clippy/test/check` + 前端 `tsc/test/build` 全过；许可证/audit 全过；更新 changelog/report。
6. **阶段 F：真实 Tauri 桌面验证与最终验收**
   - 内容：执行 §8.4 探针与覆盖矩阵 + `M2C2_DESKTOP_SMOKE_TEST_PLAN.md` 11 项 + TrackEnded/Error/RepeatOne/R-13 桌面专项；记录原始数据与未验证项；CI 全量门禁。
   - **验收标准**：§8.4 心跳/IPC 探针阈值通过并与修复前基线对比有证据；桌面用例有实际结果/截图/日志；CI 全绿；报告如实区分源码/自动化/桌面/未验证；未通过项不得放行。

每阶段独立可编译/测试/回滚；不混合 M2-D。

---

## 11. 需负责人/架构审查者确认的决策点

1. **`Option<u64>` 全链路**：批准 `EngineMessage.request_id: Option<u64>`、`AudioEventMeta.request_id: Option<u64>`、`PlaybackStateSnapshot.request_id: Option<u64>`、IPC `number | null`，禁止 0 哨兵（含既有 `AudioEngineHandle` 便捷方法默认 `None`）？
2. **`error_revision` 字段**：批准在 `PlaybackStateSnapshot` 新增 `error_revision: Option<u64>`（用于 ErrorSig 精确去重与快照补偿）？若否，接受 §4.3.3 回退方案及其风险？
3. **TrackEnded 补偿策略**：批准基于 `snapshot.status == Ended` 的每轮对账 + `EndedKey(epoch,track_id)` 近期集合（容量 64 FIFO）+ 旧 epoch 守卫；同一结束最多一次 `player:track-ended`/一次推进；空/单曲/多曲 × Repeat/Shuffle 矩阵行为（§4.2.6）？接受最坏约 200 ms 的补偿延迟？
4. **Error 来源身份**：批准 `AudioEventKind::Error { error, track_id: Option<String> }` 与 `player:error.trackId: string | null`；无活动曲目为 `null`；PlayerService 只转发产生时 trackId，不用队列推断？
5. **Error 去重**：批准 `RecentErrorSet` 容量 128 FIFO（跨 epoch 不清空）+ `ErrorSig=(epoch, revision=error_revision/meta.revision, code, message)` + 无 snapshot error 的命令错误使用 `RecentCommandErrorSet(request_id, code, message)`；同错误新 error_revision 允许重新通知、旧 error 被无关状态携带不重复、清除后再次出现允许通知？
6. **R-13 统一策略**：批准 done=业务资源已释放（closure 先 drop state 再发 `LoopExit`）、done/timeout 后均 drop JoinHandle **不 join**、panic 通过 `catch_unwind` + `LoopExit::Panicked` + `tracing::error!` 诊断、超时 warn+detach、`TauriEventSink.close()` 在 shutdown 开头取走 `AppHandle`、调用方等待上界 6 s + 2 s ≈ 8 s 且不宣称线程终止有界？
7. **R-11**：保留 `Ended → Seeking → Playing` 与 seek+play 共用同一 `Some(rid)`，不新增 Restart；按 §4.3 全失败路径与错误语义验收？
8. **R-01**：批准所有列出的 command 改 `async fn + spawn_blocking`，并以 §8.4 真实 Tauri 桌面心跳/并发探针作为 R-01 验收依据（不以单测替代）？
9. **实施顺序**：批准按 §10.2 阶段 A→F 及各自验收标准实施；本轮仅设计修订，不开始阶段 A/M2-D。
