# M2-C.3 P1-2：Error 去重/补偿与 Repeat::One 失败路径测试报告

> 任务性质：**测试补齐任务，非业务重构任务**。
> 基准：`docs/M2C3_DESIGN.md` §4.3.3/§4.3.4/§8.1.4、`docs/M2C3_SECOND_REVIEW.md` P1-2。
> 状态：**已完成，等待 ChatGPT 独立复审**。本轮完成后未 commit、未 push。

---

## 1. P1-1 本地最终校验结果

校验前状态：

- HEAD：`531cd951ac377f54b493c8d77c296551e382a1ac`
- `origin/main`：`531cd951ac377f54b493c8d77c296551e382a1ac`（本地与远端一致）
- 分支：`main`，工作区干净

| # | 命令 | 退出码 | 耗时 | 真实结果摘要 |
| :-: | :--- | :-: | :-: | :--- |
| 1 | `cargo test -p lyrion` | 0 | 37.93s（含编译） | 32 passed; 0 failed（既有 19 + P1-1 新增 13）；另有 `scan_to_db` 2 passed; 0 failed。13 个新增 TrackEnded 测试**全部通过**。 |
| 2 | `cargo fmt --all -- --check` | 0 | 0.84s | 通过，无 diff |
| 3 | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 13.26s | 通过，无 clippy lint |
| 4 | `cargo check --workspace` | 0 | 5.36s | 通过 |
| 5 | `npm run typecheck` | 0 | 1.34s | `tsc --noEmit` 通过 |
| 6 | `npm test` | 0 | 4.49s | Test Files 2 passed (2)；Tests 7 passed (7) |
| 7 | `npm run build` | 0 | 1.64s | `tsc --noEmit && vite build` 通过（built in 580ms） |

结论：**P1-1 本地最终校验全部通过**，进入 P1-2。

---

## 2. 修改文件清单

| 文件 | 变更 | 说明 |
| :--- | :--- | :--- |
| `src-tauri/src/player/service.rs` | +723 / −0 | **仅测试模块**（`mod tests`）。所有 hunk 均落在 `mod tests {` 内部，业务逻辑零改动。 |
| `docs/M2C3_P1_2_TEST_REPORT.md` | 新增 | 本报告。 |

### 2.1 测试辅助设施变更（仅测试代码）

`FakeEngine`（测试用假引擎）扩展：

- 新增字段：`fail_next_seek: AtomicBool`、`fail_next_play: AtomicBool`、`seek_count: AtomicU64`、`play_count: AtomicU64`（在 `new()` 初始化）。
- 新增方法：`set_fail_next_seek(bool)`、`set_fail_next_play(bool)`（一次性 `swap(false)`）。
- 新增 `mutate_silent(F)`：静默修改权威快照（不发事件、不清 `error_revision`），用于模拟「Error 事件丢失但快照有 error」与「错误清除」。
- 新增 `record_snapshot_error(request_id, error, status)`：模拟真实引擎 `set_error` + `publish_state`：递增 `revision`、将 `error_revision` 固定为该 revision、可选更新 status、仅发出 `StateChanged`（不发出 critical `Error` 事件）。
- `EngineControl::seek`：计数 `seek_count`；注入失败时记录 snapshot error（`AUDIO_SEEK_UNSUPPORTED`，保留当前 status）并返回 `Err`；成功时递增 epoch 并将 status 置为 `Seeking`（贴合真实引擎 `handle_seek` 的 `Ended → Seeking → Playing` 语义）。
- `EngineControl::play`：计数 `play_count`；注入失败时记录 snapshot error（`AUDIO_STREAM_ERROR`，status 置为 `Error`）并返回 `Err`。

> 以上均为测试辅助设施，不触碰 `PlayerService` / `AudioEngine` 业务逻辑。P1-1 既有 13 个 TrackEnded 测试在扩展后仍全部通过。

### 2.2 新增测试辅助函数

- `error_event(epoch, revision, request_id, track_id, code, message) -> AudioEvent`：构造带显式来源的 `AudioEventKind::Error`（`AudioError::new`）。
- `set_snapshot_error(engine, code, message, error_revision, status)`：注入「事件丢失」的快照错误。
- `clear_snapshot_error(engine)`：模拟引擎清除错误（status 置 `Playing`）。

---

## 3. P1-2 实际新增测试清单（15 个）

| # | 测试名称 | 覆盖场景 | 结果 |
| :-: | :--- | :--- | :-: |
| 1 | `error_event_normal_delivery_emits_single_player_error` | A1 Error 事件正常送达只产生一次 `player:error` | ✅ ok |
| 2 | `error_event_lost_compensated_from_snapshot_error` | A2 Error 事件丢失、snapshot.error 存在 → 补偿恰一条 | ✅ ok |
| 3 | `snapshot_error_before_late_error_event_no_duplicate` | A3 Snapshot 先到、Error 事件后到不重复上报 | ✅ ok |
| 4 | `error_event_before_snapshot_error_no_duplicate` | A4 Error 事件先到、Snapshot 后到不重复上报 | ✅ ok |
| 5 | `duplicate_error_event_same_signature_emitted_once` | B5 同一 ErrorSig 重复只上报一次 | ✅ ok |
| 6 | `errors_across_epochs_are_not_merged` | B6 不同 epoch 错误不合并 | ✅ ok |
| 7 | `late_old_epoch_error_keeps_origin_track_id_and_does_not_pollute_current` | B7 旧 epoch 晚到错误保留原 track_id，不污染当前曲目 | ✅ ok |
| 8 | `cleared_error_allows_new_error_at_new_revision_without_suppression` | B8 错误清除后新错误获得正确 revision，不被旧去重抑制 | ✅ ok |
| 9 | `sync_validation_command_failure_reports_one_error_per_request` | C9 同步命令失败（无 snapshot error）恰一条，不重复；不同 request_id 允许各自通知 | ✅ ok |
| 10 | `sync_engine_command_failure_shares_dedup_with_snapshot_compensation` | C9 同步命令失败（有 snapshot error）与快照补偿共享 ErrorSig 去重 | ✅ ok |
| 11 | `sync_command_failure_attribution_by_error_type` | C10 不同错误类型（Validation / AudioSeekUnsupported / AudioInternal）的归因、trackId、requestId | ✅ ok |
| 12 | `resolve_track_failure_returns_err_without_player_error_event` | `resolve_track` / 纯校验失败当前实现记录（契约歧义，见 §8） | ✅ ok |
| 13 | `repeat_one_seek_failure_reports_error_and_stays_ended` | D11 Repeat::One 自动 seek 失败：错误上报与播放状态 | ✅ ok |
| 14 | `repeat_one_play_failure_reports_error_and_exposes_error_state` | D12 Repeat::One 自动 play 失败：错误上报与播放状态 | ✅ ok |
| 15 | `repeat_one_failure_does_not_retry_reannounce_or_advance_queue` | D13 失败后不重试、不重复播报、不错误推进队列 | ✅ ok |

测试总数：P1-1 后 32 个 → P1-2 后 **47 个**（新增 15 个），全部通过。

---

## 4. 各测试验证目标与关键断言

### A. Error 事件与 Snapshot 补偿

1. **`error_event_normal_delivery_emits_single_player_error`**
   注入 `AudioEventKind::Error`（epoch 1, revision 11, requestId 1, trackId "a", `AUDIO_DECODE_FAILED`）。
   断言：`player:error` 恰 1 条，字段 `code/message/trackId/epoch/revision/requestId` 全部匹配；再次同步唤醒不重复。

2. **`error_event_lost_compensated_from_snapshot_error`**
   不注入 Error 事件，仅在快照写入 `error` + `error_revision=7`、`status=Error`。
   断言：对账补偿恰 1 条 `player:error`，`revision=7`、`trackId="a"`、`epoch=1`、`requestId=1`；再次唤醒不重复。

3. **`snapshot_error_before_late_error_event_no_duplicate`**
   先快照补偿（1 条），再注入同签名迟到的 Error 事件。
   断言：仍恰 1 条，不重复。

4. **`error_event_before_snapshot_error_no_duplicate`**
   先 Error 事件（1 条），再写入同 `error_revision` 的快照错误。
   断言：仍恰 1 条，不重复。

### B. Error 去重与 Epoch

5. **`duplicate_error_event_same_signature_emitted_once`**
   同一 Error 事件注入两次。断言 `player:error` 恰 1 条。

6. **`errors_across_epochs_are_not_merged`**
   队列 `[a,b]` 先 Load a（epoch 1）再 Next 到 b（epoch 2）；分别注入 epoch 1/track a/requestId 1 与 epoch 2/track b/requestId 2、相同 code/message/revision 的错误。
   断言：2 条错误，epoch、trackId、requestId 各自独立。

7. **`late_old_epoch_error_keeps_origin_track_id_and_does_not_pollute_current`**
   队列推进到 b（epoch 2）后，注入旧 epoch 1、trackId "a" 的迟到错误。
   断言：`player:error` 恰 1 条且 `trackId="a"`、`epoch=1`、`revision=42`、`requestId=1`；当前播放状态仍为 b（epoch 2、`current_index=1`），`snapshot.error` 为 None，不被旧错误污染。

8. **`cleared_error_allows_new_error_at_new_revision_without_suppression`**
   快照 error_revision=10 → 补偿 1 条；清除 error → 不产生事件；相同 code/message 以 error_revision=15 再次出现 → 第 2 条 `revision=15`；随后仅 `snapshot.revision` 增加而 `error_revision` 不变 → 不重复上报。
   断言：恰 2 条，验证「清除后新错误不被旧去重抑制」且「无关 revision 携带旧 error 不重复」。

### C. 同步命令失败

9. **`sync_validation_command_failure_reports_one_error_per_request`**
   `set_queue`（rid 1）后两次 `set_volume(-1.0 / -2.0)` 触发 `VALIDATION` 失败（快照无 error，`CommandErrorKey` 分支）。
   断言：每条命令恰 1 条 `player:error`（首次后额外对账轮不重复）；`requestId` 分别为 2、3，`trackId="a"`，`code="VALIDATION"`；不同 request_id 相同错误允许各自通知；快照 volume 未被修改。

10. **`sync_engine_command_failure_shares_dedup_with_snapshot_compensation`**
    注入 seek 失败（引擎记录 snapshot.error + `error_revision` 并返回 Err，不 emit critical Error）。
    断言：`player:error` 恰 1 条（命令错误路径与随后 `reconcile_snapshot` 共享同一 ErrorSig 去重）；`code="AUDIO_SEEK_UNSUPPORTED"`、`requestId=2`、`trackId="a"`、`epoch=1`、`revision == snapshot.error_revision`；status 保持 `Playing`。

11. **`sync_command_failure_attribution_by_error_type`**
    一次测试覆盖三类错误：
    - `VALIDATION`（set_volume 校验失败，CommandErrorKey 分支）→ requestId 2、trackId "a"；
    - `AUDIO_SEEK_UNSUPPORTED`（seek 失败，ErrorSig 分支）→ requestId 3、trackId "a"、`revision == error_revision`；
    - `AUDIO_INTERNAL`（load 失败，CommandErrorKey 分支）→ requestId 4；**此时队列 `current_index` 已被 `apply_queue_for_load` 移到 "b"，但 `trackId` 仍取引擎快照的 `"a"`，而非队列曲目 "b"**，验证「trackId 只取 `engine.snapshot().track_id`，不取队列」的硬约束。

### D. Repeat::One 失败路径

12. **`repeat_one_seek_failure_reports_error_and_stays_ended`**
    队列 `[a]` + `RepeatMode::One` + 快照 Ended + TrackEnded 事件，注入 seek 失败。
    断言：`player:error` 恰 1 条（`AUDIO_SEEK_UNSUPPORTED`、trackId "a"、epoch 1、requestId 2=重播 rid、`revision == error_revision`）；`player:track-ended` 1 条；`seek_count=1`、**`play_count=0`（seek 失败不 play）**、`load_count=1`（不推进/不重载）；播放状态保持 `Ended`、epoch 1、`current_index=0`。

13. **`repeat_one_play_failure_reports_error_and_exposes_error_state`**
    同上但注入 play 失败（seek 成功递增 epoch 到 2，再 play 失败）。
    断言：`player:error` 恰 1 条（`AUDIO_STREAM_ERROR`、trackId "a"、epoch 2、requestId 2=seek/play 共用同一重播 rid、`revision == error_revision`）；`seek_count=1`、`play_count=1`、`load_count=1`；`get_state().playback == engine.snapshot()`（快照权威），status 为 `Error`，队列 `current_index=0`、items 不变。

14. **`repeat_one_failure_does_not_retry_reannounce_or_advance_queue`**
    Repeat::One seek 失败后额外执行 5 轮同步对账。
    断言：`seek_count=1`、`play_count=0`、`load_count=1`；`player:error` 与 `player:track-ended` 均始终 1 条；队列长度 2、`current_index=0`（未错误推进）。

---

## 5. 所有执行命令及真实结果

### 5.1 P1-1 本地最终校验（阶段一）

见 §1 表格，7 条命令全部 EXIT=0。

### 5.2 P1-2 本地验证（阶段三）

| # | 命令 | 退出码 | 耗时 | 真实结果摘要 |
| :-: | :--- | :-: | :-: | :--- |
| 1 | `cargo test -p lyrion` | 0 | 4.13s | **47 passed; 0 failed**（原 32 + 新增 15）；`scan_to_db` 2 passed; 0 failed；doc-tests 0 |
| 2 | `cargo fmt --all -- --check` | 0 | 0.82s | 通过，无 diff |
| 3 | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 6.76s | 通过，无 clippy lint |
| 4 | `cargo check --workspace` | 0 | 2.80s | 通过 |
| 5 | `npm run typecheck` | 0 | 2.12s | 通过 |
| 6 | `npm test` | 0 | 5.52s | Test Files 2 passed (2)；Tests 7 passed (7) |
| 7 | `npm run build` | 0 | 2.04s | 通过（built in 657ms） |

说明：cargo 输出中仅有预存在的 `unused dependency`（`lyrion-lyrics`、`lyrion-providers`）检查提示，与本次改动无关，不影响退出码。

---

## 6. 是否发现业务逻辑缺陷

**未发现业务逻辑缺陷。**

已通过确定性测试锁定的行为均符合 `docs/M2C3_DESIGN.md` §4.3.3/§4.3.4：

- Error 事件与快照补偿共用 `RecentErrorSet`，先后竞争恰一条；
- ErrorSig 含 `epoch/revision/code/message`，跨 epoch 不合并；旧 epoch 晚到保留原 `track_id`；
- 错误清除后新 `error_revision` 不被旧去重抑制；无关 revision 携带旧 error 不重复；
- 同步命令失败恰一条，`CommandErrorKey` 与 `ErrorSig` 双分支均按设计工作；
- `trackId` 始终取 `engine.snapshot().track_id`，不取队列（已用队列已移至 "b" 但快照仍为 "a" 的场景验证）；
- Repeat::One seek/play 失败各发恰一条 `player:error`，不伪报成功、不重复重试、不推进队列，状态以引擎快照为准。

未发现需要保留最小复现并停止修复的真实缺陷。

---

## 7. 未覆盖的测试及原因

以下场景**不在本轮 P1-2 必测清单内**或受范围限制，未新增测试：

1. **`RecentErrorSet` 容量 128 FIFO 淘汰边界**：设计 §8.1.4 提及，但本轮 P1-2 的 13 项必测场景未包含；属于与 P1-1 的 RecentEndedSet 同类的集合边界测试，可按需后续补齐。
2. **Repeat::One Prepared 失败（④ 异步解码失败）经 PlayerService 的端到端路径**：需要真实 `AudioEngine` + 假 backend 集成（设计 §8.3），且其 PlayerService 侧的事件/快照去重路径与 A 组（A2/A3/A4）相同；引擎侧 `on_decoder_failed` 已有 `lyrion-audio` 单测覆盖。本轮限于 `service.rs` 测试边界，不新建集成测试文件。
3. **`emit_command_error` 的 P2-4 边界**（`snapshot.error` 残留旧错误且与本次错误不同 code/message）：属 P2 问题，本轮明确不处理；测试中在独立失败之间显式清除快照错误以保证场景隔离。
4. **R-01 真实桌面心跳 / IPC 延迟（P1-3）**：属于桌面验证阶段，不在本轮范围；仍未验证。

---

## 8. `resolve_track` 契约歧义

- **实现事实**（已由测试 `resolve_track_failure_returns_err_without_player_error_event` 锁定）：
  `Load` / `SetQueue` 的 `resolve_track()` 失败（NotFound / 不可播放 / 无路径）以及纯参数校验失败（空列表、`startIndex` 越界）直接 `return Err`，**不调用 `complete_engine_command`，因此不合成 `player:error`**；不产生事件也就不存在 trackId 误赋。现有队列与播放状态保持不变。
- **文档文本冲突**：
  - `docs/M2C3_DESIGN.md` §4.2.8：同步命令 `Err(e)`「**如需**对外/自动操作上报（`player_*` 或 `Repeat::One`），发唯一 `player:error`」——条件性表述；
  - `docs/M2C_IPC_CONTRACT.md` §3.4：「同步命令失败由 PlayerService 根据命令 `Err` 发**恰一条**」——无条件表述。
- **结论**：与第二轮报告一致，属 **B（契约歧义）**。当前实现遵循设计 §4.2.8 的较窄口径，不违反「不得用队列推断 trackId」硬约束，不构成 bug。
- **本轮处理**：**未修改业务逻辑，也未修改设计文档或 IPC 契约文档**；仅新增测试锁定当前实现行为，等待负责人裁定统一口径后，再决定是否为解析/校验失败补发 `player:error`（并同步更新该测试）。

---

## 9. 当前工作区状态

- 分支：`main`
- HEAD：`531cd951ac377f54b493c8d77c296551e382a1ac`（未变）
- 修改文件：`src-tauri/src/player/service.rs`（+723 / −0，仅 `mod tests`）
- 新增文件：`docs/M2C3_P1_2_TEST_REPORT.md`
- **未 commit、未 push**，等待 ChatGPT 独立复审；未进入 P1-3，未开始 M2-D。
- 注意：本次授权只包括 P1-1 本地校验和 P1-2 测试补齐，**不代表 M2-C.3 已正式验收**。

---

## 附录：完整 Git Diff（`src-tauri/src/player/service.rs`）

```diff
diff --git a/src-tauri/src/player/service.rs b/src-tauri/src/player/service.rs
index e18f630..a9ddda0 100644
--- a/src-tauri/src/player/service.rs
+++ b/src-tauri/src/player/service.rs
@@ -1388,6 +1388,11 @@ mod tests {
         /// When set, the next `load` fails (used to exercise the auto-advance
         /// failure path deterministically). Cleared after one failed load.
         fail_next_load: AtomicBool,
+        /// One-shot failure injections for Repeat::One replay paths.
+        fail_next_seek: AtomicBool,
+        fail_next_play: AtomicBool,
+        seek_count: AtomicU64,
+        play_count: AtomicU64,
     }
 
     impl FakeEngine {
@@ -1398,6 +1403,10 @@ mod tests {
                 play_gate,
                 load_count: AtomicU64::new(0),
                 fail_next_load: AtomicBool::new(false),
+                fail_next_seek: AtomicBool::new(false),
+                fail_next_play: AtomicBool::new(false),
+                seek_count: AtomicU64::new(0),
+                play_count: AtomicU64::new(0),
             })
         }
 
@@ -1405,6 +1414,54 @@ mod tests {
             self.fail_next_load.store(fail, Ordering::Relaxed);
         }
 
+        fn set_fail_next_seek(&self, fail: bool) {
+            self.fail_next_seek.store(fail, Ordering::Relaxed);
+        }
+
+        fn set_fail_next_play(&self, fail: bool) {
+            self.fail_next_play.store(fail, Ordering::Relaxed);
+        }
+
+        /// Mutate the authoritative snapshot without emitting an engine event
+        /// and without clearing `error_revision`. Used to simulate snapshot
+        /// error state whose critical Error event was lost, or an error clear.
+        fn mutate_silent<F: FnOnce(&mut PlaybackStateSnapshot)>(&self, apply: F) {
+            let mut guard = self.state.lock().unwrap();
+            apply(&mut guard);
+        }
+
+        /// Record an error the way the real engine's `set_error` +
+        /// `publish_state` does: bump revision, pin `error_revision` to it,
+        /// optionally update status, and emit only a `StateChanged` event
+        /// (never a critical `Error` event).
+        fn record_snapshot_error(
+            &self,
+            request_id: Option<u64>,
+            error: ApiError,
+            status: Option<PlaybackStatus>,
+        ) -> PlaybackStateSnapshot {
+            let mut guard = self.state.lock().unwrap();
+            guard.revision = guard.revision.wrapping_add(1);
+            guard.error_revision = Some(guard.revision);
+            guard.error = Some(error);
+            guard.request_id = request_id;
+            if let Some(status) = status {
+                guard.status = status;
+            }
+            let snapshot = guard.clone();
+            drop(guard);
+            let meta = AudioEventMeta {
+                epoch: snapshot.epoch,
+                revision: snapshot.revision,
+                request_id: snapshot.request_id,
+            };
+            let _ = self.events.send(AudioEvent {
+                meta,
+                kind: AudioEventKind::StateChanged(snapshot.clone()),
+            });
+            snapshot
+        }
+
         fn mutate<F: FnOnce(&mut PlaybackStateSnapshot)>(
             &self,
             request_id: Option<u64>,
@@ -1471,6 +1528,16 @@ mod tests {
             if let Some(gate) = &self.play_gate {
                 gate.wait();
             }
+            self.play_count.fetch_add(1, Ordering::Relaxed);
+            if self.fail_next_play.swap(false, Ordering::Relaxed) {
+                let error = AudioError::stream_error("injected repeat-one play failure");
+                let _ = self.record_snapshot_error(
+                    request_id,
+                    error.to_api_error(),
+                    Some(PlaybackStatus::Error),
+                );
+                return Err(error);
+            }
             self.mutate(request_id, |snap| {
                 snap.status = PlaybackStatus::Playing;
             });
@@ -1493,9 +1560,16 @@ mod tests {
         }
 
         fn seek(&self, position_ms: u64, request_id: Option<u64>) -> Result<(), AudioError> {
+            self.seek_count.fetch_add(1, Ordering::Relaxed);
+            if self.fail_next_seek.swap(false, Ordering::Relaxed) {
+                let error = AudioError::seek_unsupported("injected seek failure");
+                let _ = self.record_snapshot_error(request_id, error.to_api_error(), None);
+                return Err(error);
+            }
             self.mutate(request_id, |snap| {
                 snap.epoch += 1;
                 snap.position_ms = position_ms;
+                snap.status = PlaybackStatus::Seeking;
             });
             Ok(())
         }
@@ -2648,4 +2722,653 @@ mod tests {
 
         rig.shutdown();
     }
+
+    // ---------- P1-2: Error dedup/compensation & Repeat::One failure paths ----------
+    // Covers docs/M2C3_DESIGN.md §4.3.3/§4.3.4, §8.1.4 and docs/M2C3_SECOND_REVIEW.md P1-2.
+    // Deterministic: events/snapshots are injected before a synchronous command
+    // (get_state) wakes the loop, which drains events then reconciles the snapshot.
+
+    fn error_event(
+        epoch: u64,
+        revision: u64,
+        request_id: Option<u64>,
+        track_id: Option<&str>,
+        code: ApiErrorCode,
+        message: &str,
+    ) -> AudioEvent {
+        AudioEvent {
+            meta: AudioEventMeta {
+                epoch,
+                revision,
+                request_id,
+            },
+            kind: AudioEventKind::Error {
+                error: AudioError::new(code, message),
+                track_id: track_id.map(str::to_string),
+            },
+        }
+    }
+
+    /// Simulate a snapshot error whose critical Error event was lost (no event).
+    fn set_snapshot_error(
+        engine: &FakeEngine,
+        code: ApiErrorCode,
+        message: &str,
+        error_revision: u64,
+        status: PlaybackStatus,
+    ) {
+        engine.mutate_silent(|snap| {
+            snap.error = Some(ApiError::new(code, message));
+            snap.error_revision = Some(error_revision);
+            snap.status = status;
+        });
+    }
+
+    /// Simulate the engine clearing its error.
+    fn clear_snapshot_error(engine: &FakeEngine) {
+        engine.mutate_silent(|snap| {
+            snap.error = None;
+            snap.error_revision = None;
+            snap.status = PlaybackStatus::Playing;
+        });
+    }
+
+    #[test]
+    fn error_event_normal_delivery_emits_single_player_error() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+
+        rig.engine.push_event(error_event(
+            1,
+            11,
+            Some(1),
+            Some("a"),
+            ApiErrorCode::AudioDecodeFailed,
+            "decode failed",
+        ));
+        rig.handle.get_state().unwrap();
+
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 1, "exactly one player:error");
+        assert_eq!(errors[0]["code"], "AUDIO_DECODE_FAILED");
+        assert_eq!(errors[0]["message"], "decode failed");
+        assert_eq!(errors[0]["trackId"], "a");
+        assert_eq!(errors[0]["epoch"], 1);
+        assert_eq!(errors[0]["revision"], 11);
+        assert_eq!(errors[0]["requestId"], 1);
+
+        // Another reconcile round must not re-announce the same event.
+        rig.handle.get_state().unwrap();
+        assert_eq!(rig.sink.events_named("player:error").len(), 1);
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn error_event_lost_compensated_from_snapshot_error() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+        set_snapshot_error(
+            &rig.engine,
+            ApiErrorCode::AudioDecodeFailed,
+            "decode boom",
+            7,
+            PlaybackStatus::Error,
+        );
+
+        rig.handle.get_state().unwrap();
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 1, "compensated exactly one player:error");
+        assert_eq!(errors[0]["code"], "AUDIO_DECODE_FAILED");
+        assert_eq!(errors[0]["message"], "decode boom");
+        assert_eq!(errors[0]["trackId"], "a");
+        assert_eq!(errors[0]["epoch"], 1);
+        assert_eq!(errors[0]["revision"], 7);
+        assert_eq!(errors[0]["requestId"], 1);
+
+        rig.handle.get_state().unwrap();
+        assert_eq!(rig.sink.events_named("player:error").len(), 1);
+        rig.shutdown();
+    }
+
+    #[test]
+    fn snapshot_error_before_late_error_event_no_duplicate() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+        set_snapshot_error(
+            &rig.engine,
+            ApiErrorCode::AudioDecodeFailed,
+            "decode boom",
+            7,
+            PlaybackStatus::Error,
+        );
+        rig.handle.get_state().unwrap();
+        assert_eq!(rig.sink.events_named("player:error").len(), 1);
+
+        // The late Error event matches the compensated ErrorSig and is deduped.
+        rig.engine.push_event(error_event(
+            1,
+            7,
+            Some(1),
+            Some("a"),
+            ApiErrorCode::AudioDecodeFailed,
+            "decode boom",
+        ));
+        rig.handle.get_state().unwrap();
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 1, "late event must not duplicate");
+        assert_eq!(errors[0]["revision"], 7);
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn error_event_before_snapshot_error_no_duplicate() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+        rig.engine.push_event(error_event(
+            1,
+            7,
+            Some(1),
+            Some("a"),
+            ApiErrorCode::AudioDecodeFailed,
+            "decode boom",
+        ));
+        rig.handle.get_state().unwrap();
+        assert_eq!(rig.sink.events_named("player:error").len(), 1);
+
+        // Snapshot later carries the same error at the same error_revision.
+        set_snapshot_error(
+            &rig.engine,
+            ApiErrorCode::AudioDecodeFailed,
+            "decode boom",
+            7,
+            PlaybackStatus::Error,
+        );
+        rig.handle.get_state().unwrap();
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 1, "snapshot compensation must not duplicate");
+        assert_eq!(errors[0]["revision"], 7);
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn duplicate_error_event_same_signature_emitted_once() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+        for _ in 0..2 {
+            rig.engine.push_event(error_event(
+                1,
+                7,
+                Some(1),
+                Some("a"),
+                ApiErrorCode::AudioDecodeFailed,
+                "decode boom",
+            ));
+        }
+        rig.handle.get_state().unwrap();
+
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 1, "duplicate ErrorSig must be deduped");
+        assert_eq!(errors[0]["revision"], 7);
+        assert_eq!(errors[0]["trackId"], "a");
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn errors_across_epochs_are_not_merged() {
+        let rig = start_rig(&["a", "b"]);
+        rig.handle
+            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
+            .unwrap();
+        rig.handle.next().unwrap();
+
+        rig.engine.push_event(error_event(
+            1,
+            7,
+            Some(1),
+            Some("a"),
+            ApiErrorCode::AudioDecodeFailed,
+            "same message",
+        ));
+        rig.engine.push_event(error_event(
+            2,
+            7,
+            Some(2),
+            Some("b"),
+            ApiErrorCode::AudioDecodeFailed,
+            "same message",
+        ));
+        rig.handle.get_state().unwrap();
+
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 2, "epoch is part of ErrorSig");
+        assert_eq!(errors[0]["epoch"], 1);
+        assert_eq!(errors[0]["trackId"], "a");
+        assert_eq!(errors[0]["requestId"], 1);
+        assert_eq!(errors[1]["epoch"], 2);
+        assert_eq!(errors[1]["trackId"], "b");
+        assert_eq!(errors[1]["requestId"], 2);
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn late_old_epoch_error_keeps_origin_track_id_and_does_not_pollute_current() {
+        let rig = start_rig(&["a", "b"]);
+        rig.handle
+            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
+            .unwrap();
+        rig.handle.next().unwrap();
+        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 2);
+
+        // A's decode failure arrives after the user moved to B (epoch 2).
+        rig.engine.push_event(error_event(
+            1,
+            42,
+            Some(1),
+            Some("a"),
+            ApiErrorCode::AudioDecodeFailed,
+            "a decode failed",
+        ));
+        rig.handle.get_state().unwrap();
+
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 1);
+        assert_eq!(errors[0]["trackId"], "a", "origin track preserved");
+        assert_eq!(errors[0]["epoch"], 1);
+        assert_eq!(errors[0]["revision"], 42);
+        assert_eq!(errors[0]["requestId"], 1);
+
+        let state = rig.handle.get_state().unwrap();
+        assert_eq!(state.playback.track_id.as_deref(), Some("b"));
+        assert_eq!(state.playback.epoch, 2);
+        assert_eq!(state.queue.current_index, Some(1));
+        assert!(state.playback.error.is_none());
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn cleared_error_allows_new_error_at_new_revision_without_suppression() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+        set_snapshot_error(
+            &rig.engine,
+            ApiErrorCode::AudioDecodeFailed,
+            "decode boom",
+            10,
+            PlaybackStatus::Error,
+        );
+        rig.handle.get_state().unwrap();
+        assert_eq!(rig.sink.events_named("player:error").len(), 1);
+
+        // Error clears; no event is produced.
+        clear_snapshot_error(&rig.engine);
+        rig.handle.get_state().unwrap();
+        assert_eq!(rig.sink.events_named("player:error").len(), 1);
+
+        // Same code/message recurs at a new error_revision.
+        set_snapshot_error(
+            &rig.engine,
+            ApiErrorCode::AudioDecodeFailed,
+            "decode boom",
+            15,
+            PlaybackStatus::Error,
+        );
+        rig.handle.get_state().unwrap();
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 2, "new error_revision must not be suppressed");
+        assert_eq!(errors[1]["revision"], 15);
+        assert_eq!(errors[1]["epoch"], 1);
+        assert_eq!(errors[1]["trackId"], "a");
+        assert_eq!(errors[1]["code"], "AUDIO_DECODE_FAILED");
+
+        // An unrelated snapshot revision bump carrying the same error_revision
+        // must not re-announce the error.
+        rig.engine.mutate_silent(|snap| {
+            snap.revision += 1;
+        });
+        rig.handle.get_state().unwrap();
+        assert_eq!(rig.sink.events_named("player:error").len(), 2);
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn sync_validation_command_failure_reports_one_error_per_request() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+
+        let err = rig.handle.set_volume(-1.0).unwrap_err();
+        assert_eq!(err.code, ApiErrorCode::Validation);
+        assert!(rig.engine.snapshot().error.is_none());
+
+        // Extra reconcile round must not duplicate the command error.
+        rig.handle.get_state().unwrap();
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 1, "exactly one player:error per request");
+        assert_eq!(errors[0]["code"], "VALIDATION");
+        assert_eq!(errors[0]["requestId"], 2);
+        assert_eq!(errors[0]["trackId"], "a");
+        assert_eq!(errors[0]["epoch"], 1);
+
+        // A different request id is allowed to announce the same failure.
+        let err = rig.handle.set_volume(-2.0).unwrap_err();
+        assert_eq!(err.code, ApiErrorCode::Validation);
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 2);
+        assert_eq!(errors[1]["requestId"], 3);
+        assert_eq!(errors[1]["code"], "VALIDATION");
+        assert_eq!(errors[1]["trackId"], "a");
+        assert!((rig.engine.snapshot().volume - 1.0).abs() < 1e-6);
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn sync_engine_command_failure_shares_dedup_with_snapshot_compensation() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+
+        rig.engine.set_fail_next_seek(true);
+        let err = rig.handle.seek(0).unwrap_err();
+        assert_eq!(err.code, ApiErrorCode::AudioSeekUnsupported);
+        let snap = rig.engine.snapshot();
+        assert_eq!(
+            snap.status,
+            PlaybackStatus::Playing,
+            "seek failure keeps status"
+        );
+        let error_revision = snap.error_revision.expect("engine recorded error_revision");
+
+        // Reconcile observes the same snapshot error; shared ErrorSig dedups it.
+        rig.handle.get_state().unwrap();
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 1, "command failure and compensation dedup");
+        assert_eq!(errors[0]["code"], "AUDIO_SEEK_UNSUPPORTED");
+        assert_eq!(errors[0]["message"], "injected seek failure");
+        assert_eq!(errors[0]["trackId"], "a");
+        assert_eq!(errors[0]["epoch"], 1);
+        assert_eq!(errors[0]["requestId"], 2);
+        assert_eq!(errors[0]["revision"], serde_json::json!(error_revision));
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn sync_command_failure_attribution_by_error_type() {
+        let rig = start_rig(&["a", "b"]);
+        rig.handle
+            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
+            .unwrap();
+
+        // 1) Pure validation failure (no snapshot error) -> command error key.
+        let err = rig.handle.set_volume(-1.0).unwrap_err();
+        assert_eq!(err.code, ApiErrorCode::Validation);
+
+        // 2) Engine rejection recorded in snapshot.error -> shared ErrorSig.
+        rig.engine.set_fail_next_seek(true);
+        let err = rig.handle.seek(0).unwrap_err();
+        assert_eq!(err.code, ApiErrorCode::AudioSeekUnsupported);
+        let error_revision = rig
+            .engine
+            .snapshot()
+            .error_revision
+            .expect("seek failure recorded error_revision");
+        clear_snapshot_error(&rig.engine);
+
+        // 3) Engine internal failure on load. The queue was already moved to
+        // "b", but trackId must come from the engine snapshot ("a"), never
+        // from the queue.
+        rig.engine.set_fail_next_load(true);
+        let err = rig.handle.load("b", 0, true).unwrap_err();
+        assert_eq!(err.code, ApiErrorCode::AudioInternal);
+        let queue = rig.handle.get_queue().unwrap();
+        assert_eq!(queue.current_index, Some(1));
+        assert_eq!(queue.items[1].id, "b");
+        assert_eq!(rig.engine.snapshot().track_id.as_deref(), Some("a"));
+
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 3, "one error per failed command");
+
+        assert_eq!(errors[0]["code"], "VALIDATION");
+        assert_eq!(errors[0]["requestId"], 2);
+        assert_eq!(errors[0]["trackId"], "a");
+        assert_eq!(errors[0]["epoch"], 1);
+
+        assert_eq!(errors[1]["code"], "AUDIO_SEEK_UNSUPPORTED");
+        assert_eq!(errors[1]["requestId"], 3);
+        assert_eq!(errors[1]["trackId"], "a");
+        assert_eq!(errors[1]["epoch"], 1);
+        assert_eq!(errors[1]["revision"], serde_json::json!(error_revision));
+
+        assert_eq!(errors[2]["code"], "AUDIO_INTERNAL");
+        assert_eq!(errors[2]["requestId"], 4);
+        assert_eq!(
+            errors[2]["trackId"], "a",
+            "trackId from engine snapshot, not queue"
+        );
+        assert_eq!(errors[2]["epoch"], 1);
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn resolve_track_failure_returns_err_without_player_error_event() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+
+        // Current implementation follows the narrow reading of design §4.2.8:
+        // resolution/validation failures return Err only and do not synthesize
+        // player:error. This locks current behavior and records the P2-3
+        // contract ambiguity (see docs/M2C3_P1_2_TEST_REPORT.md).
+        let err = rig.handle.load("missing", 0, true).unwrap_err();
+        assert_eq!(err.code, ApiErrorCode::NotFound);
+        let err = rig
+            .handle
+            .set_queue(&ids(&["missing"]), None, Some(0), true)
+            .unwrap_err();
+        assert_eq!(err.code, ApiErrorCode::NotFound);
+        let err = rig
+            .handle
+            .set_queue(&ids(&["a"]), None, Some(3), true)
+            .unwrap_err();
+        assert_eq!(err.code, ApiErrorCode::Validation);
+
+        rig.handle.get_state().unwrap();
+        assert_eq!(
+            rig.sink.events_named("player:error").len(),
+            0,
+            "resolve/validation failures currently emit no player:error"
+        );
+        let state = rig.handle.get_state().unwrap();
+        assert_eq!(state.playback.track_id.as_deref(), Some("a"));
+        assert_eq!(state.queue.current_index, Some(0));
+        assert_eq!(state.queue.items.len(), 1);
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn repeat_one_seek_failure_reports_error_and_stays_ended() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+        rig.handle.set_repeat(RepeatMode::One).unwrap();
+        mark_engine_ended(&rig.engine);
+        rig.engine.set_fail_next_seek(true);
+        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));
+
+        assert!(
+            wait_until(
+                || rig.sink.events_named("player:error").len() == 1,
+                Duration::from_secs(2)
+            ),
+            "repeat-one seek failure did not report an error"
+        );
+
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 1, "exactly one player:error");
+        assert_eq!(errors[0]["code"], "AUDIO_SEEK_UNSUPPORTED");
+        assert_eq!(errors[0]["message"], "injected seek failure");
+        assert_eq!(errors[0]["trackId"], "a");
+        assert_eq!(errors[0]["epoch"], 1);
+        assert_eq!(errors[0]["requestId"], 2, "replay request id");
+        assert_eq!(rig.sink.events_named("player:track-ended").len(), 1);
+
+        assert_eq!(rig.engine.seek_count.load(Ordering::Relaxed), 1);
+        assert_eq!(
+            rig.engine.play_count.load(Ordering::Relaxed),
+            0,
+            "no play after seek failure"
+        );
+        assert_eq!(
+            rig.engine.load_count.load(Ordering::Relaxed),
+            1,
+            "repeat-one must not load"
+        );
+
+        let state = rig.handle.get_state().unwrap();
+        assert_eq!(state.playback.status, PlaybackStatus::Ended);
+        assert_eq!(state.playback.track_id.as_deref(), Some("a"));
+        assert_eq!(state.playback.epoch, 1);
+        assert_eq!(state.queue.current_index, Some(0));
+        assert_eq!(state.queue.items.len(), 1);
+        let snap = rig.engine.snapshot();
+        assert_eq!(
+            errors[0]["revision"],
+            serde_json::json!(snap.error_revision.expect("seek error revision"))
+        );
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn repeat_one_play_failure_reports_error_and_exposes_error_state() {
+        let rig = start_rig(&["a"]);
+        rig.handle
+            .set_queue(&ids(&["a"]), None, Some(0), true)
+            .unwrap();
+        rig.handle.set_repeat(RepeatMode::One).unwrap();
+        mark_engine_ended(&rig.engine);
+        rig.engine.set_fail_next_play(true);
+        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));
+
+        assert!(
+            wait_until(
+                || rig.sink.events_named("player:error").len() == 1,
+                Duration::from_secs(2)
+            ),
+            "repeat-one play failure did not report an error"
+        );
+
+        let errors = rig.sink.events_named("player:error");
+        assert_eq!(errors.len(), 1, "exactly one player:error");
+        assert_eq!(errors[0]["code"], "AUDIO_STREAM_ERROR");
+        assert_eq!(errors[0]["message"], "injected repeat-one play failure");
+        assert_eq!(errors[0]["trackId"], "a");
+        assert_eq!(errors[0]["epoch"], 2, "seek advanced the playback epoch");
+        assert_eq!(
+            errors[0]["requestId"], 2,
+            "seek and play share one replay request id"
+        );
+        assert_eq!(rig.sink.events_named("player:track-ended").len(), 1);
+
+        assert_eq!(rig.engine.seek_count.load(Ordering::Relaxed), 1);
+        assert_eq!(rig.engine.play_count.load(Ordering::Relaxed), 1);
+        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 1);
+
+        let state = rig.handle.get_state().unwrap();
+        let snap = rig.engine.snapshot();
+        assert_eq!(state.playback, snap, "snapshot is authoritative");
+        assert_eq!(state.playback.status, PlaybackStatus::Error);
+        assert_eq!(state.playback.track_id.as_deref(), Some("a"));
+        assert_eq!(state.playback.epoch, 2);
+        assert_eq!(state.queue.current_index, Some(0));
+        assert_eq!(state.queue.items.len(), 1);
+        assert_eq!(
+            errors[0]["revision"],
+            serde_json::json!(snap.error_revision.expect("play error revision"))
+        );
+
+        rig.shutdown();
+    }
+
+    #[test]
+    fn repeat_one_failure_does_not_retry_reannounce_or_advance_queue() {
+        let rig = start_rig(&["a", "b"]);
+        rig.handle
+            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
+            .unwrap();
+        rig.handle.set_repeat(RepeatMode::One).unwrap();
+        mark_engine_ended(&rig.engine);
+        rig.engine.set_fail_next_seek(true);
+        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));
+
+        assert!(wait_until(
+            || rig.sink.events_named("player:error").len() == 1,
+            Duration::from_secs(2)
+        ));
+
+        // Several extra loop rounds must not retry the replay, re-announce the
+        // error/track-ended, or advance the queue.
+        for _ in 0..5 {
+            let state = rig.handle.get_state().unwrap();
+            assert_eq!(state.queue.current_index, Some(0));
+            assert_eq!(state.playback.track_id.as_deref(), Some("a"));
+        }
+
+        assert_eq!(
+            rig.engine.seek_count.load(Ordering::Relaxed),
+            1,
+            "no seek retry"
+        );
+        assert_eq!(
+            rig.engine.play_count.load(Ordering::Relaxed),
+            0,
+            "no play retry"
+        );
+        assert_eq!(
+            rig.engine.load_count.load(Ordering::Relaxed),
+            1,
+            "no queue advance"
+        );
+        assert_eq!(
+            rig.sink.events_named("player:error").len(),
+            1,
+            "no error storm"
+        );
+        assert_eq!(
+            rig.sink.events_named("player:track-ended").len(),
+            1,
+            "no re-announce"
+        );
+        let q = rig.handle.get_queue().unwrap();
+        assert_eq!(q.items.len(), 2);
+        assert_eq!(q.current_index, Some(0));
+
+        rig.shutdown();
+    }
 }
```
