# M2B1_CALLBACK_SAFETY_REPORT.md — Lyrion M2-B.1 音频回调实时安全修复报告

- 日期：2026-12-21（Asia/Shanghai）
- 范围：仅 **M2-B 回调实时安全收尾**（`crates/lyrion-audio` 的 Consumer 生命周期/所有权转移、分配器测试、压力测试与回归）。未开始 M2-C；未实现 Opus/HTTP 流/Navidrome/播放器 UI/DB/前端变更；未新增依赖。
- 关联：`M2B_REPORT.md` §10、`M2B_CHANGELOG.md` §6、`OPEN_DECISIONS.md` O-10、`AUDIO_ENGINE_DESIGN.md` §16（§16.2/§16.3/§16.10）。

---

## 1. 原始问题（审查发现）

审查 `crates/lyrion-audio/src/stream.rs`（M2-B 实现）确认以下违反严格实时回调约束的路径：

1. `CallbackState::retire_consumer`：当 `retired_tx`（`crossbeam_channel::bounded(64)`）已满、4 槽 `retired_overflow` 也全部占用时，执行 `drop(old)`。
2. `retire_consumer`：当 `retired_tx` 返回 `Disconnected` 时，执行 `drop(old)`。
3. `CallbackState::drain_overflow`：重新存放失败时，若 `retired_overflow[0]` 已被占用，会隐式 drop 返回的 `old`（`try_send` 的 `Err(old)` 在分支结束后被丢弃）。
4. `tests/engine_callback_alloc.rs`：全局计数分配器只统计 `alloc`/`alloc_zeroed`/`realloc`，**不统计 `dealloc`**；因此 M2-B 报告中的“零分配”不能证明回调路径不执行堆释放；且计数区间未做线程隔离，理论上可能把其他线程的分配算入。

这些路径可能在 CPAL 实时回调线程上触发 `RingConsumer` 的析构（释放其 `Arc<HeapRb>` 引用；若为最后一个引用则释放 ring 内存），违反“回调不分配、不释放、不阻塞、不丢弃 Consumer、不丢失资源”的要求。`drop`/隐式丢弃本身不能通过删除语句或 `mem::forget` 解决，必须重构 Consumer 所有权与生命周期。

---

## 2. 修复后的所有权模型

### 2.1 传输结构（无锁、预分配、无“断开”状态）

用 `ringbuf 0.6`（既有依赖）的预分配 SPSC ring 替换 `crossbeam_channel` 作为 pending/retired 传输：

| 结构 | 类型 | 容量 | 生产者 | 消费者 | 说明 |
| --- | --- | --- | --- | --- | --- |
| pending | `HeapRb<PendingConsumer>` = `HeapRb<(u64, RingConsumer)>` | `PENDING_CONSUMER_CAPACITY = 32` | 控制线程 `pending_prod` | 回调 `pending_cons` | 发布新 epoch 的 consumer；`try_push` 满时把 `(epoch, consumer)` 退回控制线程（控制线程处理/丢弃，非实时） |
| retired | `HeapRb<RingConsumer>` | `RETIRED_CONSUMER_CAPACITY = 128` | 回调 `retired_prod` | 控制线程 `retired_cons` | 旧 consumer 交给控制线程 drop；无 disconnected 状态（控制线程持有 consumer 端直到 stream 关闭） |
| overflow | `[Option<RingConsumer>; 34]`（`RETIRED_OVERFLOW_CAPACITY = PENDING_CONSUMER_CAPACITY + 2`） | 34 槽（固定数组，位于 `CallbackState`） | 回调 | 回调（`drain_overflow` 回送 retired ring）或 `CallbackState::drop` | retired ring 满时的回调本地暂存；不分配 |
| held_new | `Option<PendingConsumer>`（1 槽） | 1 | 回调 | 回调 | 已从 pending 弹出、但因旧 consumer 无法退休而暂未采纳的新 consumer；占用时不再弹出更多 pending |

`CallbackState` 字段：

```text
pending_cons: HeapCons<(u64, RingConsumer)>
retired_prod: HeapProd<RingConsumer>
consumer: Option<(u64, RingConsumer)>      // 当前正在使用的 consumer
held_new: Option<(u64, RingConsumer)>      // 已弹出但尚未采纳的新 consumer（容量 1）
retired_overflow: [Option<RingConsumer>; 34]
local_epoch: u64
gain: f32
scratch: Vec<f32>                           // 预分配，不在回调扩容
```

### 2.2 不变量

- **INV-1（回调不 drop）**：`CallbackState::callback` 及其调用的所有函数中不存在 `RingConsumer` 的 `drop`/隐式丢弃路径；每个被移除的 consumer 要么被移入 `retired_prod`，要么存入 `retired_overflow`，要么保持/恢复在 `consumer` 或 `held_new`。
- **INV-2（不丢 Consumer）**：对任意时刻，`created = retired_drained_total + retired_len + pending_len + 1(active consumer) + overflow_parked`，且 `0 ≤ overflow_parked ≤ 34`；压力测试在每次回调后断言该守恒式。
- **INV-3（旧 epoch 隔离）**：回调只从 `consumer` 中 epoch 等于 `shared.current_epoch` 且 `ready_epoch == epoch`、`output_enabled == 1` 的 ring 取 PCM；若因 retired/overflow 满而未能采纳最新 epoch，`consumer` 仍是旧 epoch，`consumer_matches == false`，回调整体输出静音且 `frames_rendered` 不增加。旧 PCM 物理上只存在于旧 ring，不可能进入新 ring 或新 epoch 输出。
- **INV-4（不阻塞）**：回调只使用 `try_pop`/`try_push`/`is_full`/固定数组/原子量；没有 `send`/`recv`、锁、睡眠或等待。
- **INV-5（最终由非实时路径释放）**：所有 consumer 最终在控制线程 `RealBackend::drop`/`close_backend` 的 `drain_retired` 或 `retired_cons` 析构中释放；`CallbackState::drop` 仅在显式流 teardown（CPAL 工作线程在回调循环退出后，或测试线程）执行，把剩余 consumer 交回 retired ring，由控制线程释放（容量按最坏情况设计；仅当 ring 已满时才在 teardown 线程释放，绝不在回调中发生）。

### 2.3 关键算法

**`adopt_pending`**（每次回调入口执行，最多采纳 `PENDING_CONSUMER_CAPACITY` 个）：

1. `drain_overflow()`：按槽位顺序把 `retired_overflow` 中暂存的 consumer `try_push` 到 `retired_prod`；成功则槽位清空；失败（retired 满）则**放回原槽位**并停止（修复旧代码隐式 drop）。
2. 循环（`adopts < 32`）：
   - 若 `held_new` 为空：
     - 若 `consumer.is_some()` 且 `!overflow_has_free()` 且 `retired_prod.is_full()` → `break`（**不弹出** pending；先保留当前 consumer，等待控制线程排空 retired）。
     - `pending_cons.try_pop()` → `Some` 存入 `held_new`，`None` → `break`。
   - 若 `held_new` 仍为空 → `break`。
   - 若 `consumer.take()` 得到 `(old_epoch, old)`：调用 `try_retire(old)`：
     - `retired_prod.try_push(old)` 成功 → 旧 consumer 已交给控制线程；
     - 失败返回 `old` → `park_overflow(old)` 找空闲槽存放；
     - 仍失败（overflow 满，理论上被前置检查排除）→ 把 `old` 放回 `consumer`，保留 `held_new`，`break`（不 drop、不阻塞）。
   - `held_new.take()` 取出 `(epoch, consumer)` 设为当前 `consumer`，`adopted_epoch.fetch_max(epoch)`，`adopts += 1`。

**`try_retire`**：`retired_prod.try_push(old)`；`Err(old)` 时 `park_overflow(old)`；若 overflow 满返回 `Err(old)` 给调用方恢复，**函数本身不 drop**。

**`drain_overflow`**：`slot.take()` → `try_push`；`Err(old)` → `*slot = Some(old); break;`（放回同一槽，**不 drop**）。

**`CallbackState::drop`**（显式 teardown，非回调）：依次把 `consumer`、`held_new`、`retired_overflow` 中的 consumer `try_push` 到 `retired_prod`；容量按 `RETIRED_CONSUMER_CAPACITY = 128 ≥ 1 + 1 + 34` 设计，且 `RealBackend::drop` 在停止流前先在控制线程排空 retired，因此引擎 teardown 时这些 push 均可成功，consumer 最终在控制线程释放。若 ring 已满（仅异常路径），余下项在该 teardown 线程释放并注释说明，绝不在实时回调内发生。

**`RealBackend` 字段顺序与 Drop**：`_stream`（最先 drop，停止 CPAL 工作线程并触发 `CallbackState::drop`）→ `info` → `pending_prod`（在控制线程释放 pending ring 中残留项）→ `retired_cons`（最后在控制线程释放 retired ring 中残留 consumer）。`RealBackend::drop` 在字段析构前先在控制线程 `try_pop` 排空 `retired_cons` 并 drop，为 teardown 交回的 consumer 腾出空间。

**引擎控制线程**：`ControlState::retire_consumers`/`close_backend` 每轮从 `retired_cons` 排空到 `Vec` 并在控制线程 drop；`publish_consumer` 在 pending ring 满时重试（≤50 ms），失败返回的 consumer 在控制线程处理。

---

## 3. 每条回调退出路径的内存生命周期

| 退出路径 | 触发的 Consumer 移动 | 是否有分配/释放 | 最终释放位置 |
| --- | --- | --- | --- |
| `channels == 0` 早退 | 无（不触碰 consumer；仅 `internal_warning_count += 1`） | 无 / 无 | 不适用 |
| 采纳后 `!active`（未启用/未 ready/epoch 不匹配）写静音返回 | 仅 `adopt_pending` 中的移动（见下）；不读取旧 ring | 无 / 无 | 被退休的 consumer → 控制线程；当前 consumer 保留 |
| 活跃播放分块循环结束（含 underrun/EOF 静音） | `consumer.as_mut()` 仅借用调用 `pop_slice`；无所有权转移 | 无 / 无 | 当前 consumer 保留到下一次采纳或 teardown |
| `adopt_pending`: `pending_cons.try_pop` → `held_new` | 移动 `(epoch, consumer)` | 无 / 无 | 下一步移入 `consumer` 或保留在 `held_new` |
| `adopt_pending`: `consumer.take` → `try_retire` → `retired_prod.try_push` Ok | 旧 consumer 移入 retired ring | 无 / 无 | 控制线程 `drain_retired` / `retired_cons` drop |
| `adopt_pending`: `try_retire` → retired 满 → `park_overflow` Ok | 旧 consumer 移入 overflow 槽 | 无 / 无 | 后续回调 `drain_overflow` 移入 retired ring → 控制线程；或 `CallbackState::drop` 交回 retired ring → 控制线程 |
| `adopt_pending`: `try_retire` Err（overflow 满） | 旧 consumer 放回 `consumer`；新 consumer 留在 `held_new`；`break` | 无 / 无 | 当前 consumer 保留；`held_new` 保留；等待控制线程排空后重试 |
| `adopt_pending`: 采纳 `held_new` 为当前 consumer | 移动 `(epoch, consumer)` | 无 / 无 | 当前 consumer 保留到下一次退休/teardown |
| `drain_overflow`: `slot.take` → `try_push` Ok | 移入 retired ring | 无 / 无 | 控制线程 |
| `drain_overflow`: `try_push` Err | `old` 放回原槽，停止 | 无 / 无 | 保留在 overflow，下次重试/teardown |
| `CallbackState::drop`（显式流 teardown，CPAL 工作线程在回调循环结束后或测试线程） | `consumer`/`held_new`/`overflow` → `retired_prod` | teardown 线程可能 push 失败时释放（仅异常容量场景；引擎路径不触发） | 控制线程 `retired_cons` 析构 |
| `RealBackend::drop` / `close_backend`（控制线程） | 排空 `retired_cons` 并 drop；`_stream` drop 触发 `CallbackState::drop`；`pending_prod`/`retired_cons` 析构清理残留 | 控制线程释放 | 控制线程 |
| CPAL `err_fn`（错误回调） | 不涉及 Consumer；仅原子写错误码/计数 | Lyrion 代码无分配/释放/锁/日志（见 §8 外部限制） | 不适用 |

结论：回调数据路径（`CallbackState::callback`）在全部退出路径上 **不执行堆分配、不执行堆释放、不执行锁等待、不执行 I/O/日志/解码/阻塞**，且不丢弃任何 Consumer。

---

## 4. 分配器测试（`tests/engine_callback_alloc.rs`）

### 4.1 实现方式

- 全局分配器 `CountingAllocator` 包装 `System`，分别统计 `alloc`、`alloc_zeroed`、`realloc`、`dealloc`。
- 计数器为 **thread-local**（`Cell<bool>` + 4×`Cell<usize>`，`const` 初始化、无析构），只在调用 `CallbackState::callback` 的线程且 `COUNTING_ENABLED=true` 时计数；测试框架、断言与其他线程的分配/释放不会被计入。
- `measure(f)`：清零计数 → 开启计数 → 仅执行 `f`（`probe.render(&mut out)`，输出缓冲与夹具均在区间外准备）→ 关闭计数 → 读取计数。所有断言、夹具准备、epoch 发布、retired 排空均在统计区间外完成。
- 预热（`CallbackProbe::new`、首次 render、drop）在统计区间外完成。

### 4.2 测试与计数结果

| 测试 | 内容 | 实测计数 |
| --- | --- | --- |
| `counting_allocator_tracks_all_four_operations` | instrumentation 自检：`Vec::with_capacity(64)` + drop | `alloc=1, alloc_zeroed=0, realloc=0, dealloc=1` |
| 同上 | `vec![0u8; 1024]` + drop | `alloc_zeroed≥1, dealloc=1` |
| 同上 | `Vec::with_capacity(16)` → `resize(4096)` + drop | `realloc≥1, dealloc≥1` |
| `counters_are_isolated_per_thread` | 另一线程做 2,000 次 512B Vec 分配/释放；本线程 measured 一次 32B `with_capacity` | 本线程 `alloc=1, dealloc=1`（未被其他线程污染） |
| `callback_path_makes_no_allocations_or_deallocations_for_arbitrary_sizes_channels_and_epochs` | 1/2/6 声道 × 帧数 `[0,1,7,1024,2185,10000]` × `f32`/`i16` + epoch 切换 + 音量/静音变化，共 39 次 measured 回调 | 每次 `alloc=0, alloc_zeroed=0, realloc=0, dealloc=0` |
| `callback_with_full_retired_ring_and_overflow_makes_no_allocations_or_deallocations` | 先把 retired ring 填满（128）、overflow 填到 32，再 measured 回调 1：overflow 满 34 后停止采纳（旧 epoch 静音）；控制线程排空 retired 后 measured 回调 2：overflow flush + 采纳全部 pending（193 epoch 共 192 个 consumer 交回控制线程） | 两次均 `alloc=0, alloc_zeroed=0, realloc=0, dealloc=0` |

- 合计 **41 次 measured 回调**：`alloc=0`、`alloc_zeroed=0`、`realloc=0`、`dealloc=0`。
- 测试局限：计数器为线程局部，证明的是**执行 `CallbackState::callback` 的线程在该函数内**没有堆分配/释放；不能观测 CPAL/WASAPI 自身内部或其它线程的分配（不属于 Lyrion 回调代码），也**未在真实 WASAPI 回调线程上挂接计数分配器**（Release 二进制未含计数分配器）。因此另有 §5 的独立生命周期/压力验证与真实设备行为验证。

---

## 5. 压力测试与生命周期验证

### 5.1 `tests/engine_callback_stress.rs`（CallbackProbe 驱动真实 `CallbackState::callback`）

| 测试 | 覆盖场景 | 断言与结果 |
| --- | --- | --- |
| `delayed_control_drain_overflow_pressure_and_epoch_isolation` | 1) 控制侧主动延迟消费 retired consumer；2) 16 轮 × 最多 32 个 epoch（创建 > `retired 128 + overflow 34 = 162` 个 consumer）；3) retired ring 达到容量；4) overflow 34 槽全部占用；5) pending 队列达到容量 32；6) 不同回调长度/帧数 | PASS：达到并断言 `retired_len == 128`、`parked == 34`、`pending_len == 32`；每次回调后消费者守恒 `0 ≤ parked ≤ 34`；未采纳最新 epoch 时输出严格全 0 且 `frames_rendered` 不增（旧 PCM 不混入）；采纳后非零样本只能等于当前 epoch 值；最终 `pending=0`、`retired=0`、`adopted==latest`、`retired_drained_total == created - 1` |
| `pending_backlog_is_bounded_and_recovers_completely` | pending 队列积压 32；第 33 次发布被拒绝（返回 consumer 到控制侧） | PASS：拒绝后队列未损坏；一次回调采纳全部 32 个，输出最新 epoch 值；`retired_drained == 32`；无丢失 |
| `interleaved_epochs_output_toggles_and_partial_drains_never_lose_consumers` | 120 步混合：可变批量发布、可变回调长度（1–48 帧）、输出开关、音量/静音切换、周期性部分排空 retired | PASS：每步 `adopted_epoch` 单调、`parked ∈ [0,34]`、`pending_len ≤ 32`、`retired_len ≤ 128`；最终全部排空，`retired_drained == created - 1` |

### 5.2 `crates/lyrion-audio/src/stream.rs` 单元测试（新增 4 个）

- `retired_full_parks_in_overflow_and_drains_without_loss`：retired 满后旧 consumer 进入 overflow；控制线程排空 retired 后下一回调把 overflow 项交回 retired ring（不丢弃）。
- `overflow_full_defers_adoption_without_drop_and_isolates_epochs`：overflow 满时停止采纳（consumer epoch 163 ≠ current_epoch 193 → 输出全 0、时钟不推进），再次回调仍不丢失/不 panic；排空 retired 后下一回调 flush overflow 并采纳至 epoch 193，输出最新 epoch PCM，`retired_drained == 192 == created - 1`。
- `pending_ring_full_rejects_publish_without_corruption`：pending 满时发布返回错误（consumer 退回控制侧），队列不损坏；pump 后全部采纳、retired 计数正确。
- `callback_state_drop_hands_remaining_consumers_to_retired_ring`：retired 128 + overflow 34 + 当前 1 + pending 30 的状态下，先排空 retired 再 drop `CallbackState`：Drop 把当前 + overflow 共 35 个 consumer 交回 retired ring（`occupied_len == 35`），pending 仍 30；随后控制线程释放全部，无丢失。

### 5.3 `crates/lyrion-audio/src/engine_tests.rs` 新增 2 个引擎级压力测试

- `rapid_many_seeks_with_concurrent_pumping_preserve_latest_epoch`：30 s WAV，独立泵线程持续驱动 Fake 回调；连续 80 次 Seek 全部成功，最终 epoch = 初始 + 80、状态 `Playing`、无 Error 事件、`stream_error_count=0`、`internal_warning_count=0`、`detached_decoders=0`；Stop 后关闭后端。
- `mixed_load_seek_pause_stop_cycles_release_all_resources`：6 轮 Load（autoplay true/false 交替）→ Play → Seek → Pause → Stop，每轮 Stop 后关闭后端（`closed_count` 递增至 6）；无 Error 事件、无 internal warning/detached decoder；`shutdown` 后 `closed_count == 6`。

---

## 6. 回归测试与真实设备结果

### 6.1 自动化回归（本地真实执行）

| 命令 | 结果 |
| --- | --- |
| `cargo test -p lyrion-audio --lib` | **64 passed; 0 failed**（engine 15、decoder 8、stream 13、output 7、pcm 7、resampler 6、clock 4、ring 4） |
| `cargo test -p lyrion-audio` | **72 passed; 0 failed**（lib 64 + callback_realtime 1 + engine_callback_alloc 4 + engine_callback_stress 3） |
| `cargo test --workspace` | **117 passed; 0 failed**（audio 72、core 12、db 17、providers 13、src-tauri 3） |
| `cargo fmt --all -- --check` | PASS（exit 0） |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS（0 warnings） |
| `node scripts/check-rust-licenses.mjs` | PASS（355 registry packages；无依赖变化） |
| `npm run license:check` / `typecheck` / `test` / `build` | PASS（159 packages / tsc exit 0 / 4 tests / vite build exit 0） |
| `cargo deny check licenses` / `bans` | PASS（本地 0.22.3 与 CI 0.21.0 均 `bans ok, licenses ok`） |
| `cargo audit` | exit 0（沿用既有 4 个 allowed unmaintained 告警） |

### 6.2 Windows Release 真实设备回归（2026-12-21 09:07，`m2b-engine.exe`）

- 本次运行 `m2b-engine --list` **仅枚举到 1 个端点**：`扬声器 (Realtek(R) Audio)`（48 kHz/2ch/f32，默认）。M2-B 时的 EDIFIER 蓝牙与 NVIDIA HDMI 端点当时未出现在枚举中。
- 可重新验证的用例（均通过）：
  - t02 默认设备 3 s 播放（Realtek 48k）：Ended，`rendered_frames=144000`、`underrun=0`、`stream_errors=0`、`latency≈31.97 ms`、max_cb=1056。
  - t03 Realtek 3 s 播放：Ended，`rendered_frames=144000`、`underrun=0`、`stream_errors=0`。
  - t05 暂停/恢复（800 ms 暂停 700 ms 后恢复，3 s Stop）：暂停期间 rendered/位置冻结，恢复后继续；Stopped 后设备释放；underrun=0。
  - t06 Seek 10 s：Seeking→Playing；underrun=0。
  - t07 25 次快速连续 Seek：全部 Ok，epoch=28，无 Error 事件；underrun=0。
  - t08/t09/t10/t11 设备切换用例：因仅 Realtek 可用，H24F8/EDIFIER 打开失败后均回退到默认 Realtek 成功（位置连续、underrun=0）；**未实际切换到第二个物理端点**。
  - t12 6 声道 5.1 WAV 下混立体声：Ended，`rendered_frames=96000`（2 s×48k），underrun=0。
  - t13 无效文件：`AUDIO_UNSUPPORTED_FORMAT` + Error；t14 缺失文件/ t15 无效设备 Load 错误路径正常。
  - t16 `--no-autoplay` Ready→Play：Ended，`rendered_frames=144000`，underrun=0。
  - t17 `--start-ms 12000`：从 12000 ms 起播并 Stop；underrun=0。
  - t18 44.1 kHz 源 → 48 kHz 重采样 3 s：Ended，`rendered_frames=144000`，underrun=0。
  - t04 NVIDIA 播放：**本次运行无法验证**（设备未枚举到：`AUDIO_DEVICE_UNAVAILABLE: output device not found: H24F8`），非代码回归。
- 10 分钟时钟漂移回归（44.1 kHz 源 → 48 kHz Realtek，600 s，静默渲染，Release）：自然 Ended；`wall_ms=601087`（含加载约 108 ms）、`rendered_frames=28,800,000`（=600 s×48 kHz，精确）、`pos_ms=600000=duration`、`underrun_frames=0`、`stream_errors=0`、`internal_warnings=0`、`detached_decoders=0`、`callbacks=59984`、`max_cb_frames=1056`、`latency≈23.55 ms`；逻辑时钟相对渲染 PCM 漂移 0 ms，播放阶段墙钟与渲染时长差约 1 ms 量级。验证了 M2-B.1 Consumer 传输改动在 10 分钟连续播放（含每 1 s tick 与持续回调采纳/保持）下无 underrun、无流错误、无资源异常。

---

## 7. CI 结果

- 提交：**`2e5ab58`**（`fix: make audio callback drop-free and verify zero alloc/dealloc (M2-B.1)`）已推送 `origin/main`。
- GitHub Actions run **`50705755777` = SUCCESS**（head `2e5ab58`）：
  - **Rust checks (Windows)** 17m07s：`Rustfmt`、`Clippy`、`Cargo test`（workspace 117 tests）、`Cargo check`、`Rust license gate`、`Cargo deny (licenses)`、`Cargo deny (bans)`、`Cargo audit` 全部 **success**。
  - **Frontend checks** 33s：`TypeScript typecheck`、`Vitest`（4 tests）、`Vite build`、`Frontend license gate` 全部 **success**。
- 说明：CI 仅运行自动化测试（含 `CallbackProbe` 驱动的回调分配/压力测试），不执行真实音频设备手工测试；真实设备回归见 §6。

---

## 8. 尚未验证的内容（NOT VERIFIED）

1. **真实 WASAPI 回调线程上的分配器计数**：计数分配器仅在测试二进制（debug，`CallbackProbe` 在测试线程同步调用 `CallbackState::callback`）中启用；Release `m2b-engine.exe` 未挂接计数分配器。真实设备回归验证的是行为（帧数/underrun/stream error/设备切换/Seek），不是回调线程分配计数。
2. **CPAL 外部代码**：CPAL/WASAPI 内部回调包装、线程调度与错误回调对象的构造/析构（`cpal::Error` 内含 `Option<Cow<'static, str>>`，若携带 owned message，其析构发生在 CPAL 音频线程；这是 CPAL 外部行为，Lyrion 的 `err_fn` 仅做原子读取与写入，无分配/锁/日志）。该路径未纳入分配器计数。
3. **真实硬件故障注入**：物理拔插/禁用端点、Windows Audio 服务重启、蓝牙断连仍无法在本机安全注入；恢复逻辑由 Fake 后端注入 stream error 的成功/失败路径覆盖。
4. **本次真实设备运行仅 1 个物理端点（Realtek）**：跨端点切换（EDIFIER/NVIDIA）、蓝牙 44.1 kHz 默认设备路径与多端点并发未在本次回归中复测；M2-B 先前运行记录可作参考，但本次不标记为重新 VERIFIED。
5. **客观音质/THD/频响/回环录音**：未做。
6. **1 小时以上长稳/蓝牙稳定性**：未做；10 分钟漂移为单次 POC 回归。
7. **`PERFORMANCE_TARGETS.md` 全部 Lyrion 目标**：仍为 `TARGET / NOT VERIFIED`（本次无打包 Release 性能测量）。
8. **Opus（O-31）/HTTP 流/Navidrome/播放器 UI**：未实现，仍按原 OPEN 状态（O-31 BLOCK-M2；O-10 保持 BLOCK-M5）。
