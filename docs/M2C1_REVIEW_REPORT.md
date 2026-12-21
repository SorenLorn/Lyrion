# Lyrion M2-C.1 — Host 播放集成审查与验收报告

> 阶段：M2-C.1（M2-C 缺陷修复与验收）
> 仓库：https://github.com/SorenLorn/Lyrion
> 基线：M2-C 代码 `eeaa93b`、M2-C 文档 `266b097`
> 本阶段代码/文档提交：代码 `0aa5866`、文档 `7b145ec`（CI 结果见 §5）
> 日期：2026-12-21

---

## 1. 修复前的问题

对 M2-C 实现进行代码审查后，确认以下 6 类缺陷：

| # | 问题 | 现状与影响 |
| --- | --- | --- |
| 1 | **队列未真正接通** | `QueueModel::set_items()` 标有 `#[allow(dead_code)]`，无任何 IPC 命令可建立多曲目队列；`player_next`/`player_previous`/`TrackEnded` 都无法在真实队列上工作；`player_load` 加载队列外曲目时队列不变，快照与当前曲目不一致 |
| 2 | **Shuffle 索引错位** | `QueueModel::set_shuffle()` 把当前曲目在乱序序列中的 `pos` 写回 `current_index`，而 `current_index` 语义是 `items` 原始索引；开启 Shuffle 后当前曲目身份可能跳到其他曲目，Next/Previous 导航错位 |
| 3 | **RequestId 与事件关联错误** | `PlayerLoopState::on_engine_event()` 用处理时的全局最新 `self.request_id` 标记所有 `StateChanged`/`PositionTick`/`TrackEnded` 等事件；旧请求/旧 epoch 的迟到事件会被误标成最新请求 |
| 4 | **前端无事件订阅边界** | `src/lib/ipc.ts` 只有 Command 方法，没有统一的 `player:*` 事件订阅/取消订阅入口；6 类事件无法通过 IPC Bridge 消费 |
| 5 | **音量/静音持久化缺失** | 契约声称 `player_set_volume` / `player_set_muted` 持久化到 `AudioSettings`，实际只调用引擎，未写入 `app_settings`；且无保存失败一致性处理 |
| 6 | **退出流程可无限阻塞** | `PlayerServiceHandle::dispatch` 使用无限阻塞 `send`；`PlayerService::shutdown` 对命令通道满时阻塞发送 `Shutdown`，并无界 `join()` 事件循环线程 |

---

## 2. 修复后的实现

### 2.1 队列接通

- 新增 IPC Command **`player_set_queue`**（`trackIds`、`context?`、`startIndex?`、`autoplay?` → `PlayerStateView`），作为 M2-C 多曲目队列的正式入口；已同步到 `M2C_IPC_CONTRACT.md`、`src/lib/ipc.ts`、`src/lib/types.ts`、`src/test/mockIpc.ts`、`src-tauri/src/lib.rs`。
- `QueueModel::set_items()` 正式接入（移除 dead_code 标记）；PlayerService 在修改队列前解析并校验全部曲目，失败时不改动既有队列/播放状态。
- `player_next`/`player_previous`/`TrackEnded` 自动续播统一走 `command_load_index`，基于真实队列加载。
- `player_load` 语义明确：曲目在队列内 → 移动 `currentIndex`；曲目在队列外 → 替换为单曲队列（`context.type = "single"`、`currentIndex = 0`），保证队列快照与当前播放曲目一致。
- 队列状态与播放状态统一：`currentIndex` 指向的 `items` 项与 `PlaybackStateSnapshot.trackId` 一致。

### 2.2 Shuffle 索引修复

- `current_index` 明确为 `items` 原始曲目索引，**永不**表示乱序序列中的位置。
- `set_shuffle()` 只重新生成内部 `order`（固定乱序排列），不改 `current_index`；开启/关闭均保持当前曲目身份；关闭时 `order` 恢复恒等顺序。
- `next_index`/`previous_index` 在 `order` 中按当前曲目位置移动，并遵守 `RepeatMode` 边界规则。

### 2.3 RequestId / Epoch / Revision 事件关联

- 职责重新划分（详见 `M2C_IPC_CONTRACT.md` §4）：
  - `epoch`：引擎 `Load`/Seek 切换的音频世代，隔离旧 PCM 与旧曲事件；
  - `requestId`：标识驱动本次变化的播放影响命令（`load/play/pause/stop/seek/set_volume/set_muted/set_output_device/next/previous/set_queue` 与 `TrackEnded` 自动续播递增；`set_repeat`/`set_shuffle` 不递增，用 `queue.revision` 标识队列变化）；
  - `revision`：同一 Epoch 内引擎状态发布顺序；`queue.revision` 标识队列变更顺序。
- 归因机制（不改动 `lyrion-audio` 引擎 API，使用现有 `AudioEvent` 携带的 `epoch` 与同步命令语义）：
  1. 执行引擎命令前排空通道已有事件（按各自 epoch 归因，避免计入新命令）；
  2. 同步引擎命令产生的事件归因到该命令的 `requestId`；
  3. 异步事件通过 `epoch_owners: HashMap<u64, u64>` 按自身 epoch 查表归因；
  4. `Error`/`DeviceChanged`/`Underrun` 无 epoch 字段时按当前快照 epoch 查表，查不到归为 `0`；
  5. `TrackEnded` 自动续播分配新 `requestId` 并绑定新 epoch。
- 所有 `player:*` 事件载荷补齐 `requestId`。

### 2.4 前端事件订阅边界

- `src/lib/ipc.ts` 新增：
  - `PLAYER_EVENT_NAMES`（6 个规范事件名）；
  - `subscribePlayerEvents(handlers): Promise<PlayerUnsubscribe>` 统一订阅/取消订阅入口，覆盖 `state`、`progress`、`trackEnded`、`error`、`device`、`underrun`；
  - `realBridge()` 基于 `@tauri-apps/api/event` 的 `listen`，支持注册期间取消；
  - `PlayerEventHandlers` 与 5 个事件载荷类型（`PlayerProgress`、`PlayerTrackEnded`、`PlayerErrorEvent`、`PlayerDeviceEvent`、`PlayerUnderrunEvent`）；
  - `isStalePlaybackEvent(known, incoming)` 新鲜度过滤纯函数。
- 组件/后续 UI 用法：挂载时调用 `const off = await ipc.subscribePlayerEvents({...})`，回调内用 `isStalePlaybackEvent` 丢弃旧 epoch / 旧 revision 事件；卸载时调用 `off()`。详见 `M2C_IPC_CONTRACT.md` §5。
- `mockIpc.ts` 新增 `emitPlayerEvent` 供契约测试模拟 6 类事件与乱序场景。

### 2.5 音量/静音持久化

- `SetVolume`/`SetMuted` 在引擎设置成功后调用 `db.load_settings()` → 修改 `audio.volume`/`audio.muted` → `db.save_settings(&settings, now_ms)`。
- 持久化失败时**回滚引擎状态**到修改前值并返回错误（如只读库返回 `DB_ERROR`），保证内存状态与已持久化设置一致。
- 校验失败（如音量越界）不修改引擎与设置。

### 2.6 退出流程

- `PlayerServiceHandle::dispatch` 使用 `send_timeout(COMMAND_SEND_TIMEOUT = 500 ms)`，通道满快速返回 `AUDIO_INTERNAL`。
- `PlayerService::shutdown` 流程与最长等待：
  1. 置 `shutdown_flag = true`，非阻塞 `try_send(Shutdown)`；
  2. 事件循环每轮检查退出标志，即使命令通道满载也能退出；
  3. 最多等待 `PLAYER_LOOP_SHUTDOWN_TIMEOUT = 6 s` 的 `loop_done` 完成信号（覆盖一次在途引擎命令 ack 的 5 s + 200 ms tick），收到后正常 `join()`；
  4. 超时才记录警告并 detach（非无条件），随后仍调用 `AudioEngine::shutdown()` 释放音频设备；引擎自身有界等待（命令 ack ≤ 5 s + 控制线程退出等待 1.5 s，超时才 detach）。
- 最长退出等待：正常 < 1 s；理论上界约 6 s + 6.5 s（极端情况）。

---

## 3. 新增测试及结果

### 3.1 测试覆盖映射

| 要求 | 测试 | 结果 |
| --- | --- | --- |
| 多曲目队列建立、Next、Previous | `queue_set_queue_next_previous_and_repeat_modes`、`set_queue_validation_failure_leaves_queue_untouched` | PASS |
| Repeat Off / All / One | 同上 + `queue.rs` 的 `repeat_all_wraps_around`、`repeat_one_stays_on_current` | PASS |
| Shuffle 开启、关闭、切换当前曲目 | `shuffle_keeps_current_track_identity_and_navigates_in_shuffled_order`、`shuffle_off_is_identity_order_and_preserves_track` | PASS |
| 连续快速 Load | `rapid_load_events_are_attributed_to_their_own_request_and_epoch`、`player_load_outside_queue_replaces_with_single_item_queue` | PASS |
| 连续快速 Seek | `rapid_seeks_correlate_requests_and_epochs` | PASS |
| Load 后旧 epoch 事件过滤 | `rapid_load_events_are_attributed_to_their_own_request_and_epoch`（旧 epoch StateChanged/PositionTick 保留旧 epoch 与旧 requestId）、前端 `isStalePlaybackEvent` 测试 | PASS |
| RequestId 正确关联 | `rapid_load_...`、`rapid_seeks_...`、`play_pause_events_use_each_commands_request_id`、`track_ended_auto_advances_through_real_queue_with_fresh_request_id` | PASS |
| 音量、静音持久化或契约行为 | `volume_and_mute_persist_to_settings_and_invalid_volume_is_rejected`、`volume_persistence_failure_reverts_engine_state` | PASS |
| PlayerService 正常关闭 | `normal_shutdown_returns_promptly_and_stops_accepting_commands` | PASS |
| 命令通道满载时关闭 | `shutdown_does_not_hang_when_command_channel_is_full` | PASS |
| 前端订阅/取消订阅 6 类事件、`player_set_queue` 路由 | `src/lib/ipc.test.ts`（3 个新测试） | PASS |

### 3.2 测试实现说明

- 在 `service.rs` 引入可测试抽象：`EngineControl`（生产实现委托 `AudioEngineHandle`）、`EventSink`（生产实现委托 `AppHandle::emit`）、测试替身 `FakeEngine`/`RecordingSink`/`PlayGate`；不改动 `lyrion-audio` 引擎或回调核心。
- 测试使用真实 `lyrion-db` 内存库与 `apply_root_scan_outcome` 构造曲库曲目（含 `file_path`），使用只读库文件验证持久化失败回滚。
- 命令通道满载测试：用 `PlayGate` 让假引擎阻塞在 `play()` 内占住事件循环，填满 64 容量命令通道，验证普通命令 `dispatch` 在超时内返回错误，且 `shutdown` 在释放在途调用后快速返回、不无限等待。

---

## 4. 本地测试结果（实际执行）

| 检查 | 命令 | 实际结果 |
| --- | --- | --- |
| Rust 格式 | `cargo fmt --all -- --check` | **通过（EXIT=0）** |
| Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | **通过（EXIT=0）** |
| Rust 全量测试 | `cargo test --workspace` | **全部通过，无 FAILED**：`lyrion` 19 passed、`lyrion-audio` 64 passed、`lyrion-db` 17 passed、`lyrion-core` 12 passed、`lyrion-providers` 13 passed、`lyrion-lyrics` 1 passed，其余集成/空套件 0 failed |
| Rust 编译检查 | `cargo check --workspace` | **通过（EXIT=0）** |
| 前端类型检查 | `npx tsc --noEmit` | **通过（EXIT=0）** |
| 前端测试 | `npm test -- --run` | **2 files passed，7 tests passed** |
| 前端构建 | `npm run build` | **通过**（`tsc --noEmit && vite build`，built in ~1.06s） |
| 前端许可证检查 | `node scripts/check-licenses.mjs` | **通过**（159 packages checked，含 O-32 BlueOak-1.0.0 dev-only 例外） |
| Rust 许可证检查 | `node scripts/check-rust-licenses.mjs` | **通过**（355 registry packages checked） |
| cargo-deny licenses | `cargo deny check licenses` | **通过**（`licenses ok`，本地 cargo-deny 0.22.3） |
| cargo-deny bans | `cargo deny check bans` | **通过**（`bans ok`，仅有 permitted duplicate warnings） |
| cargo-audit | `cargo audit` | **通过（EXIT=0）**：无漏洞；4 条允许的 unmaintained 警告（`paste`、`zbus_names`、`zvariant`、`zvariant_derive`，均为现有传递依赖，无修复版本） |

---

## 5. GitHub Actions 结果及链接

- **工作流**：`CI`（`.github/workflows/ci.yml`），触发方式：push 到 `main`
- **Run URL**：https://github.com/SorenLorn/Lyrion/actions/runs/50807743891
- **提交**：`7b145ec`（包含 M2-C.1 代码提交 `0aa5866` 与文档提交 `7b145ec`）
- **运行结果**：`completed` / **`success`**
  - **Rust checks (Windows)**：`success`（14/14 steps）：Rustfmt、Clippy（`-D warnings`）、Cargo test、Cargo check、Rust license gate、Cargo deny (licenses)、Cargo deny (bans)、Cargo audit 全部通过
  - **Frontend checks**：`success`（11/11 steps）：`npm ci`、TypeScript typecheck、Vitest、Vite build、Frontend license gate 全部通过
- **说明**：上一 M2-C 基线 run（`50804586544`，commit `266b097`）的失败步骤为 `Rustfmt`；本次 M2-C.1 已通过 `cargo fmt --all` 修复并在此 run 中通过 Rustfmt 及后续全部步骤。

---

## 6. 尚未验证的项目

以下项目**未在本次本地测试中验证**，不得视为已通过：

1. **真实音频硬件输出**：真实 WASAPI 设备打开、解码播放、设备切换、长时间播放与欠载表现（本地测试使用 `FakeEngine` 替身验证控制层逻辑，不涉及真实设备）。
2. **真实 Tauri 桌面运行**：完整 Tauri 窗口 + 前端调用 `player_set_queue` / 订阅事件的端到端桌面运行（本地未启动桌面应用进行人工/自动交互验证）。
3. **Tauri 真实 `listen` 权限与事件链路**：前端 `subscribePlayerEvents` 的 `@tauri-apps/api/event` 真实 Tauri 运行时调用仅通过类型检查与 mock 桥接测试，未在打包桌面环境验证。
4. **M2-B.1 回调实时性仍为既有 NOT VERIFIED 项**：未在真实硬件上重新测 10 分钟漂移/分配计数等专项。
5. **Opus（O-31）、Navidrome、HTTP Range**：不在 M2-C/M2-C.1 范围，未实现。
6. **队列持久化、播放历史、歌词联动**：维持推迟，未实现。
7. **多线程高并发下 Tauri Command 实际排队压力**：Rust 单测覆盖命令通道满载关闭与有界发送，但未在真实 Tauri 运行时做并发 IPC 压测。

---

## 7. 是否建议正式验收 M2-C

**建议正式验收 M2-C（以 M2-C.1 修复后状态）。**

理由：

- 任务列出的 6 类缺陷已全部修复，并有对应单元/回归测试覆盖（Rust 19 passed，前端 7 passed）。
- 本地全部指定检查命令通过：`cargo fmt --check`、`cargo clippy -D warnings`、`cargo test --workspace`、`cargo check --workspace`、`tsc --noEmit`、`npm test`、`npm run build`、许可证检查、`cargo deny`（licenses/bans）与 `cargo audit`。
- 未触碰 M2-B.1 回调实时安全核心，未新增依赖，未修改数据库 Schema，未提前实现 M2-D/UI。
- 未验证事项集中在真实硬件/真实桌面运行与既有 NOT VERIFIED 音频性能项，不影响 Host 控制层逻辑的验收；建议保持标记为 NOT VERIFIED，并在后续真实设备验证阶段补测。
- 建议验收同时确认：CI 实际运行结果（见 §5）、以及 M2-C.1 的两处语义明确化（`player_load` 队列外单曲替换为单曲队列；引擎级加载失败时队列指向尝试曲目以与 `Error` 状态一致）。
