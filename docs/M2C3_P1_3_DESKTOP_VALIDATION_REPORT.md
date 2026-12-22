# Lyrion M2-C.3 P1-3 真实 Tauri 桌面验证报告

> 任务：M2-C.3 P1-3 真实桌面验证（P1-3-A / P1-3-B / P1-3-C / P1-3-D）。
> 基线：HEAD `531cd951ac377f54b493c8d77c296551e382a1ac`（与 `origin/main` 一致）；P1-2 未提交改动完整保留。
> 状态：**已完成，等待独立复审**。未 commit、未 push、未 reset/checkout/stash；未修改业务代码、IPC 契约、P1-2 测试与 P1-2 报告。
> 重要说明：本轮仅完成 P1-3 桌面验证并新增验证设施与报告，**不代表 M2-C.3 已正式验收**。

---

## 1. 测试环境与硬件

原始记录：`docs/p13_validation/raw/environment.txt`、`docs/p13_validation/raw/page_results.json`（`environment` / `tests.boot`）。

| 项目 | 实测值 |
| --- | --- |
| 操作系统 | Microsoft Windows 11 专业版 10.0.26300 build 26300（64 位） |
| 主机 / 内存 | MECHREVO Jiaolong Series GM5NG0O / 15.9 GB |
| CPU | AMD Ryzen 5 4600H with Radeon Graphics（6 核 / 12 逻辑线程） |
| GPU | NVIDIA GeForce RTX 3060 Laptop GPU（驱动 32.0.16.2124） |
| WebView2 Runtime | 159.0.4402.72 |
| Node / npm | v26.13.1 / 11.20.0 |
| Rust / Cargo | rustc 1.94.0 / cargo 1.94.0（`x86_64-pc-windows-msvc`） |
| 主机会话 | 交互式 Console 会话（Session 1，桌面 `explorer.exe` 运行中） |
| 应用 | Lyrion 0.1.0（Tauri 2.13.1，windows / x86_64，Debug profile + `custom-protocol` 生产资产内嵌） |
| 可见音频设备（`player_list_output_devices`） | 3 个：`耳机 (EDIFIER MT6 Pro)`、`扬声器 (Realtek(R) Audio)`、`H24F8 (NVIDIA High Definition Audio)` |
| 实际使用的默认输出设备（引擎快照 `outputDevice`） | **`耳机 (EDIFIER MT6 Pro)`**，id = `wasapi:{0.0.0.00000000}.{2e437182-8987-4b46-9db4-aedb8794e007}` |
| 输出端点共享模式格式（注册表 `PKEY_AudioEngine_DeviceFormat`） | `WAVE_FORMAT_EXTENSIBLE (0xFFFE)`，2 声道（立体声），**44100 Hz**，16-bit |
| 测试 WAV 夹具格式 | PCM 16-bit 立体声 **44100 Hz**（正弦音；long=120 s，short-a/b/c=3 s；另有 corrupt 4096B 非音频与 missing 缺文件夹具） |

说明：引擎启动后实际打开并输出到系统默认耳机端点（`player:state` 的 `outputDevice` 在播放期间恒为该端点）。脚本无法判定“人耳可听到声音”，见 §9 NOT VERIFIED。

---

## 2. 应用构建方式和启动方式

**主验证（本报告数据来源）采用内嵌生产资产的真实 Tauri 二进制**，而非浏览器页面或 Mock：

1. **隔离数据目录与种子曲库**（新增独立种子程序 `scripts/p13_validation/seed`，通过真实 `lyrion-db` 公共 API 写入）：
   - 数据目录：`G:\Github-Warehouse\Lyrion\target\p13_validation\data_prod`（临时隔离，不污染 `%APPDATA%\Lyrion`）。
   - 生成 6 首登记曲目：`p13-long`(120s)、`p13-short-a/b/c`(3s)、`p13-corrupt`（损坏 WAV）、`p13-missing`（DB 登记但文件不存在）。
2. **生产资产构建**（不改动 tracked 的 `vite.config.ts` / `tauri.conf.json`）：
   - 临时 Vite 构建配置 `scripts/p13_validation/vite.p13.build.config.ts` 将生产 `index.html` 与验证页 `scripts/p13_validation/web/p13.html` 一并构建进 `dist/`（验证后已执行 `npm run build` 还原为标准生产 `dist/`）。
   - 以 `TAURI_CONFIG` 环境变量合并临时配置 `scripts/p13_validation/tauri.p13.conf.json`（仅为 `app.windows[0].additionalBrowserArgs` 增加 `--remote-debugging-port=9222 --remote-allow-origins=*`），执行：
     `cargo build -p lyrion --features tauri/custom-protocol`
   - 产物 `target/debug/lyrion.exe`（内嵌 `dist/`，使用 Tauri 自定义协议 `http://tauri.localhost/`）。
3. **启动**：设置 `LYRION_DATA_DIR=...\target\p13_validation\data_prod`，直接启动 `target\debug\lyrion.exe`。真实窗口标题 `Lyrion`（1200×800，WebView2 进程），真实后端（SQLite + AudioEngine + PlayerService）。
4. **驱动**：通过 WebView2 远程调试端口（CDP `127.0.0.1:9222`）附加到真实 WebView 页面，采集启动壳 DOM 与截图，导航到验证页，轮询/派发真实鼠标输入/采集结果与截图，最后通过 `WM_CLOSE`（等价用户点击窗口关闭按钮）关闭并测量进程退出。

**补充对照（dev 模式）**：另以 `node_modules/.bin/tauri.cmd dev --no-watch --config scripts/p13_validation/tauri.p13.conf.json` 运行过一次 `tauri dev` + Vite（结果保存在 `docs/p13_validation/raw_dev/`）。该模式下验证页与全部 IPC/播放/压力流程同样通过，但**入口 M1 壳页面在 dev 模式未渲染**（见 §9 观察项）。主报告结论均取生产内嵌资产二进制运行（`raw/`）。

---

## 3. 测试脚本及执行步骤

### 3.1 验证设施文件与用途（全部为新增未跟踪文件）

| 文件 | 用途 |
| --- | --- |
| `scripts/p13_validation/seed/Cargo.toml`、`Cargo.lock`、`src/main.rs` | 独立种子工具：生成 WAV 夹具并调用 `lyrion-db` 公共 API 写入根目录/曲目（不修改产品代码；`Cargo.lock` 为首次构建自动生成） |
| `scripts/p13_validation/web/p13.html`、`p13-smoke.ts` | 运行在真实 Tauri WebView 内的验证页：通过真实 `src/lib/ipc.ts` 调用 PlayerService 命令、订阅 6 类事件、rAF+20ms 定时器心跳、`window.__P13` 结果收集 |
| `scripts/p13_validation/cdp_driver.mjs` | CDP 驱动：等待目标、采集启动壳文本/截图、导航到验证页、按阶段截图、派发 10 次真实 CDP 鼠标点击、保存 `page_results.json`、触发 `WM_CLOSE` 并测量进程退出 |
| `scripts/p13_validation/diag_startup.mjs` | dev 模式启动页诊断与 `getCurrentWindow().close()` ACL 行为验证（补充证据） |
| `scripts/p13_validation/tauri.p13.conf.json` | 仅追加 `additionalBrowserArgs`（CDP 端口）的 Tauri 配置覆盖文件；不修改 `src-tauri/tauri.conf.json` |
| `scripts/p13_validation/vite.p13.build.config.ts` | 临时 Vite 构建配置，把验证页作为附加入口打包进 `dist`（验证后 `dist` 已还原） |
| `docs/p13_validation/raw/` | **主验证原始数据**：`page_results.json`、`driver_result.json`、`cdp_driver.log`、`cdp_targets.json`、`startup_page.json`、`environment.txt`、`close_timing.json`、`app_logs/lyrion_prod_excerpt.log`、`screenshots/*.png`、`cargo_build_prod2.log`、`npm_build_restore.log` |
| `docs/p13_validation/raw_dev/` | 补充 dev 模式运行原始数据与 `startup_diagnostic.txt` |
| `docs/M2C3_P1_3_DESKTOP_VALIDATION_REPORT.md` | 本报告 |

### 3.2 执行步骤（可复现）

```powershell
# 1) 隔离种子数据
$env:CARGO_TARGET_DIR = "G:\Github-Warehouse\Lyrion\target\p13_validation_seed"
cargo run --quiet --manifest-path scripts\p13_validation\seed\Cargo.toml -- "G:\Github-Warehouse\Lyrion\target\p13_validation\data_prod"

# 2) 生产资产 + 验证页构建（临时，不改 tracked 配置）
node_modules\.bin\vite.cmd build --config scripts\p13_validation\vite.p13.build.config.ts
$env:TAURI_CONFIG = Get-Content scripts\p13_validation\tauri.p13.conf.json -Raw
cargo build -p lyrion --features tauri/custom-protocol

# 3) 启动真实 Tauri 应用（独立进程）
$env:LYRION_DATA_DIR = "G:\Github-Warehouse\Lyrion\target\p13_validation\data_prod"
.\target\debug\lyrion.exe

# 4) CDP 驱动验证（启动壳采集 -> 验证页全流程 -> 真实点击 -> 结果采集 -> WM_CLOSE）
node scripts\p13_validation\cdp_driver.mjs 9222 "http://tauri.localhost/scripts/p13_validation/web/p13.html" "docs\p13_validation\raw" "docs\p13_validation\raw\screenshots"

# 5) 还原标准 dist（仅保留生产入口）
npm run build
```

验证页内自动执行全部阶段（阶段名与原始窗口记录在 `page_results.json.summary.heartbeat.phaseWindows`）：`boot → baseline_idle → playback_lifecycle → track_ended_auto_advance → error_missing_file → error_corrupt_file → playback_recovery → continuous_ipc_playback → stress_concurrent_reads → stress_concurrent_controls → stress_mixed → stress_error_paths → stress_mass_queries → stress_slow_set_queue → stress_interaction → before_close`。全部 34 项断言 `checks` 通过（`checks failed: []`，`issues: []`）。

---

## 4. WebView 心跳原始数据（P1-3-A）

采集方式：验证页内 `requestAnimationFrame` 间隔（rAF gap）与 `setInterval(20ms)` 定时器实际间隔（timer gap）全程采样，按阶段归档；原始逐样本数组保存在 `page_results.json` 的 `heartbeat.raw.rafByPhase` / `timerByPhase`。心跳从页面加载开始，覆盖空闲基线、播放控制、错误状态切换、全部并发压力与慢操作、交互与关闭前。

**整体统计（生产二进制运行，总覆盖约 20 s）**

| 指标 | rAF gap (ms) | 20ms timer gap (ms) |
| --- | ---: | ---: |
| 样本数 | 2763 | 779 |
| 最小 / 平均 | 0.3 / 5.646 | 5.0 / 20.028 |
| P50 / P95 / P99 | 5.6 / 7.0 / 10.9 | 20.0 / 22.0 / 29.1 |
| 最大 | **27.9** | **48.8** |
| >50 ms 次数 | **0** | — |
| >40 ms 次数 | — | **1** |
| >100 ms / >200 ms 次数 | **0 / 0** | **0 / 0** |
| 估算丢失 tick 数（round(dt/20)-1 求和） | — | **5**（占 779 样本 0.64%） |

> 全流程 **无任何 >50 ms 的 rAF 长帧**、无任何 >100 ms 的定时器停顿；基线空闲 rAF 最大 10.3 ms / timer 最大 21.9 ms，各命令/压力阶段最大 27.9 ms（rAF）/ 48.8 ms（timer），符合设计 §8.4“最大 gap ≤ 基线+50ms 或 ≤100ms”的判定语义。

**分阶段心跳（rAF / timer 的 max、p99 与丢帧）**

| 阶段 | rAF 样本 | rAF max | rAF p95 | rAF p99 | rAF >50ms | timer 样本 | timer max | timer p95 | timer p99 | timer >40ms | dropped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| boot | 113 | 9.9 | 5.8 | 7.0 | 0 | 31 | 21.1 | 21.1 | 21.1 | 0 | 0 |
| baseline_idle | 541 | 10.3 | 5.7 | 5.8 | 0 | 150 | 21.9 | 21.1 | 21.4 | 0 | 0 |
| playback_lifecycle | 503 | 10.9 | 5.7 | 6.5 | 0 | 140 | 22.1 | 21.2 | 21.9 | 0 | 0 |
| track_ended_auto_advance | 599 | 8.1 | 5.8 | 6.4 | 0 | 166 | 21.9 | 21.2 | 21.8 | 0 | 0 |
| error_missing_file | 8 | 7.3 | 7.3 | 7.3 | 0 | 3 | 26.9 | 26.9 | 26.9 | 0 | 0 |
| error_corrupt_file | 58 | 8.0 | 7.2 | 8.0 | 0 | 16 | 25.0 | 25.0 | 25.0 | 0 | 0 |
| playback_recovery | 39 | 8.8 | 8.5 | 8.8 | 0 | 11 | 21.3 | 21.3 | 21.3 | 0 | 0 |
| continuous_ipc_playback | 206 | 18.5 | 10.2 | 11.9 | 0 | 59 | 29.3 | 28.9 | 29.3 | 0 | 0 |
| stress_concurrent_reads | 27 | 27.9 | 27.9 | 27.9 | 0 | 10 | 48.8 | 48.8 | 48.8 | 1 | 2 |
| stress_concurrent_controls | 82 | 11.6 | 10.1 | 11.6 | 0 | 25 | 27.6 | 23.4 | 27.6 | 0 | 0 |
| stress_mixed | 74 | 20.0 | 14.0 | 20.0 | 0 | 23 | 30.6 | 25.3 | 30.6 | 0 | 1 |
| stress_error_paths | 45 | 15.0 | 10.0 | 15.0 | 0 | 14 | 36.8 | 36.8 | 36.8 | 0 | 1 |
| stress_mass_queries | 139 | 12.8 | 8.7 | 12.2 | 0 | 39 | 26.0 | 23.4 | 26.0 | 0 | 0 |
| stress_slow_set_queue | 86 | 14.4 | 8.0 | 14.4 | 0 | 24 | 24.1 | 22.5 | 24.1 | 0 | 0 |
| stress_interaction | 193 | 9.2 | 7.7 | 9.1 | 0 | 53 | 35.7 | 26.8 | 35.7 | 0 | 1 |
| before_close | 50 | 15.4 | 6.6 | 15.4 | 0 | 15 | 25.8 | 25.8 | 25.8 | 0 | 0 |

**P1-3-A 判定**

| 项 | 结果 | 依据 |
| --- | :-: | --- |
| 1. 应用正常启动 | **PASS** | 生产内嵌二进制启动；`startup_page.json`：`ready=complete`，M1 壳文本“后端已就绪 · Lyrion 0.1.0 · 契约版本 1，曲库根：1 / 可播放曲目：6 / Provider：1 / 播放状态：idle”；日志 `Lyrion host started (M2-C...)`、`schema_version=1`；截图 `screenshots/01_startup_production_shell.png` |
| 2. WebView 心跳持续运行 | **PASS** | 全程 2763 rAF / 779 timer 样本，覆盖全部阶段；`longRaf`（>50ms）为空 |
| 3. 播放命令执行期间心跳不明显停顿 | **PASS** | `playback_lifecycle` rAF max 10.9 ms / p99 6.5 ms，timer max 22.1 ms，dropped 0；`track_ended_auto_advance` rAF max 8.1 ms |
| 4. 并发 IPC 期间心跳正常 | **PASS** | `stress_concurrent_reads` rAF max 27.9 ms（仅 1 次 timer 48.8 ms，无 >100ms）；`stress_mass_queries` rAF max 12.8 ms；`stress_slow_set_queue` rAF max 14.4 ms，dropped 0 |
| 5. 错误/状态切换后 UI 仍能响应 | **PASS** | `error_missing_file` / `error_corrupt_file` 阶段 rAF max 7.3/8.0 ms；错误后 `get_queue`/`get_state` 正常；后续真实 CDP 点击 handler 延迟 ≤1.4 ms，播放仍为 playing |

---

## 5. IPC 延迟统计（P1-3-B）

所有调用经真实 WebView → Tauri IPC → `PlayerService`（`spawn_blocking` 异步命令）。逐请求样本保存在 `page_results.json.ipcSamples`（612 条，含 `label/phase/tStart/tEnd/durationMs/ok/error`）；按阶段汇总：

| 阶段（场景） | 请求数 | 并发 | 成功 | 失败 | 超时 | P50 (ms) | P95 (ms) | P99 (ms) | Max (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| boot/environment | 4 | 顺序 | 4 | 0 | 0 | 8.1 | 158.2 | 158.2 | 158.2 |
| playback_lifecycle | 13 | 顺序 | 13 | 0 | 0 | 9.5 | 59.2 | 59.2 | 59.2 |
| track_ended_auto_advance | 3 | 顺序 | 3 | 0 | 0 | 10.0 | 29.4 | 29.4 | 29.4 |
| error_missing_file | 3 | 顺序 | 2 | 1（预期） | 0 | 12.6 | 17.1 | 17.1 | 17.1 |
| error_corrupt_file | 3 | 顺序 | 3 | 0 | 0 | 13.3 | 65.6 | 65.6 | 65.6 |
| playback_recovery | 1 | 顺序 | 1 | 0 | 0 | 20.9 | 20.9 | 20.9 | 20.9 |
| **continuous_ipc_playback**（播放中连续命令+查询） | 71 | 7/轮×10+1 | 71 | 0 | 0 | 24.7 | 31.0 | 33.1 | 33.1 |
| **stress_concurrent_reads**（并发读状态） | 72 | 24/轮×3 | 72 | 0 | 0 | 33.1 | 82.1 | 83.0 | 83.0 |
| **stress_concurrent_controls**（并发合法控制） | 28 | 8/轮×3+4 | 28 | 0 | 0 | 56.5 | 66.5 | 67.4 | 67.4 |
| **stress_mixed**（读+控制混合） | 38 | 12/轮×3+2 | 38 | 0 | 0 | 42.9 | 62.1 | 64.2 | 64.2 |
| **stress_error_paths**（负载下错误返回） | 12 | 12 | 7 | 5（全部为契约错误） | 0 | 30.5 | 34.7 | 34.7 | 34.7 |
| **stress_mass_queries**（大量查询） | 300 | 8 | 300 | 0 | 0 | 18.0 | 34.8 | 46.5 | 60.4 |
| **stress_slow_set_queue**（1000 项慢 set_queue + 12 探针） | 14 | 1 慢 + 12 并发 | 14 | 0 | 0 | 387.3 | 429.4 | 429.4 | 429.4 |
| **stress_interaction**（真实点击 + 后台查询） | 46 | 后台串行 + 10 点击 | 46 | 0 | 0 | 5.8 | 19.5 | 20.7 | 20.7 |
| before_close | 4 | 顺序 | 4 | 0 | 0 | 6.8 | 48.7 | 48.7 | 48.7 |
| **合计** | **612** | — | **606** | **6（全为预期契约错误）** | **0** | — | — | — | — |

**并发场景拆分**

- **并发读取**（`stress_concurrent_reads`）：3 轮 × 24 并发（每轮 16×`player_get_state` + 8×`player_get_queue`），72/72 成功，0 失败/超时，轮次最大延迟 42.9 / 83.0 / 37.6 ms。
- **并发控制**（`stress_concurrent_controls`）：3 轮 × 8 并发（每轮 4 合法 `player_seek` + 4 合法 `player_set_volume`），24/24 控制请求成功；之后 `player_play` 恢复 playing，`volume` 恢复 0.5；`finalState` = playing / p13-long。
- **混合**（`stress_mixed`）：3 轮 × 12 并发（4 get_state、2 get_queue、2 seek、2 set_volume、1 set_muted、1 play），36/36 成功，轮次最大 64.2 / 48.4 / 46.6 ms；`finalState` = playing / p13-long。
- **错误返回**（`stress_error_paths`）：12 并发（6×get_state 正常 + 2×`player_load("p13-missing")` + 2×`player_set_volume(1.5/-0.1)` + 1×`player_next()` 边界）；6 个正常读取全部成功；5 个失败均按契约返回 `AUDIO_SOURCE_NOT_FOUND`×2、`VALIDATION`×2、`NOT_FOUND`×1，最大 34.7 ms，0 超时；随后 `player_load("p13-long")` 恢复 playing。无死锁、无无限等待、无 UI 假死。
- **UI 心跳与 IPC 延迟关联**：见 §4 分阶段表与下表（同一阶段内 IPC 最大延迟 vs 心跳最大间隔；心跳全程独立于 IPC 延迟，即使慢命令 429 ms 期间 rAF max 14.4 ms / timer max 24.1 ms）。
  | 压力阶段 | IPC Max (ms) | rAF Max (ms) | rAF >50ms | timer Max (ms) | dropped |
  | --- | ---: | ---: | ---: | ---: | ---: |
  | stress_concurrent_reads | 83.0 | 27.9 | 0 | 48.8 | 2 |
  | stress_concurrent_controls | 67.4 | 11.6 | 0 | 27.6 | 0 |
  | stress_mixed | 64.2 | 20.0 | 0 | 30.6 | 1 |
  | stress_error_paths | 34.7 | 15.0 | 0 | 36.8 | 1 |
  | stress_mass_queries | 60.4 | 12.8 | 0 | 26.0 | 0 |
  | stress_slow_set_queue | 429.4（慢命令；探针 354–423） | 14.4 | 0 | 24.1 | 0 |
  | stress_interaction | 20.7 | 9.2 | 0 | 35.7 | 1 |

**P1-3-B 判定**：5 项全部 **PASS**。

---

## 6. 播放事件一致性结果（P1-3-C）

全部为真实 WASAPI 端点播放（`耳机 (EDIFIER MT6 Pro)`，44100 Hz / 16-bit / 立体声端点格式）。原始步骤数据见 `page_results.json.tests.*`，事件原始流见 `page_results.json.events`（共 142 条：state 104、progress 31、track-ended 1、error 4、device 2、underrun 0）。

### 6.1 Load → Play → Pause → Resume

| 步骤 | 实际结果 |
| --- | --- |
| `player_set_queue(["p13-long","p13-short-a"], context=album/p13, startIndex=0, autoplay=true)` | 成功；返回 `status=loading, trackId=p13-long, queueLen=2, currentIndex=0` |
| 等待 `player:state` playing | `epoch=2, requestId=1, revision=2, trackId=p13-long` |
| 首个 `player:progress` | `positionMs=0, durationMs=120000, epoch=2, revision=2, requestId=null`（周期事件 requestId 为 null，符合契约） |
| `player_pause()` | 成功；state 事件 `status=paused, epoch=2, requestId=2, revision=3, positionMs=0`；随后 1.3 s 内 progress 计数保持 1→1（暂停期间不再推进） |
| `player_play()`（Resume） | 成功；等待到 `status=playing` 的 state 事件，并收到新的 `player:progress` |
| `player_stop()`（自动推进阶段后） | 成功 |

### 6.2 Seek

- `player_seek(5000)`：返回 `status=seeking, positionMs=5000, epoch=3, requestId=4, revision=5`；随后 `player:state` playing（`positionMs=4968, epoch=3, requestId=4, revision=6`）；+300ms 后 `player_get_state` 为 `status=playing, positionMs=5467, epoch=3, requestId=4, revision=6`。
- 快速连续 seek：`seek(2000)` → `epoch=4, requestId=5, positionMs=2000`；紧接 `seek(10000)` → `epoch=5, requestId=6, positionMs=10000`；最终 playing 事件 `epoch=5, requestId=6, positionMs=9967, revision=9`。`epoch` 与 `requestId` 严格递增且与命令一一对应。

### 6.3 SetVolume / Mute

| 操作 | 返回快照 | `settings_get` 持久化 |
| --- | --- | --- |
| `player_set_volume(0.35)` | `volume=0.3499999940395355` | `audio.volume=0.3499999940395355` |
| `player_set_muted(true)` | `muted=true` | `audio.muted=true` |
| `player_set_muted(false)` + `player_set_volume(0.5)` | 成功 | 恢复 0.5 / muted=false |

### 6.4 TrackEnded 后自动推进

- 队列 `["p13-short-a","p13-short-b","p13-short-c"]`，auto play；playing 事件 `p13-short-a, epoch=7, requestId=11, revision=15, durationMs=3000`。
- `player:track-ended`（tPerf=9570.9 ms，`atUnixMs=1797928158761`，距开始事件 `atUnixMs=1797928155720` 约 3041 ms，符合 3 s 曲目自然结束）：`trackId=p13-short-a, epoch=7, requestId=11, revision=16`（requestId 为产生时 origin）。
- 自动推进后的 playing 事件（tPerf=9786.9 ms，`atUnixMs=1797928158812`）：`trackId=p13-short-b, epoch=9, requestId=12, revision=18, status=playing, durationMs=3000`（新 requestId=12，属自动推进命令）。
- `player_get_queue()`：`items.length=3, currentIndex=1`（正确推进 1 首，未跳多首）。

### 6.5 播放错误后 UI 状态

1. **缺失文件（同步 Load 失败）**：`player_load("p13-missing")` 返回 Err `AUDIO_SOURCE_NOT_FOUND`（message 含缺失路径）；收到 `player:error`：`code=AUDIO_SOURCE_NOT_FOUND, trackId=p13-missing, epoch=11, requestId=14, revision=20`；`player_get_state()`：`status=error, trackId=p13-missing, error.code=AUDIO_SOURCE_NOT_FOUND, errorRevision=20`；随后 `player_get_queue()` 成功（UI 仍可响应）。
2. **损坏文件（异步解码失败）**：`player_load("p13-corrupt")` 返回 Ok（`status=loading, trackId=p13-corrupt`）；随后异步收到 `player:error`：`code=AUDIO_UNSUPPORTED_FORMAT, trackId=p13-corrupt, epoch=14, requestId=15, revision=22`；`player:state` error 事件 `status=error, trackId=p13-corrupt, epoch=14, requestId=15, errorRevision=22`；`player_get_state()` 一致；`player_get_queue()` 成功。应用日志记录实际解码探测错误：`ERROR probe reached EOF at 4096 bytes`。
3. **恢复**（`playback_recovery`）：`player_load("p13-long")` 成功，随后 playing 事件 `trackId=p13-long, epoch=16, requestId=16, revision=24, error=null`，错误已清除。

### 6.6 播放命令执行过程中连续发起 IPC 请求

`continuous_ipc_playback`：10 轮，每轮并发 1 次 `player_seek` + 6 次 `player_get_state`（共 71 次含收尾读取）：**71/71 成功，0 失败/超时**，最大 33.1 ms；最终状态 `status=playing, trackId=p13-long`。

### 6.7 关闭应用（PlayerService / 音频引擎关闭契约）

- 关闭前状态（`before_close`）：`status=playing, trackId=p13-long, positionMs=158, epoch=54, requestId=84, revision=104, volume=0.5, muted=false, outputDevice=耳机 (EDIFIER MT6 Pro)`；队列 1 首、currentIndex 0、repeat off、shuffle false；同时等待到 playing 事件与 progress 事件（确认正在真实播放）。
- 通过 `Process.CloseMainWindow()` 发送 **WM_CLOSE**（等价用户点击窗口关闭按钮，走 Tauri 正常窗口关闭 → AppState Drop → `PlayerService::shutdown` → `AudioEngine::shutdown`）。证据：`raw/cdp_driver.log` 与 `raw/close_timing.json`：
  - 发送触发器 → 检测到 `lyrion.exe` 退出：总 1503 ms，其中 PowerShell 辅助进程启动开销约 1094 ms；
  - **WM_CLOSE 实际发出 → 进程退出 ≈ 409 ms**（`close_timing.json`）。
- 应用日志（`raw/app_logs/lyrion_prod_excerpt.log`）**没有任何** `player loop did not exit within timeout; detaching`、`control loop ...`、panic 或超时告警；退出后 `Get-Process lyrion` 无残留进程。正常关闭契约 PASS。

**P1-3-C 判定**：7 项全部 **PASS**（第 7 项基于进程退出与日志证据；内部 Drop 探针未加，见 §9）。

---

## 7. 慢操作与压力测试结果（P1-3-D）

### 7.1 大量 IPC 查询

- 300 次真实 IPC 查询，并发 8：`player_get_state`×180、`player_get_queue`×60、`settings_get`×30、`diagnostics_get`×15、`app_bootstrap`×15。
- 结果：**300/300 成功，0 失败，0 超时**，总墙钟 780.7 ms；延迟 P50=18.0 ms、P95=34.8 ms、P99=46.5 ms、Max=60.4 ms；同阶段心跳 rAF max 12.8 ms / timer max 26.0 ms / dropped 0。

### 7.2 播放控制与查询交错

- `continuous_ipc_playback` 71/71 成功；`stress_mixed` 36/36 成功（每轮 4 get_state + 2 get_queue + 2 seek + 2 set_volume + 1 set_muted + 1 play）；`stress_error_paths` 正常读取 6/6 成功且预期错误全部及时返回。全部阶段 rAF >50 ms 次数为 0。

### 7.3 慢操作（1000 项 `player_set_queue`）+ 并发探针

- `player_set_queue` 传入 1000 个重复合法 `trackId="p13-long"`（放大 DB 解析与 IPC 载荷）：成功，返回 `queue.items.length=1000`，慢命令耗时 **429.4 ms**。
- 同时（+20 ms 起）并发 12 次轻量读（8×get_state + 4×get_queue）：**12/12 成功**，延迟 354.4–423.0 ms（P50 387.3），与慢命令窗口重叠（`overlap=true`）。
- 说明：该 350–430 ms 等待来自 **PlayerService 单命令循环顺序处理**（读命令排在 `set_queue` 之后），并非 Tauri 主线程/WebView 阻塞或线程池饥饿；同阶段 **WebView 心跳 rAF max 14.4 ms、timer max 24.1 ms、dropped 0**，且慢操作后 `player:state` 恢复 playing（`restore` 成功）。
- 随后 `player_set_queue(["p13-long"])` 恢复单曲队列并重新 playing，成功。

### 7.4 WebView 心跳在持续负载下的表现

见 §4 分阶段表：所有负载阶段（10 轮连续 IPC、24 并发读、8 并发控制、12 混合、12 负载错误、300 查询、1000 项慢队列、交互）**rAF >50 ms 次数 = 0，>100 ms = 0**；timer 仅 1 次 >40 ms（48.8 ms，并发读阶段），无 >100 ms。基线 rAF max 10.3 ms，负载最大 27.9 ms（增幅 +17.6 ms，<50 ms 阈值）。

### 7.5 播放过程中窗口交互响应

- 在 `playing`（p13-long）+ 后台持续 `player_get_state` 查询（15 ms 间隔）期间，CDP 驱动向真实 WebView 页面按钮派发 **10 次真实鼠标输入**（`Input.dispatchMouseEvent` mousePressed/mouseReleased）。
- 页面收到 10 次 `click`（及 10 次 `pointerdown`），**事件派发到处理器延迟：min 0.7 ms / P50 1.1 ms / P95 1.4 ms / Max 1.4 ms**；交互后 `get_state` 仍为 `status=playing, trackId=p13-long`。
- **范围说明**：此项测量的是 WebView 内容区的真实输入响应；**OS 窗口边框拖拽/缩放**未单独测量，见 §9。

**P1-3-D 判定**：大量 IPC 查询 PASS；播放控制与查询交错 PASS；持续负载中心跳表现 PASS；播放中窗口交互响应 **PARTIAL**（WebView 真实输入响应已测 PASS；窗口边框拖拽/缩放未测 NOT VERIFIED）。

---

## 8. 截图与日志证据

主运行原始目录：`docs/p13_validation/raw/`

- `page_results.json`（197 KB）：完整原始数据：`checks`（34 项全 PASS）、`tests.*`、`events`（142 条原始事件）、`ipcSamples`（612 条逐请求时间戳与延迟）、`heartbeat.raw.rafByPhase`/`timerByPhase`/`phaseWindows`、`summary`。
- `startup_page.json`：生产启动壳 DOM 文本（“后端已就绪 · Lyrion 0.1.0 · 契约版本 1 …”）。
- `driver_result.json`、`cdp_driver.log`、`cdp_targets.json`：CDP 连接/阶段切换/截图/交互/关闭完整日志。
- `close_timing.json`：WM_CLOSE 关闭时序（发送→退出 ≈409 ms）。
- `environment.txt`：OS/CPU/内存/GPU/WebView2/音频端点格式。
- `app_logs/lyrion_prod_excerpt.log`：本次生产运行日志（启动、`IPC app_bootstrap served track_count=6 root_count=1 provider_count=1`、损坏文件探测 `ERROR probe reached EOF at 4096 bytes`，无 WARN/detach/timeout/panic）。
- `screenshots/`（全部为 WebView 真实截图，CDP `Page.captureScreenshot`）：
  - `01_startup_production_shell.png`（生产 M1 壳启动画面）
  - `02_phase_baseline_idle.png`、`03_phase_playback_lifecycle.png`、`04_phase_track_ended_auto_advance.png`、`05_phase_error_corrupt_file.png`、`06_phase_stress_concurrent_reads.png`、`07_phase_stress_mass_queries.png`、`08_phase_stress_slow_set_queue.png`、`09_phase_stress_interaction.png`、`xx_interaction_probe.png`、`99_before_close_playing.png`
- `cargo_build_prod2.log`：`cargo build -p lyrion --features tauri/custom-protocol` 构建日志；`npm_build_restore.log`：验证后还原标准 dist 构建日志。

补充对照原始目录：`docs/p13_validation/raw_dev/`（dev 模式完整运行与 `startup_diagnostic.txt`）。

---

## 9. FAIL / PARTIAL / NOT VERIFIED 项

### 9.1 验证项状态总表

| 组 | 项 | 状态 | 说明 |
| --- | --- | :-: | --- |
| P1-3-A | 1 应用正常启动（生产内嵌二进制） | **PASS** | 见 §4/§8 |
| P1-3-A | 2 WebView 心跳持续运行 | **PASS** | 2763 rAF / 779 timer，全程 |
| P1-3-A | 3 播放命令期间心跳无明显停顿 | **PASS** | rAF max 10.9 ms，timer max 22.1 ms |
| P1-3-A | 4 并发 IPC 期间心跳正常 | **PASS** | 全阶段 rAF >50ms = 0，>100ms = 0 |
| P1-3-A | 5 错误/状态切换后 UI 仍响应 | **PASS** | 错误阶段 + 真实点击验证 |
| P1-3-B | 1 并发读取播放状态 | **PASS** | 72/72，并发 24 |
| P1-3-B | 2 并发合法播放控制 | **PASS** | 24/24，并发 8 |
| P1-3-B | 3 读取与控制混合 | **PASS** | 36/36，并发 12 |
| P1-3-B | 4 请求失败错误正常返回 | **PASS** | 5 个契约错误及时返回，0 超时 |
| P1-3-B | 5 无死锁/无限等待/UI 假死 | **PASS** | 全请求结算，心跳平稳 |
| P1-3-C | 1 Load → Play → Pause → Resume | **PASS** | 状态/进度/requestId 均一致 |
| P1-3-C | 2 Seek（含快速连续 seek） | **PASS** | 位置/epoch/requestId 匹配 |
| P1-3-C | 3 SetVolume / Mute | **PASS** | 快照 + settings 持久化一致 |
| P1-3-C | 4 TrackEnded 后自动推进 | **PASS** | 3 s 曲目结束 → short-b，currentIndex 0→1 |
| P1-3-C | 5 播放错误后 UI 状态正确 | **PASS** | 缺失文件 + 损坏文件两类错误 |
| P1-3-C | 6 播放命令中连续 IPC 请求 | **PASS** | 71/71 |
| P1-3-C | 7 关闭应用按契约结束 | **PASS** | 播放中 WM_CLOSE → ~0.4 s 进程退出，无 detach 告警，无残留 |
| P1-3-D | 1 大量 IPC 查询 | **PASS** | 300/300，P95 34.8 ms |
| P1-3-D | 2 播放控制与查询交错 | **PASS** | continuous + mixed 全成功 |
| P1-3-D | 3 持续负载下心跳表现 | **PASS** | 见 §4/§7.4 |
| P1-3-D | 4 播放中窗口交互响应 | **PARTIAL** | WebView 真实输入响应 PASS（10 次点击 handler 0.7–1.4 ms）；OS 窗口边框拖拽/缩放 **NOT VERIFIED** |

### 9.2 FAIL 项

1. **`tauri dev`（Vite 开发模式）下 M1 入口页面空白（非生产构建）**
   - 现象：以 `node_modules/.bin/tauri.cmd dev --no-watch --config scripts/p13_validation/tauri.p13.conf.json` 启动真实 Tauri 窗口后，入口 `http://localhost:5173/` 的 `#root` 为空、`body.innerText=""`、`ready=interactive`，且应用日志无该页面的 `app_bootstrap` 调用；同一 dev 会话导航到验证页 `scripts/p13_validation/web/p13.html` 可正常加载并完成全部 IPC/播放/压力流程（见 `docs/p13_validation/raw_dev/`）。`startup_diagnostic.txt` 记录：入口 HTML 含 1 个 161 字节内联 module 脚本（Vite 注入）+ `/@vite/client` + `/src/main.tsx`；控制台仅见 `[vite] connecting/connected`，未捕获到进一步异常输出。
   - 对照：同一套源码/依赖下，**内嵌生产资产二进制**启动正常渲染 M1 壳（`raw/startup_page.json` + `raw/screenshots/01_startup_production_shell.png`），P1-3 主验证全流程基于生产二进制通过。
   - 定性：该问题仅出现在 `tauri dev` 开发服务器入口页，**未定位根因**（可能涉及开发模式 Vite 模块加载/React 预置脚本与 CSP 交互），**本轮未修改任何代码**。记录为 FAIL/待排查观察项，供复审决定是否单独处理。
2. **`getCurrentWindow().close()` 被默认能力 ACL 拒绝（非用户关闭路径）**
   - `raw_dev/startup_diagnostic.txt`：`window.__TAURI_INTERNALS__.invoke("plugin:window|close", {label:"main"})` 返回 `window.close not allowed. Permissions associated with this command: core:window:allow-close`。`capabilities/default.json` 仅授予 `core:default`（含 `core:window:default`，但不含 `allow-close`）。这是当前能力配置的预期限制，不是关闭逻辑缺陷；真实用户关闭通过 `WM_CLOSE`（§6.7）验证通过。记录供参考。

### 9.3 NOT VERIFIED 项

1. **人耳可听音频输出**：端点已确认打开为默认设备 `耳机 (EDIFIER MT6 Pro)`（format 44100 Hz/16-bit/2ch），引擎产生真实 `playing` 状态与 `player:progress`；但脚本无法验证物理声压/人耳可听效果，标记 **NOT VERIFIED**（硬件可听性）。
2. **OS 窗口边框拖拽/缩放响应**：仅验证 WebView 内容区真实输入（CDP 鼠标点击）；窗口边框拖动、最大化/缩放未单独测量，**NOT VERIFIED**。
3. **多慢操作并发池饥饿**（如 8 个并发 1000 项 `set_queue`）：本轮为 1 个慢命令 + 12 个读探针；未做多慢命令并发，**NOT VERIFIED**。
4. **内部 Drop 顺序探针 / 音频流独立停止时刻**：关闭验证基于进程退出耗时与日志无 detach/timeout 告警；未为 PlayerService/Engine 加入 Drop 探针（禁止修改业务代码），**NOT VERIFIED**（间接证据 PASS）。
5. **Repeat::One 真实桌面成功/失败、TrackEnded 丢失补偿的真实桌面故障注入**：不在本轮 P1-3 必测清单内（P1-1/P1-2 已用自动化测试覆盖）；真实桌面未单独执行，**NOT VERIFIED**（超出本轮范围）。
6. **`player:underrun` 事件**：全程未观测到 underrun（事件计数 0）；未能稳定触发，未作为判定项。

---

## 10. Git 状态及本轮变更文件清单

生成本报告时：

- 分支：`main`
- HEAD：`531cd951ac377f54b493c8d77c296551e382a1ac`
- `origin/main`：`531cd951ac377f54b493c8d77c296551e382a1ac`（一致；**未 commit、未 push**）
- P1-2 未提交改动**完整保留**：`git diff --stat` 仍为 `src-tauri/src/player/service.rs | 723 +++++...`（+723 / −0，仅 `mod tests`；本轮未触碰）；`docs/M2C3_P1_2_TEST_REPORT.md`、`docs/M2C3_P1_2_REVIEW_PACKAGE.md` 未改动。
- 未修改：`PlayerService`/`AudioEngine` 业务代码、IPC DTO、前端、数据库、`docs/M2C3_DESIGN.md`、`src-tauri/tauri.conf.json`、`vite.config.ts` 等 tracked 文件（本轮零 tracked 文件修改）。
- `dist/` 已用 `npm run build` 还原为标准生产构建（仅 `index.html` + `assets/index-*.js/css`，不含验证页）；`target/` 为构建产物（gitignored）。

`git status --short`：

```text
 M src-tauri/src/player/service.rs
?? docs/M2C3_P1_2_REVIEW_PACKAGE.md
?? docs/M2C3_P1_2_TEST_REPORT.md
?? docs/p13_validation/
?? scripts/p13_validation/
```

本轮新增未跟踪文件（P1-3 验证设施与报告）：

```text
scripts/p13_validation/seed/Cargo.toml
scripts/p13_validation/seed/Cargo.lock
scripts/p13_validation/seed/src/main.rs
scripts/p13_validation/tauri.p13.conf.json
scripts/p13_validation/vite.p13.build.config.ts
scripts/p13_validation/cdp_driver.mjs
scripts/p13_validation/diag_startup.mjs
scripts/p13_validation/web/p13.html
scripts/p13_validation/web/p13-smoke.ts
docs/p13_validation/raw/...                (主验证原始数据 + screenshots + app_logs)
docs/p13_validation/raw_dev/...            (dev 模式补充对照 + startup_diagnostic.txt)
docs/M2C3_P1_3_DESKTOP_VALIDATION_REPORT.md
```

原始数据位置汇总：

- 主验证（生产内嵌二进制）：`G:\Github-Warehouse\Lyrion\docs\p13_validation\raw\`
- 补充对照（dev 模式）：`G:\Github-Warehouse\Lyrion\docs\p13_validation\raw_dev\`
- 种子数据与分析用 DB：`G:\Github-Warehouse\Lyrion\target\p13_validation\data`（dev）与 `...\data_prod`（主验证，临时目录，可删除重建）

---

**报告结束。等待独立复审。**
