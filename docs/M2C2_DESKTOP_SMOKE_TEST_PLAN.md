# Lyrion M2-C.2 第一阶段 — 真实 Tauri 桌面端冒烟验证方案

> 阶段：M2-C.2 第一阶段（只制定方案，不修改业务代码/生产 UI）
> 适用基线：本地 `d23c79d`（业务代码与 CI 已通过的 `7b145ec` 一致）
> 关联文档：`M2C2_INDEPENDENT_REVIEW.md`、`M2C_IPC_CONTRACT.md`、`M2C_STATE_MACHINE.md`
> 环境：Windows 10/11 x64、WebView2 Runtime、真实音频输出设备

---

## 1. 当前项目是否具备真实桌面端测试条件

### 1.1 已具备的工程条件（源码/配置检查）

| 条件 | 现状 | 证据 |
| --- | --- | --- |
| Tauri 2 应用配置 | 已配置，`devUrl: http://localhost:5173`，`beforeDevCommand: npm run dev` | `src-tauri/tauri.conf.json` |
| Tauri 窗口 | 主窗口 label=`main`，1200×800，可见 | `tauri.conf.json`、`capabilities/default.json` |
| 前端 dev server | Vite，`npm run dev` | `package.json` |
| Rust 工具链 | 固定 `1.94.0`，含 rustfmt/clippy，目标 `x86_64-pc-windows-msvc` | `rust-toolchain.toml` |
| 构建/测试基线 | CI Run [50807743891](https://github.com/SorenLorn/Lyrion/actions/runs/50807743891) success（Rust + Frontend）；`src-tauri/target` 本地可构建 | CI / 本地 |
| IPC 命令 | 16 个 player Command 已注册（含 `player_set_queue`） | `src-tauri/src/lib.rs` `generate_handler!` |
| 事件权限 | `core:default` 包含 `core:event:default`（监听权限） | `capabilities/default.json`、`acl-manifests.json` |
| 数据目录 override | 支持 `LYRION_DATA_DIR` 环境变量，正常路径 `%APPDATA%\Lyrion` | `lib.rs::resolve_data_dir` |
| 前端 IPC 边界 | `src/lib/ipc.ts` 已封装全部命令与 `subscribePlayerEvents` | `ipc.ts` |

### 1.2 当前缺口（因此需要临时测试入口）

1. **生产 UI 无播放入口**：`src/app/App.tsx` 仅为 M1 外壳（显示 bootstrap 状态/计数），没有播放器控件、队列面板或事件显示。
2. **无曲库扫描/添加根的 IPC 命令**：当前只注册 `library_list_roots`、`providers_list` 等只读命令，没有触发扫描或添加曲库根的 Command；因此测试曲库必须先直接写入隔离的 SQLite。
3. **未开启 `withGlobalTauri`**：`tauri.conf.json` 未设置 `app.withGlobalTauri`，WebView2 DevTools 控制台通常没有 `window.__TAURI__` 全局对象，不能直接在控制台调用 `invoke`；实际做法是使用导入 `src/lib/ipc.ts` 的临时页面。
4. **需要真实音频输出设备**：无扬声器/耳机设备时 `player_set_queue` / `player_load` 会进入 `AUDIO_DEVICE_UNAVAILABLE`；`player:device`、`player:underrun` 事件依赖具体设备/负载，未必每次可触发。

**结论**：具备运行真实桌面应用的条件，但必须准备「隔离测试数据目录 + 预置曲库 + 临时开发测试页」；**不修改生产 UI、不提交临时测试页**。

---

## 2. 测试前准备

### 2.1 环境检查

```powershell
cd G:\Github-Warehouse\Lyrion
git status --short          # 期望干净；仅可存在本阶段未提交文档
cargo --version             # 期望 1.94.0
node --version              # 期望与 CI 一致（Node 26）
npm ci
```

确认系统有可用的输出设备（扬声器/耳机）。WebView2 Runtime 在 Windows 11 通常已内置。

### 2.2 隔离数据目录

使用 `LYRION_DATA_DIR` 指向临时目录，避免污染个人 `%APPDATA%\Lyrion`：

```powershell
$smoke = "$env:TEMP\lyrion-smoke-m2c2"
Remove-Item -Recurse -Force $smoke -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Path $smoke | Out-Null
$env:LYRION_DATA_DIR = $smoke
```

数据库文件将为 `$smoke\lyrion.db`（`Db::open_write` 自动建表/迁移），日志在 `$smoke\logs\lyrion.log`。

### 2.3 预置测试曲库（3 首可播放 + 1 首缺失文件）

**音频文件**：生成 4 个短 WAV（建议 3 秒单声道 8kHz 或 44.1kHz 正弦音，便于快速触发 `TrackEnded`）：

- `$smoke\music\track_a.wav`（3s）
- `$smoke\music\track_b.wav`（3s）
- `$smoke\music\track_c.wav`（3s）
- `$smoke\music\track_missing.wav`（先生成再删除，或仅在 DB 登记不存在的路径，用于触发 `player:error`）

可以用 PowerShell 写一个简单的 16-bit PCM WAV 生成脚本（参考 `src-tauri/tests/scan_to_db.rs` 中的 `write_wav` 字节布局）。

**写入 SQLite（不修改 Schema）**：当前没有扫描 IPC，需要一次性临时脚本（不提交到仓库，或使用 `cargo` 临时 example 后删除）调用现成 `lyrion-db` 公共 API，与 `src-tauri/tests/scan_to_db.rs` 相同模式：

```rust
// 临时脚本语义（非生产代码，验证后删除）：
// let db = lyrion_db::Db::open_write(Path::new("<$smoke>/lyrion.db"), None)?;
// let root = db.add_root("<$smoke>/music", now_ms)?;
// let outcome = RootScanOutcome { root_id: root.id, status: Completed, ..., tracks: vec![
//   ScannedTrack { id: "smoke-a", title: "Track A", file_path: ".../track_a.wav", availability: Playable, ... },
//   ScannedTrack { id: "smoke-b", ... track_b.wav ... },
//   ScannedTrack { id: "smoke-c", ... track_c.wav ... },
//   ScannedTrack { id: "smoke-missing", ..., file_path: ".../track_missing.wav", availability: Playable, ... },
// ]};
// db.apply_root_scan_outcome(&outcome, Some("smoke-scan"), now_ms)?;
```

`ScannedTrack` 必填字段可完全照抄 `src-tauri/tests/scan_to_db.rs` 中 `seeded` 对象的字段（`external_id = lyrion_core::path_key(&path)`、`action = ScanTrackAction::Added`、`availability = TrackAvailability::Playable`、`file_fingerprint` 可为任意非空字符串或 `None` 等）。验证时可用 `sqlite3` 或临时脚本查询 `SELECT id,title,file_path,availability FROM tracks` 确认 4 条记录存在。

> 说明：也可以复用 `src-tauri/tests/scan_to_db.rs` 的扫描模式对临时目录执行一次真实 `scan_root`，但需要额外处理 `lyrion-providers` 调用；上述直接 `apply_root_scan_outcome` 更可控。

### 2.4 临时开发测试页（不进入生产 UI、不提交）

利用 Vite dev server 提供独立页面，主窗口保持 Tauri 上下文（`main` label，`core:default` 权限）：

1. 在仓库根临时创建 **未跟踪** 文件（验证后删除）：
   - `smoke.html`：`<div id="app"></div><script type="module" src="/src/dev/playerSmoke.ts"></script>`
   - `src/dev/playerSmoke.ts`：只导入 `../lib/ipc`（`ipc`、`PLAYER_EVENT_NAMES`、`isStalePlaybackEvent`）与 `../lib/types`；不导入任何生产业务逻辑；在页面上渲染按钮/输出/事件日志。
2. 测试页应提供的最小能力：
   - 按钮/输入：`player_get_state`、`player_get_queue`、`player_set_queue`（输入 3 个 trackId，默认 `smoke-a,smoke-b,smoke-c`）、`player_load`、`play`、`pause`、`stop`、`seek`、`next`、`previous`、`set_repeat`（off/all/one）、`set_shuffle`、`set_volume`、`set_muted`、`list_output_devices`、`set_output_device`；
   - 「订阅 6 类事件」按钮（调用 `ipc.subscribePlayerEvents`，保存返回的 `off`）与「取消订阅」按钮（调用 `off()`）；
   - 事件日志表（事件名、时间戳、`epoch`/`requestId`/`revision`/`trackId`/`status`/`positionMs` 等）；
   - 当前状态 JSON 展示；
   - 一个 100 ms `setInterval` 计时器显示 tick 延迟（用于辅助观察 R-01 主线程阻塞，见 §3 用例 12）。
3. 启动与进入测试页：
   ```powershell
   npm run tauri dev
   ```
   待窗口打开、编译完成。在同源地址导航到临时页：在 WebView2 DevTools 控制台（debug/dev 构建可用右键 Inspect 或 F12）执行：
   ```js
   location.href = "http://localhost:5173/smoke.html"
   ```
   （或把窗口地址栏/开发流程导航到该 URL；仍在 `localhost:5173` 同源且窗口 label 为 `main`，Tauri `invoke`/`listen` 应可用。）
   - 若因 CSP 无法加载：检查控制台错误；`script-src 'self'` 允许同源模块脚本；不要修改生产 CSP。
   - 备选：在 Tauri DevTools 内用 `await import('/src/lib/ipc.ts')` 直接获得 `ipc` 调用（Vite dev 支持 TS 模块），无需创建 `smoke.html`；两种方式二选一，均不提交。
4. 验证结束后删除 `smoke.html`、`src/dev/` 临时文件并确认 `git status` 干净。

---

## 3. 测试用例（逐项执行并记录）

> 记录格式建议见 §6。每项需记录「实际观察」与证据（截图/事件表/日志/DB 查询），不得将推断写成实测。

### 用例 1：Tauri 应用正常启动

- **步骤**：隔离数据目录后执行 `npm run tauri dev`，等待主窗口打开。
- **预期**：
  - 窗口标题 `Lyrion`，页面显示 `M1 本地曲库基础设施` 与后端就绪/曲库计数（若用临时页，页面正常加载）。
  - 日志 `$smoke\logs\lyrion.log` 出现 `Lyrion host started (M2-C: audio engine and player service initialized)`；启动阶段不打开音频设备（未调用 Load 前）。
  - `player_get_state` 返回 `status: "idle"`、`epoch: 0`、`requestId: 0`、`revision: 0`、`trackId: null`、`queue.items: []`、`queue.currentIndex: null`、`volume/muted` 与默认设置一致。
- **记录**：截图、`player_get_state` JSON、启动日志片段。

### 用例 2：前端成功调用 `player_get_state`

- **步骤**：在临时页点击「get_state」；再用 `ipc.appBootstrap()` 验证 bootstrap 内 `player`/`queue` 字段。
- **预期**：返回 `PlayerStateView`（`playback` + `queue`）；字段 camelCase；`apiVersion` 正常；不抛异常。
- **记录**：返回 JSON。

### 用例 3：`player_set_queue` 建立至少三首歌曲的队列

- **步骤**：调用 `player_set_queue({ trackIds: ["smoke-a","smoke-b","smoke-c"], context: {type:"album", id:"smoke"}, startIndex: 0, autoplay: true })`。
- **预期**：
  - 返回 `PlayerStateView`：`queue.items.length === 3`、`queue.items[0].id === "smoke-a"`、`queue.currentIndex === 0`、`queue.repeat === "off"`、`queue.shuffle === false`、`queue.context.type === "album"`。
  - 播放快照：`trackId === "smoke-a"`、`status` 进入 `loading`/`ready`/`playing`（真实解码异步，`player_load` ack 表示加载已启动，最终通过 `player:state` 事件达到 `playing`）、`epoch` 递增（首次数值需记录）、`requestId` 递增（首次为 1 或按已调用命令数递增）。
  - 若音频设备可用：随后收到 `player:state`（`playing`）与 1 Hz `player:progress`；若无设备：返回/事件 `AUDIO_DEVICE_UNAVAILABLE`/`AUDIO_DEVICE_LOST`，记录为环境问题而非通过。
- **验证失败保持**：再调用 `player_set_queue({ trackIds: ["not-exist"] })`，预期返回 `NOT_FOUND`，且 `player_get_queue` 仍为 3 首、`currentIndex` 不变、`revision` 不变（源码检查支持，桌面端复核）。

### 用例 4：Load / Play / Pause / Resume / Stop

- **步骤**：
  1. `player_pause()` → 等待 `player:state`（`paused`）→ 观察 `player:progress` 停止。
  2. `player_play()`（Resume）→ 期待 `player:state`（`playing`）并恢复 `player:progress`。
  3. `player_stop()` → 期待 `player:state`（`stopped`，`positionMs` 重置为 0；队列 `currentIndex` 保留）。
  4. `player_load({ trackId: "smoke-b", autoplay: true })`（在队列内）→ 期待 `trackId: "smoke-b"`、`queue.currentIndex === 1`、队列仍 3 首。
  5. `player_load({ trackId: "smoke-missing", autoplay: true })`（队列外，且文件不存在）→ 预期命令返回 `AUDIO_SOURCE_NOT_FOUND`，收到 `player:error`，状态进入 `error`（记录 R-06/行为：队列是否被替换为单曲 `smoke-missing`）。
- **记录**：每次命令返回 JSON、事件序列（含 `epoch/requestId/revision/status`）；Play 后约 2-3 秒的 `progress` 事件。
- **额外记录（验证 D-01）**：在 `stopped`（或 `idle`）状态下调用 `player_play()`，记录实际返回（源码预期引擎返回 Ok 且状态不变，而非契约写的 `VALIDATION`）。

### 用例 5：Seek

- **步骤**：确保在播（重新 `player_load("smoke-a")` 播放）；调用 `player_seek({ positionMs: 1500 })`；再快速连续调用 `player_seek(500)`、`player_seek(2500)`（间隔 < 100 ms）。
- **预期**：
  - 每次返回快照 `positionMs` 接近目标值（真实引擎可能受解码/重采样影响；记录实际值），`epoch` 递增、`requestId` 递增。
  - 返回后立即用该快照刷新，不等下一个 progress tick；随后 1 Hz progress 从新位置继续。
  - 旧 `epoch` 的 `player:progress` 即使迟到，其 `epoch` 小于当前已见 epoch（前端过滤函数应丢弃）；记录事件表中是否观察到旧 epoch 事件及其 `epoch/requestId`（验证 R-02/R-05）。
- **记录**：各次返回、progress 序列、是否有旧 epoch 事件及字段。

### 用例 6：Next / Previous

- **步骤**：以队列 `smoke-a, smoke-b, smoke-c`、Repeat Off 播放 `smoke-a`：
  1. `player_next()` → 期待 `smoke-b`、`queue.currentIndex === 1`、`player:state` 更新。
  2. `player_next()` → 期待 `smoke-c`、`currentIndex === 2`。
  3. `player_next()` → 期待返回 `NOT_FOUND`，状态保持 `smoke-c`、`currentIndex === 2`。
  4. `player_previous()` → 期待 `smoke-b`、`currentIndex === 1`。
- **记录**：每次 `PlayerStateView` 与事件。

### 用例 7：Repeat / Shuffle

- **Repeat All**：`player_set_repeat("all")` → 回到 `smoke-c` 后 `player_next()` 期待 `smoke-a`、`currentIndex === 0`；`player_previous()` 期待 `smoke-c`。
- **Repeat One**：`player_set_repeat("one")` → `player_next()` 期待保持当前曲（重新加载当前曲，记录 `currentIndex` 不变）；**重点**：让 3 秒短曲自然播完（或 `seek` 到接近结尾），观察 `player:track-ended` 后是否自动重播当前曲（`status` 回到 `playing`，`epoch` 递增）；必要时重复 2 次确认稳定（验证 R-11）。
- **Repeat Off 自然结束自动续播**：`player_set_repeat("off")`，播放 `smoke-a`，等待 3 秒自然结束 → 期待 `player:track-ended`（`trackId: "smoke-a"`）后自动加载 `smoke-b` 并播放（`player:state` `trackId: "smoke-b"`、`queue.currentIndex === 1`）；到 `smoke-c` 播完后期待停在上 `ended`（无自动下一首）。
- **Shuffle**：队列 3 首，当前 `smoke-b`（`currentIndex` 记录为 1）：
  1. `player_set_shuffle(true)` → 返回 `QueueSnapshot`：`shuffle: true`、`items` 顺序不变、`currentIndex` 仍为 1（`items[1] === "smoke-b"`）；记录 `player:state` 的 `trackId` 未变。
  2. 连续 `player_next()` 三次遍历乱序顺序（Repeat Off 时第三次可能返回 `NOT_FOUND`；记录实际顺序与 `currentIndex`/`trackId` 对应关系）。
  3. `player_set_shuffle(false)` → `shuffle: false`、`currentIndex` 仍对应切换前的当前曲；之后 `player_next()` 按原始顺序递增（或到边界 `NOT_FOUND`）。
  4. **Shuffle + Repeat All**：开启 `repeat=all`，验证 `next` 在乱序序列上环绕遍历全部 3 首（记录顺序是否出现重复/遗漏，尤其验证 R-08 洗牌分布；可多次开关 shuffle 记录排列）。
- **记录**：每次返回的队列快照、`currentIndex` 与 `trackId`、事件序列。

### 用例 8：前端收到六类事件中的实际可触发事件

在临时页先调用「订阅 6 类事件」，然后按触发条件操作，记录事件名、载荷关键字段（`epoch/requestId/revision/trackId/status/positionMs/code/deviceId/name/countDelta`）：

| 事件 | 触发方式 | 预期载荷关键字段 | 可触发条件 |
| --- | --- | --- | --- |
| `player:state` | set_queue/load/play/pause/stop/seek/next/previous | 完整 `PlaybackStateSnapshot`（camelCase，含 `epoch/requestId/revision`） | 必可触发 |
| `player:progress` | 进入 `playing` 后等待 | `trackId/positionMs/durationMs/atUnixMs/epoch/requestId`，约 1 Hz | 必可触发（设备正常时） |
| `player:track-ended` | 3 秒短曲自然播完 | `trackId/epoch/requestId/atUnixMs` | 必可触发 |
| `player:error` | `player_load("smoke-missing")` | `code/message/retryable/details/trackId/epoch/requestId/atUnixMs` | 必可触发（缺失文件） |
| `player:device` | `list_output_devices` 后 `set_output_device` 切换到另一设备（或断开设备） | `deviceId/name/epoch/requestId/atUnixMs` | 条件触发：至少 2 个输出设备或设备切换成功 |
| `player:underrun` | 播放中制造缓冲不足（如快速连续 seek/系统负载/拖延解码） | `countDelta/epoch/requestId/atUnixMs` | 难以稳定触发；若未出现需如实记录「未观察到」，不得记为通过 |

- 同时检查：`player:state`/`progress` 的 `trackId` 与当前队列是否一致（记录 R-05 在旧 epoch 迟到时的表现）。
- 记录各事件实际到达次数与顺序；检查 `requestId` 是否与对应命令关联（连续 Load/Seek 场景）。

### 用例 9：取消订阅后不再收到对应事件

- **步骤**：订阅 6 类事件并确认开始收到 `player:state`/`progress`；调用返回的 `off()`；随后执行 `player_pause()`、`player_play()`、`player_seek(1000)`，等待 ≥ 3 秒。
- **预期**：`off()` 后临时页事件日志不再新增任何 `player:*` 记录（包括 1 Hz progress）。
- **额外（伪代码验证）**：重复调用 `off()` 两次不抛异常（幂等）；再次调用 `subscribePlayerEvents` 可重新收到事件。
- **注意（R-09）**：注册完成前无法拿到 `off()`；可尝试在页面加载时快速关闭窗口/取消来验证是否泄漏（真实桥接需要源码级测试，桌面端只能记录现象）。

### 用例 10：音量、静音设置重启后保持

- **步骤**：
  1. 调用 `player_set_volume(0.42)` → 返回快照 `volume ≈ 0.42`；`player_set_muted(true)` → `muted: true`。
  2. 调用 `settings_get()` 或查询 DB（`%LYRION_DATA_DIR%\lyrion.db` 的 `app_settings` 表 `key='settings.v1'` JSON）确认 `audio.volume ≈ 0.42`、`audio.muted = true`。
  3. 正常关闭应用（关闭窗口）并确认进程退出；重新设置同一 `LYRION_DATA_DIR` 启动 `npm run tauri dev`。
  4. 调用 `player_get_state()`、`settings_get()`、`app_bootstrap()`。
- **预期**：重启后 `settings_get().audio.volume ≈ 0.42`、`muted = true`；`player_get_state().playback.volume ≈ 0.42`、`muted = true`；`app_bootstrap` 的 `settings.audio` 一致；引擎启动音量/静音与设置一致。
- **失败回滚验证（可选，需制造持久化失败环境）**：只在能构造只读数据库/磁盘错误时验证 `player_set_volume` 返回错误且状态回滚（自动化测试已用只读库覆盖，桌面端通常不强制）。
- **记录**：操作前后 JSON、DB `settings.v1` 内容、重启前后快照。

### 用例 11：正常退出与异常情况下的退出行为

- **正常退出（播放中）**：队列播放中关闭主窗口 → 观察音频立即停止、窗口关闭、`lyrion.exe` 进程在约 1-2 秒内退出；检查日志无 `player loop did not exit within timeout; detaching` 警告。
- **正常退出（暂停/空闲）**：重复确认退出迅速、无残留进程。
- **退出时存在并发/在途命令**：在临时页连续快速触发多条命令（例如 `set_queue`/`seek`/`get_state` 轮询）同时关闭窗口 → 记录是否能在合理时间（预期远小于 6 s 玩家循环等待 + 引擎关闭）内退出、有无残留进程或警告日志；检查重启后数据库可正常打开、无损坏。
- **异常退出**：
  - 任务管理器结束进程（`Stop-Process -Name lyrion -Force` 或等价方式）模拟强杀；重启应用确认可正常启动、DB/WAL 正常、`player_get_state` 为 `idle`（M2-C 无会话恢复）。
  - （可选）关闭过程中若观察到 `player loop did not exit within timeout; detaching` 日志，记录为 R-13 风险证据。
- **验证 `AppState::drop → PlayerService::shutdown`**：通过进程退出时间、音频停止、日志警告缺失间接验证；如需直接证据，可在允许的后续阶段加临时日志（本阶段不修改代码，故只能间接观察并如实标注）。
- **记录**：每次退出时间、进程列表结果（`Get-Process lyrion`）、日志尾段、重启结果。

### 用例 12（附加，针对 R-01）：Tauri 同步命令主线程阻塞观察

- **步骤**：临时页内置 100 ms 间隔的计时器显示最大/当前间隔；播放中连续触发多条 `player_*` 命令（尤其 `player_set_queue`、`player_seek`、`player_get_state`，以及加载存在设备延迟时的 `Load`）；记录计时器延迟、UI 是否冻结、事件到达是否停顿。
- **预期（源码推断，待实测）**：由于 `src-tauri/src/lib.rs` 的 Command 为同步阻塞函数，在命令等待 PlayerService/引擎 ack 期间主线程可能被占用；若观察到明显卡顿（>100 ms 级），则为 R-01 的真实桌面证据。记录实际数据，不预设结论。

---

## 4. 验收/通过标准

本阶段桌面验证的结论必须分为四类记录：

1. **源码检查通过**（已在 `M2C2_INDEPENDENT_REVIEW.md` 记录）。
2. **自动化测试通过**（CI Run 50807743891 + 本地 19 项通过；不代表真实硬件）。
3. **真实桌面测试通过**（仅当按本文用例实际执行并观察到预期结果）：
   - 用例 1-7、9、10 全部通过（或明确标注环境不满足项，如无第二输出设备导致 `player:device` 不可测）；
   - 用例 8 中 `state/progress/track-ended/error` 必测通过，`device/underrun` 条件/难以触发项如实记录；
   - 用例 11 正常退出通过，异常退出记录行为；
   - 用例 12 记录 R-01 实测现象。
4. **尚未验证 / 未通过 / 发现的新问题**：任何未执行、因环境无法触发或失败的用例均列入，不得写成通过。

**桌面验证结束条件**：所有必测用例有实际结果与证据；发现的新问题记录到后续报告（不在验证中临时改业务代码）；删除临时测试页与测试数据后可提交验证报告；未启动 M2-D、未实现生产 UI。

---

## 5. 测试数据与路径速查

| 项目 | 路径/值 |
| --- | --- |
| 隔离数据目录 | `$env:LYRION_DATA_DIR`（例：`%TEMP%\lyrion-smoke-m2c2`） |
| SQLite | `%LYRION_DATA_DIR%\lyrion.db` |
| 日志 | `%LYRION_DATA_DIR%\logs\lyrion.log` |
| 默认真实数据目录 | `%APPDATA%\Lyrion`（`tauri.conf.json` `$DATA/Lyrion`） |
| 临时测试页 | 仓库根 `smoke.html` + `src/dev/playerSmoke.ts`（**验证后删除，不提交**） |
| 测试曲目 ID | `smoke-a`、`smoke-b`、`smoke-c`（3s WAV）、`smoke-missing`（文件不存在） |
| 启动命令 | `$env:LYRION_DATA_DIR="..." ; npm run tauri dev` |
| 进入测试页 | DevTools：`location.href = "http://localhost:5173/smoke.html"` |
| 数据库检查 | `sqlite3 "$env:LYRION_DATA_DIR\lyrion.db" "SELECT key, value_json FROM app_settings;"` |

---

## 6. 记录模板

| 用例 | 日期/环境 | 结果（通过/失败/条件未触发/未执行） | 实际观察 | 证据（截图/日志/事件表/DB） | 备注/新问题 |
| --- | --- | --- | --- | --- | --- |
| 1 启动 | | | | | |
| 2 get_state | | | | | |
| 3 set_queue | | | | | |
| 4 Load/Play/Pause/Resume/Stop | | | | | |
| 5 Seek | | | | | |
| 6 Next/Previous | | | | | |
| 7 Repeat/Shuffle | | | | | |
| 8 六类事件 | | | | | |
| 9 取消订阅 | | | | | |
| 10 持久化重启 | | | | | |
| 11 正常/异常退出 | | | | | |
| 12 主线程阻塞观察 | | | | | |

---

## 7. 风险与注意事项

1. **需要真实音频设备**：没有可用输出设备时，`load`/`set_queue` 会返回 `AUDIO_DEVICE_UNAVAILABLE`，播放相关用例无法通过；应换有扬声器/耳机的机器或说明环境限制，不得视为代码失败。
2. **`player:device` / `player:underrun` 可能不可稳定触发**：`player:device` 依赖设备切换/断开；`player:underrun` 依赖缓冲不足，普通播放不易出现。应标记为「条件触发/未观察到」而非「通过」。
3. **首次 `npm run tauri dev` 编译较慢**：属正常现象；确保 WebView2 与 MSVC 工具链存在。
4. **临时测试文件不得提交**：`smoke.html`、`src/dev/`、测试数据目录应在验证后清理；生产 UI/配置/Schema 不改动。
5. **R-01/R-02/R-03 等源码发现项**：桌面验证可提供 R-01/R-02 的实测证据，但不要在本阶段顺手修复；发现新问题记录到验证报告并交由负责人决策。
6. **退出行为需区分正常/强杀**：强杀进程不会执行 Rust Drop，不能用来否定正常 `AppState::drop → PlayerService::shutdown`；正常关闭需验证日志与进程。
7. **不得将自动化测试（假引擎）结果描述为真实硬件验证**：本方案中的真实桌面结果必须来自实际执行与观测。
