# Lyrion M2-C.3 — CI 时序测试失败根因定位与最小修复报告

> 日期：2026-12-22（Asia/Shanghai）
> 项目：`G:\Github-Warehouse\Lyrion`
> 工作区保护：保留上一轮 P1-07 未提交改动（`M src-tauri/src/player/service.rs`：`emit_command_error` + 新测试）、`?? docs/M2C3_FINAL_AUDIT_REPORT.md`、`?? docs/M2C3_CI_FAILURE_INVESTIGATION.md`；未修改 P1-07 的生产代码或测试。未 commit、未 push、未 reset/checkout/stash/clean。
> 本阶段只处理 CI 测试失败，不处理其他 M2-C.3 遗留门禁。

---

## 1. CI 原始失败证据

### 1.1 Run 与提交

| 项 | 值 |
| --- | --- |
| Run ID | `51013719754`（workflow `CI`，Run #17） |
| URL | `https://github.com/SorenLorn/Lyrion/actions/runs/51013719754` |
| Commit SHA | `20deeb53e7a1a42ec4985600eeafb991f066c66a`（`main`，创建时即 `origin/main`） |
| 标题 | `docs(p13): add real Tauri desktop validation report and facilities` |
| 创建时间 (UTC) | `2026-12-22T08:43:40Z` |
| 状态 | COMPLETED / **FAILURE**（总耗时 11m27s） |
| 失败 Job | `Rust checks (Windows)`，job id `157496157382` |
| 失败 Step | 第 7 步 `Cargo test`（`cargo test --workspace`，08:52:09→08:55:02Z），注解 `Process completed with exit code 1.` |
| 后续被跳过 | 第 8–12 步：`Cargo check`、`Rust license gate`、`Cargo deny (licenses)`、`Cargo deny (bans)`、`Cargo audit` |
| 通过步骤 | 1–6：Set up、checkout、Install Rust 1.94.0、Install cargo-deny/cargo-audit、`Rustfmt`、`Clippy`；Frontend job 全部 8 步成功 |

### 1.2 CI 失败测试完整名称与日志：**BLOCKED（无法获取）**

2026-12-22 再次尝试获取 Rust job 完整日志，结果：

- 匿名 job 页面（`.../job/157496157382`）只有 `Sign in to view logs`；
- `.../job/157496157382/logs`、`/logs/7`、`/commit/<sha>/checks/157496157382/logs/7` 等路径均返回 `404 Not Found`（9 字节）；
- `gh auth status` → `You are not logged into any GitHub hosts`；
- `api.github.com/repos/SorenLorn/Lyrion/actions/jobs/157496157382/logs` 等 REST 请求 3 次重试均返回 `403 API rate limit exceeded`。

**结论：Run `51013719754` 的 CI 原始失败测试名、panic / 断言 / 超时文本在本次调查中不可得，标记为 BLOCKED，不凭历史报告猜测其失败用例。**

CI 页面唯一可得错误文本：`Process completed with exit code 1.`

---

## 2. 失败用例与根因

### 2.1 CI 侧

- 根因 **BLOCKED**：缺原始日志，无法确认 Run 17 的 `Cargo test` 具体失败用例。
- 已有上下文证据（来自上一份调查报告，未变）：
  - Run 13（`2f639cb`）、Run 14（`fd1bb57`，仅 docs）、Run 15（`2aef221`，仅 docs）同样在 `Cargo test` 步骤失败；Run 16（`531cd95`）通过；
  - 因此不预设是某一笔代码改动引入，也不预设一定是 CI 环境问题；需 CI 日志才能定论。
  - 本地多次执行 `cargo test --workspace` 观察到同类步骤的间歇失败，并已在本轮定位到具体测试设计缺陷（见 2.2）。

### 2.2 本地可复现的三个可疑测试根因

| 测试 | 本地复现证据 | 根因（已从源码与失败输出确认） | 性质 |
| --- | --- | --- | --- |
| `command_ack_timeout_returns_audio_internal` | 上一阶段工作区 `cargo test --workspace` 失败 1 次：`test ... command_ack_timeout_returns_audio_internal ... FAILED`，`75 passed; 1 failed`，耗时 5.04s；单独重跑通过（5.02s） | 测试设施 `OpenGate::wait`（`engine_tests.rs:280`）有两个缺陷：① 安全超时 5s 与 `COMMAND_ACK_TIMEOUT=5s` 相同，且 gate 计时在被测 ack 计时**之前**开始（`gate.entered` 在 gate 内设置，测试线程观察到后才启动 ack 线程），所以 gate 会早于 ack 期限自动打开；被阻塞的 Load 得以推进，随后 Pause 可能在 ack 超时前得到应答，`send_command` 返回 `Ok(())`，`unwrap_err()` 失败（耗时与 5.04s 吻合）；② `wait_timeout` 的 `WaitTimeoutResult` 被丢弃，任何 `!*guard` 的唤醒（含非超时唤醒）都会 `break`，使 gate 提前放行 | **测试设计缺陷**，非生产代码缺陷 |
| `shutdown_does_not_hang_when_command_channel_is_full` | 上一阶段 5 次 `cargo test --workspace` 第 3 次失败：`panicked at src-tauri\src\player\service.rs:2165:9: full channel must report an error`，`47 passed; 1 failed; finished in 0.59s` | 测试设施 `PlayGate::wait`（`service.rs:1375`）同样丢弃 `WaitTimeoutResult`，只要 `wait_timeout` 返回且 `*guard == false` 就 `break`。失败发生在 0.59s，远小于 5s 安全超时、也早于测试的 `gate.release()`（约 2.1s），证明 gate 被提前放行：player loop 继续消费已排队的 64 条 `GetQueue`，释放通道槽位，于是 `handle.get_queue()` 返回 `Ok`，第 2165 行断言失败。500ms dispatch 超时与 2s shutdown 等待断言本身从未到达 | **测试设计缺陷**，非生产代码缺陷 |
| `load_play_pause_resume_volume_mute_stop_lifecycle` | **本轮直接复现**（在一次 `cargo test -p lyrion-audio` 中）：`panicked at crates\lyrion-audio\src\engine_tests.rs:508:5: unmuted tail peak 0 diag=AudioDiagnostics { underrun_frames: 928, submitted_frames: 20916, frames_rendered: 13892, ... } snap=PlaybackStateSnapshot { status: Playing, track_id: Some("track-1"), position_ms: 271, duration_ms: Some(1000), epoch: 2, volume: 1.0, muted: false, error: None }`，`75 passed; 1 failed; finished in 5.04s` | 测试使用 `FakeFactory::pump_latest` 以快于实时的突发块（2000/4410 帧）驱动假回调，而 decoder 线程异步填充 ring。`wait_pumping(!buffering)` 之后 ring 仅有约 prebuffer 充盈度（≥8820 帧），随后 4410+2000+2000+2000=10410 帧的连续瞬时消费依赖 decoder 及时补充；并行负载下 decoder 线程得不到调度，ring 在最后一次 pump 期间干涸（`underrun_frames: 928`），回调输出零填充，尾部 500 帧 peak=0 → 断言失败。引擎状态为 Playing/volume=1.0/muted=false，行为符合设计（欠载填零） | **测试设计缺陷**，非生产代码缺陷 |

---

## 3. 三个可疑测试逐项分析

### 3.1 `command_ack_timeout_returns_audio_internal`（`crates/lyrion-audio/src/engine_tests.rs:1916`）

- **要保证的业务不变量**：
  1. 控制线程在 `ensure_backend` 中被阻塞超过 `COMMAND_ACK_TIMEOUT`（5s）时，`send_command` 有界返回 `AudioError`（`ApiErrorCode::AudioInternal`，"acknowledgement timed out"），不能无限阻塞调用方；
  2. ack 超时不会取消命令：gate 释放后，被阻塞的 Load 仍会执行，`track_id` 最终出现在快照中；阻塞 Load 的返回可为 Ok 或 AudioInternal（文档明确不取消）。
- **当前测试的时序依赖**：
  - `AudioEngineHandle::send_command`（`engine.rs:260`）使用真实墙钟 `reply_rx.recv_timeout(COMMAND_ACK_TIMEOUT)`（5s）；
  - 测试断言 `elapsed >= 4_800ms && elapsed < 6_000ms`；
  - 测试设施 `OpenGate` 的 5s 安全超时与 ack 超时相同且先启动（时序竞争，见 §2.2）；`wait_timeout` 返回值被丢弃。
- **超时来源**：`COMMAND_ACK_TIMEOUT` 是被测生产逻辑的有界超时；失败来自测试设施的 5s 安全超时提前放行 gate，而非业务超时失效。
- **是否存在生产代码真实竞态/死锁**：源码核查未发现。`send_command` 的入队（`COMMAND_SEND_TIMEOUT=500ms`）与等待应答（5s）都有界；超时后返回 `AudioInternal`，命令留在队列中不被取消（与文档一致）。
- **确定性修复可行性**：修复测试设施——把 `OpenGate` 安全超时提高到远大于 `COMMAND_ACK_TIMEOUT`（15s），并且只在 `timeout.timed_out()` 或显式 release 时退出等待。这样 gate 不会再先于 ack 超时自行打开，被测的 5s 超时与错误码路径确定发生。
- **修复后安全性质**：仍使用真实 5s 超时路径；仍断言返回错误码为 `AudioInternal`、耗时下界、以及释放后 Load 确实执行。未放宽任何断言。
- **剩余风险**：`elapsed < 6_000ms` 上界在极端调度延迟（唤醒后线程被延迟 >1s）下仍可能失败；本轮**未**改动它（改动等于放宽阈值或需要给生产 `AudioEngineHandle` 注入测试用短超时，后者属于生产代码 API 变更，未获批准）。

### 3.2 `load_play_pause_resume_volume_mute_stop_lifecycle`（`engine_tests.rs:420`）

- **要保证的业务不变量**（本测试对应用户可观察的核心生命周期）：
  Load → 等待 Prepared(Playing/时长) → 输出真实 PCM（peak>0.2、位置前进 20–120ms）→ Pause 静音/冻结位置与渲染计数 → Resume 后恢复 PCM 与位置 → `set_volume(0.25)` 增益渐变且峰值缩放正确（0.08–0.18）→ `set_muted(true)` 静音且保留用户 volume 0.25 → `set_muted(false)` + `set_volume(1.0)` 恢复可听 PCM（tail peak > 0.3）→ Stop 保留曲目、位置归零、释放设备 → 再次 Load(Ready)/Play 正常 → 事件含 DeviceChanged 与 Paused。
- **当前测试的时序依赖**：
  - 假输出回调由测试线程用 `factory.pump_latest(N)` 瞬间吞吐大量帧（4410/2000 帧），不按实时节奏等待 decoder；
  - `wait_pumping(&factory, 5000, 512, …)` 与 `wait_until(3000/1000, …)` 是条件轮询，本身正确；
  - 但最终 `set_muted(false) + set_volume(1.0)` 之后直接盲 pump `2_000` 帧并断言尾部 500 帧 `peak > 0.3`，该消费量（累计 10410 帧）超过 `!buffering` 时的 prebuffer 水位（≥8820 帧），依赖 decoder 线程在两次 pump 之间抢到 CPU 补足数据。
- **超时来源**：不是被测逻辑超时；是 decoder 异步生产与测试同步突发消费之间的速度差，在并行测试负载下暴露。
- **是否存在生产代码真实竞态/死锁**：未发现。失败诊断显示 `status=Playing, volume=1.0, muted=false, error=None`，`underrun_frames: 928` 与“ring 暂时为空时回调填零并计欠载”的设计一致（`stream.rs:452-460`）。
- **确定性修复可行性**：把“瞬时盲 pump 一次”改成“有界地等待该可观察条件”——在 `wait_until(5000, …)` 中循环 `pump_latest(2_000)` 并计算尾部 500 帧 `peak`，一旦 `peak > 0.3` 即通过；5s 仅作挂起保护（与同测试既有 `wait_pumping(..., 5000, ...)` 一致），阈值 0.3 与尾部窗口不变。
- **修复后安全性质**：仍要求解除静音/恢复音量后真实输出 PCM 的尾部 500 帧 `peak > 0.3`；若静音未解除或音量未恢复，输出持续为 0，5s 后仍会失败，不会误放行。其它音量渐变、静音、暂停、停止、事件断言均未改动。

### 3.3 `shutdown_does_not_hang_when_command_channel_is_full`（`src-tauri/src/player/service.rs:2137`）

- **要保证的业务不变量**：
  1. 当命令通道（容量 64）已满且 player loop 正在执行引擎调用时，普通 `dispatch` 必须在 `COMMAND_SEND_TIMEOUT`(500ms) 内失败返回错误，不能永久阻塞调用方；
  2. 满通道下 `PlayerService::shutdown` 仍能在有界时间内返回（测试等待 2s），不会因为 `Shutdown` 的 `try_send` 失败而挂起；
  3. 正在执行中的引擎调用返回后 loop 能退出。
- **当前测试的时序依赖**：
  - 使用 `PlayGate` 把 loop 卡在 `FakeEngine::play` 中，用 `gate.entered` 观察进入；
  - 依赖 `PlayGate::wait` 在未 release 前一直阻塞；但该函数忽略 `WaitTimeoutResult`，任何 `wait_timeout` 返回且 `guard==false` 都会 `break`；
  - 失败时测试总耗时仅 0.59s（远小于 5s 安全超时、且早于 release），推得 gate 提前放行 → loop 消费队列 → slot 释放 → `get_queue()` 返回 Ok → 第 2165 行 `assert!(busy.is_err())` 失败。
- **超时来源**：非业务超时；测试夹具 gate 的提前唤醒/提前退出。
- **是否存在生产代码真实竞态/死锁**：`PlayerServiceHandle::dispatch`（`service.rs:215-227`）使用 `send_timeout(500ms)` 并在满时返回 `AudioInternal("player command channel is full")`；`PlayerService::shutdown` 先置共享 flag、`try_send(Shutdown)`、关闭 sink、等待 `loop_done` 最多 6s。这些路径未发现会永久阻塞或释放槽位的竞态。失败证据指向测试 gate。
- **确定性修复可行性**：`PlayGate::wait` 仅在 `*guard || timeout.timed_out()` 时退出，非超时唤醒继续等待；5s 安全超时语义保留。
- **修复后安全性质**：断言完全未改（通道满 `get_queue()` 必须 Err、dispatch 耗时有界、shutdown 2s 内完成、无 detach 挂起）；gate 不再提前放行。

---

## 4. 修复前复现情况

所有本地输出保存在 `%TEMP%\ci_fix_validation\`（非仓库）。

### 4.1 `load_play_pause_resume_volume_mute_stop_lifecycle`（本轮直接复现，修复前）

命令：`cargo test -p lyrion-audio`（在仅完成 OpenGate/PlayGate 修复、尚未修改 lifecycle 测试时）

```text
test engine::tests::load_play_pause_resume_volume_mute_stop_lifecycle ... FAILED
---- engine::tests::load_play_pause_resume_volume_mute_stop_lifecycle stdout ----
thread 'engine::tests::load_play_pause_resume_volume_mute_stop_lifecycle' (34488) panicked at crates\lyrion-audio\src\engine_tests.rs:508:5:
unmuted tail peak 0 diag=AudioDiagnostics { underrun_frames: 928, submitted_frames: 20916, frames_rendered: 13892, latency_us: 14630, callback_count: 14, max_callback_frames: 4410, stream_error_count: 0, internal_warning_count: 0, detached_decoders: 0, output_device_id: Some("fake:default"), output_device_name: Some("Fake Default Output"), output_sample_rate: Some(44100), output_channels: Some(2), output_sample_format: Some("f32"), critical_events_dropped: 0, lossy_events_dropped: 0 } snap=PlaybackStateSnapshot { status: Playing, buffering: false, track_id: Some("track-1"), position_ms: 271, at_unix_ms: 1797942860694, duration_ms: Some(1000), epoch: 2, request_id: None, revision: 9, error_revision: None, volume: 1.0, muted: false, output_device: Some(OutputDevice { id: Some("fake:default"), name: "Fake Default Output" }), error: None }
test result: FAILED. 75 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.04s
```

### 4.2 `shutdown_does_not_hang_when_command_channel_is_full`（上一阶段调查，修复前）

命令：`cargo test --workspace` 连续 5 次，第 3 次失败（`%TEMP%\ci_local_runs\ws_run_3.log`）

```text
thread 'player::service::tests::shutdown_does_not_hang_when_command_channel_is_full' (33896) panicked at src-tauri\src\player\service.rs:2165:9:
full channel must report an error
test result: FAILED. 47 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.59s
```

### 4.3 `command_ack_timeout_returns_audio_internal`（P1-07 阶段，修复前）

命令：`cargo test --workspace`

```text
test engine::tests::command_ack_timeout_returns_audio_internal ... FAILED
test result: FAILED. 75 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.04s
TEST_WORKSPACE_EXIT=101
```

随后单独重跑通过（5.02s），整条 workspace 重跑通过。

---

## 5. 最小修改内容及 diff

**本轮只修改测试设施/测试断言时序，未修改任何生产代码**：

1. `src-tauri/src/player/service.rs` 的 `mod tests` 内 `PlayGate::wait`（`service.rs:1374-1390`）：仅在实际超时或已 release 时退出等待，忽略非超时唤醒。
2. `crates/lyrion-audio/src/engine_tests.rs` 的 `OpenGate::wait`（`engine_tests.rs:280-297`）：同上，且安全超时从 5s 调整为 15s（必须大于 `COMMAND_ACK_TIMEOUT` 5s，避免 gate 先于被测超时自动打开）。
3. `crates/lyrion-audio/src/engine_tests.rs` 的 `load_play_pause_resume_volume_mute_stop_lifecycle`（`engine_tests.rs:503-520`）：解除静音/恢复音量后的可听性检查由“单次盲 pump”改为 `wait_until(5000, …)` 有界条件等待；尾部窗口（2000 帧 pump 的最后 500 帧）与阈值 `> 0.3` 不变。

> 说明：`src-tauri/src/player/service.rs` 的 `git diff` 还包含上一轮已存在的 P1-07 改动（`emit_command_error` 判定 + 新测试，未改动）；本报告 §5 的 diff 仅列本轮新增的测试设施改动。`crates/lyrion-audio/src/engine_tests.rs` 为本轮新修改的文件。

```diff
--- a/src-tauri/src/player/service.rs
+++ b/src-tauri/src/player/service.rs
@@ -1376,10 +1376,12 @@ mod tests {
             self.entered.store(true, Ordering::Release);
             let mut guard = self.proceed.lock().unwrap();
             while !*guard {
-                let (next, _) = self.cv.wait_timeout(guard, Duration::from_secs(5)).unwrap();
+                let (next, timeout) = self.cv.wait_timeout(guard, Duration::from_secs(5)).unwrap();
                 guard = next;
-                if !*guard {
+                // Only an actual timeout may break the wait; a non-timeout
+                // wakeup (e.g. a spurious condvar wakeup) keeps waiting.
+                if *guard || timeout.timed_out() {
                     // Safety timeout so a failed test cannot hang the suite.
                     break;
                 }
```

```diff
--- a/crates/lyrion-audio/src/engine_tests.rs
+++ b/crates/lyrion-audio/src/engine_tests.rs
@@ -280,10 +280,16 @@ impl OpenGate {
     fn wait(&self) {
         self.entered.store(true, Ordering::Release);
         let mut guard = self.proceed.lock().unwrap();
+        // Safety timeout only: it must stay well above COMMAND_ACK_TIMEOUT (5 s)
+        // so the gate never opens by itself while a test is deliberately
+        // waiting for the command ack timeout to elapse.
+        let safety_timeout = Duration::from_secs(15);
         while !*guard {
-            let (next, _) = self.cv.wait_timeout(guard, Duration::from_secs(5)).unwrap();
+            let (next, timeout) = self.cv.wait_timeout(guard, safety_timeout).unwrap();
             guard = next;
-            if !*guard {
+            // Only an actual timeout may break the wait; a non-timeout
+            // wakeup (e.g. a spurious condvar wakeup) keeps waiting.
+            if *guard || timeout.timed_out() {
                 break;
             }
         }
@@ -497,12 +503,17 @@ fn load_play_pause_resume_volume_mute_stop_lifecycle() {
     assert!(handle.snapshot().muted);
     handle.set_muted(false).unwrap();
     handle.set_volume(1.0).unwrap();
-    let out = factory.pump_latest(2_000);
-    let tail = &out[(2_000 - 500) * 2..];
+    // The fake callback is pumped faster than real time, so wait (bounded) for
+    // the decoder to supply PCM instead of assuming it is already buffered.
+    let mut unmuted_tail_peak = 0.0f32;
+    let unmuted_audible = wait_until(5000, || {
+        let out = factory.pump_latest(2_000);
+        unmuted_tail_peak = peak(&out[(2_000 - 500) * 2..]);
+        unmuted_tail_peak > 0.3
+    });
     assert!(
-        peak(tail) > 0.3,
-        "unmuted tail peak {} diag={:?} snap={:?}",
-        peak(tail),
+        unmuted_audible,
+        "unmuted tail peak {unmuted_tail_peak} diag={:?} snap={:?}",
         handle.diagnostics(),
         handle.snapshot()
     );
```

---

## 6. 修复后的重复测试结果

全部命令均在 `G:\Github-Warehouse\Lyrion` 下执行；日志保存在 `%TEMP%\ci_fix_validation\`。

### 6.1 针对三个可疑测试的重复验证

| 轮次 | 命令 | 结果 |
| --- | --- | --- |
| Stage A：仅修复 `PlayGate` 后 | 循环 30 次 `cargo test -p lyrion --lib player::service::tests::shutdown_does_not_hang_when_command_channel_is_full` | **30/30 通过**（exit 0，无失败；单次测试 0.6s） |
| Stage B：修复 `OpenGate`（15s + timed_out）后 | 循环 5 次 `cargo test -p lyrion-audio --lib command_ack_timeout_returns_audio_internal` | **5/5 通过**（exit 0） |
| Stage B | 循环 5 次 `cargo test -p lyrion-audio --lib full_command_channel_send_timeout_and_shutdown_detach` | **5/5 通过**（exit 0） |
| Stage B | 循环 5 次 `cargo test -p lyrion-audio --lib load_play_pause_resume_volume_mute_stop_lifecycle` | 5/5 通过；但随后一次完整 `cargo test -p lyrion-audio` 中该用例失败（§4.1），促成第三处修复 |
| Stage C：修复 lifecycle 条件等待后 | 循环 10 次 `cargo test -p lyrion-audio --lib load_play_pause_resume_volume_mute_stop_lifecycle` | **10/10 通过**（exit 0） |
| Stage B（仅三项门禁修复后） | `cargo test --workspace` 连续 5 次 | **5/5 通过**（exit 0） |
| Stage C（全部修复后，最终状态） | `cargo test --workspace` 连续 5 次 | **5/5 通过**（exit 0，全部 crate `0 failed; 0 ignored`） |

### 6.2 最终状态（全部修复完成后）

| 命令 | 退出码 | 结果 |
| --- | ---: | --- |
| `cargo test -p lyrion` | 0 | `lyrion_lib` 48 passed；`scan_to_db` 2 passed；0 failed、0 ignored |
| `cargo test -p lyrion-audio` ×3 次（连续） | 0 / 0 / 0 | 每次 `lyrion_audio` lib 76 passed、`callback_realtime` 1、`engine_callback_alloc` 4、`engine_callback_stress` 3，全部 0 failed、0 ignored（分别耗时 5.02s / 5.02s / 5.03s） |
| `cargo test --workspace` ×5 次（连续） | 0 ×5 | 每次：lyrion 48 + scan_to_db 2、lyrion-audio 76、callback_realtime 1、engine_callback_alloc 4、engine_callback_stress 3、lyrion-core 12、lyrion-db 17、lyrion-lyrics 0、lyrion-providers 13，全部 0 failed、0 ignored |
| `cargo fmt --all -- --check` | 0 | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 通过（`Finished dev profile ... in 2.44s`，无警告） |
| `cargo check --workspace` | 0 | 通过 |

**如实记录的失败**：在 Stage B 结束后的 `cargo test -p lyrion-audio` 中，`load_play_pause_resume_volume_mute_stop_lifecycle` 仍失败一次（§4.1，`unmuted tail peak 0`，`underrun_frames: 928`）；该失败直接促成 §5 第三处测试修复。修复后 10/10 及全部最终门禁通过。

---

## 7. 是否影响生产代码

- **否。** 本轮三处修改全部在测试代码/测试设施内：
  - `src-tauri/src/player/service.rs` 的 `mod tests`（`PlayGate` 是 `#[cfg(test)]` 内的辅助类型）；
  - `crates/lyrion-audio/src/engine_tests.rs`（测试文件，由 `#[cfg(test)] mod engine_tests` 引入）。
- 未修改 `crates/lyrion-audio/src/engine.rs`、`src-tauri/src/lib.rs`、`stream.rs`/`output.rs`、前端、IPC 契约或任何运行时行为；生产代码零改动（`git diff --stat` 中 `service.rs` 的 `emit_command_error` 改动为上一轮既有 P1-07，本轮未触碰）。
- P1-07 的生产代码与测试保持原样；`docs/M2C3_FINAL_AUDIT_REPORT.md`、`docs/M2C3_CI_FAILURE_INVESTIGATION.md` 未改动。

---

## 8. 未解决的问题

1. **CI Run `51013719754` 的真实失败用例仍未确认（BLOCKED）**：GitHub 日志需登录，REST API 403 限流，无本地凭据。无法证明本轮修复是否覆盖了 Run 17 的确切失败原因；只能在提交并触发新 CI 后验证。
2. **`command_ack_timeout_returns_audio_internal` 的墙钟上界 `elapsed < 6_000ms` 仍保留**：gate 不再抢先放行后，主因已消除；但在极端调度延迟（`recv_timeout` 返回后线程被挂起 >1s）下仍可能误报。未改动是为了不删除/放宽断言；若要彻底确定性化，需要给 `AudioEngineHandle::send_command` 注入测试用短超时（涉及生产代码 API，待批准）。
3. **`load_play_pause_resume_volume_mute_stop_lifecycle` 其余若干 pump 断言**（如 line ~443、~490）在 ring 已由 `wait_pumping(!buffering)` 保证 ≥ prebuffer 的前提下有足够余量，本轮与历史中均未失败；但若极端负载使 decoder 在初始 wait 前未预充，`wait_pumping` 本身已有 5s 条件等待保护。仍存在理论上的墙钟边界（`wait_until(3000/1000)` 等），未改动。
4. **`full_command_channel_send_timeout_and_shutdown_detach`** 与 ack 测试共享 `OpenGate`，本轮 5/5 通过；其耗时上下界（`450..1500ms`、`1800..3500ms`）同样依赖墙钟，属同类残余风险，未改。
5. **CI 其余门禁**：HEAD 上被跳过的 `Cargo check`、`Rust license gate`、`cargo deny`×2、`cargo audit` 仍未在 GitHub Actions 上验证；本地 `cargo-deny`/`cargo-audit` 本轮未执行（本机不一定安装）。`cargo check --workspace` 本地已通过。
6. **本阶段未处理其他 M2-C.3 遗留项**（P1-01/P1-03/P1-04/P1-05/P1-06/P2 等，见最终审计报告）。

---

## 9. 是否可以进入完整 CI 验证

**可以。** 条件与说明：

- 生产代码零改动，仅 2 个已完成本地验证的测试文件需要与既有 P1-07 改动一并提交（由负责人执行，本轮禁止 commit/push）。
- 本地最终状态：`cargo test -p lyrion`、`cargo test -p lyrion-audio`（3 次）、`cargo test --workspace`（5 次）、`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo check --workspace` 全部 exit 0。
- 提交并 push 后，需在 GitHub Actions 上运行**完整 CI**（Rust 12 步 + Frontend 8 步），确认 `Cargo test` 与后续 5 个被跳过门禁（`Cargo check`、Rust license gate、cargo deny licenses/bans、cargo audit）全部实际执行并 PASS；本地通过不替代 GitHub CI 通过。
- 若新 CI 仍在 `Cargo test` 失败：**不要**再猜测，需由仓库所有者登录 GitHub 导出失败 job 日志（失败用例名 + panic 文本）后再处理；若新 CI 显示失败用例是 `command_ack_timeout_returns_audio_internal` 的上界或其它墙钟断言，再考虑经批准的生产/测试注入式短超时方案。

---

## 附：本轮修改文件与 Git 状态

```text
 M crates/lyrion-audio/src/engine_tests.rs   （本轮新增：OpenGate::wait 修复 + lifecycle 等待修复）
 M src-tauri/src/player/service.rs           （上一轮 P1-07 改动保留 + 本轮 PlayGate::wait 测试修复）
?? docs/M2C3_FINAL_AUDIT_REPORT.md           （上一轮，保留未改）
?? docs/M2C3_CI_FAILURE_INVESTIGATION.md     （上一轮，保留未改）
?? docs/M2C3_CI_TIMING_TEST_FIX_REPORT.md    （本报告，新增）
```

未 commit、未 push、未 reset/checkout/stash/clean；未修改任何生产代码；未修改 P1-07 生产代码或测试；未删除断言、未放宽阈值、未使用 `#[ignore]`。

*本报告为 CI 测试失败根因调查与最小测试修复的产物；等待 ChatGPT 复审，本结果不代表 M2-C.3 已通过验收。*
