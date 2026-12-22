# Lyrion M2-C.3 最终独立审计报告

> 审计日期：2026-12-22（Asia/Shanghai）
> 审计性质：只读验收审计（只新增本报告，不修改任何源码/测试/现有文档，不 commit、不 push，不运行会改变项目数据的测试或程序）
> 审计对象：`G:\Github-Warehouse\Lyrion`（GitHub：`https://github.com/SorenLorn/Lyrion`）
> 最终结论：**FAIL**

---

## 1. 审计范围与方法

- **范围**：P1-1（TrackEnded 补偿与幂等测试）、P1-2（Error 去重/快照补偿/Repeat::One 失败路径测试）、P1-3（真实 Tauri 桌面验证原始数据）、设计 v3（`docs/M2C3_DESIGN.md`）门禁、历史报告与 GitHub 提交/CI 一致性、遗留 P1/P2 问题是否阻断验收。
- **方法**：
  1. 冻结 Git 状态（`git status --short`、`git log`、`git diff --name-only`、提交 diff 逐 hunk 检查）。
  2. 阅读实际生产源码与测试源码（`src-tauri/src/player/service.rs`、`src-tauri/src/lib.rs`、`crates/lyrion-audio/src/engine_tests.rs` 等），不以提交说明或历史报告代替源码。
  3. 使用只读 Python 脚本重新计算 `docs/p13_validation/raw/page_results.json` 的样本数、延迟分位、事件计数与报告核对。
  4. 通过代理抓取 GitHub Actions 页面，解析 run 列表、每次 run 的 job/step 状态；未能访问需登录的 CI 日志与受速率限制的 REST API。
- **未做（受只读约束）**：未本地运行 `cargo test` / `npm test` / 桌面程序；未修改或重跑任何东西；未覆盖或清理工作区。
- **结论分级**：`PASS` / `CONDITIONAL PASS` / `FAIL`。不以“未发现源码错误”替代“验收项通过”。

---

## 2. 当前 Git 冻结状态

| 项 | 实测值 |
| --- | --- |
| 分支 | `main` |
| HEAD | `20deeb53e7a1a42ec4985600eeafb991f066c66a` |
| `origin/main` | 与 HEAD 一致（`20deeb53…`） |
| 工作区 | `git status --short` 为空（干净） |
| 最近提交 | `20deeb5`（P1-3）→ `7393111`（P1-2）→ `531cd95`（P1-1）→ `2aef221`（docs: second review）→ `fd1bb57` |

### 2.1 三笔待审提交的边界核验

| 提交 | 主题 | 文件与规模 | 边界结论 |
| --- | --- | --- | --- |
| `531cd951ac377f54b493c8d77c296551e382a1ac` | P1-1 TrackEnded 测试 | `docs/M2C3_P1_1_TEST_REPORT.md`（+213）；`src-tauri/src/player/service.rs`（+518） | 所有 hunk 位于 `service.rs` 的 `mod tests`（第 1315 行起）→ **仅测试** |
| `7393111a047a9b9075f794b9dde2e10b63b2cd52` | P1-2 Error 测试 | `docs/M2C3_P1_2_TEST_REPORT.md`（+998）；`docs/M2C3_P1_2_REVIEW_PACKAGE.md`（+3414）；`service.rs`（+723） | 所有 hunk 位于 `mod tests` → **仅测试** |
| `20deeb53e7a1a42ec4985600eeafb991f066c66a` | P1-3 桌面验证 | 56 个文件，+3219；唯一 Rust 文件 `scripts/p13_validation/seed/src/main.rs`（独立 Cargo 工程，非 workspace 成员） | **无生产/业务代码改动**；仅新增验证设施、原始数据、截图与报告 |

- `git diff --name-only 531cd95 20deeb5` 限定到代码/配置路径后仅 `src-tauri/src/player/service.rs`（P1-2 测试）；无 `.github`、`crates`、`src`、`package.json`、`Cargo.toml/lock`、`vite.config.ts`、`tsconfig.json` 改动。
- `crates/lyrion-audio/src/stream.rs`、`crates/lyrion-audio/src/output.rs` 自设计基线 `56ed336` 起 **零改动**。
- 全仓无 `epoch_owners` 残留；全仓无 `#[ignore]` 屏蔽测试。
- 未发现未披露的生产代码修改。

### 2.2 设计红线复核（不构成违规）

- `request_id: 0` 仅为 `PlayerLoopState` 内部计数器种子（`service.rs:528`），`next_request_id()` 使用 `wrapping_add(1)`，首个对外 id 为 1；所有对外 DTO/事件为 `Option<u64>`；`engine_tests.rs:1268` 断言不存在 `Some(0)` → **无 0 哨兵**。
- `src-tauri/src/lib.rs:71` 的阻塞 `db.load_settings()` 位于同步 `setup` 启动钩子，不是 `#[tauri::command] async fn`。
- 全部 21 个 `#[tauri::command]` 均为 `async fn` 并通过 `run_blocking` 包装阻塞调用。
- 无 `AudioCommand::Restart`、无 `eventSeq`，`stream.rs` 实时回调未改动、无新增依赖。

---

## 3. P1-1 审计结果（13 个 TrackEnded 测试）

源码：`src-tauri/src/player/service.rs:2251-2724`；相关实现：`handle_track_ended`（786-815）、`reconcile_snapshot`（821-873）、`apply_ended_queue_action`（878-899）、`RecentEndedSet`（63-87）。

测试 1–13 的测试名、核心操作、关键断言与审计结论：

| # | 测试函数（行号） | 核心操作 | 关键断言 | 覆盖程度 / 审计结论 |
| --- | --- | --- | --- | --- |
| 1 | `track_ended_normal_delivery_advances_exactly_once`（2252） | 2 曲队列，注入正常 TrackEnded("a") | `player:track-ended` 恰 1 条（trackId=a）；`load_count==2`；playback.track_id=b；queue.current_index=1 | **有效，PASS**。同时验证事件、队列与引擎加载次数。 |
| 2 | `track_ended_event_lost_compensated_from_ended_snapshot`（2287） | 不注入事件，仅 `mark_engine_ended`（snapshot.status=Ended） | 对账合成 1 条 track-ended；`load_count==2`；track_id=b | **有效，PASS**。 |
| 3 | `snapshot_ended_before_late_track_ended_event_no_double_advance`（2320） | 先 snapshot Ended 补偿推进到 b，再注入晚到事件 `track_ended(1,50,…, "a")` | track-ended 仍 1 条；`load_count==2`；状态 b | **有效，PASS**。注意：晚到事件被 `epoch 1 < snapshot epoch 2` 的旧 epoch 守卫拦截（`handle_track_ended:794`），并非直接测到 `RecentEndedSet` 去重；结论仍是“不重复推进”。 |
| 4 | `track_ended_event_before_snapshot_no_double_advance`（2360） | 单曲队列 `["a"]`，先注入事件再置 snapshot Ended | track-ended 恰 1 条；`load_count==1`（注释“单曲不推进”） | **断言偏弱（P2-04）**。单曲队列 + Repeat::Off 即使重复处理也不会推进，`load_count==1` 是空断言；真正有意义的是 track-ended 计数恰 1。建议改为 2 曲队列并断言 `load_count==2`。 |
| 5 | `duplicate_track_ended_event_processed_once`（2388） | 2 曲队列，连续注入两条相同 TrackEnded | track-ended 1 条；`load_count==2` | **有效，PASS**。但第一条事件已推进到 b（epoch 2），第二条同 key 事件被旧 epoch 守卫先拦截；`RecentEndedSet` 的重复拦截在 #7 中被直接验证。 |
| 6 | `stale_epoch_track_ended_does_not_advance_current`（2420） | 队列 a/b/c，先 `next()` 到 b（epoch 2），再注入 epoch 1 事件 | track-ended 0 条；`load_count==2`；状态 b、index 1 | **有效，PASS**（旧 epoch 守卫）。 |
| 7 | `recent_ended_set_capacity_eviction_behavior`（2452） | 单曲队列，注入 64 个不同 key（k0..k63），再 k63 重复、k64 新键、k0 重复 | 64 条 → 重复不增（64）→ k64 后 65 条 → k0 被 FIFO 淘汰后重复再报（66 条）；`load_count==1` | **有效，PASS**。状态不变因此确实命中去重集合路径；FIFO 淘汰与“淘汰后按新键处理”语义与实现一致。 |
| 8 | `repeat_one_track_ended_replays_current_track`（2504） | 单曲队列 + Repeat::One，注入 TrackEnded | 收到 1 条 track-ended；epoch 变 2（seek 推进）；status=Playing；track 仍为 a；`load_count==1` | **有效，PASS**。 |
| 9 | `repeat_all_track_ended_wraps_at_queue_end`（2544） | 2 曲 + Repeat::All，`next()` 到 b 后注入 b 结束事件 | 自动回到 a；index 0；track-ended 1 条；`load_count==3` | **有效，PASS**。 |
| 10 | `shuffle_track_ended_advances_in_shuffled_order`（2583） | 3 曲 + Shuffle + Repeat::All，注入 a 结束 | 推进到非 a 曲目；1 条 track-ended；`load_count==2`；队列含该曲目且 current_index 指向它 | **有效，PASS**（顺序随机，断言为不变量而非固定置换，合理）。 |
| 11 | `track_ended_with_empty_queue_is_safe`（2628） | 不入队，注入 `track_ended(0,0,None,"a")` | 仍播报 1 条 track-ended；`load_count==0`；队列空、index None | **有效，PASS**（不崩溃、不推进）。 |
| 12 | `auto_advance_failure_marks_ended_and_reports_error_without_retry`（2652） | 2 曲队列，注入 load 失败后 TrackEnded("a") | player:error 恰 1 条；track-ended 1 条；`load_count==2`；额外轮次不重试 | **部分有效（P2-04）**：**未断言最终播放状态/队列**；测试名“marks_ended”与断言不符（FakeEngine 失败 load 在 mutate 前返回，snapshot.status 仍为 Playing；且 `command_load_index` 先执行 `set_current(index)`，失败后队列 current_index 已变为 1）。当前只证明“恰一次失败尝试 + 一次错误事件 + 不重试”。 |
| 13 | `user_load_before_track_ended_preserves_user_intent`（2694） | 用户 `load("b")`（epoch 2）后注入旧 epoch-1 的 a 结束事件 | track-ended 0 条；`load_count==2`；状态 b、index 1 | **有效，PASS**。 |

补充（既有测试 `track_ended_auto_advances_through_real_queue_with_fresh_request_id`，2178）：验证正常事件路径的 requestId/revision 载荷与推进。

### 3.1 P1-1 总体判断

- 13 个测试真实存在、命名与场景对应，均使用 `wait_until` 条件轮询（5 ms 步进、2 s 超时，见 1719-1728）而非单纯固定 sleep，且不依赖随机数。
- **设计 §8.1.3（1067）要求的“Repeat/Shuffle/队列矩阵（正常与丢失两条路径分别测）：空队列/单曲/多曲非末尾/多曲末尾 × Off/All/One × shuffle on/off；单曲 All 重载同曲新 epoch；SetRepeat/SetShuffle 不改 epoch 后按最新策略决策一次”只覆盖了部分组合**：缺失“丢失路径（snapshot 补偿）下的 Repeat/Shuffle/空队列场景”，也缺失“单曲 Repeat::All 重载同曲新 epoch”“仅 SetRepeat/SetShuffle 后下轮对账”等。→ P2-04。
- **旧 epoch 仍被 `RecentEndedSet` 淘汰后的守卫**（1065）有实现（`handle_track_ended:794`）但无直接测试（#7 在单 epoch 内测淘汰；#6 测旧 epoch 但未先淘汰）→ 归入 P2-04。
- 自动化执行证据仅来自 P1-1 报告记录的本地 `cargo test -p lyrion`（32→47 passed）；当前 HEAD 的 GitHub CI 为红（见 §6）。**未在本次审计中重跑**。

---

## 4. P1-2 审计结果（15 个 Error 测试）

源码：`src-tauri/src/player/service.rs:2776-3373`；相关实现：`ErrorSig`/`RecentErrorSet`（89-123）、`on_engine_event` Error 分支（715-737）、`reconcile_snapshot` 错误补偿（830-852）、`emit_command_error`（930-977）、`handle_repeat_one_replay`（905-923）、`resolve_track`（1215-1231）。

| # | 测试函数（行号） | 核心操作 | 关键断言 | 覆盖程度 / 审计结论 |
| --- | --- | --- | --- | --- |
| 1 | `error_event_normal_delivery_emits_single_player_error`（2777） | 注入 Error 事件（epoch1/rev11/rid1/track a/AUDIO_DECODE_FAILED） | 恰 1 条 player:error；code/message/trackId/epoch/revision/requestId 全部核对；再一轮不重复 | **有效，PASS**。 |
| 2 | `error_event_lost_compensated_from_snapshot_error`（2810） | 不注入事件，`set_snapshot_error(rev=7,status=Error)` | 对账合成 1 条；字段 revision=7、trackId=a、requestId=1；再一轮不重复 | **有效，PASS**。 |
| 3 | `snapshot_error_before_late_error_event_no_duplicate`（2839） | 先快照补偿（rev7），再注入同签名晚到 Error 事件 | 仍 1 条；revision=7 | **有效，PASS**。 |
| 4 | `error_event_before_snapshot_error_no_duplicate`（2872） | 先 Error 事件（rev7），再 `set_snapshot_error(rev7)` | 仍 1 条；revision=7 | **有效，PASS**。 |
| 5 | `duplicate_error_event_same_signature_emitted_once`（2905） | 连续注入 2 条相同 Error 事件 | 恰 1 条；revision 7；trackId a | **有效，PASS**。 |
| 6 | `errors_across_epochs_are_not_merged`（2931） | `next()` 到 b（epoch2）；注入 epoch1/a 与 epoch2/b 两条同 code/message/rev 的错误 | 2 条；分别带各自 epoch/trackId/requestId | **有效，PASS**（epoch 进入 ErrorSig）。 |
| 7 | `late_old_epoch_error_keeps_origin_track_id_and_does_not_pollute_current`（2969） | 切到 b（epoch2）后注入 A 的旧 epoch 错误 | 1 条且 trackId=a、epoch1、rev42、rid1；当前状态仍 b/epoch2/error=None | **有效，PASS**。 |
| 8 | `cleared_error_allows_new_error_at_new_revision_without_suppression`（3005） | 快照错误 rev10 → 清除 → 同 code/message 新错误 rev15 → 仅 bump revision | 2 条，第 2 条 revision=15；仅 bump revision 不再通知 | **有效，PASS**。仅覆盖快照路径，未覆盖“清除后事件路径再次到达”。 |
| 9 | `sync_validation_command_failure_reports_one_error_per_request`（3053） | `set_volume(-1.0)` 失败两次（FakeEngine 校验失败，不写 snapshot.error） | 每次恰 1 条（rid 2、rid 3），code=VALIDATION，trackId=a；额外轮次不重复；volume 未变 | **有效，PASS**。注意：仅因 FakeEngine 未记录 snapshot.error 才走 `RecentCommandErrorSet` 分支；与 P1-07 的边界相关。 |
| 10 | `sync_engine_command_failure_shares_dedup_with_snapshot_compensation`（3086） | `set_fail_next_seek` 使引擎记录 snapshot error；随后再一轮对账 | 仅 1 条；code=AUDIO_SEEK_UNSUPPORTED；revision=snapshot.error_revision；rid2；状态仍 Playing | **有效，PASS**（共享 ErrorSig 去重）。 |
| 11 | `sync_command_failure_attribution_by_error_type`（3118） | ①set_volume(-1)；②seek 失败并清除；③load("b") 失败（队列已指向 b，引擎快照仍为 a） | 3 条依次为 VALIDATION(rid2)、AUDIO_SEEK_UNSUPPORTED(rid3)、AUDIO_INTERNAL(rid4)；第 3 条 trackId=a（取自快照，非队列） | **有效，PASS**。 |
| 12 | `resolve_track_failure_returns_err_without_player_error_event`（3176） | `load("missing")`、`set_queue(["missing"])`、`set_queue(["a"], startIndex=3)` | 均返回 Err；`player:error` 数量 0；状态与队列不变 | **锁定当前实现，PASS（作为现状锁定）**；对应契约歧义 → P2-03。 |
| 13 | `repeat_one_seek_failure_reports_error_and_stays_ended`（3214） | Repeat::One + snapshot Ended + seek 失败 | 1 条 AUDIO_SEEK_UNSUPPORTED（rid2、epoch1、rev=error_revision）；track-ended 1 条；seek 1 次、play 0 次、load 1 次；状态 Ended、队列不变 | **有效，PASS**。 |
| 14 | `repeat_one_play_failure_reports_error_and_exposes_error_state`（3269） | Repeat::One + snapshot Ended + seek 成功、play 失败 | 1 条 AUDIO_STREAM_ERROR（rid2、epoch2、rev=error_revision）；seek/play 各 1 次、load 1 次；状态等于引擎快照（status=Error） | **有效，PASS**。 |
| 15 | `repeat_one_failure_does_not_retry_reannounce_or_advance_queue`（3320） | Repeat::One + seek 失败，再额外 5 轮 `get_state` | seek 1/play 0/load 1；error 1 条、track-ended 1 条；队列 2 首、index 0 | **有效，PASS**。 |

### 4.1 三个指定边界独立检查

**① `RecentErrorSet` 容量 128 的 FIFO 淘汰边界：无测试（确认缺失）**
- 设计 §8.1.4（1080）明确要求“有界 `RecentErrorSet` 容量 128 FIFO 淘汰：插入第 129 条淘汰最旧；已淘汰签名再次出现按新错误处理（受 epoch/error_revision 约束）；真实新错误不被吞”；§10.1（1158）也写明“测试淘汰边界”。
- `service.rs` 中除常量定义（101）与 `mark_if_new`（110-122）外，**没有任何测试引用 `RECENT_ERROR_CAPACITY` / 128**；P1-2 报告 §7 第 1 条也自认未覆盖。
- 结论：**P2-01（测试缺口）**。

**② Repeat::One Prepared 异步失败（设计 §4.3.1 阶段④ / §4.3.2 第 4 点）的 PlayerService 端到端路径：无测试**
- `service.rs` 的 Repeat::One 测试只覆盖提交阶段 ① 的 seek/play 同步失败；Prepared 失败（`on_decoder_failed` → `StateChanged(Error)` + critical `Error`）在 PlayerService 侧依赖“事件/快照去重”这条通用路径，但没有以 Repeat::One 重播为来源的专门用例。
- 引擎侧 `on_decoder_failed` 单测存在于 `crates/lyrion-audio/src/engine_tests.rs:1704`；设计 §8.1.4（1082）与 §10.2 阶段 C 验收（1183）要求 Repeat::One 全路径含 Prepared 失败（到达/丢失/重复）。P1-2 报告 §7 第 2 条自认未覆盖。
- 结论：**P2-02（测试缺口）**。

**③ `emit_command_error` 是否可能因为旧 `snapshot.error` 残留而错误抑制/错配新错误：是（源码可推导，未运行）**
- 实现（`service.rs:930-956`）：只要 `snapshot.error.is_some()`，就用**旧快照的 `epoch` 与 `error_revision`** 与**本次命令错误的 `code/message`** 组成 `ErrorSig`，并进入共享 `RecentErrorSet`。
- 设计 §4.3.3（641）要求：“若命令完成后 `snapshot.error` 存在且 **`error_revision` 对应本次错误** → 用该 `ErrorSig`；若命令错误未写入 snapshot.error（纯校验/解析失败/无状态变化）→ 由命令错误去重处理”。实现没有判断 `error_revision` 是否属于本次错误。
- 可推导的偏差场景：引擎错误仍残留在 `snapshot.error`（如上一轮解码/seek 错误尚未清除），此时发生一次不写 `snapshot.error` 的纯命令失败（例如非法 `set_volume` 被引擎参数校验拒绝）：
  - 事件仍带旧 `error_revision`/旧 `epoch`（与本次失败不对应）；
  - 若同一失败在不同 `request_id` 下再次发生，`ErrorSig` 完全相同（旧 epoch、旧 revision、同 code、同 message）→ 第二次被去重**静默吞掉**，违反 §4.3.3（675）“不同 request_id 的相同错误允许各自通知”。
- P1-2 报告 §6 写“未发现业务逻辑缺陷”，但 §7 第 3 条又承认该“P2-4 边界”未处理，且测试中通过 `clear_snapshot_error` 主动规避了这一状态 → 报告结论与边界事实不一致。
- 结论：**P1-07（行为偏差，非阻断单测可证）**；现有测试因显式隔离状态而未覆盖。

### 4.2 `resolve_track` 契约歧义（设计 §4.2.8 vs `docs/M2C_IPC_CONTRACT.md` §3.4）

| 文档/实现 | 文本 | 解读 |
| --- | --- | --- |
| `docs/M2C3_DESIGN.md:498`（§4.2.8） | “同步命令 `Err(e)`：**如需**对外/自动操作上报（`player_*` 或 `Repeat::One`），发唯一 `player:error`…” | 条件性、较窄 |
| `docs/M2C_IPC_CONTRACT.md:296`（§3.4） | “同步命令失败由 PlayerService 根据命令 `Err` 发**恰一条**” | 无条件、较宽 |
| 实现 | `Load` 解析失败、`SetQueue` 解析/参数校验失败、`Next/Previous` 越界：直接返回 `Err`，**不**调用 `complete_engine_command`，因此**不发** `player:error`；而 `set_volume` 非法值经引擎返回 Err → 走 `complete_engine_command` → **发** `player:error` | 两份文档冲突；且同一类“请求校验失败”在不同命令间行为不一致 |

- 是否冲突：**是**（“如需” vs “恰一条”）。
- 当前代码遵循：设计 §4.2.8 的窄口径；但 `set_volume` 的校验失败属于引擎侧，走了宽口径路径，形成命令间不一致。
- 用户可观察影响：前端通过 `invoke` 的 Promise rejection 能收到错误；是否收到 `player:error` 事件取决于失败发生在 PlayerService 参数校验还是引擎校验。现有测试 `resolve_track_failure_returns_err_without_player_error_event` 与 `sync_validation_command_failure_reports_one_error_per_request` 分别锁定了这两半现状。
- 建议：负责人裁定统一契约（推荐：纯请求校验/解析失败只返回 `Err`、不合成 `player:error`；引擎记录或改变状态的失败发恰一条），同步修订设计 §4.2.8 与 IPC 契约 §3.4，并调整/新增测试。
- 是否阻断验收：**不单独阻断（P2-03）**，但需在进入 M2-D 前定性。

---

## 5. P1-3 原始证据核验

复核对象：`docs/M2C3_P1_3_DESKTOP_VALIDATION_REPORT.md` 与 `docs/p13_validation/raw/`、`docs/p13_validation/raw_dev/`。只读脚本对 `page_results.json` 重新计算后与报告一致：

| 核验项 | 原始 JSON/日志结果 | 报告一致性 |
| --- | --- | --- |
| 1 真实 Tauri 窗口是否启动 | `meta.pageUrl=http://tauri.localhost/scripts/p13_validation/web/p13.html`，UA 为 Edge/WebView2 159，窗口 1200×800；`environment.bootstrap` 成功 | 一致（生产内嵌资产二进制，非浏览器单开 React） |
| 2 是否生产内嵌二进制完成主验证 | 报告 §2：`cargo build -p lyrion --features tauri/custom-protocol` 后直接运行 `target/debug/lyrion.exe`，`LYRION_DATA_DIR` 隔离；`raw/` 为主验证，`raw_dev/` 为 dev 对照 | 一致 |
| 3 心跳采样与长帧 | rAF 2763 样本：p50 5.6 / p95 7.0 / p99 10.9 / max 27.9 ms，>50 ms 为 0；timer 779 样本：p50 20 / p95 22 / p99 29.1 / max 48.8 ms，dropped 5 | 一致（脚本重算） |
| 4 IPC 样本数与分位 | `ipcSamples` 612 条；606 ok / 6 预期契约错误；0 超时；分阶段数字与报告表一致（如 `stress_concurrent_reads` 72/72，max 83.0；`stress_slow_set_queue` 14，max 429.4） | 一致 |
| 5 300 次 IPC 查询一致性 | `stress_mass_queries` 300/300 成功，0 失败，p95 34.8 / max 60.4 ms | 一致 |
| 6 1000 项队列与并发查询 | `stress_slow_set_queue`：1 个 1000 项 `set_queue`（429.4 ms）+ 12 探针（354–423 ms 重叠），14/14 成功 | 一致；但“单慢命令 + 12 读”不能推定多个慢命令并发无池饥饿（见问题 D） |
| 7 TrackEnded 自动推进是否真实结束触发 | `track_ended_auto_advance`：3 s 曲目 `p13-short-a` 自然结束（约 3041 ms）→ `track-ended`(epoch7, rid11) → `p13-short-b`(rid12) → currentIndex 0→1；events 中 track-ended 1 条 | 一致（真实播完触发） |
| 8 缺失/损坏文件错误是否真实发生 | 缺失：`player_load("p13-missing")` 返回 Err 且收到 `player:error` trackId=p13-missing、status=error；损坏：`audio_log` 有 `ERROR probe reached EOF at 4096 bytes`，收到 `AUDIO_UNSUPPORTED_FORMAT` 异步错误 | 一致 |
| 9 关闭是否 WM_CLOSE | `close_timing.json`：`Process.CloseMainWindow()` 发送后 ≈409 ms 进程退出；`lyrion_prod_excerpt.log` 无 detach/timeout/panic 告警 | 一致 |
| 10 残留进程/超时/panic/detach | 退出后无 `lyrion` 残留；检查日志无相关告警 | 一致 |

### 5.1 报告特别审查的四个问题

- **问题 A：`tauri dev` 入口页空白**：仅出现在 Vite dev server；生产内嵌资产运行正常，主验证不受影响。**定性**：开发环境/工具链问题，未定位根因，不直接阻断 M2-C.3 桌面验证目标（M2-C.3 面向生产构建），但属于未关闭的观察项，应**单独立项排查**（P2-06）。不得在未定位前宣称“开发模式已验证”。
- **问题 B：窗口交互**：报告 §7.5 验证的是 CDP 向 WebView 内容区派发 10 次真实鼠标输入（handler 0.7–1.4 ms），**不等于 OS 原生窗口边框拖拽/缩放**；后者保持 NOT VERIFIED。报告 §9.1 已标为 PARTIAL，表述准确。
- **问题 C：音频输出**：仅确认默认端点打开（`耳机 (EDIFIER MT6 Pro)`，44100 Hz/16-bit/2ch）、引擎进入 playing 并产生 progress；**人耳可听性保持 NOT VERIFIED**，不得升级为 PASS。
- **问题 D：慢操作**：仅 1 个 1000 项 `set_queue` + 12 个只读探针；**多个慢命令并发导致的 `spawn_blocking` 池饥饿未验证**，且 §8.4.4 要求的“每个场景重复 3 次”仅在并发读/控制/混合实现，其余阶段为单次。报告 §9.3 已标 NOT VERIFIED，范围边界清晰。

### 5.2 原始数据未覆盖的 §8.4 要求

- **缺少修复前基线 `d23c79d` 的对比数据**（§8.4.5 与 §10.2-F 明确要求写入对比证据；在报告中检索 `d23c79d`/“修复前”为 0 命中；`docs/p13_validation/` 下也无基线目录/文件）。当前只能验证“绝对值达标”（心跳 max 27.9 ms ≤100 ms，IPC p95 多数 ≤100 ms），无法验证“相对基线不再阻塞”。
- **命令覆盖不全（§8.4.3，1129）**：612 条 `ipcSamples` 标签中不存在 `player_set_repeat`、`player_set_shuffle`、`player_previous`、`library_list_roots`、`providers_list`；`player_next` 仅出现为错误路径的 `next_at_boundary`。`player_set_volume`、`player_set_muted`、`player_seek`、`player_pause`、`player_play`(resume)、`player_load_*`、`player_stop`、`player_list_output_devices`、`app_bootstrap`、`diagnostics_get`、`settings_get`、`player_get_state`、`player_get_queue`、`player_set_queue` 已有样本。
- **§8.4.6 其他桌面验收项未做**（P1-3 报告 §9.3 自述）：Repeat::One 真实桌面成功/失败；音量/静音**重启后**持久化（仅同会话 `settings_get` 回读）；6 类事件**取消订阅**；强制/并发退出（仅正常 WM_CLOSE）；TrackEnded 丢失补偿的真实桌面故障注入。
- **证据载体**：心跳/事件由验证页 `scripts/p13_validation/web/p13.html` 在真实 WebView 内采集，调用真实 `src/lib/ipc.ts` 与后端；但生产 React UI（`src/app/App.tsx`）当前只调用 `ipc.appBootstrap()`，**未订阅任何 `player:*` 事件**，因此“UI 事件一致性”只在验证页而非生产页面得到证明；`ipc.ts` 的真实 Tauri `listen` 路径无自动化测试覆盖（P2-05）。

---

## 6. CI 状态（GitHub Actions，workflow `CI`）

抓取时间 2026-12-22（Asia/Shanghai）；workflow 文件 `.github/workflows/ci.yml`；页面共 17 个 run，全部 `main`。GitHub REST API 受速率限制（403），CI 日志需登录，**失败用例名未知**。

### 6.1 与本次验收相关的 run

| Run ID | SHA | 提交 | 结论 | 失败步骤 |
| --- | --- | --- | --- | --- |
| `51013719754` | `20deeb5`（**当前 HEAD**） | P1-3 | **FAILURE** | Rust job 第 7 步 `Cargo test` 失败；其后 `Cargo check`、`Rust license gate`、`cargo deny (licenses)`、`cargo deny (bans)`、`cargo audit` 共 5 步 **skipped**；前端 8 步全通过 |
| （无 run） | `7393111`（P1-2） | P1-2 | **不存在** | P1-2 提交未触发/未产生任何 CI 运行 |
| `51004226292` | `531cd95`（P1-1） | P1-1 | SUCCESS | Rust 12 步全过、Frontend 全过 |
| `50961852538` | `2aef221` | 第二轮复审文档 | FAILURE | 同为 `Cargo test` 失败（后续门禁 skipped） |
| `50872859560` | `fd1bb57` | 阶段 A 审计准备 | FAILURE | 同为 `Cargo test` 失败 |
| `50868834181` | `2f639cb` | M2-C.3 阶段 A 实现 | **FAILURE** | 同为 `Cargo test` 失败（与历史报告声称的“两 job 均成功”矛盾） |
| `50825166654` | `56ed336` | 设计 v3 | SUCCESS | 全过 |

其余更早的 M2-C/M2-B/M1/M0 历史 run：SUCCESS 8 次，FAILURE 2 次（`266b097`、`b66d868`、`e742b7e`，均非本轮范围）。所有失败 run 均无重跑（`?attempt=2` 不存在）。

### 6.2 事实与含义

1. **HEAD（`20deeb5`）对应 CI 为红**，且 `Cargo test` 失败导致 `Cargo check`、许可证、`cargo deny`、`cargo audit` 五道门禁被跳过，**§10.2-F 要求的“CI 全绿”未满足**。
2. **P1-2 提交（`7393111`）没有独立的 CI 运行**；覆盖其代码的唯一 run（P1-3 的 run 17）失败。P1-2 报告记录的执行命令为 `cargo test -p lyrion`（32/47 passed），**未执行 CI 使用的 `cargo test --workspace`**（后者包含 `lyrion-audio` 76 个测试，其中 `crates/lyrion-audio/src/engine_tests.rs:414` 的 `load_play_pause_resume_volume_mute_stop_lifecycle` 使用 `wait_until(3000, …)` 墙钟等待，历史报告自述其为本地 flaky 用例）。
3. **历史报告与事实不符**：`docs/M2C3_POST_IMPLEMENTATION_AUDIT.md:42-53` 与 `docs/M2C3_SECOND_REVIEW.md:55、62-69、363、385、425` 称 run `50868834181`（`2f639cb`）两 job 均成功、“全量本地测试与 CI 通过”；实时 GitHub 显示该 run 为 FAILURE（`Cargo test` 失败）。这直接动摇了第二轮复审“CI 通过”的前提。
4. **本地通过 / CI 通过 / 桌面验证需分开陈述**：P1-1/P1-2 只有本地 `-p lyrion` 结果；CI 仅 P1-1 单独提交全绿；P1-3 为真实 Windows 桌面运行（与 CI 无关）。三者在当前状态互不等价。
5. **失败根因未定位**：run 13/14/15/17 的失败步骤一致（`Cargo test`），但因日志需登录且本审计禁止运行测试，无法确认是哪个测试失败。“flaky 音频测试”是与现有线索一致的**推测**，不是已证事实。

---

## 7. 设计 v3 门禁矩阵

标记：✅ 通过；⚠️ 部分通过/证据不足；❌ 未通过/缺失；— 不适用。四列分别对应源码审查、自动化测试、真实桌面验证、未验证项。

| 门禁项（设计要求） | 源码审查 | 自动化测试 | 真实桌面 | 备注 / 结论 |
| --- | :-: | :-: | :-: | --- |
| R-01：全部 command `async fn` + `run_blocking`，无 async 内直接阻塞（§8.1、§10.2-E） | ✅（21 个 command 均 async + `run_blocking`；静态扫描未见直接 `handle.*`/`db.*` 阻塞） | ❌ §8.1.1 的 `run_blocking` 单测（ThreadId、Ok/Err 透传、JoinError→INTERNAL）、`diagnostics_get` 单次 `get_state()` 断言、静态检查测试 **均不存在**（`lib.rs` 仅 1 个无关 `#[test]`，全 `src-tauri` 无 `ThreadId` 引用） | ⚠️ 绝对阈值通过（心跳 max 27.9 ms、IPC p95 ≤ 100 ms 的多数场景），但缺 `d23c79d` 修复前基线对比（§8.4.5） | **阶段 E/F 未满足 → 阻断** |
| R-02：`request_id` 来源与 `Option<u64>`，无 0 哨兵 | ✅ | ✅（`engine_tests` + `service` 测试，`engine_tests.rs:1268` 断言无 `Some(0)`） | ⚠️ 桌面事件中 requestId 与命令对应（set_queue/seek/pause/resume/track-ended）已观察 | 通过（桌面按样本抽检） |
| R-03：Error/DeviceChanged/Underrun 携带产生时 epoch 元信息 | ✅ | ✅（P1-2 跨 epoch 测试；引擎侧测试存在） | ⚠️ 缺失/损坏错误 epoch 已观察；`player:underrun` 全程 0 次未观测 | 自动化通过；underrun 桌面未覆盖 |
| TrackEnded 事件丢失 snapshot 补偿与幂等（§4.2.6） | ✅ | ✅ 13 个测试覆盖主路径（局部覆盖薄弱见 P2-04） | ⚠️ 仅正常结束+自动推进验证；丢失补偿/重复触发保护的真实桌面未做 | 自动化通过；桌面补偿未验证 |
| Error 事件与 snapshot 统一去重（§4.3.3） | ⚠️ 主路径符合；`emit_command_error` 残留旧 snapshot.error 时边界偏差（P1-07） | ⚠️ 15 个测试覆盖主路径，未覆盖 P1-07 边界与 RecentErrorSet 128 淘汰 | ⚠️ 缺失/损坏错误与恢复已验证；Repeat::One 桌面未做 | 有行为偏差 → 需修复/定性 |
| `error_revision` 语义（设置/保持/清除） | ✅（引擎侧实现；`service.rs:831、933` 消费） | ✅ 引擎侧测试 + #8 #10 覆盖 | ⚠️ 桌面错误事件带 errorRevision（20/22）与快照一致 | 通过 |
| `RecentEndedSet` 容量 64 FIFO | ✅ | ✅ #7 直接测试淘汰与淘汰后重处理 | — | 通过 |
| `RecentErrorSet` 容量 128 FIFO（§8.1.4，1080） | ✅ 实现（101-123） | ❌ **无任何测试** | — | 测试缺口 P2-01 |
| R-13：shutdown/done/drop/panic/JoinHandle 生命周期 | ✅（`shutdown` 6 s 有界、drop 不 join、`catch_unwind`+`LoopExit`+`TauriEventSink::close`） | ✅ 既有 `normal_shutdown_returns_promptly_and_stops_accepting_commands`、`shutdown_does_not_hang_when_command_channel_is_full` + 引擎侧测试 | ⚠️ 正常 WM_CLOSE ≈409 ms 退出、无 detach 告警、无残留；强制/并发退出与内部 Drop 探针未验证 | 源码+自动化通过；桌面仅正常退出 |
| Audio callback 实时性（`stream.rs` 零改动） | ✅（自 `56ed336` 零改动） | ✅ 既有 M2-B.1 回调安全测试（历史报告） | — | 通过 |
| 前端事件订阅与类型契约 | ⚠️ 生产 UI `App.tsx` 未订阅任何 `player:*`；`ipc.ts` `listen` 路径无自动化测试 | ⚠️ 仅有 mock bridge 测试（P1-3 自述） | ⚠️ 仅验证页订阅 6 类事件；取消订阅未测 | 部分通过 P2-05 |
| 旧 epoch 事件不污染当前状态 | ✅ `handle_track_ended` 旧 epoch 守卫；Error 保留原 trackId | ✅ P1-1 #6/#13、P1-2 #6/#7 | ⚠️ 桌面 A→B 旧错误晚到未专门验证；缺失/损坏错误本身 trackId 正确 | 自动化通过 |
| §8.4.3 命令覆盖（全部 `player_*` + `app_bootstrap`/`diagnostics_get`/`player_list_output_devices`/`settings_get`/`library_list_roots`/`providers_list`） | — | — | ❌ 缺少 `player_set_repeat`、`player_set_shuffle`、`player_previous`、`library_list_roots`、`providers_list` 样本 | 覆盖不全 → 组合进 P1-06 |
| §8.4.6 其他桌面项（Repeat::One、重启持久化、6 事件取消订阅、强制/并发退出） | — | — | ❌ 未执行（报告 §9.3 自述） | 未验证 → P1-06 |
| §10.2-F “CI 全绿”“未通过项不得放行” | — | — | — | ❌ HEAD CI 红、5 道门禁 skipped → **阻断** |

---

## 8. 问题清单（P0 / P1 / P2 / P3）

> 无 P0（未发现数据丢失/安全/严重正确性缺陷）。

### P1（阻断验收）

| 编号 | 位置 | 实际证据 | 能否复现 | 影响范围 | 是否阻断 | 推荐处理 |
| --- | --- | --- | --- | --- | :-: | --- |
| P1-01 | GitHub Actions run `51013719754`（HEAD `20deeb5`）；`.github/workflows/ci.yml` | Rust job `Cargo test` 失败（exit 1）；`Cargo check`/license/`cargo deny`×2/`cargo audit` 5 步 skipped；前端全过 | 可（CI 页面可见） | 验收门禁 | **是** | 获取失败用例名（登录查看日志或负责人授权本地跑 `cargo test --workspace`），定位并修复根因（若为 flaky，改为确定性同步，不得放宽阈值），重推至 HEAD CI 全绿 |
| P1-02 | 提交 `7393111`（P1-2）；`docs/M2C3_P1_2_TEST_REPORT.md` | 该 SHA 无任何 workflow run；P1-2 报告只执行 `cargo test -p lyrion`，未跑 CI 的 `cargo test --workspace` | 可（Actions 列表） | P1-2 测试的 CI 可信度 | **是** | 合并/重推后确保 P1-2 代码被一次全绿 CI 覆盖；本地补跑 `cargo test --workspace` 并记录 |
| P1-03 | `docs/M2C3_POST_IMPLEMENTATION_AUDIT.md:42-53`；`docs/M2C3_SECOND_REVIEW.md:55、62-69、363、385、425` | 两份报告称 run `50868834181` 两 job 均成功/CI 通过；GitHub 实时为该 run FAILURE（`Cargo test`） | 可（对照 CI 页面） | 历史结论的可信度（第二轮 CONDITIONAL PASS 的前提） | **是** | 更正两份报告的 CI 事实；基于真实 CI 状态重做结论 |
| P1-04 | `docs/M2C3_DESIGN.md:1046-1049`（§8.1.1）、`:1189`（§10.2-E）；`src-tauri/src/lib.rs` | `lib.rs` 仅 1 个 `#[test]`（517 行，`data_dir_override_only_used_when_non_empty`）；全 `src-tauri` 无 `ThreadId`；无 `run_blocking` 单测/`JoinError→INTERNAL` 测试/`diagnostics_get` 单次 `get_state()` 断言/静态检查测试 | 可（源码检索） | 阶段 E 验收 | **是** | 补齐 §8.1.1 全部 helper/命令逻辑单测与静态检查 |
| P1-05 | `docs/M2C3_DESIGN.md:1131,1192`（§8.4.5、§10.2-F）；`docs/M2C3_P1_3_DESKTOP_VALIDATION_REPORT.md`；`docs/p13_validation/` | 报告与原始目录均无 `d23c79d` 修复前基线对比数据（检索 0 命中） | 可（检索） | R-01 桌面证据完整性（阶段 F） | **是** | 构建 `d23c79d` 基线并在同环境复测心跳/IPC 同场景，补入报告对比表 |
| P1-06 | `docs/M2C3_DESIGN.md:1129,1132`（§8.4.3、§8.4.6）；`docs/p13_validation/raw/page_results.json` | 612 条 `ipcSamples` 无 `player_set_repeat`/`player_set_shuffle`/`player_previous`/`library_list_roots`/`providers_list`；§8.4.6 的 Repeat::One 桌面、重启持久化、6 事件取消订阅、强制/并发退出、TrackEnded 丢失补偿未执行（报告 §9.3） | 可（JSON 标签扫描） | 阶段 F 覆盖矩阵 | **是** | 补齐命令覆盖与 §8.4.6 桌面项，或在验收标准中经负责人批准明确降级/延期 |
| P1-07 | `src-tauri/src/player/service.rs:930-956`（`emit_command_error`） | `snapshot.error.is_some()` 即用旧 `epoch`/`error_revision` 与本次错误 code/message 组成 `ErrorSig`；残留旧错误下纯命令失败会带旧 revision，且不同 `request_id` 的相同失败第二次被去重吞掉；违反设计 §4.3.3（641、675）；现有测试用 `clear_snapshot_error` 规避未覆盖；P1-2 报告 §6“未发现业务逻辑缺陷”与 §7 第 3 条自相矛盾 | 源码可推导；未运行复现（只读约束） | `player:error` 上报准确性 | **是** | 判断 `error_revision` 是否属于本次失败（例如比较命令前后 `error_revision`/`snapshot.error` 是否由本次命令写入），否则走 `RecentCommandErrorSet`；补对应确定性测试；修正 P1-2 报告结论 |

### P2（非阻断但需记录/跟进）

| 编号 | 位置 | 证据 | 是否阻断 | 推荐处理 |
| --- | --- | --- | :-: | --- |
| P2-01 | `docs/M2C3_DESIGN.md:1080`；`service.rs:101-123` | `RecentErrorSet` 容量 128 FIFO 淘汰无任何测试（P1-2 报告 §7.1 自认） | 否（但属设计要求的测试） | 参照 `recent_ended_set_capacity_eviction_behavior` 新增确定性测试 |
| P2-02 | `docs/M2C3_DESIGN.md:1082、1183`；`service.rs` Repeat::One 测试 | Prepared 失败（阶段④）经 PlayerService 的端到端用例缺失；仅引擎侧 `on_decoder_failed` 单测（`engine_tests.rs:1704`） | 否 | 在 §8.3 集成层（真实 `AudioEngine` + 假 backend）补 Repeat::One Prepared 失败的事件到达/丢失/重复用例 |
| P2-03 | `docs/M2C3_DESIGN.md:498` vs `docs/M2C_IPC_CONTRACT.md:296`；`service.rs:1166-1189、1215-1231`；测试 #12 | 两份文档对同步命令失败是否必发 `player:error` 表述冲突；实现按窄口径且在不同命令间不一致（`set_volume` 校验失败发事件，`set_queue`/`load` 解析校验失败不发） | 否（契约歧义） | 负责人裁定统一口径，修订两份文档并调整测试 |
| P2-04 | `service.rs:2360-2385、2388-2417、2652-2691`；`docs/M2C3_DESIGN.md:1067、1069-1070` | P1-1 局部测试弱点：单曲队列用于证明“不重复推进”（断言空）；自动推进失败未断言最终状态且名实不符（“marks ended” 但 FakeEngine 仍 Playing、队列 current_index 已移到 1）；Repeat/Shuffle/空队列矩阵仅覆盖正常路径，缺少丢失路径矩阵、单曲 All 重载、仅 SetRepeat/SetShuffle 后对账；`wait_until` 为 2 s 墙钟轮询（5 ms 步进），CI 高负载下存在偶发超时风险 | 否 | 加强断言（2 曲队列、最终 status/queue 断言），补齐矩阵组合；评估超时余量 |
| P2-05 | `src/app/App.tsx`、`src/lib/ipc.ts`、`scripts/p13_validation/web/p13.html`；P1-3 报告 §3.1 | 桌面事件/心跳证据来自验证页而非生产 UI；生产 UI 未订阅 `player:*` 事件；`ipc.ts` 真实 `listen` 路径无自动化覆盖 | 否（M2-C.3 范围内 UI 接线可能属其他里程碑） | 明确生产 UI 订阅是否属于 M2-C.3/M2-D 范围；如属于，需补实现与测试；否则在报告中明确范围边界 |
| P2-06 | `docs/M2C3_P1_3_DESKTOP_VALIDATION_REPORT.md:330-333`；`docs/p13_validation/raw_dev/startup_diagnostic.txt` | `tauri dev` 入口页空白，根因未定位；生产内嵌二进制正常 | 否（生产目标不受影响） | 单独立项排查（Vite dev/CSP/React 预置脚本），保留诊断数据 |
| P2-07 | P1-3 报告 §9.2 第 2 条 | `getCurrentWindow().close()` 被 capabilities 拒绝（缺 `core:window:allow-close`）；真实用户关闭走 WM_CLOSE 已验证 | 否 | 保持现状或在后续里程碑明确是否允许前端调用 close |
| P2-08 | P1-1 报告（“未提交、未推送”）；P1-2 报告 §9（“未 commit、未 push”）；P1-3 报告 §10（基线 `531cd95`、P1-2 未提交） | 三份报告描述的工作区/HEAD 均相对当前 HEAD `20deeb5` 过期；历史报告 CI 陈述错误再加 P1-03 | 否 | 更新报告状态段落，或在交付说明中统一引用当前 HEAD |
| P2-09 | `src-tauri/src/player/service.rs` 测试 `wait_until`（1719-1728）；`crates/lyrion-audio/src/engine_tests.rs:414` | P1-2 有 3 处 `Duration::from_secs(2)` 轮询；音频侧有 `wait_until(3000, …)` 墙钟等待的已知 flaky 用例；CI 连续 4 次在 `Cargo test` 失败（未证实同因） | 否（作为 CI 风险） | 定位 CI 失败用例；若涉及时序等待，改为确定性同步（不通过放大阈值掩盖） |

### P3（维护性）

| 编号 | 位置 | 证据 | 推荐处理 |
| --- | --- | --- | --- |
| P3-01 | `service.rs:2652` 等测试名/注释 | 测试名 `auto_advance_failure_marks_ended_...` 与断言不符；`duplicate_track_ended_event_processed_once` 实际同时经过旧 epoch 守卫 | 重命名或补充断言，保持名实一致 |
| P3-02 | P1-1/P1-2 报告执行记录 | 两份报告只记录 `cargo test -p lyrion`，未记录 `cargo test --workspace`（设计 §9，1138 要求） | 后续报告统一记录全量命令与真实输出 |
| P3-03 | `scripts/p13_validation/seed/Cargo.lock` 等 | 验证设施已提交进仓库（56 个文件 +3219 行），其中 `seed` 含独立 `Cargo.lock`；不影响构建但增加仓库体积 | 确认是否保留在仓库，或注明验证设施归属与清理计划 |
| P3-04 | `docs/M2C3_P1_3_DESKTOP_VALIDATION_REPORT.md` §4/§7.4 | “符合设计 §8.4 最大 gap ≤ 基线+50 ms 或 ≤100 ms 的判定语义”作为绝对阈值结论成立，但在缺基线对比时措辞容易被误读为已满足基线对比要求 | 措辞改为“绝对阈值通过；相对基线对比尚未执行（见 P1-05）” |

---

## 9. 仍未验证的项目

1. CI run 13/14/15/17 的失败用例名与根因（日志需登录；本审计未运行测试）。
2. HEAD 上 `cargo check --workspace`、license gate、`cargo deny`、`cargo audit` 是否通过（被 `Cargo test` 失败跳过，从未在 HEAD 运行）。
3. P1-2 代码在 `cargo test --workspace` 全量范围（含 `lyrion-audio`）下的通过性。
4. `d23c79d` 修复前基线对比数据（心跳/IPC 相对改善量）。
5. `player_set_repeat`、`player_set_shuffle`、`player_previous`、`library_list_roots`、`providers_list` 的真实 IPC 延迟样本。
6. 多个慢命令并发下的 `spawn_blocking` 池饥饿；§8.4.4“每类重复 3 次”的其余阶段。
7. 人耳可听音频输出（保持 NOT VERIFIED）。
8. OS 原生窗口边框拖拽/缩放（保持 NOT VERIFIED）。
9. Repeat::One 真实桌面成功/失败；TrackEnded 丢失补偿的真实桌面故障注入；音量/静音重启后持久化；6 类事件取消订阅；强制/并发退出与 detach 告警；内部 Drop 探针。
10. `player:underrun` 事件（全程未触发，0 条）。
11. 生产 React UI 对 `player:*` 事件的订阅/渲染（当前 `App.tsx` 未订阅）。

---

## 10. M2-C.3 最终验收结论

**结论：FAIL**

判定依据（均为已核实事实）：

1. **HEAD CI 为红且门禁被跳过**（§6、P1-01）：违反设计 §10.2-F“CI 全绿”“未通过项不得放行”。
2. **P1-2 没有属于自己的 CI 运行**（P1-02），且其报告未执行 `cargo test --workspace`，新增 15 个测试仅在 `-p lyrion` 子集本地通过。
3. **历史报告对 CI 状态存在失实陈述**（P1-03），第二轮复审 CONDITIONAL PASS 的“全量测试与 CI 通过”前提不成立。
4. **设计 v3 阶段 E/F 的强制验收项缺失**：§8.1.1 / §10.2-E 的 R-01 helper/命令单测与静态检查未交付（P1-04，cited 1046-1049、1189）；§8.4.5 / §10.2-F 的修复前基线对比缺失（P1-05，cited 1131、1192）；§8.4.3 命令覆盖与 §8.4.6 桌面项未完成（P1-06，cited 1129、1132）。
5. **P1-07 行为偏差**：`emit_command_error` 在旧 `snapshot.error` 残留时可能错配 revision 并在不同 `request_id` 间错误抑制新的纯命令失败；P1-2 报告 §6“未发现业务逻辑缺陷”与 §7 自认未处理的“P2-4 边界”矛盾。

同时明确肯定已完成且有据可查的部分（不因 FAIL 而否定）：

- P1-1（13 个）与 P1-2（15 个）测试真实存在、改动严格限于 `mod tests`、无业务代码修改；主路径断言有效，测试设计基本确定性；P1-2 报告如实披露了三处未覆盖边界与 `resolve_track` 契约歧义。
- P1-3 真实桌面验证基于生产内嵌资产二进制完成，原始 JSON 重算与报告数字一致（34 项 checks 全通过、612 条 IPC 样本、心跳与事件计数、WM_CLOSE ≈409 ms 退出无残留/detach）；`stream.rs` 零改动、无 0 哨兵、无 `epoch_owners`、无 `#[ignore]`；未发现 P0 缺陷。
- P1-3 报告对问题 A–D 的自我标注（dev 空白、WebView 交互 vs OS 窗口交互、音频可听性、慢操作边界）总体诚实。

**剩余条件（若重评为 CONDITIONAL PASS 所需的最低修复）**：

1. 使 HEAD 的 CI 全绿（含 `Cargo test --workspace` 及后续 5 道门禁），定位并真实修复失败根因。
2. 补齐 §8.1.1/§10.2-E 的 R-01 单测与静态检查；补做 §8.4.5 的 `d23c79d` 基线对比。
3. 更正 `M2C3_POST_IMPLEMENTATION_AUDIT.md` 与 `M2C3_SECOND_REVIEW.md` 中关于 run `50868834181` 的失实 CI 结论。
4. 修复或由负责人正式裁定 P1-07（建议按设计 §4.3.3 修复 `emit_command_error` 的判断并补测），修正 P1-2 报告 §6 结论。
5. 对 §8.4.3 缺失命令与 §8.4.6 未做桌面项给出补充证据或经批准的降级/延期说明。

---

## 11. 是否允许进入 M2-D

**不允许**。M2-C.3 尚未正式验收（结论 FAIL），设计 §10.2 明确要求阶段 A→F 顺序及“未通过项不得放行”，且 §10.2 末尾规定“不混合 M2-D”。需完成 §10 的剩余条件并重新复审通过后方可进入 M2-D。

---

## 12. 推荐的下一步任务顺序

1. **CI 红灯排查（最高优先级）**：登录 GitHub 查看 run `51013719754` 的 Rust job `Cargo test` 日志，取得失败用例名；若为 `crates/lyrion-audio/src/engine_tests.rs:414` 的时序 flaky，改为确定性同步（不得放宽阈值）；本地授权后运行 `cargo test --workspace` 验证，推送到 HEAD 使全部门禁（`Cargo test`、`Cargo check`、许可证、`cargo deny`×2、`cargo audit`）全绿。
2. **更正历史报告失实 CI 结论**（`M2C3_POST_IMPLEMENTATION_AUDIT.md`、`M2C3_SECOND_REVIEW.md`）。
3. **P1-07 修复与补测**：`emit_command_error` 仅在 `error_revision` 对应本次命令失败时使用共享 `ErrorSig`，否则走 `RecentCommandErrorSet`；新增“旧 snapshot.error 残留 + 不同 request_id 两次相同纯命令失败各自上报”的确定性测试；更新 P1-2 报告 §6/§7。
4. **补齐阶段 E 证据**：§8.1.1 `run_blocking`（ThreadId/透传/JoinError→INTERNAL）、`diagnostics_get` 单次 `get_state()` 断言、静态检查测试。
5. **补齐阶段 F 证据**：以 `d23c79d` 为基线重跑同场景桌面探针并给出对比；补齐缺失命令（`set_repeat`/`set_shuffle`/`previous`/`library_list_roots`/`providers_list`）的 IPC 样本；按需补 Repeat::One 桌面、重启持久化、事件取消订阅、强制/并发退出或经批准列为限制项；解决或登记 `tauri dev` 空白页问题。
6. **P2 测试补齐**：`RecentErrorSet` 容量 128 淘汰测试；Repeat::One Prepared 失败经 PlayerService 的集成测试；裁定并统一 `resolve_track` 契约表述；加强 P1-1 薄弱断言与矩阵覆盖。
7. **重提最终独立复审**：以新的 HEAD CI 全绿、更正后的报告与补充证据进行复审；复审通过前保持 M2-C.3 未验收、不进入 M2-D。

---

*本报告仅为只读审计产物；未修改任何源码、测试、配置或其他文档，未 commit、未 push。*
