# M2-C.3 P1-1：TrackEnded 确定性测试补齐报告

> 任务性质：**测试补齐任务，非业务重构任务**。
> 基准：`docs/M2C3_DESIGN.md` §4.2.6、`docs/M2C3_SECOND_REVIEW.md` P1-1。
> 状态：**已完成，等待人工复审**。未提交、未推送。

---

## 1. 修改文件清单

| 文件 | 变更 | 说明 |
| :--- | :--- | :--- |
| `src-tauri/src/player/service.rs` | +518 / −0 | **仅测试模块**（`mod tests`，自第 1315 行起）。所有 hunk 均落在 `mod tests {` 内部，业务逻辑零改动。 |

### 1.1 测试辅助设施改动（仅测试代码）

`FakeEngine`（测试用假引擎）新增失败注入能力，用于确定性构造「自动推进失败」路径：

- 结构体新增字段 `fail_next_load: AtomicBool`（带注释）。
- `new()` 中初始化 `fail_next_load: AtomicBool::new(false)`。
- 新增方法 `fn set_fail_next_load(&self, fail: bool)`，以 `Ordering::Relaxed` 存储。
- `EngineControl::load` 开头在 `load_count.fetch_add` 之后插入：
  ```rust
  if self.fail_next_load.swap(false, Ordering::Relaxed) {
      return Err(AudioError::internal("injected auto-advance load failure"));
  }
  ```
  使用 `swap(false)` 保证**只失败一次**，避免污染后续断言。

> 以上均为测试辅助设施，不触碰 `PlayerService` / `AudioEngine` 业务逻辑。

### 1.2 新增测试辅助函数

- `fn track_ended(epoch, revision, request_id, track_id) -> AudioEvent`：构造带显式来源归因的 TrackEnded 引擎事件。
- `fn mark_engine_ended(engine: &FakeEngine)`：将权威引擎快照标记为 `Ended`（保留当前 epoch/track）。

---

## 2. 与 P1-1 逐项对应关系

| P1-1 要求 | 覆盖测试 | 结果 |
| :--- | :--- | :--- |
| **A①** TrackEnded 事件正常送达时，只触发一次自动推进 | `track_ended_normal_delivery_advances_exactly_once`（与既有 `track_ended_auto_advances_through_real_queue_with_fresh_request_id` 互补） | ✅ pass |
| **A②** TrackEnded 事件丢失，但 snapshot.status=Ended 时补偿推进 | `track_ended_event_lost_compensated_from_ended_snapshot` | ✅ pass |
| **A③** Snapshot 先到、事件后到，不重复推进 | `snapshot_ended_before_late_track_ended_event_no_double_advance` | ✅ pass |
| **A④** 事件先到、Snapshot 后到，不重复推进 | `track_ended_event_before_snapshot_no_double_advance` | ✅ pass |
| **B⑤** 同一 `(epoch, track_id)` 重复收到 TrackEnded，只处理一次 | `duplicate_track_ended_event_processed_once` | ✅ pass |
| **B⑥** 旧 epoch 的 TrackEnded 晚到，不得推进当前曲目 | `stale_epoch_track_ended_does_not_advance_current` | ✅ pass |
| **B⑦** RecentEndedSet 容量 64 淘汰行为，不得因容量限制错误重复推进 | `recent_ended_set_capacity_eviction_behavior` | ✅ pass |
| **C⑧** Repeat 模式下 TrackEnded 行为符合设计 | `repeat_one_track_ended_replays_current_track`、`repeat_all_track_ended_wraps_at_queue_end` | ✅ pass |
| **C⑨** Shuffle 模式下 TrackEnded 行为符合设计 | `shuffle_track_ended_advances_in_shuffled_order` | ✅ pass |
| **C⑩** 空队列时收到 TrackEnded，不得错误推进或崩溃 | `track_ended_with_empty_queue_is_safe` | ✅ pass |
| **D⑪** 自动推进失败时，状态和错误处理符合设计 | `auto_advance_failure_marks_ended_and_reports_error_without_retry` | ✅ pass |
| **D⑫** 用户命令抢先于自动推进，不得重复推进或覆盖用户意图 | `user_load_before_track_ended_preserves_user_intent` | ✅ pass |

**P1-1 全部 12 项要求均已覆盖，无遗漏场景。**

---

## 3. 各测试覆盖场景与断言要点

### A. 事件与 Snapshot 补偿

**`track_ended_normal_delivery_advances_exactly_once`**（A①）
- 队列 `[a, b]`，注入 `track_ended(epoch=1, rev=1, req=1, "a")`。
- 断言：推进到 `b`；`player:track-ended` 恰好 1 条且 `trackId=="a"`；`load_count==2`（初始加载 + 恰好一次推进）；`current_index==1`。

**`track_ended_event_lost_compensated_from_ended_snapshot`**（A②）
- 不注入 TrackEnded 事件，仅 `mark_engine_ended`（快照 Ended）。
- 断言：补偿合成 1 条 `player:track-ended`（`trackId=="a"`）；推进到 `b`；`load_count==2`。

**`snapshot_ended_before_late_track_ended_event_no_double_advance`**（A③）
- 先 `mark_engine_ended` 触发补偿推进到 `b`（epoch 2），再注入迟到的 `track_ended(epoch=1, rev=50, "a")`。
- 断言：`player:track-ended` 仍为 1（迟到事件不重复播报）；`load_count` 仍为 2（不重复推进）；当前仍为 `b`。

**`track_ended_event_before_snapshot_no_double_advance`**（A④）
- 单曲目队列 `[a]`，先注入 `track_ended(epoch=1, "a")`，再 `mark_engine_ended`，同步唤醒。
- 断言：`player:track-ended` 仅 1 条（事件路径与快照补偿不重复播报）；`load_count==1`（单曲目不推进）。

### B. 幂等与 Epoch

**`duplicate_track_ended_event_processed_once`**（B⑤）
- 注入两条相同的 `track_ended(epoch=1, rev=1, req=1, "a")`。
- 断言：`player:track-ended` 仅 1 条（去重）；`load_count==2`（不重复推进）。

**`stale_epoch_track_ended_does_not_advance_current`**（B⑥）
- 队列 `[a,b,c]`，用户 `next()` 推进到 `b`（epoch 2），再注入旧 epoch=1 的 `track_ended("a")`。
- 断言：`player:track-ended` 为 0（旧 epoch 被忽略）；`load_count==2`（不推进）；当前仍为 `b`、`current_index==1`。

**`recent_ended_set_capacity_eviction_behavior`**（B⑦）
- 单曲目队列 + Repeat::Off（不推进，仅标记）。注入 64 个不同 key `(epoch=1, k0..k63)`。
- 断言：64 条 `player:track-ended`；重复 `k63` 去重（仍 64）；新 key `k64` 触发 FIFO 淘汰最旧 `k0`，播报第 65 条；已淘汰的 `k0` 再次出现被视为新 key，播报第 66 条；全程 `load_count==1`（无推进）。

### C. 队列行为

**`repeat_one_track_ended_replays_current_track`**（C⑧ RepeatOne）
- 单曲目 `[a]` + `RepeatMode::One`，注入 `track_ended(epoch=1, "a")`。
- 断言：epoch 推进到 2（通过 seek 重放）；`player:track-ended` 1 条；当前仍为 `a`；status 为 `Playing`；`load_count==1`（不加载新曲目）。

**`repeat_all_track_ended_wraps_at_queue_end`**（C⑧ RepeatAll）
- 队列 `[a,b]` + `RepeatMode::All`，`next()` 到 `b`（epoch 2），注入 `track_ended(epoch=2, "b")`。
- 断言：回绕到 `a`；`player:track-ended` 1 条；`load_count==3`（回绕加载首曲）；`current_index==0`。

**`shuffle_track_ended_advances_in_shuffled_order`**（C⑨）
- 队列 `[a,b,c]` + `set_shuffle(true)` + `RepeatMode::All`（保证下一首必为不同曲目，消除随机排列不确定性）。
- 断言：推进到非 `a` 的曲目；`player:track-ended` 1 条；`load_count==2`；新曲目命中队列项且 `current_index` 与之对应。

**`track_ended_with_empty_queue_is_safe`**（C⑩）
- 不 `set_queue`（空队列，`current_index=None`），注入 `track_ended(epoch=0, req=None, "a")`。
- 断言：`player:track-ended` 1 条（仍播报）；`load_count==0`（不推进）；队列为空、`current_index==None`；不崩溃。

### D. 竞态与失败路径

**`auto_advance_failure_marks_ended_and_reports_error_without_retry`**（D⑪）
- 队列 `[a,b]`，`set_fail_next_load(true)` 注入自动推进加载失败，注入 `track_ended(epoch=1, "a")`。
- 断言：出现 1 条 `player:error`；`player:track-ended` 1 条；`load_count==2`（一次推进尝试）；再次同步唤醒后无重试风暴（`player:track-ended` 仍 1、`load_count` 仍 2）。

**`user_load_before_track_ended_preserves_user_intent`**（D⑫）
- 队列 `[a,b]`，用户 `load("b", 0, true)` 抢先推进到 `b`（epoch 2），再注入旧 epoch=1 的 `track_ended("a")`。
- 断言：`player:track-ended` 为 0（迟到结束不播报）；`load_count==2`（不自动推进覆盖用户意图）；当前为 `b`、`current_index==1`。

---

## 4. 确定性说明

所有测试均为**确定性**，不依赖随机 sleep 或脆弱时间窗口：

1. **事件/快照先注入，再同步唤醒**：所有引擎事件与快照状态在派发同步命令之前注入。通过 `rig.handle.get_state()`（同步命令）唤醒事件循环，其内部执行顺序固定为 `drain_engine_events()` → `reconcile_snapshot()`，消除竞态不确定性。
2. **`wait_until` 轮询 + 最终再判定**：`wait_until(predicate, Duration::from_secs(2))` 以 5ms 间隔轮询，超时后最终再判定一次，避免固定 sleep 的脆弱性。
3. **推进次数与曲目身份显式断言**：每个测试均断言 `load_count`（推进次数）、`player:track-ended` 事件条数与 `trackId`、`playback.track_id` 与 `queue.current_index`（曲目身份），而非仅验证函数返回成功。
4. **Shuffle 测试的确定性构造**：Shuffle 的 `order` 为随机排列，测试通过 `RepeatMode::All` 保证下一首必为不同曲目，断言「推进到不同曲目 + 命中队列项」而非具体曲目名，消除随机性。
5. **失败注入一次性**：`fail_next_load` 使用 `swap(false)`，保证只失败一次，不污染后续断言。

---

## 5. 是否发现业务逻辑缺陷

**未发现业务逻辑缺陷。**

全部 13 个新增测试的断言均与 `docs/M2C3_DESIGN.md` §4.2.6 描述的 TrackEnded 补偿对账与幂等设计一致，实际行为与预期行为完全吻合：

- 事件路径与快照补偿路径共用同一 `recent_ended` 集合，去重幂等正确。
- 旧 epoch 守卫、重复事件去重、RecentEndedSet FIFO 淘汰均符合设计。
- Repeat/Shuffle/空队列场景行为符合设计。
- 自动推进失败被正确记录（`player:error`）且不重试（ended key 已标记）。
- 用户命令抢先时，旧 epoch 结束事件被正确忽略，不覆盖用户意图。

> 说明：编写测试期间曾出现一次**测试代码自身的语法错误**（13 处 `start_rig(&[...])` 的切片闭合 `]` 被误写为 `)`），导致编译失败。该错误属于测试代码笔误，**非业务逻辑缺陷**，已修复（将 `)` 改回 `]`），修复后编译与测试全部通过。此过程未触碰任何业务代码。

---

## 6. 验证命令及真实结果

所有命令均在 `G:\Github-Warehouse\Lyrion` 下执行，结果为真实输出。

### 6.1 单元测试

```text
命令：cargo test --manifest-path G:\Github-Warehouse\Lyrion\Cargo.toml -p lyrion
退出码：0
```

```text
running 32 tests
... (全部 ok) ...
test result: ok. 32 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.83s

running 0 tests
test result: ok. 0 passed; 0 failed; ...

running 2 tests   (tests\scan_to_db.rs)
test scan_to_sqlite_add_and_incremental_skip_roundtrip ... ok
test move_preserves_id_and_delete_marks_missing ... ok
test result: ok. 2 passed; 0 failed; ...

Doc-tests lyrion_lib: 0 passed; 0 failed
```

- 既有 19 个测试 + 新增 13 个测试 = **32 passed; 0 failed**。
- 唯一警告为预存在的 `unused dependency`（`lyrion-lyrics`、`lyrion-providers`），与本次改动无关。

### 6.2 格式检查

```text
命令：cargo fmt --manifest-path G:\Github-Warehouse\Lyrion\Cargo.toml --all -- --check
退出码：0
```

格式化通过，无 diff。

### 6.3 Clippy

```text
命令：cargo clippy --manifest-path G:\Github-Warehouse\Lyrion\Cargo.toml -p lyrion --all-targets -- -D warnings
退出码：0
```

无 clippy lint 错误。仅出现预存在的 `unused dependency` cargo 警告（非 clippy lint，不导致失败）。

---

## 7. 未覆盖场景及原因

**无未覆盖场景。** P1-1 列出的 12 项要求均已由上述 13 个测试（含 1 个补充测试）完整覆盖。

---

## 8. 工作区状态

- 分支：`main`
- 修改文件：`src-tauri/src/player/service.rs`（+518 / −0，仅测试模块）
- 新增文件：`docs/M2C3_P1_1_TEST_REPORT.md`（本报告）
- **未提交、未推送**，等待人工复审。
