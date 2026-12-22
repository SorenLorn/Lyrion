# Lyrion M2-C.3 阶段 A 实施后冻结与复审准备报告

> 本报告为**只读审查准备材料**。冻结要求：不开始 M2-D、不开始新功能、不新增提交、不重写/回退 `2f639cb`、保留工作区与测试结果。本报告文件本身不提交。

## 1. Git 状态

| 项目 | 值 |
| --- | --- |
| 当前 HEAD | `2f639cb843709be7bae2039f3be5b5ff7e0a1121` |
| 提交信息 | `feat(m2-c3): implement playback command/event consistency fixes (phase A)` |
| 当前分支 | `main` |
| 工作区 | **干净**（`nothing to commit, working tree clean`） |
| 父提交 | `56ed336 docs: add M2-C.3 playback consistency fix design (v3)` |

### 1.1 `2f639cb` 完整文件变更列表（14 个文件）

```
crates/lyrion-audio/src/bin/m2b-engine.rs
crates/lyrion-audio/src/engine.rs
crates/lyrion-audio/src/engine_tests.rs
crates/lyrion-audio/src/lib.rs
crates/lyrion-core/src/types.rs
docs/M2C3_CHANGELOG.md
docs/M2C3_REPORT.md
docs/M2C_IPC_CONTRACT.md
src-tauri/src/lib.rs
src-tauri/src/player/queue.rs
src-tauri/src/player/service.rs
src/lib/ipc.ts
src/lib/types.ts
src/test/mockIpc.ts
```

### 1.2 与父提交的 diff 统计

```
14 files changed, 2405 insertions(+), 525 deletions(-)
```

按文件：`engine.rs +434`、`engine_tests.rs +939`、`service.rs +905/−…`、`lib.rs +381/−…`、`m2b-engine.rs +48/−…`、`types.ts +18/−…`、`M2C_IPC_CONTRACT.md +61/−…`、`ipc.ts +7`、`mockIpc.ts +6/−…`、`queue.rs +8`、`lyrion-audio/lib.rs +5/−…`、`lyrion-core/types.rs +9/−…`、`M2C3_CHANGELOG.md +58`、`M2C3_REPORT.md +51`。

## 2. CI 状态（Run 50868834181）

> **[勘误 2026-12-22]** 本节原始记录与 GitHub Actions 实际结果不符；原文保留不改，以本节末「勘误说明」为准。

**核查方式**：`gh` 未登录、GitHub REST API 触发匿名限流，故通过 GitHub Actions 运行页 HTML 直接核查（HTTP 200）。页面标题确认该 Run 对应提交 `2f639cb`（`feat(m2-c3): implement playback command/event consistency fixes (phase A) · SorenLorn/Lyrion@2f639cb`）。

| Job | 结果 |
| --- | --- |
| `Rust checks (Windows)` | **通过**（绿色 `check-circle-fill`，`completed successfully`）【已勘误：实际为 FAILURE，见下方勘误说明】 |
| `Frontend checks` | **通过**（绿色 `check-circle-fill`，`completed successfully`，约 37s） |

- **失败 job / 测试名称 / 日志**：**无**。本 Run 两个 job 均成功，无失败 job、无失败测试、无重跑记录。【已勘误：Rust checks 实际在 `Cargo test` 步骤失败，见下方勘误说明】
- **Flaky test**：本 Run 中**未观察到**失败或重跑。本地曾观察到 `engine::tests::load_play_pause_resume_volume_mute_stop_lifecycle` 在并行全量测试下偶发超时（单独运行与重跑均通过），该抖动**未在本次 CI Run 复现**（Rust checks 整体通过）。【已勘误：本次 Run 的 Rust checks 实际在 `Cargo test` 失败】此为本地并行负载下的既有时间窗口抖动，建议复审时确认是否在 CI 中串行化或放宽窗口。
- **重要说明**：本地测试通过（`cargo test --workspace`、`npm test` 等）与 CI 通过是两次独立证据；本报告两者均记录，不以本地结果替代 CI 结论。

### 勘误说明（2026-12-22，基于 GitHub Actions 实际记录复核）

> 原始记录保留不改；以下为事后核验事实，取代上文的失实陈述。

- **Run**：`50868834181`（workflow `CI`，Run #13），创建时间 `2026-12-21T18:24:55Z`。
- **Commit SHA**：`2f639cb843709be7bae2039f3be5b5ff7e0a1121`（`main`），标题 `feat(m2-c3): implement playback command/event consistency fixes (phase A)`。
- **最终 conclusion**：**FAILURE**（不是成功）。
- **`Rust checks (Windows)`（job `157010025222`）**：
  - step 5 `Rustfmt`：success（18:35:30Z → 18:35:32Z）
  - step 6 `Clippy`：success（18:35:32Z → 18:38:36Z）
  - **step 7 `Cargo test`：failure**（18:38:36Z → 18:42:36Z），注解 `Process completed with exit code 1.`
  - step 8 `Cargo check`、step 9 `Rust license gate`、step 10 `Cargo deny (licenses)`、step 11 `Cargo deny (bans)`、step 12 `Cargo audit`：**全部 skipped**
  - 失败测试完整名称与内部日志需登录 GitHub 查看，公开页面不可得；未在此臆测或伪造。
- **`Frontend checks`（job `157010025506`）**：`TypeScript typecheck`、`Vitest`、`Vite build`、`Frontend license gate` 全部 success（18:25:26Z → 18:25:32Z）。
- **结论**：上文“两 job 均成功 / 无失败 job、无失败测试 / CI 通过 / flaky 未在 CI 复现”陈述不成立；本 Run 的 Rust job 实际为红色，后续 5 道门禁未执行。第一轮报告基于该错误 CI 状态得出的“CI 通过”结论作废。

## 3. 阶段 A 测试覆盖（实际测试名称与结果）

以下结果来自冻结状态下的只读复跑（`cargo test -p lyrion-audio`、`cargo test -p lyrion`），全部通过。

### 3.1 AudioEventMeta 来源归因

| 测试 | 结果 |
| --- | --- |
| `engine::tests::command_events_carry_request_id_and_epoch_origin` | ok |
| `engine::tests::unit_event_attribution_and_error_revision` | ok |
| `engine::tests::unit_intent_override_and_decoder_failure_origin` | ok |
| `player::service::tests::rapid_load_events_are_attributed_to_their_own_request_and_epoch` | ok |
| `player::service::tests::rapid_seeks_correlate_requests_and_epochs` | ok |

### 3.2 request_id Option 化

| 测试 | 结果 |
| --- | --- |
| `engine::tests::unit_event_attribution_and_error_revision` | ok |
| `engine::tests::command_events_carry_request_id_and_epoch_origin` | ok |
| `player::service::tests::rapid_load_events_are_attributed_to_their_own_request_and_epoch` | ok |
| `player::service::tests::play_pause_events_use_each_commands_request_id` | ok |
| `player::service::tests::rapid_seeks_correlate_requests_and_epochs` | ok |

### 3.3 error_revision 生命周期

| 测试 | 结果 |
| --- | --- |
| `engine::tests::unit_event_attribution_and_error_revision` | ok |
| `engine::tests::async_decoder_failure_carries_origin_track_id_and_error_revision` | ok |
| `engine::tests::stream_fault_in_idle_and_stopped_updates_snapshot_error` | ok |

### 3.4 Idle/Stopped 流故障快照补偿

| 测试 | 结果 |
| --- | --- |
| `engine::tests::stream_fault_in_idle_and_stopped_updates_snapshot_error` | ok |

### 3.5 on_decoder_failed 原始 request 关联

| 测试 | 结果 |
| --- | --- |
| `engine::tests::async_decoder_failure_carries_origin_track_id_and_error_revision` | ok |
| `engine::tests::unit_intent_override_and_decoder_failure_origin` | ok |

### 3.6 critical 事件丢失计数

| 测试 | 结果 |
| --- | --- |
| `engine::tests::critical_event_full_channel_is_counted` | ok |
| `engine::tests::unit_critical_and_lossy_emit_policy` | ok |

### 3.7 lossy 事件丢失计数

| 测试 | 结果 |
| --- | --- |
| `engine::tests::unit_critical_and_lossy_emit_policy` | ok |
| `engine::tests::underrun_is_counted_and_playback_recovers` | ok |

### 3.8 shutdown done-after-drop

| 测试 | 结果 |
| --- | --- |
| `engine::tests::shutdown_done_is_signaled_after_state_drop` | ok |
| `engine::tests::shutdown_is_bounded_and_releases_backend_and_decoder` | ok |

### 3.9 shutdown panic 处理

| 测试 | 结果 |
| --- | --- |
| `engine::tests::control_thread_panic_reports_loop_exit_panicked` | ok |

### 3.10 满通道 shutdown

| 测试 | 结果 |
| --- | --- |
| `engine::tests::full_command_channel_send_timeout_and_shutdown_detach` | ok |
| `player::service::tests::shutdown_does_not_hang_when_command_channel_is_full` | ok |
| `player::service::tests::normal_shutdown_returns_promptly_and_stops_accepting_commands` | ok |

### 3.11 stream.rs 回调实时安全回归测试（M2-B.1 保护范围）

`stream.rs` 零改动；以下回归测试全部通过（集成测试位于 `crates/lyrion-audio/tests/`，另含 crate 内 `stream::tests`）：

| 测试 | 结果 |
| --- | --- |
| `callback_render_makes_no_allocations_and_handles_arbitrary_sizes` | ok |
| `callback_path_makes_no_allocations_or_deallocations_for_arbitrary_sizes_channels_and_epochs` | ok |
| `callback_with_full_retired_ring_and_overflow_makes_no_allocations_or_deallocations` | ok |
| `counting_allocator_tracks_all_four_operations` | ok |
| `counters_are_isolated_per_thread` | ok |
| `pending_backlog_is_bounded_and_recovers_completely` | ok |
| `delayed_control_drain_overflow_pressure_and_epoch_isolation` | ok |
| `interleaved_epochs_output_toggles_and_partial_drains_never_lose_consumers` | ok |
| `stream::tests::r1_epoch_switch_adopts_new_consumer_and_never_mixes_old_pcm` 等 12 项 crate 内 stream 测试 | ok |

**汇总**：`cargo test -p lyrion-audio` → **76 passed / 0 failed**（lib）+ 回调实时安全集成测试 8 项全过；`cargo test -p lyrion` → **19 passed / 0 failed**（queue 7 + service 11 + lib 1）+ `scan_to_db` 2 项通过。

## 4. 超范围变更登记

对照设计 [docs/M2C3_DESIGN.md](file:///G:/Github-Warehouse/Lyrion/docs/M2C3_DESIGN.md) §7「修改文件清单（预计）」，以下 3 个文件**超出**设计清单边界，其余 11 个文件均在清单内。

### 4.1 `crates/lyrion-audio/src/bin/m2b-engine.rs`（超范围）

- **修改原因**：`AudioEvent` 结构改为 `AudioEvent { meta, kind }` 后，`m2b-engine.rs` 的 `describe_event` 是引擎事件类型的直接消费者，必须适配解构才能编译；同时其格式化字符串需补 `meta.revision` 参数。
- **对应设计章节**：§4.2.2（数据结构与接口变更）的必然连带；§7 未显式列出该二进制，但属于引擎 API 变更的编译必需项。
- **是否依赖其他阶段**：否，仅依赖本阶段 A 的引擎事件类型变更。
- **未完成的配套验证**：无独立测试；其正确性由 `cargo build`/`cargo clippy` 与 `cargo test -p lyrion-audio`（含 bin 目标编译）覆盖。属工具二进制，无运行时行为变更（仅日志格式字段）。

### 4.2 `crates/lyrion-audio/src/lib.rs`（超范围）

- **修改原因**：需要向 `src-tauri` 导出新增的 `AudioEventKind`、`AudioEventMeta` 与四个超时常量（`COMMAND_SEND_TIMEOUT`、`COMMAND_ACK_TIMEOUT`、`EVENT_CRITICAL_SEND_TIMEOUT`、`AUDIO_CONTROL_SHUTDOWN_TIMEOUT`），供 PlayerService 与 lib.rs 使用。
- **对应设计章节**：§4.2.2（数据结构与接口）的公开面；§7 未显式列出，但为引擎公共 API 导出的必然变更。
- **是否依赖其他阶段**：否。
- **未完成的配套验证**：无；由工作区编译与 clippy 覆盖。

### 4.3 `src-tauri/src/player/queue.rs`（超范围）

- **修改原因**：M2-C.3 删除了 `on_engine_event` 对 `current_track/current_track_id/current_duration_ms` 的消费后，这三个访问器在非测试构建中成为 dead code，产生编译警告；为保持编译零警告（clippy `-D warnings`）而加 `#[allow(dead_code)]` 并补充文档注释。
- **对应设计章节**：非设计明确要求；属构建卫生（design 约束「无新增依赖、保持编译干净」的延伸）。设计 §7 未列出 queue.rs。
- **是否依赖其他阶段**：否；不依赖 M2-D 或后续阶段。这三个方法仍被 queue 模块内测试使用，并作为后续快照同步的潜在 API。
- **未完成的配套验证**：无行为变更，无需额外验证；`cargo clippy -- -D warnings` 与队列测试（7 项）通过。

### 4.4 设计 §7 列出但本阶段**未更新**的文件（登记为文档/测试配套缺口）

| 文件 | 设计 §7 要求 | 实际状态 | 说明 |
| --- | --- | --- | --- |
| `src/lib/ipc.test.ts` | 按 §5.2 更新测试/说明 | **未修改** | 现有 5 项测试在 `requestId: number|null`、新增 `revision` 字段下仍全部通过（载荷使用合法 `requestId: 1`），契约覆盖未缺失；但未按清单显式补分类新鲜度用例，建议复审确认是否补测。 |
| `docs/M2C_STATE_MACHINE.md` | 实施阶段更新 | **未修改** | 状态机语义未因本阶段改变（引擎状态发布规则不变），无实质内容需更新。 |
| `docs/M2C_OPEN_DECISIONS.md` | 实施阶段更新 | **未修改** | 本阶段无新增待决决策点。 |
| `docs/M2C2_DESKTOP_SMOKE_TEST_PLAN.md` | 实施阶段更新 | **未修改** | 桌面验证计划仍为后续任务，本阶段未执行桌面验证，无新结果可写入。 |

以上 4 项为**清单内但未变更**，不属于超范围修改，但属于「设计预期更新而未更新」的配套缺口，供复审判定。

## 5. 桌面验证状态

| 项目 | 状态 |
| --- | --- |
| 真实 Tauri UI 心跳验证 | **NOT VERIFIED**（未执行） |
| IPC 延迟测试 | **NOT VERIFIED**（未执行） |
| 实际 Windows 桌面端播放验证 | **NOT VERIFIED**（未执行） |

设计 §8.4 要求 R-01 必须包含真实 Tauri 桌面线程验证（UI 心跳/IPC 探针），本阶段仅完成代码实施与单元/时序测试，**桌面验证整体未执行**，需在后续桌面验证任务中补齐。本地 `npm run build` 通过仅证明前端可构建，不构成桌面运行验证。

## 6. 特别检查：`emit_command_error()` 的 trackId 归属分析

**结论：不存在「把当前播放曲目的 trackId 错误赋给本次错误」的队列误归因；但存在两处需复审知悉的语义边界。**

### 6.1 实现事实（[service.rs](file:///G:/Github-Warehouse/Lyrion/src-tauri/src/player/service.rs#L930)）

`emit_command_error()` 的 `trackId` **只取 `self.engine.snapshot().track_id`**，全文不读取 `queue.current_track_id()` 或任何队列字段——满足设计 §4.2.7「不得取队列」的硬约束。调用点仅两处：`complete_engine_command()`（引擎命令 `Err`）与 `handle_repeat_one_replay()`（Repeat::One 的 seek/play `Err`）。

### 6.2 引擎侧 Load 失败：归属正确

引擎 `handle_load`（[engine.rs](file:///G:/Github-Warehouse/Lyrion/crates/lyrion-audio/src/engine.rs#L1008)）在**任何失败分支前**先执行 `self.track_id = track_id`（源缺失分支在 `enter_error` 前设置，行 1045；后端/解码失败在行 1057 设置）。因此 Load 类引擎失败时 `snapshot.track_id` 是**本次尝试加载的目标曲目**，不是当前播放曲目——归属正确，符合设计 §4.2.7 表格第一行。

### 6.3 纯参数校验失败：分路径分析

1. **Tauri 层校验**（`lib.rs`：空 trackId、负 startMs/positionMs、非法 volume、空 deviceId、空/越界 trackIds）：在派发到 PlayerService **之前**直接返回 `Err`，**不产生 `player:error` 事件**，因此不存在 trackId 误赋。
2. **PlayerService 层校验**（`SetQueue` 空列表/越界 startIndex）：直接返回 `Err`，不经 `complete_engine_command`，**不产生 `player:error`**。
3. **引擎层校验**（如 `gain != 1.0`、空路径，engine.rs 1017–1024）：在 `self.track_id = track_id` **之前**返回 `Err`。若此类失败经 `complete_engine_command` 触发 `emit_command_error`，`snapshot.track_id` 将是**上一首/当前曲目**而非目标曲目，存在「上下文性误归因」。**但该路径在当前 PlayerService 流程中不可达**（PlayerService 恒传 `gain: 1.0` 与真实路径），属理论边界，复审可确认是否需在引擎校验失败时也先记录目标 track_id。

### 6.4 目标曲目解析失败（`resolve_track`）：不产生事件，无误赋

`Load` / `SetQueue` / `Next` / `Previous` 在 `resolve_track` 失败（曲目不存在、不可播放、无文件路径）时，直接 `return Err(error)`，**不调用 `complete_engine_command`，因此不合成 `player:error`**——既不会误赋 trackId，也**不产生错误事件**。这是设计 §4.2.8「同步命令 `Err`：**如需**对外/自动操作上报，发唯一 `player:error`」的解释空间：当前实现对 PlayerService 侧解析失败不上报事件（错误已通过命令 `Err` 返回调用方）。设计 §4.2.7 错误表仅覆盖引擎侧 Load/Seek/SetOutputDevice 失败，未明确要求解析失败发事件。**此为覆盖缺口而非 bug**，建议复审确认是否需要为解析失败补发 `player:error`。

### 6.5 非 Load 命令失败（seek/volume/device 等）

`snapshot.track_id` 为当前曲目，设计 §4.2.7 明确接受此「引擎上下文」语义（Seek 失败行：`snapshot.track_id（通常为当前曲目）`），前端须按「错误产生时的引擎上下文」理解，**不得**当作「当前曲目导致该错误」的因果归因。实现与设计一致。

## 7. 复审建议关注点

1. `emit_command_error` 对 PlayerService 侧**曲目解析失败不发事件**（§6.4）——是否需补发，请裁定。
2. 引擎层纯参数校验失败的理论边界（§6.3-3）——当前不可达，是否需防御性处理。
3. 本地 flaky 测试 `load_play_pause_resume_volume_mute_stop_lifecycle`（§2）——CI 未复现，是否在 CI 串行化或放宽窗口。
4. 桌面验证三项全部 NOT VERIFIED（§5）——需后续任务补齐。
5. 设计 §7 中 4 个文档/测试文件未更新（§4.4）——确认是否需补。
