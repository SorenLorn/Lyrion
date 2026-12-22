# Lyrion M2-C.3 — Final Acceptance Gate Closure Report

> 日期：2026-12-22（Asia/Shanghai）；验收记录整理更新：2026-12-22（本地验证已通过；提交/推送另行由负责人执行）
> 项目：`G:\Github-Warehouse\Lyrion`，基线 HEAD：`75eb0c7810a794930eb96fca1c9e7e54037727bf`（与 `origin/main` 一致）
> 工作区保护：上一轮已提交的 P1-07 修复、时序测试修复、最终审计报告、CI 调查/时序修复报告均保留未动（均在 HEAD `75eb0c7` 中）。未执行 reset / checkout / stash / clean；本阶段**未 commit、未 push**。
> 本阶段目标：集中收尾最终审计遗留门禁，区分硬门禁、可延期 NOT VERIFIED 项与已满足项。
> 当前结论：**CONDITIONAL PASS**。本地验证已全部通过；GitHub Actions Run #18 状态以实际结果为准（记录时仍 `IN_PROGRESS`）；任何未经负责人签核的遗留风险均不得视为已接受。

---

## 0. 结论摘要

- **R-01 专项证据（A）**：**已关闭**。补齐 §8.1.1 / §10.2-E 要求的 `run_blocking` 单测（线程、透传、JoinError→INTERNAL）、`diagnostics_get` 单次 `get_state()` 行为测试、`app_bootstrap` 纯逻辑测试、以及"async command 不直接阻塞"的静态检查测试；并用最终状态重跑真实桌面验证，得到新的绝对阈值证据。
- **修复前基线对比（B）**：**NOT VERIFIED，列为延期项（未经负责人签核，不得视为已接受）**。`d23c79d` 存在，但当前**没有可靠的修复前基线证据**（工作区保护禁止 checkout，且无可信的历史基线原始测量）；按任务要求不伪造性能提升，保留绝对阈值证据并记录延期理由与后续步骤。
- **IPC 命令覆盖（C）**：**已关闭**。复用 P1-3 真实桌面验证设施新增 `ipc_command_coverage` 阶段，在真实 Tauri WebView2 + 真实 `src/lib/ipc.ts` 上执行 `library_list_roots`、`providers_list`、`player_set_repeat`（合法/非法）、`player_set_shuffle`（合法/非法）、`player_previous`（合法/边界错误），21 个 IPC 样本、0 超时、状态一致性全部通过。
- **真实桌面验证遗留项（D）**：**前端取消订阅已关闭**（真实 `listen → unlisten` 验证：退订后不再收到事件）；其余 6 项（Repeat::One 真实桌面成功/失败、重启后设置持久化真实桌面、强制/并发关闭、TrackEnded 丢失补偿真实桌面、underrun 事件、生产 `App.tsx` 的真实事件订阅）**标记 NOT VERIFIED**，其中前 5 项归入"后续人工/真实设备验证"，`App.tsx` 事件订阅归入"暂缓支持的功能/范围外"；均**未经负责人签核，不得视为已接受**。
- **历史报告勘误（P1-03）**：**已处理（勘误完成）**。已基于 GitHub Actions 实际记录核实 Run `50868834181`：commit `2f639cb843709be7bae2039f3be5b5ff7e0a1121`，最终 conclusion **FAILURE**（Rust job `Cargo test` 失败、后续 5 步 skipped；Frontend job 成功）。`docs/M2C3_POST_IMPLEMENTATION_AUDIT.md` 与 `docs/M2C3_SECOND_REVIEW.md` 的原审计记录完整保留，已在原文中追加勘误标记并在文末补充「勘误说明」。
- **本地全量验证**：`cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo check --workspace`、`cargo test --workspace`、`npm run typecheck`、`npm test`、`npm run build` **全部退出码 0**。
- **新增 P0/P1**：**无**。
- **M2-C.3 最终建议结论**：**CONDITIONAL PASS**（核心实现与本地硬门禁已闭合；剩余条件：① 等待已推送提交 `75eb0c7` 的 GitHub Actions Run #18 以实际结果为准（全绿方可）；② `d23c79d` 修复前基线对比延期须经负责人签核；③ §6 NOT VERIFIED 清单须经负责人签核）。历史报告 CI 陈述勘误已完成（见 §2）。
- **M2-D 进入条件**：**不立即放行**；在 GitHub Actions 完整 CI 全绿且其余条件经负责人签核后方可进入 M2-D。

---

## 1. 原最终审计遗留门禁清单（来源 `docs/M2C3_FINAL_AUDIT_REPORT.md`）

| 编号 | 遗留项 | 类别 |
| --- | --- | --- |
| P1-01 | HEAD 的 GitHub Actions CI 为红（`Cargo test` 失败，后续 5 道门禁 skipped） | 硬门禁（CI） |
| P1-02 | P1-2 提交没有独立的 CI 运行覆盖 | 硬门禁（CI） |
| P1-03 | 历史报告失实陈述 Run 50868834181 为全绿 | 证据一致性（**已勘误，见 §2**） |
| P1-04 | §8.1.1 / §10.2-E R-01 helper / 命令逻辑单测与静态检查缺失 | 硬门禁（本轮 A） |
| P1-05 | §8.4.5 / §10.2-F 缺少 `d23c79d` 修复前基线对比 | 硬门禁（本轮 B） |
| P1-06 | §8.4.3 IPC 命令覆盖不全 + §8.4.6 桌面验收项未完成 | 硬门禁（本轮 C/D） |
| P1-07 | `emit_command_error` 旧 `snapshot.error` 残留时的错误归因/去重缺陷 | 生产缺陷（已在 `75eb0c7` 修复并复审 PASS） |
| P2-01 | `RecentErrorSet` 容量 128 淘汰无测试 | 非阻断 |
| P2-02 | Repeat::One Prepared 失败经 PlayerService 的端到端测试缺失 | 非阻断 |
| P2-03 | `resolve_track` / 同步命令失败契约表述冲突 | 非阻断 |
| P2-04 | P1-1 局部断言偏弱、Repeat/Shuffle 矩阵不完整 | 非阻断 |
| P2-05 | 生产 `App.tsx` 未订阅 `player:*`；真实 `listen` 路径无测试 | 非阻断（本轮 D） |
| P2-06 | `tauri dev` 入口页空白（根因未定位，生产二进制正常） | 非阻断 |
| P2-07 | `getCurrentWindow().close()` 被 capabilities ACL 拒绝（预期限制） | 非阻断 |
| P2-08 | 旧报告工作区/HEAD 状态描述过期 | 非阻断 |
| P2-09 | 时序测试不稳定（已在 `75eb0c7` 修复） | 非阻断（已处理） |

> 本阶段任务范围：A（R-01 证据）、B（基线对比）、C（IPC 覆盖）、D（桌面遗留项）。P1-01/02/03 与 P2 项目不在本轮实施范围或在上一轮已处理。

---

## 2. 每项处理结果

| 项 | 处理结果 | 证据 / 说明 |
| --- | --- | --- |
| **A. R-01 专项证据** | **已关闭** | 见 §3、§4。新增 5 个确定性测试（`src-tauri/src/lib.rs`）：`run_blocking` 线程/透传/JoinError→INTERNAL；`diagnostics_audio_fields` 调用 getter 恰好一次；`bootstrap_player_and_queue` Ok/Err/None 回退；`active_scan_from_latest` 仅筛选 Queued/Running；静态检查 21 个 `#[tauri::command]` 均为 `async fn` 且阻塞调用只在 `run_blocking(...)` 内、`diagnostics_get` 仅 1 次 `get_state()`。源码核实：21 个命令全部 `async fn + run_blocking`；`run_blocking` 用 `spawn_blocking`，`JoinError → ApiError::internal`。 |
| **B. `d23c79d` 基线对比** | **NOT VERIFIED（延期）** | `d23c79d` 是 M2-C.1 文档提交（2026-12-21）。本轮禁止 checkout/修改工作区，也未已有可信的基线原始测量数据；无法在不扰动受保护工作区的前提下重建并运行旧版桌面程序。**没有伪造任何性能提升数字**；保留当前实现的绝对阈值证据（本轮真实桌面：heartbeat rAF max 32.3 ms / p95 6.5 ms、IPC 645 样本 0 超时、p95 不超过既有阈值）。延期理由与建议见 §6。 |
| **C. IPC 命令覆盖（§8.4.3）** | **已关闭** | 新增真实桌面阶段 `ipc_command_coverage`（`scripts/p13_validation/web/p13-smoke.ts`），在真实 Tauri WebView2 中经真实 `src/lib/ipc.ts` 调用：`library_list_roots`（返回 1 个根、`trackCount=6`）、`providers_list`（返回 local provider，`enabled=true, removed=false`）、`player_set_repeat`（`all` 返回快照 `repeat="all"`、非法 `"bogus"` 被 Tauri 参数解析拒绝且队列仍为 `all`、`off` 恢复）、`player_set_shuffle`（`true/false` 保持当前曲目 `p13-long` 与 `currentIndex=0`、非法 `"yes"` 被拒绝且保持 `false`）、`player_previous`（边界 index 0 + Repeat::Off 返回 `NOT_FOUND` 且状态不变；index 1 → 0 正确加载 `p13-long`）。21 个样本，18 ok / 3 预期错误，0 超时，无死锁。 |
| **D1. Repeat::One 真实桌面成功/失败** | **NOT VERIFIED（延期）** | 自动化测试已确定性覆盖：`repeat_one_track_ended_replays_current_track`、`repeat_one_seek_failure_reports_error_and_stays_ended`、`repeat_one_play_failure_reports_error_and_exposes_error_state`、`repeat_one_failure_does_not_retry_reannounce_or_advance_queue`（P1-1/P1-2）。真实桌面失败路径需要"可加载但 seek 不支持"的专用音频资产或故障注入钩子（不应为测试改生产接口），本轮不扩大范围；列为后续桌面专项。 |
| **D2. 重启后设置持久化** | **部分自动化通过；真实桌面重启 NOT VERIFIED（延期）** | 自动化：`volume_and_mute_persist_to_settings_and_invalid_volume_is_rejected`、`volume_persistence_failure_reverts_engine_state` 覆盖 volume/muted 写入 setting 与失败回滚；`setup_state` 启动时 `db.load_settings()` 并传入 `EngineOptions`（源码审查）。真实跨进程重启（关闭应用→再次启动读取 `settings_get`）需要两次启动编排，本轮未执行；列为后续桌面专项。 |
| **D3. 前端取消订阅** | **已关闭** | 既有 mock 单元测试 `ipc.test.ts` "subscribes and unsubscribes all six player events through one entry"；本轮新增真实桌面验证（`coverage.event_unsubscribe`）：通过真实 `ipc.subscribePlayerEvents` 订阅额外 `state` 监听 → `player_set_volume(0.45)` 触发并收到事件（count=1）→ 调用 unsubscribe → `player_set_volume(0.55)` 后再等待 400ms，count 仍为 1（未再收到事件）。真实 Tauri `listen → unlisten` 路径通过。 |
| **D4. 强制关闭与并发关闭** | **正常 WM_CLOSE 已复验；强制/并发关闭 NOT VERIFIED（延期）** | 本轮真实桌面运行结束时通过 `Process.CloseMainWindow()`（WM_CLOSE）关闭播放中的窗口：exitDurationMs=672ms，进程退出、无残留；日志无 detach/timeout/panic。强制终止（如 `taskkill /F`）与并发关闭需要外部进程编排且无法验证 shutdown 契约本身（强制杀进程不执行应用 shutdown 逻辑）；并发关闭需额外驱动支持，本轮未做。已有单元测试覆盖满通道/阻塞 shutdown 的有界行为。 |
| **D5. TrackEnded 丢失补偿（真实桌面）** | **NOT VERIFIED（延期）** | 事件丢失注入需要生产侧故障注入钩子（本阶段不改生产代码、不得用 mock 冒充真实桌面）；确定性单测已覆盖 P1-1 全部场景（`track_ended_event_lost_compensated_from_ended_snapshot` 等 13 项）。本轮真实桌面已验证正常曲目自然结束的自动推进（`track_ended.getQueue.currentIndex 0→1`）。 |
| **D6. underrun 事件** | **NOT VERIFIED（延期）** | 本轮真实桌面运行 `player:underrun` 计数仍为 0（未触发，不可稳定复现）；引擎侧 `underrun_is_counted_and_playback_recovers`、`sustained_underrun_over_one_second_enters_buffering_state` 自动化覆盖计数/缓冲逻辑。 |
| **D7. 生产 `App.tsx` 真实事件订阅** | **NOT VERIFIED / 暂缓支持（范围外）** | `src/app/App.tsx` 是 M1 壳，只调用 `ipc.appBootstrap()`；`src/lib/ipc.ts` 提供 `subscribePlayerEvents`（6 类事件）+ 取消订阅，mock 单测 + 本轮真实桌面 `listen/unlisten` 均已验证。生产 UI 对 `player:*` 事件的展示接线属于后续 UI 里程碑（M2-C.3 范围是 PlayerService/引擎/IPC 契约），明确暂缓到后续里程碑；未经签核不得视为已接受。 |
| **P1-03. 历史报告 CI 陈述勘误** | **已勘误（原文保留 + 修订说明）** | GitHub Actions 实际记录：Run `50868834181`（Run #13）SHA `2f639cb843709be7bae2039f3be5b5ff7e0a1121`，conclusion **FAILURE**；`Rust checks (Windows)` job `157010025222` step 7 `Cargo test` 失败（`Process completed with exit code 1.`），步骤 8–12 skipped；`Frontend checks` job `157010025506` 全步成功。已在 `docs/M2C3_POST_IMPLEMENTATION_AUDIT.md` §2 与 `docs/M2C3_SECOND_REVIEW.md`（头部、§2、§3、§10、§12、§14 及文末）追加勘误标记与「勘误说明」，原始审计文本未删除。 |

**本轮关闭 3 项主门禁（A、C、D3）+ 完成历史报告勘误（P1-03）+ 正常关闭复验（D4 部分）；剩余未经签核的 NOT VERIFIED 项：B（§8.4.5 基线对比，当前无可靠修复前基线证据）、D1（Repeat::One 真实桌面）、D2（真实桌面重启持久化）、D4（强制/并发关闭）、D5（TrackEnded 丢失补偿真实桌面）、D6（underrun 真实桌面）、D7（生产 App.tsx 事件订阅，暂缓支持）；另有 CI Run #18 结果待实际确认（P1-01/02）。上述遗留项均未经负责人签核，不得描述为已接受。**

---

## 3. 修改文件及具体改动

### 3.1 `src-tauri/src/lib.rs`（生产代码仅做最小纯逻辑提取，无行为/契约改变）

- 新增纯函数：
  - `active_scan_from_latest(Option<&ScanInfo>) -> Option<ScanInfo>`：仅保留 `Queued`/`Running` 扫描（`app_bootstrap` 与 `diagnostics_get` 共用，行为与原内联逻辑一致）；
  - `bootstrap_player_and_queue(Option<ApiResult<PlayerStateView>>, &SettingValues) -> (PlaybackStateSnapshot, QueueSnapshot)`：Ok 透传、Err/None 回退 `idle` 并带上持久化的 volume/muted（行为与原逻辑一致）；
  - `diagnostics_audio_fields<F: FnOnce() -> ApiResult<PlayerStateView>>(Option<F>) -> (String, Option<String>)`：`FnOnce` 保证只消费一次 `get_state()`，映射 `initialized`/`error`/`not_initialized` 与设备名（行为与原逻辑一致）。
- `app_bootstrap` 与 `diagnostics_get` 改为调用上述纯函数；参数/返回值/错误语义/`run_blocking` 用法均未改；未增删 Tauri command（仍为 21 个）。
- 测试模块新增 4 个测试函数（见 §4），连同既有 `data_dir_override_only_used_when_non_empty` 共 5 个。
- 代码审查结论：这是设计 §8.1.1 明确要求的"提取纯逻辑可测函数"，不是命令体系重构；对比 diff 可见无新接口暴露（纯函数均为私有），IPC 契约未变。

### 3.2 `scripts/p13_validation/web/p13-smoke.ts`（真实桌面验证设施）

- 在 `playback_recovery` 与 `continuous_ipc_playback` 之间新增 `ipc_command_coverage` 阶段（+262 行），覆盖 §8.4.3 此前遗漏的 5 个 IPC 命令与真实 Tauri 事件退订：
  - `library_list_roots` / `providers_list` 合法调用与返回值断言；
  - `player_set_repeat`：`all` 合法与状态一致、非法枚举值被拒绝且队列不变、`off` 恢复；
  - `player_set_shuffle`：`true/false` 且当前曲目/索引不变、非法类型被拒绝且保持 `false`；
  - `player_previous`：index 0 + Repeat::Off 边界返回 `NOT_FOUND` 且状态不变；index 1→0 合法加载 `p13-long`；
  - 真实 `subscribePlayerEvents` → 收到事件 → unsubscribe → 不再收到事件（`coverage.event_unsubscribe`）；
  - 统计本阶段样本数/成功/失败/超时，断言无超时（`coverage.no_deadlock_or_timeout`）。
- 未改变既有阶段断言；退回标准构建后 `npm run build` 只产出标准生产 `dist`（已确认仅 `index.html` + `assets/`）。

### 3.3 新增真实桌面原始证据

`docs/p13_validation/final_gate/raw/`（新目录，不改动 P1-3 原有 `docs/p13_validation/raw/`）：
- `page_results.json`（213,917 字节）：47 项 checks 全通过、`issues: []`、645 条 IPC 样本、152 条事件、心跳原始样本、coverage 阶段详细结果；
- `driver_result.json`（含 `phasesObserved`、WM_CLOSE 关闭计时 672ms、error=null）；
- `cdp_driver.log`、`cdp_targets.json`、`startup_page.json`、`app_log_lyrion.log`；
- `screenshots/` 11 张真实 WebView 截图（启动壳、各阶段、交互探针、关闭前播放状态）。

### 3.4 本阶段未修改的文件（确认）

- `src-tauri/src/player/service.rs`、`crates/lyrion-audio/src/*`、`src-tauri/src/player/*`、前端 `src/**`、`docs/M2C3_FINAL_AUDIT_REPORT.md`、`docs/M2C3_CI_FAILURE_INVESTIGATION.md`、`docs/M2C3_CI_TIMING_TEST_FIX_REPORT.md`、`docs/M2C3_DESIGN.md`、历史测试报告均未修改。
- `docs/M2C3_FINAL_GATE_CLOSURE_REPORT.md`：本报告（新增）。

---

## 4. 新增测试及覆盖的不变量（`src-tauri/src/lib.rs` `mod tests`）

| 测试 | 覆盖的不变量 | 关键断言 |
| --- | --- | --- |
| `run_blocking_runs_off_calling_thread_passes_values_and_maps_panic_to_internal` | R-01：阻塞闭包不在调用线程执行；Ok/Err 透传；JoinError → `ApiError::INTERNAL` | `ran_on != caller ThreadId`；`42` 透传；`ApiError::validation("bad input")` 原样返回；闭包 panic 时 `run_blocking` 返回 `code == ApiErrorCode::Internal`、message 含 `"blocking task"` |
| `diagnostics_audio_fields_reads_player_state_exactly_once` | `diagnostics_get` 仅调用一次 `get_state()`；状态/设备名映射正确 | 计数器断言调用次数 `== 1`；`("initialized", Some("Speakers"))`；Err → `("error", None)`；None → `("not_initialized", None)` |
| `bootstrap_player_and_queue_prefers_engine_and_falls_back_to_idle_settings` | `app_bootstrap` 优先使用引擎快照；引擎错误/未初始化时回退 idle 并携带持久化 volume/muted | Ok 透传 playback/queue；Err 与 None 均 `status=Idle`、`volume=0.35`、`muted=true`、空队列 |
| `active_scan_from_latest_only_keeps_queued_or_running` | 共享扫描状态筛选逻辑 | `Queued`/`Running` 保留；`Completed`/`Failed`/`Cancelled` 丢弃；`None` 返回 `None` |
| `tauri_commands_are_async_and_blocking_work_runs_inside_run_blocking` | 静态检查：21 个 `#[tauri::command]` 全部 `async fn`；`db.*`/`handle.*`/`p.get_state()`/`list_audio_output_devices()` 不在 `run_blocking(` 之前直接出现；`diagnostics_get` 源码中 `get_state()` 恰好 1 次 | 命令总数 `== 21`；每个命令体必须含 `run_blocking(`；阻塞调用前缀扫描为 0；`diagnostics_get.matches("get_state()").count() == 1` |

> 说明：`run_blocking` panic 测试会在测试输出中打印一条预期 panic 信息（`blocking task panic for test`），但测试结果为 `ok`（JoinError 被映射为 `INTERNAL`），不影响测试结果。

### 4.1 真实桌面验证（`docs/p13_validation/final_gate/raw/page_results.json`）

- 环境：`http://tauri.localhost/scripts/p13_validation/web/p13.html`，真实 Tauri WebView2（Edg/159.0.4402.72），1200×800，`hardwareConcurrency=12`，生产内嵌二进制（`cargo build -p lyrion --features tauri/custom-protocol`，`LYRION_DATA_DIR=target/p13_validation/data_prod`）。
- **47/47 checks PASS，`issues: []`，error=null**；645 条 IPC 样本（636 成功 + 9 个预期契约/参数错误，**0 超时**）；152 条事件（state 113、progress 32、error 4、device 2、track-ended 1、underrun 0）。
- `ipc_command_coverage` 阶段：**21 样本（18 ok、3 预期错误、0 超时）**，执行耗时 878.1 ms；关键值：
  - `library_list_roots` → 1 root，`trackCount=6`，`status="ok"`；
  - `providers_list` → 1 provider `id="local"`、`enabled=true`、`removed=false`、`status="ready"`；
  - `previous_at_boundary` → `{code:"NOT_FOUND", message:"queue empty or at boundary"}`，之后 `trackId=p13-long, currentIndex=0` 不变；
  - `player_previous`（index 1 → 0）→ 返回 `trackId=p13-long, currentIndex=0`，随后收到 `player:state` playing（epoch 22, requestId 20）；
  - `set_repeat_all` → 返回 `repeat="all", revision=17`，`get_queue` 确认 `repeat="all"`；`set_repeat_invalid("bogus")` → 拒绝消息 `invalid args mode ... unknown variant bogus, expected one of off, all, one`，队列仍为 `"all"`；`set_repeat_off` → `"off"`；
  - `set_shuffle(true/false)` → 返回 `shuffle` 状态正确，`playback.trackId` 保持 `p13-long`、`queue.currentIndex` 保持 `0`；`set_shuffle_invalid("yes")` → 拒绝消息 `invalid args shuffle ... expected a boolean`，最终 `shuffle=false`；
  - `event_unsubscribe` → 退订前收到 1 条事件，退订后再触发状态变化，计数保持 `1`；
  - 同一阶段心跳：rAF 159 样本 max 7.7 ms、timer 44 样本 max 22.4 ms、无 >50ms rAF、dropped 0。
- 总体心跳：rAF 2767 样本，p50 5.6 / p95 6.5 / p99 8.5 / **max 32.3 ms**（>50ms: 0，>100ms: 0）；timer 771 样本，p50 20 / p95 21.4 / p99 27.2 / **max 52.3 ms**（>40ms: 1，>100ms: 0，droppedTicks 4）。
- 关闭：播放中 WM_CLOSE → 进程退出 672 ms，进程无残留，应用日志无 detach/timeout/panic。

---

## 5. 本地验证结果（最终代码状态，全部真实退出码）

| # | 命令 | 退出码 | 结果 |
| --- | --- | ---: | --- |
| 1 | `cargo fmt --all -- --check` | 0 | 通过 |
| 2 | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 通过（无警告） |
| 3 | `cargo check --workspace` | 0 | 通过 |
| 4 | `cargo test --workspace` | 0 | 通过：`lyrion_lib` **53 passed**（原 48 + 新增 5）、`scan_to_db` 2、`lyrion-audio` 76、`callback_realtime` 1、`engine_callback_alloc` 4、`engine_callback_stress` 3、`lyrion-core` 12、`lyrion-db` 17、`lyrion-lyrics` 0、`lyrion-providers` 13；全部 `0 failed; 0 ignored` |
| 5 | `npm run typecheck` | 0 | 通过（`tsc --noEmit`） |
| 6 | `npm test` | 0 | 通过：2 files / 7 tests passed（`src/lib/ipc.test.ts` 5、`src/app/App.test.tsx` 2） |
| 7 | `npm run build` | 0 | 通过（vite 8.4.4，20 modules）；`dist/` 已还原为标准生产构建（仅 `index.html`、`assets/index-*.js/css`，不含验证页） |
| 附 | 真实桌面验证（CDP 驱动，生产内嵌二进制） | 0 | 47/47 checks PASS，0 issues，645 IPC 样本 0 超时，WM_CLOSE 672ms |

**如实记录的过程事件**：
- 首次以 `Start-Process` 启动验证用 `lyrion.exe` 时，子进程随启动它的临时 PowerShell 会话结束而被终止（应用日志仅记录一次启动 bootstrap 后消失），CDP 未就绪；随后改为以独立后台进程（daemon）方式启动同一二进制，验证完整通过。这属于验证启动方式问题，不是应用缺陷。
- 本阶段最终 `cargo test --workspace` 首次运行即全通过，无偶发失败（此前阶段的时序测试偶发失败已由 `75eb0c7` 修复，修复后在本阶段及上一阶段多次重复运行均稳定通过）。
- 本地全部通过不等同于 GitHub Actions 通过；新提交 `75eb0c7` 的 CI Run #18（`51060758448`）在本次报告生成时仍为 `IN_PROGRESS`（见 §8）。

---

## 6. NOT VERIFIED 项目清单（分类、延期/暂缓理由）

> **声明**：以下所有 NOT VERIFIED 项均为**未关闭事项**。在负责人逐项书面签核（接受延期/暂缓）之前，**不得**在任何验收材料或结论中将其描述为"已接受"、"已豁免"或"已通过"。

### 6.1 后续人工 / 真实设备验证（不得用 Mock 或验证页冒充真实桌面）

| 项目 | 状态 | 归类 | 延期理由与当前缺口 | 已有替代证据 / 后续动作 |
| --- | --- | --- | --- | --- |
| §8.4.5 `d23c79d` 修复前基线对比 | **NOT VERIFIED（延期项，未签核）** | 基线证据补齐（后续独立验证） | **当前没有可靠的修复前基线证据**：`d23c79d` 虽存在，但工作区保护禁止 checkout/stash/clean；也不存在可信的修复前桌面探针原始数据（历史报告未归档该基线对比）。本报告不伪造或推测性能提升数字。 | 当前实现的绝对阈值由 P1-3 与本轮 `final_gate` 真实桌面数据支撑（heartbeat rAF max 32.3ms ≤100ms；IPC 645 样本 0 超时）。后续如需补测：经负责人批准，在**隔离 clone/独立工作树**检出 `d23c79d`，按同一场景采样心跳/IPC 并与现实现比较，再更新报告。 |
| Repeat::One 真实桌面成功/失败 | **NOT VERIFIED（未签核）** | 后续人工 / 真实设备验证 | 真实桌面失败路径需要"可加载但 seek 不支持"的专用音频资产或故障注入钩子；本阶段不得修改生产接口、不得用 Mock 冒充真实桌面。 | 确定性单测（P1-1/P1-2 共 4 个 Repeat::One 测试）覆盖成功、seek 失败、play 失败、不重试/不推进；后续桌面专项新增资产与阶段。 |
| 重启后设置持久化（真实桌面跨进程重启） | **NOT VERIFIED（未签核）** | 后续人工 / 真实设备验证 | 需要两次完整启动（写入→关闭→再启动→`settings_get`）的桌面编排，本阶段单次桌面验证未覆盖跨进程重启；现有自动化测试使用内存/单进程 DB，未验证完整应用重启链路。 | 既有 service 测试覆盖 volume/mute 持久化与失败回滚；`setup_state` 源码确认启动时 `db.load_settings()` 并传入 `EngineOptions`。后续可增加两轮启动的桌面脚本。 |
| 强制关闭 / 并发关闭 | **NOT VERIFIED（未签核）**；正常 WM_CLOSE 已复验 | 后续人工 / 破坏性测试 | 强制终止（如 `taskkill /F`）不执行应用 shutdown 契约，无法验证有界关闭逻辑；并发关闭（如在途慢命令/多窗口）需要外部驱动扩展，属于破坏性测试，本轮未执行。 | 本轮正常 WM_CLOSE 退出 672ms、无残留、无 detach/panic；既有单元测试覆盖满通道/阻塞 shutdown 的 6s 上界、不 join、timeout detach + warn。后续可安排"播放中慢命令 + WM_CLOSE"专项。 |
| TrackEnded 丢失补偿（真实桌面） | **NOT VERIFIED（未签核）** | 后续人工 / 真实设备验证（需故障注入） | 需在引擎/事件通道丢弃 TrackEnded 事件的故障注入能力；本阶段禁止为测试修改生产代码，且不得用 Mock 冒充真实桌面丢失路径。 | 确定性单测 13 项覆盖补偿/幂等/旧 epoch/容量 64；真实桌面已验证正常自然结束自动推进（3s 曲目 → 下一曲，currentIndex 0→1）。 |
| `player:underrun` 事件（真实桌面） | **NOT VERIFIED（未签核）** | 后续人工 / 真实设备验证 | 稳定触发欠载需要可控的慢解码/缓冲不足条件；本轮真实桌面运行中 `player:underrun` 计数为 0，未能稳定复现。 | 引擎测试 `underrun_is_counted_and_playback_recovers`、`sustained_underrun_over_one_second_enters_buffering_state` 覆盖计数/缓冲；`stream` 测试覆盖 callback 填零与计数。 |

### 6.2 暂缓支持的功能 / 范围外

| 项目 | 状态 | 归类 | 说明 |
| --- | --- | --- | --- |
| 生产 `App.tsx` 的 `player:*` 事件订阅与 UI 展示 | **NOT VERIFIED（未签核）**；不作为 M2-C.3 阻断项 | **暂缓支持的功能**（后续 UI 里程碑） | `src/app/App.tsx` 为 M1 壳，仅调用 `ipc.appBootstrap()`；生成播放器 UI 与事件消费属于后续里程碑（代码注释明确 "Full routes, player UI ... are later milestones"）。`src/lib/ipc.ts` 的 `subscribePlayerEvents`（6 类事件）与取消订阅已通过 mock 单测和本轮真实 Tauri `listen/unlisten` 验证；生产 UI 接线**暂缓**，未经签核不得视为已接受。 |

### 6.3 其他未处理 P2（非本轮范围，不阻断核心验收）

| 项目 | 状态 | 说明 |
| --- | --- | --- |
| 其他 P2（P2-01/02/03/04/06/07/08） | 未处理（未签核豁免） | 本阶段仅处理 CI / 最终验收剩余门禁（A–D）与验收记录整理；P2-01/02 属测试补齐、P2-03 属契约文档裁定、P2-04 属 P1-1 断言加强、P2-06 `tauri dev` 空白页另立项（生产二进制正常）、P2-07 为 capabilities 预期限制、P2-08 为旧报告状态描述过期。留待后续迭代，不阻断 M2-C.3 核心验收。 |

---

## 7. 是否发现新的 P0/P1

**未发现新的 P0 或 P1 生产缺陷。**

- 本轮唯一的生产代码改动是 `src-tauri/src/lib.rs` 的纯逻辑提取（`active_scan_from_latest`、`bootstrap_player_and_queue`、`diagnostics_audio_fields`）及调用替换，行为与原实现一致，无 IPC 契约变化、无新增生产接口、无状态机/引擎改动；全部单测与真实桌面全流程（47 checks）通过。
- 唯一过程问题是验证脚本首次启动方式导致子进程被会话回收（已用正确的后台进程方式解决），与应用行为无关。
- 既有 P1/P2 清单中尚未关闭的属于遗留门禁/延期项（见 §6、§8），不是本轮新引入的缺陷。

---

## 8. M2-C.3 最终建议结论

### **CONDITIONAL PASS（条件通过）**

理由：

**已满足的核心条件**
1. 生产缺陷 P1-07 已修复并独立复审 PASS（`75eb0c7`）；P1-1/P1-2 测试完整保留并通过。
2. §8.1.1 / §10.2-E 的 R-01 单测、纯逻辑提取与静态检查已补齐（5 个新测试），真实桌面绝对阈值达标（本报告 §4）。
3. §8.4.3 原先遗漏的 5 个 IPC 命令（`player_set_repeat`、`player_set_shuffle`、`player_previous`、`library_list_roots`、`providers_list`）已在真实桌面全部覆盖，合法/非法/边界/状态一致性/无死锁均有证据；真实 Tauri `listen → unlisten` 取消订阅已验证。
4. 本地 7 项门禁（fmt / clippy / check / workspace tests / typecheck / vitest / build）全部 PASS；真实桌面 47/47 checks PASS，0 超时。
5. **历史报告 CI 陈述勘误已完成（2026-12-22）**：`docs/M2C3_POST_IMPLEMENTATION_AUDIT.md` 与 `docs/M2C3_SECOND_REVIEW.md` 中关于 Run `50868834181` 的失实陈述已在原文保留的前提下追加勘误标记与「勘误说明」；实际记录为 FAILURE（SHA `2f639cb843709be7bae2039f3be5b5ff7e0a1121`，Rust job `Cargo test` 失败、步骤 8–12 skipped；Frontend job 全步成功）。

**仍附条件（必须确认后才能正式 PASS / 进入 M2-D）**
1. **GitHub Actions 实际结果**：已推送的 `75eb0c7` 触发 Run #18（`51060758448`）。截至 2026-12-22T13:01:01Z（21:01 CST）该 run 仍为 `IN_PROGRESS`；**其状态以 GitHub Actions 实际结果为准**，本报告不预判。最终验收必须以该 run（或后续含这些改动的 commit 的 run）**Rust 12 步 + Frontend 8 步全部 PASS** 为准；本地验证通过不能替代 GitHub Actions 通过。
2. **§8.4.5 基线对比（延期项，未签核）**：`d23c79d` 修复前基线对照**当前没有可靠证据**，已列为延期项；需负责人**书面签核接受延期**（明确记录为已知限制）或在隔离环境补做后更新报告。在签核前不得视为已接受。
3. **§6 NOT VERIFIED 清单（未经签核不得视为已接受）**：§6.1 的 6 项（含基线对比）需负责人签核接受延期，§6.2 的生产 `App.tsx` 事件订阅需负责人签核为暂缓支持；此前均为未关闭风险。

> 若 Run #18 失败，则应维持上一轮的 **FAIL** 结论，并按失败日志定位；若 Run #18 全绿且上述条件 2、3 经负责人签核，则可升级为 **PASS**。

---

## 9. 是否具备进入 M2-D 的条件

**不立即具备；待剩余条件确认后具备。**

- 允许现在开始准备 M2-D 的调研/设计材料，但**不应正式放行进入 M2-D 实现**，直到：
  1. Run #18（或基于 `75eb0c7` 之后提交的新 run）的完整 CI 以 GitHub Actions **实际结果**为准**全绿**（含之前被跳过的 `Cargo check`、Rust license gate、`cargo deny` licenses/bans、`cargo audit`）；
  2. 负责人对 §8.4.5 基线对比的延期（或补测）以及 §6 NOT VERIFIED 清单（人工验证与暂缓支持功能）明确签核。
  > 历史报告 CI 陈述勘误已于 2026-12-22 完成（原记录保留 + 勘误说明），不再作为未完成条件。

---

## 附：本阶段 Git 状态（未 commit / 未 push）

```text
 M scripts/p13_validation/web/p13-smoke.ts      （新增 ipc_command_coverage 真实桌面阶段）
 M src-tauri/src/lib.rs                         （R-01 纯逻辑提取 + 5 个确定性测试）
 M docs/M2C3_POST_IMPLEMENTATION_AUDIT.md       （追加 Run 50868834181 勘误标记与勘误说明；原文保留）
 M docs/M2C3_SECOND_REVIEW.md                   （追加 Run 50868834181 勘误标记与勘误说明；原文保留）
 M docs/M2C3_FINAL_GATE_CLOSURE_REPORT.md       （本报告：验收记录整理）
?? docs/p13_validation/final_gate/              （本轮真实桌面原始证据、日志、11 张截图）
```

> 说明：`docs/M2C3_FINAL_GATE_CLOSURE_REPORT.md` 在本轮验收记录整理时由未跟踪文件更新为当前版本（含勘误、§8.4.5 延期与 §6 分类）。

HEAD 为 `75eb0c7810a794930eb96fca1c9e7e54037727bf`（与 `origin/main` 一致）。未 commit、未 push、未 reset/checkout/stash/clean。

*本报告为 M2-C.3 最终验收门禁收尾产物；本地验证通过不等于 GitHub Actions 通过，等待最终验收。*
