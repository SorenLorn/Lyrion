# Lyrion M2-C.3 — GitHub Actions CI 失败调查报告（Run 51013719754）

> 调查日期：2026-12-22（Asia/Shanghai）
> 项目：`G:\Github-Warehouse\Lyrion`
> 性质：只读调查。未修改任何生产代码、测试代码或历史报告；未 commit / push / reset / checkout / stash；未通过增加超时、删除断言、忽略测试等方式掩盖失败。仅新增本报告。
> 调查对象：GitHub Actions Run `51013719754`（最新 main 的 CI）。

---

## 0. 结论摘要

- **Run `51013719754` 确认 FAILURE**：提交 `20deeb53e7a1a42ec4985600eeafb991f066c66a`（`main`，当前 HEAD == `origin/main`），创建时间 `2026-12-22T08:43:40Z`。
- **失败 Job / Step**：`Rust checks (Windows)`（job `157496157382`）第 7 步 **`Cargo test`**（`cargo test --workspace`）失败，GitHub 标注 `Process completed with exit code 1.`；该 job 后续 5 个门禁步骤全部 **skipped**。`Frontend checks`（job `157496157084`）全部步骤成功。
- **失败测试的完整名称：未能获取**（不是未尝试，也不是“没有失败用例”）。GitHub 匿名访问的 Actions 日志页明确显示 `Sign in to view logs`；GitHub REST API 未认证访问返回 `403 API rate limit exceeded`；本机 `gh` 未登录。因此无法从公开页面取得 `Cargo test` 步骤的原始日志、失败测试名和断言位置。
- **现有证据指向“既有测试/环境时序不稳定”，而非本轮某笔提交引入的产品代码缺陷**（推断，非已证实结论）：
  1. Run 13（`2f639cb` 阶段 A 代码）、Run 14（`fd1bb57`，**仅改 1 个 docs 文件**）、Run 15（`2aef221`，**仅改 1 个 docs 文件**）、Run 17（`20deeb5`）均在同一个 `Cargo test` 步骤失败；Run 16（`531cd95`）通过。纯文档提交也会失败，说明该失败在该时段具有间歇性，不可能由这些提交的代码变化引起。
  2. 本地对照执行 `cargo test --workspace` 也复现了间歇性失败：P1-07 实施期间 3 次全量运行中 1 次失败于 `lyrion-audio::engine::tests::command_ack_timeout_returns_audio_internal`；本次调查连续 5 次全量运行中 1 次失败于 `lyrion::player::service::tests::shutdown_does_not_hang_when_command_channel_is_full`（`service.rs:2165`），其单独/重跑均通过。两者都是依赖墙钟/线程时序的既有测试，均不在 P1-07 生产改动路径上。
- **是否属于代码缺陷**：**不能认定为产品/业务代码缺陷**（现有证据无法证明，也无法完全排除）；但**测试代码存在时序不稳定缺陷**已在本地被直接观察到。Run 17 的具体失败用例需登录 GitHub 读取日志后才能定论。
- **是否需要重新运行完整 CI**：**需要**。在取得日志、处理时序不稳定问题后，应在新提交上重新运行完整 CI（Rust + Frontend 全部门禁），不能以“重跑碰巧通过”替代修复，也不能以本地通过替代 GitHub Actions 通过。

---

## 1. Run 与 commit 信息

来源：GitHub Actions 页面（经代理匿名抓取，2026-12-22）

| 字段 | 实测值 |
| --- | --- |
| Repository | `SorenLorn/Lyrion` |
| Workflow | `CI`（`.github/workflows/ci.yml`），Run 编号 #17 |
| Run ID | `51013719754` |
| Run URL | `https://github.com/SorenLorn/Lyrion/actions/runs/51013719754` |
| 触发事件 | `push` 到 `main`（branch `refs/heads/main`） |
| Commit SHA | `20deeb53e7a1a42ec4985600eeafb991f066c66a`（`20deeb5`） |
| Commit 标题 | `docs(p13): add real Tauri desktop validation report and facilities` |
| 创建时间 (UTC) | `2026-12-22T08:43:40Z`（北京时间 16:43:40） |
| 最终状态 | `WORKFLOW_RUN_STATUS_COMPLETED` / **`WORKFLOW_RUN_CONCLUSION_FAILURE`** |
| 总耗时 | `11m 27s` |
| 重跑 | 无（仅 `attempt=1`；不存在 `?attempt=2`） |

### 1.1 历史对照 Run（同一 workflow，`main`）

| Run | SHA | 提交内容（`git show --stat`） | 结论 | `Cargo test` 步骤 |
| --- | --- | --- | --- | --- |
| `51013719754` (#17) | `20deeb5` | P1-3 报告 + 验证设施（无生产代码） | **FAILURE** | failure（08:52:09→08:55:02Z） |
| `51004226292` (#16) | `531cd95` | P1-1 测试 + 报告 | SUCCESS | success |
| `50961852538` (#15) | `2aef221` | **仅** `docs/M2C3_SECOND_REVIEW.md` | **FAILURE** | failure（03:29:24→03:32:30Z） |
| `50872859560` (#14) | `fd1bb57` | **仅** `docs/M2C3_POST_IMPLEMENTATION_AUDIT.md` | **FAILURE** | failure（18:59:59→19:04:02Z） |
| `50868834181` (#13) | `2f639cb` | M2-C.3 阶段 A 代码 | **FAILURE** | failure（18:38:36→18:42:36Z） |
| `50825166654` (#12) | `56ed336` | 设计 v3 文档 | SUCCESS | success |

> 说明：`fd1bb57` 的 `git show --stat` 只有 `docs/M2C3_POST_IMPLEMENTATION_AUDIT.md`（231 行）；`2aef221` 只有 `docs/M2C3_SECOND_REVIEW.md`（429 行）。这两次 CI 失败与提交内的代码无关。

---

## 2. 失败 Job / Step 与后续门禁状态

### 2.1 Rust job（`Rust checks (Windows)`，job id `157496157382`）

来源：`https://github.com/SorenLorn/Lyrion/actions/runs/51013719754/job/157496157382`（匿名页面，2026-12-22 抓取）

| 步骤号 | Step 名称 | 结论 | 开始 (UTC) | 结束 (UTC) |
| ---: | --- | --- | --- | --- |
| 1 | Set up job | success | 08:43:44 | 08:43:45 |
| 2 | Run actions/checkout@v4 | success | 08:43:45 | 08:43:49 |
| 3 | Install Rust 1.94.0 | success | 08:43:49 | 08:44:01 |
| 4 | Install cargo-deny and cargo-audit | success | 08:44:01 | 08:50:16 |
| 5 | Rustfmt | success | 08:50:16 | 08:50:18 |
| 6 | Clippy | success | 08:50:18 | 08:52:09 |
| **7** | **Cargo test** | **failure** | 08:52:09 | 08:55:02 |
| 8 | Cargo check | **skipped** | 08:55:02 | 08:55:02 |
| 9 | Rust license gate | **skipped** | 08:55:02 | 08:55:02 |
| 10 | Cargo deny (licenses) | **skipped** | 08:55:02 | 08:55:02 |
| 11 | Cargo deny (bans) | **skipped** | 08:55:02 | 08:55:02 |
| 12 | Cargo audit | **skipped** | 08:55:02 | 08:55:02 |
| 24 | Post Run actions/checkout@v4 | success | 08:55:02 | 08:55:04 |
| 25 | Complete job | success | 08:55:04 | 08:55:05 |

- `Cargo test` 步骤对应的命令（`.github/workflows/ci.yml:31-32`）：`cargo test --workspace`。
- 失败注解（run 页面唯一可见错误文本）：`Process completed with exit code 1.`
- 失败发生在 step 7 **`Cargo test`** 内部（不是 checkout、工具链安装、Rustfmt 或 Clippy）。
- `Clippy`（`cargo clippy --workspace --all-targets -- -D warnings`）成功，说明 workspace 全部目标（含测试目标）编译/类型/ lint 检查通过；step 7 失败可能是测试运行期失败（断言/panic/超时），也可能是测试二进制链接等构建期失败——**无原始日志，无法区分**。

### 2.2 Frontend job（`Frontend checks`，job id `157496157084`）

来源：`https://github.com/SorenLorn/Lyrion/actions/runs/51013719754/job/157496157084`

| 步骤号 | Step 名称 | 结论 | 时间 (UTC) |
| ---: | --- | --- | --- |
| 1 | Set up job | success | 08:43:43 → 08:43:44 |
| 2 | Run actions/checkout@v4 | success | 08:43:44 → 08:43:49 |
| 3 | Run actions/setup-node@v4 | success | 08:43:49 → 08:44:00 |
| 4 | Install npm dependencies | success | 08:44:00 → 08:44:09 |
| 5 | TypeScript typecheck | success | 08:44:09 → 08:44:10 |
| 6 | Vitest | success | 08:44:10 → 08:44:12 |
| 7 | Vite build | success | 08:44:12 → 08:44:14 |
| 8 | Frontend license gate | success | 08:44:14 → 08:44:15 |
| 15–17 | Post steps / Complete job | success | 08:44:15 → 08:44:17 |

---

## 3. 失败测试完整名称与原始失败日志

### 3.1 获取结果：不可得（登录限制 + API 限流）

失败测试的完整名称、Rust 测试输出（`failures:` 段、panic 位置）**未能获取**。已尝试的途径与原始响应：

| 尝试 | 目标 | 结果 |
| --- | --- | --- |
| 匿名抓取 run/job 页面 | `github.com/SorenLorn/Lyrion/actions/runs/51013719754[/job/157496157382]` | 页面嵌入 `Sign in to view logs` 链接；无日志正文 |
| 认证页未登录 | `gh auth status` | `You are not logged into any GitHub hosts` |
| 步骤日志 AJAX 路径 | `.../job/157496157382/logs/6`、`/logs?step=7`、`/commit/<sha>/checks/157496157382/logs/7` | `404 Not Found`（9 字节 `Not Found`） |
| REST API run/job/logs | `api.github.com/repos/SorenLorn/Lyrion/actions/runs/51013719754`、`/actions/jobs/157496157382/logs` | `403`，`{"message":"API rate limit exceeded for ..."}`（代理出口 IP 多次变化仍被限流） |

**因此本报告无法提供 CI 侧的“失败测试完整名称”和“原始失败日志”。** 以下 3.2 是 CI 页面唯一可得的错误信息；3.3 是本机对照运行的原始输出（明确不是 CI 日志，不得当作 CI 结果引用）。

### 3.2 CI 页面可见的唯一错误信息

```text
Rust checks (Windows)
Process completed with exit code 1.
```

### 3.3 本地对照运行的原始失败输出（非 CI）

**(a) 本地 `cargo test --workspace` 失败于 `lyrion-audio`（P1-07 实施阶段，1 次；随后重跑通过）**

命令：`cargo test --workspace`（在工作区含 P1-07 未提交改动时执行）

```text
Running unittests src\lib.rs (target\debug\deps\lyrion_audio-cd9ed4814888919a.exe)
test engine::tests::stream_error_with_failed_recovery_enters_error_without_retry_loop ... ok
test engine::tests::command_ack_timeout_returns_audio_internal ... FAILED
test result: FAILED. 75 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.04s
error: test failed, to rerun pass `-p lyrion-audio --lib`
TEST_WORKSPACE_EXIT=101
```

- 单独重跑 `cargo test -p lyrion-audio --lib command_ack_timeout_returns_audio_internal -- --nocapture` → `1 passed; 0 failed`（5.02 s）。
- 随后整条 `cargo test --workspace` 重跑 → exit 0（全部 76 + 其余通过）。
- 说明：本次失败输出经过过滤（保留 `test result`/`FAILED` 行），panic 断言明细未保存；失败发生在 `lyrion-audio` 测试运行期。

**(b) 本次调查本地连续 5 次 `cargo test --workspace`，第 3 次失败于 `lyrion`（`service.rs:2165`）**

命令：`cd G:\Github-Warehouse\Lyrion; for i in 1..5 { cargo test --workspace *> $env:TEMP\ci_local_runs\ws_run_$i.log }`

| 本地次 | exit | 失败用例 |
| ---: | ---: | --- |
| 1 | 0 | 无（`lyrion` 48/48、`lyrion-audio` 76/76 等全部通过） |
| 2 | 0 | 无 |
| **3** | **101** | **`player::service::tests::shutdown_does_not_hang_when_command_channel_is_full`** |
| 4 | 0 | 无 |
| 5 | 0 | 无 |

第 3 次原始失败段（`%TEMP%\ci_local_runs\ws_run_3.log`）：

```text
---- player::service::tests::shutdown_does_not_hang_when_command_channel_is_full stdout ----

thread 'player::service::tests::shutdown_does_not_hang_when_command_channel_is_full' (33896) panicked at src-tauri\src\player\service.rs:2165:9:
full channel must report an error
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

failures:
    player::service::tests::shutdown_does_not_hang_when_command_channel_is_full

test result: FAILED. 47 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.59s
```

对应断言（`src-tauri/src/player/service.rs:2163-2167`）：

```rust
let started = Instant::now();
let busy = handle.get_queue();
assert!(busy.is_err(), "full channel must report an error");
```

即：测试向已满的 `PlayerCommand` 通道调用 `handle.get_queue()`，期望 500 ms 内返回 `Err`，本次实际返回了 `Ok`。同一测试在其余 4 次全量运行及此前多次 `cargo test -p lyrion` 中均通过。**失败的具体竞争机制尚未定位**（本次只读调查未修改测试去进一步插桩）。

---

## 4. 失败原因分析

### 4.1 已确认事实

1. Run `51013719754` 的失败步骤是 Rust job 的 `Cargo test`（`cargo test --workspace`），退出码 1；其后 5 步被跳过。
2. Rustfmt、Clippy（`--workspace --all-targets -D warnings`）在本次 run 中通过；Frontend job 全部通过。
3. 同一 `Cargo test` 步骤在 Run 13/14/15 也失败，其中 Run 14（`fd1bb57`）和 Run 15（`2aef221`）是**只改 docs 的单文件提交**；Run 16（`531cd95`）通过。
4. 本地含 P1-07 改动的工作区多次执行 `cargo test --workspace`，观察到两个不同的既有测试间歇性失败：
   - `lyrion-audio::engine::tests::command_ack_timeout_returns_audio_internal`（1 次失败、单独重跑与后续全量重跑通过）；
   - `lyrion::player::service::tests::shutdown_does_not_hang_when_command_channel_is_full`（5 次中 1 次失败，断言 `service.rs:2165`）。
5. 这两个测试都在本轮 P1-07 改动之前就存在（git HEAD 已包含），且不经过 P1-07 修改的 `emit_command_error` 失败上报路径；`command_ack_timeout...` 位于未改动的 `crates/lyrion-audio`。

### 4.2 合理推断（明确标注为推断，非定论）

- **推断 1：Run 17 的 `Cargo test` 失败大概率是测试运行期的时序/环境类间歇失败，而非 P1-3 文档提交引入的问题。**
  依据：Run 14/15 为纯文档提交同样在 `Cargo test` 失败；Run 16 通过；本地同一条命令可间歇复现两类时序敏感测试失败；Clippy 已通过所有目标的编译检查。
- **推断 2：可能的候选失败用例（仅为候选，未经 CI 日志证实）**：
  - `crates/lyrion-audio/src/engine_tests.rs` 中依赖墙钟等待的用例，如 `command_ack_timeout_returns_audio_internal`（断言 5 s ack 超时耗时落在 `4_800..6_000 ms`，`engine_tests.rs:1905-1952`）、`load_play_pause_resume_volume_mute_stop_lifecycle`（历史报告自述在并行全量测试下偶发失败，`engine_tests.rs:414`，使用 `wait_until(3000, …)`）；
  - `src-tauri/src/player/service.rs` 中 `shutdown_does_not_hang_when_command_channel_is_full`（本地已复现失败，`service.rs:2135-2185`）。
- **推断 3：本次 P1-1/P1-2 新增的 28 个测试不像是失败原因。**
  依据：`cargo test -p lyrion --lib` 在本地多次运行均为 `48 passed; 0 failed`（含 P1-1 13 个、P1-2 15 个与 P1-07 新增 1 个）；`cargo test --workspace` 的 5 次本地运行中 `lyrion` 仅在上述既有 `shutdown_does_not_hang...` 用例失败 1 次，P1-1/P1-2 测试 0 失败；但这些均是本地证据，不能替代 CI 日志。

### 4.3 仍不能确认的内容

- Run 17 的具体失败用例名、panic/断言信息、耗时（无法访问需登录的日志）。
- 失败是测试断言、测试超时、进程 panic、链接/构建失败还是 runner 资源问题（无日志无法归类）。
- 本地 `shutdown_does_not_hang_when_command_channel_is_full` 为何在通道已满且 loop 阻塞于 `PlayGate` 时 `handle.get_queue()` 仍返回 `Ok`（需专门的最小复现/插桩，本轮不修改代码）。

---

## 5. 本地与 CI 的差异对照

### 5.1 当前工作区

| 项 | 实测值 |
| --- | --- |
| 分支 / HEAD | `main` / `20deeb53e7a1a42ec4985600eeafb991f066c66a`（与 `origin/main` 一致） |
| 工作区未提交改动 | `M src-tauri/src/player/service.rs`（P1-07：`emit_command_error` +11/-1 与新测试 +100，`+112 / -1`） |
| 未跟踪文件 | `docs/M2C3_FINAL_AUDIT_REPORT.md`（上一轮审计报告）、`docs/M2C3_CI_FAILURE_INVESTIGATION.md`（本报告） |
| 与 Run 17 所测代码的差异 | Run 17 测的是 HEAD `20deeb5`，**不含** P1-07 未提交改动；本地测试工作区包含 P1-07 改动。P1-07 改动只影响命令失败时的 `player:error` 上报分支，不涉及 `lyrion-audio` 或关闭/通道代码。 |

### 5.2 命令与结果对照

| 项目 | GitHub Actions Run 17（HEAD `20deeb5`） | 本机（当前工作区，含 P1-07 + 新测试） |
| --- | --- | --- |
| 操作系统/runner | `windows-latest`（GitHub 托管） | Windows 11 专业版本机（Ryzen 5 4600H，6 核 12 线程；见 `docs/p13_validation/raw/environment.txt`） |
| Rust | 1.94.0（CI 步骤显式安装） | rustc 1.94.0 / cargo 1.94.0（x86_64-pc-windows-msvc） |
| 全量测试命令 | `cargo test --workspace` | `cargo test --workspace`（相同命令） |
| 测试结果 | **FAIL**（具体用例未知） | 5 次中 4 次 exit 0、1 次 exit 101（`shutdown_does_not_hang_when_command_channel_is_full`）；P1-07 验证阶段另 3 次中 2 次通过、1 次 `command_ack_timeout_returns_audio_internal` 失败 |
| `cargo test -p lyrion` | CI 不单独运行 | 工作区多次运行均通过（`lyrion_lib` 48/48、`scan_to_db` 2/2） |
| 前端 | `typecheck` / `vitest` / `build` / license 全成功 | 本次调查未运行前端命令（只读调查范围） |

**差异要点**：CI 为干净 runner、冷缓存、并发度受 runner CPU 数限制，且可能受托管机共享资源抖动影响；本地有缓存、CPU 更多。两处均执行同一条 `cargo test --workspace`。**本地通过不等于 GitHub Actions 通过**；本次本地也并非全通过，恰好复现了间歇性失败。

---

## 6. 门禁完整性

### 6.1 Run `51013719754`（HEAD `20deeb5`）各门禁实际状态

| 门禁 | CI 状态（Run 17） | 证据来源 |
| --- | --- | --- |
| cargo fmt（`cargo fmt --all -- --check`） | **PASS** | Rust job step 5 `Rustfmt` = success（08:50:16→08:50:18Z） |
| cargo clippy（`cargo clippy --workspace --all-targets -- -D warnings`） | **PASS** | Rust job step 6 `Clippy` = success（08:50:18→08:52:09Z） |
| cargo test --workspace | **FAIL** | Rust job step 7 `Cargo test` = failure（08:52:09→08:55:02Z）；注解 `Process completed with exit code 1.`；失败用例名未知（日志需登录） |
| cargo check --workspace | **SKIPPED** | Rust job step 8 = skipped |
| Rust license gate（`node scripts/check-rust-licenses.mjs`） | **SKIPPED** | Rust job step 9 = skipped |
| cargo deny（licenses） | **SKIPPED** | Rust job step 10 = skipped |
| cargo deny（bans） | **SKIPPED** | Rust job step 11 = skipped |
| cargo audit | **SKIPPED** | Rust job step 12 = skipped |
| Frontend typecheck（`npm run typecheck`） | **PASS** | Frontend job step 5 `TypeScript typecheck` = success |
| Frontend tests（`npm run test` / Vitest） | **PASS** | Frontend job step 6 `Vitest` = success |
| Frontend build（`npm run build`） | **PASS** | Frontend job step 7 `Vite build` = success |
| Frontend license gate（`npm run license:check`） | **PASS** | Frontend job step 8 = success |

> 结论：Run 17 有 1 个 FAIL（`Cargo test`）+ 5 个因失败被 **SKIPPED** 的 Rust 门禁；前端 4 项全部 PASS。HEAD 上的 `cargo check`、许可证、`cargo deny`、`cargo audit` 从未在该 run 实际执行。

### 6.2 本地当前工作区（补充对照，非 CI）

| 门禁 | 本地状态 | 证据来源 |
| --- | --- | --- |
| cargo fmt --all -- --check | PASS | P1-07 实施阶段最终记录（exit 0） |
| cargo clippy --workspace --all-targets -- -D warnings | PASS | P1-07 实施阶段最终记录（exit 0，无警告） |
| cargo test --workspace | **间歇 FAIL**（5 次中 1 次 `shutdown_does_not_hang...`；P1-07 阶段 3 次中 1 次 `command_ack_timeout...`） | 本报告 §3.3 / §5.2 |
| cargo check --workspace | PASS | P1-07 实施阶段最终记录（exit 0） |
| cargo-deny / cargo-audit | **NOT RUN**（本机未执行） | — |
| Frontend typecheck / tests / build | **NOT RUN**（本次只读调查未执行；CI Run 17 中均 PASS） | CI step 状态（§2.2） |

---

## 7. 是否属于代码缺陷

1. **产品/业务代码缺陷：现有证据无法认定。**
   - 触发失败的 Run 17 所测提交 `20deeb5` 本身不含生产代码改动（P1-3 仅新增验证设施/文档/原始数据）；同步骤失败的 Run 14/15 更是纯 docs 提交。
   - Clippy 对所有目标（含测试）通过，未见编译/类型/静态检查错误。
   - 本地对照没有发现 P1-1/P1-2 新增测试失败，也没有发现 Run 17 引入的任何业务行为异常。
2. **测试可靠性缺陷：是（已本地实证，但与 Run 17 的因果关系未直接证实）。**
   - `shutdown_does_not_hang_when_command_channel_is_full` 1/5 本地失败（`service.rs:2165` 断言 `handle.get_queue()` 应返回 Err，实际返回 Ok）；
   - `command_ack_timeout_returns_audio_internal` 1/3 本地工作区运行失败（断言 5 s 超时耗时在 4.8–6.0 s 区间，依赖墙钟与并行负载）；
   - 历史报告已登记的 `load_play_pause_resume_volume_mute_stop_lifecycle` 也是墙钟等待型用例。
   - 这些属于**测试代码/测试环境时序不稳定**，不是运行时产品功能缺陷，但会导致 CI 随机失败并阻断门禁。
3. **保留意见**：在取得 Run 17 的 `Cargo test` 原始日志前，不能排除任何具体测试（包括新测试或环境初始化）失败；本报告不预设失败一定是代码缺陷，也不预设一定是 CI 环境问题。

---

## 8. 最小修复建议

> 本轮只读调查，未实施以下任何修改。

1. **先取得真实日志（唯一能闭环的第一步）**：由仓库所有者登录 GitHub → Run `51013719754` → `Rust checks (Windows)` → 展开 step 7 `Cargo test` 或下载原始日志，记录失败用例完整名称、panic/断言文本、耗时。若日志已过期，可授权后在同一 SHA 上重跑该失败 job 并观察是否复现/换用例（重跑仅用于诊断，不替代修复）。
2. **按日志结果分类处理**：
   - 若失败用例是 `command_ack_timeout_returns_audio_internal`（或同类墙钟超时断言）：改为确定性同步——例如通过可注入的 `EngineOptions`/测试用短 ack 超时或可控时钟/条件变量来推进，断言相对注入的超时值，而不是依赖 5 s 真实墙钟落在 `4.8–6.0 s`；**不得通过放宽上限或忽略测试来“修复”**。
   - 若是 `shutdown_does_not_hang_when_command_channel_is_full`：先用单独循环复现并查明 `handle.get_queue()` 在通道已满时为何返回 `Ok`（是否为 `PlayGate`/通道填充与 loop 消费的竞争或测试假设问题），再把“通道已满”的建立做成确定性同步；**不得用 sleep 或加大超时掩盖**。
   - 若是 `load_play_pause_resume_volume_mute_stop_lifecycle`：按历史报告（P2/P3-4）把 `wait_until(3000, …)` 改为确定性事件等待或串行化，同样不得放宽阈值。
   - 若日志显示的是真实的产品代码失败（非上述时序用例）：按真实失败原因单独开修复任务，不在本 CI 调查中猜测。
3. **CI 配置层面的最小稳健化（仅在前述根因确认后考虑）**：不要通过 `--test-threads=1` 或重跑容忍不稳定；应修复用例本身的时序依赖。若确需临时定位，可在诊断分支显式打开 `RUST_BACKTRACE=1` 与 `--nocapture` 收集失败证据。
4. **修复验证**：在修复提交上运行本地 `cargo test --workspace` 多次（含并行默认）确认稳定后，推送并在 GitHub Actions 上跑完整 CI，确认 12 个 Rust 门禁步骤与 Frontend 全部 PASS（无 skipped）。

---

## 9. 是否需要重新运行完整 CI

**需要。** 理由：

1. Run `51013719754` 当前为 FAILURE：`Cargo test` 失败且 `Cargo check`、`Rust license gate`、`cargo deny (licenses)`、`cargo deny (bans)`、`cargo audit` 5 道门禁被跳过，HEAD 上这些门禁**从未**在 GitHub Actions 实际验证过；
2. 本地部分通过（且本机也观察到间歇失败）不能替代 GitHub Actions 结果；
3. 需要先在取得日志并处理失败根因（时序不稳定测试等）之后，在新的提交上重新触发完整的 `CI` workflow（Rust + Frontend 全部门禁），并以该次运行全绿作为验收证据；若仅重跑 Run 17 碰巧通过而没有处理根因，不满足设计 §10.2-F 的“CI 全绿”稳定性要求。

---

## 附录：调查过程与证据位置

- 只读抓取的 GitHub 页面（保存在 `%TEMP%`，不在仓库内）：`ci_run17.html`（Run 17）、`ci_job_backend.html`（job 157496157382）、`ci_job_frontend.html`（job 157496157084）、`ci_wf_runs.html`（workflow runs 列表）、`ci_job_<run>.html` / `ci_run_<run>.html`（Run 13/14/15/16）。
- GitHub Actions 工作流定义：`.github/workflows/ci.yml`（Rust 11 步 + Frontend 8 步）。
- 本地对照命令与输出：
  - `cargo test --workspace` 连续 5 次：`%TEMP%\ci_local_runs\ws_run_1.log` … `ws_run_5.log`（第 3 次失败）；
  - P1-07 验证阶段 `cargo test --workspace` 曾 1 次失败于 `command_ack_timeout_returns_audio_internal`，单独重跑通过、随后全量重跑通过；
  - `cargo test -p lyrion --lib player::service::tests` → `40 passed; 0 failed`。
- 涉及测试源码位置：
  - `crates/lyrion-audio/src/engine_tests.rs:1905-1952`（`command_ack_timeout_returns_audio_internal`，墙钟断言 `4_800..6_000 ms`）；
  - `crates/lyrion-audio/src/engine_tests.rs:414`（`load_play_pause_resume_volume_mute_stop_lifecycle`，`wait_until(3000, …)`）；
  - `src-tauri/src/player/service.rs:2135-2185`（`shutdown_does_not_hang_when_command_channel_is_full`，本次本地失败于 2165 行）。

*本报告仅为只读 CI 调查产物；未修改任何生产代码、测试代码或历史报告，未 commit / push，未进入 M2-D。*
