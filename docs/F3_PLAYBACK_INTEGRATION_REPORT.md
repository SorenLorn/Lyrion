# F3 — 播放器状态与传输链路接入报告

- 日期：2026-12-23
- 基线：Lyrion HEAD `495ba3b`（`feat(m2d): add player store and library read IPC (phases 1-2)`）；F1-A / F1-B / F1-C / F1-C.1 改动仍在工作区（未提交）
- 上游：Folia Major `0.8.4`，commit `20381e2ad5faa65f5effd6419c918ab10c8d1761`（见 [UPSTREAM.md](file:///G:/Github-Warehouse/Lyrion/folia/UPSTREAM.md)）
- 阶段依据：[FOLIA_FRONTEND_MIGRATION_AUDIT.md](file:///G:/Github-Warehouse/Lyrion/docs/FOLIA_FRONTEND_MIGRATION_AUDIT.md) §11 F3；前置报告 [F1A_FOLIA_FRONTEND_IMPORT_REPORT.md](file:///G:/Github-Warehouse/Lyrion/docs/F1A_FOLIA_FRONTEND_IMPORT_REPORT.md)、[F1B_LYRION_ADAPTER_REPORT.md](file:///G:/Github-Warehouse/Lyrion/docs/F1B_LYRION_ADAPTER_REPORT.md)、[F1C_TAURI_WEBVIEW_ACCEPTANCE.md](file:///G:/Github-Warehouse/Lyrion/docs/F1C_TAURI_WEBVIEW_ACCEPTANCE.md)、[F1C1_DESKTOP_INTEGRATION_FIX_REPORT.md](file:///G:/Github-Warehouse/Lyrion/docs/F1C1_DESKTOP_INTEGRATION_FIX_REPORT.md)
- 范围：把 Lyrion 既有 Rust 播放权威（`player_get_state` / `player_get_queue` / `player_*` 命令 / 六类 `player:*` 事件）接入 Folia 原版播放 UI 与 Store；**未修改** Rust 音频引擎、`src-tauri/src/player/**`、SQLite Schema、既有 IPC 命令语义；未重写/删除 Folia UI；未 commit / push。

---

## 0. 结论速览

| # | 验收项（审计 F3） | 状态 | 关键证据 |
| --- | --- | --- | --- |
| 1 | `playerAdapter` 完整映射 13 个播放命令 + 6 类事件 | **PASS** | 适配器实现 + 5 个命令/事件单测（`playerCommands.test.ts`）+ RTL 组件测试 |
| 2 | Folia `usePlaybackStore` 改为适配器驱动的派生视图 | **PASS** | `lyrionPlaybackRuntime.ts` 订阅适配器；真实 Tauri 中 UI 标题/时长/进度/图标随 Rust 状态同步 |
| 3 | 前端不再直接解码/输出音频（停用 `<audio>` / Web Audio） | **PASS** | 全部快照 `document.querySelectorAll('audio').length === 0`；包装 `AudioContext` 构造计数全程为 `0` |
| 4 | 播放/暂停/进度/Seek 由 Rust 引擎驱动，UI 一致 | **PASS** | 真实点击浮动播放键：Rust `paused 2000ms → playing 3398ms → ended 4000ms`；进度条点击 seek 到 `3100ms`；UI 图标与 `00:0x` 同步 |
| 5 | 上一首 / 下一首 / 队列切换 | **PASS** | 队列 tab 点击 `F3 Tone A` → `player_set_queue` 播放 `f3-track-1`；上一首/下一首按钮 → `f3-track-1 ↔ f3-track-2`（`requestId=25/26`） |
| 6 | 音量 / 静音 / 输出设备 / 循环 / 随机 | **PASS** | 面板滑块 `req=11`、静音 `req=12`、静音中调音量自动取消静音 `req=14`；循环 off→all→one→off；随机 qrev 7→8；设备切换到 Realtek `req=28` 并恢复 EDIFIER `req=29` |
| 7 | 旧事件/旧队列不污染；错误事件可归因与提示 | **PASS** | 适配器新鲜度过滤单测；真实缺失 WAV 触发 `AUDIO_SOURCE_NOT_FOUND` 且 UI 显示“播放出错 / audio source unavailable: …”，恢复文件后再次播放成功 |
| 8 | 不支持特性明确禁用/降级（automix / stems / EQ 预览 / 队列编辑） | **PASS（部分静态 UI）** | automix 点击无效果；EQ 对话框打开但显示“需要 WebGPU 和内置的分轨模型”；队列删除提示“Queue editing is not available with Lyrion yet”且队列不变；会话恢复跳过 |
| 9 | 既有回归（前端 + Rust）全部通过 | **PASS** | `npm test` 12 文件 / 73 用例；`typecheck`、`typecheck:folia`、`build`、`build:folia`、许可证门禁、`cargo fmt/test/clippy` 全绿 |
| 10 | 非本地/在线源、队列细粒度编辑（增删移动清空） | **NOT VERIFIED / 后续阶段** | 仅本地种子库参与验证；队列编辑按 F5 禁用；在线/歌单/FM 上下文未接入（F4/F5/F6） |
| 11 | 普通浏览器（非 Tauri）播放链路 | **NOT RE-VERIFIED** | 运行时全部入口由 `isLyrionPlaybackActive()` 守卫；`npm run build` / `build:folia` 通过；本轮未在普通 Chrome 中重新实测浏览器播放 |

真实运行环境为 Windows 11 + WebView2 的 Lyrion/Folia Tauri 调试构建；证据目录（本地，未提交）：
`C:\Users\18408\.gemini\antigravity\brain\765bbe0f-8698-4fe4-9ac7-4c0c14252292\scratch\tauri-evidence-f3\`。

---

## 1. 架构与数据流

### 1.1 目标链路

```
Folia 原版 React UI（App / FloatingPlayerControls / UnifiedPanel / Settings / Hooks）
        │  读取派生视图：usePlaybackStore、useAudioSettingsStore（仅作为 view model）
        ▼
folia/src/services/lyrionPlaybackRuntime.ts   （F3 新增：把适配器投影进 Folia Store；向前端暴露命令）
        │  订阅 snapshot 变化 / 事件；调用 playerAdapter 方法
        ▼
src/adapters/lyrion/playerAdapter.ts          （F3 扩展：命令 + 队列 + 进度外推 + 事件归一化）
        │  Tauri invoke / listen
        ▼
Lyrion Rust Commands / Events（player_get_state、player_get_queue、player_play …、player:state/progress/device/error/underrun/track-ended）
        ▼
Lyrion Core / AudioEngine / PlayerService / SQLite（既有 M2-C.3 实现，未改动）
```

关键原则：

- **单一权威**：所有播放状态、队列、音量、静音、输出设备、循环、随机都以 Rust `player_get_state` / `player_get_queue` 快照与事件为准；Folia Store 只做投影，不在前端维护第二套权威。
- **不双重发声**：Tauri 模式下 `App.tsx` 不挂载 `<audio>` deck（`audioElement = lyrionPlaybackActive ? null : <decks>`）；`usePlaybackAudioBridge` 在激活时直接跳过 `AudioContext` 创建与自动播放；automix/stem-mixer/本地音量预览/EQ 预览路径全部旁路。
- **浏览器回退保持原样**：`installLyrionFoliaBridge()` 在非 Tauri 环境返回 `null`；`isLyrionPlaybackActive()` 为假时所有 Folia 分支保持上游逻辑。
- **可回滚**：F3 全部为前端适配层 + Folia 条件旁路；不涉及 Rust/DB/IPC 契约变化。回滚前端变更即可退回 F1-B 的“只读状态 + 静态 UI”状态。

### 1.2 命令与事件映射

| Folia 语义 / 入口 | 适配器方法 | Lyrion IPC | 说明 |
| --- | --- | --- | --- |
| 启动订阅 | `playerAdapter.start()` / `subscribe()` | `player_get_state`、`player_get_queue`、`player:state` / `player:progress` / `player:device` / `player:error` / `player:underrun` / `player:track-ended` | 用 `playbackFreshness` 过滤旧 epoch/revision 事件 |
| 播放 / 暂停 / 停止 | `play()` / `pause()` / `stop()` | `player_play` / `player_pause` / `player_stop` | 命令返回快照并更新投影 |
| 进度拖拽 / 键盘 ±5s | `seek(positionMs)` | `player_seek` | 位置外推：`playing` 时用 `positionMs + (now - atUnixMs)`，钳制到 `durationMs` |
| 上一首 / 下一首 | `previous()` / `next()` | `player_previous` / `player_next` | 队列边界 `NOT_FOUND: queue empty or at boundary` 被识别为安静失败（不弹错误）；UI 在边界隐藏对应按钮 |
| 加载单曲 | `load(trackId, startMs, autoplay)` | `player_load` | 已实现并单测；Folia F3 的“点歌播放”使用整队列替换路径（见下） |
| 点歌 / 切队列 | `setQueue(trackIds, context, startIndex, autoplay)` | `player_set_queue` | Folia `playSong(song, queue)` 把本地曲目 ID（`TrackSummary.id`，经 `sourceRef.mediaId` 还原）转成 `trackIds`，保留播放顺序与起始下标 |
| 队列快照 | `getQueue()` / `refresh()` + 事件 | `player_get_queue`，`trackEnded` / `state` 切歌时补拉 | 队列 revision 单调校验，拒绝更旧队列 |
| 音量 / 静音 | `setVolume(v)` / `setMuted(m)` | `player_set_volume` / `player_set_muted` | 音量 > 0 且当前静音时，运行时先 `player_set_volume` 再 `player_set_muted(false)` 自动取消静音 |
| 输出设备 | `setOutputDevice(id)` / `listOutputDevices()` | `player_set_output_device` / `player_list_output_devices` | `default`/空字符串归一化为 `null`（系统默认） |
| 循环 / 随机 | `setRepeat(mode)` / `setShuffle(bool)` | `player_set_repeat` / `player_set_shuffle` | 循环 `off → all → one → off`；随机状态由 Rust 队列权威持有 |
| 错误归一化 | `normalizeClientError` + 连接状态保留 | 任意命令拒绝 / `player:error` | 失败返回 ApiError 契约；不把瞬态命令错误误判为连接断开 |

### 1.3 状态映射

Lyrion 九态 → Folia 三态（`mapPlaybackStatus`）：

| Lyrion `PlaybackStatus` | Folia `PlayerState` | `isLoadingToPlay` |
| --- | --- | --- |
| `playing` | `PLAYING` | `false` |
| `paused`、`ready`、`seeking` | `PAUSED` | `false` |
| `loading` | `IDLE` | `true` |
| `idle`、`stopped`、`ended`、`error` | `IDLE` | `false` |

> **关键决策**：Rust `ready` 表示解码器已装载、等待播放（不是加载中）；映射为 Folia `PAUSED`，否则 Folia 会隐藏播放键或误显示加载态。
> `ended` 映射为 `IDLE`，Folia 显示播放键与 `00:04 / 00:04`；此时点击播放或按空格由 Rust 语义决定（实测暂停在末尾后恢复会立即结束并自动切到下一首）。

其它投影：

- `usePlaybackStore`：`currentSong`（由 `snapshot.trackId` 在当前队列查表，`TrackSummary → SongResult` 复用 `mapTrackToFoliaSong` 并补 `id/localRef/sourceRef`）、`playQueue`、`playerState`、`duration`、`isLoadingToPlay`、`audioSrc = null`、`transitionDisplay = null`；曲目变化时清空 `lyrics` / `cachedCoverUrl` / 歌词行索引。
- `useAudioSettingsStore`：`volume`、`isMuted`、`loopMode`、`audioOutputDeviceId` 与 Rust 快照双向同步（写入走命令，回读靠事件/快照）。
- 位置显示与歌词时钟：`usePlaybackVisualizerBridge` 在 Tauri 模式下用 `lyrionPlaybackTimeSeconds()`（即适配器外推）驱动 `currentTime` / `lyricCurrentTime`，不依赖 `<audio>.currentTime`。

---

## 2. 代码改动清单

### 2.1 适配器侧（`src/adapters/lyrion/`）

| 文件 | 改动 |
| --- | --- |
| `playerAdapter.ts` | 重写/扩展为 F3 完整能力：`FoliaPlayerProjection` / `PlayerAdapterSnapshot`；`start/refresh/getQueue/load/play/pause/stop/seek/next/previous/setVolume/setMuted/setOutputDevice/setRepeat/setShuffle/setQueue/listOutputDevices`；`projectPlaybackPositionSeconds` 外推；切歌/`trackEnded` 时刷新队列并拒绝旧 revision；`playbackFreshness` 旧事件过滤；命令错误归一化且保留连接 |
| `playerAdapter.test.ts` | `mapPlaybackStatus("ready")` 期望更新为 `PAUSED`（F3 语义修正） |
| `playerCommands.test.ts`（新增） | 5 个单测：进度外推与钳制；13 类命令派发与快照应用；命令错误归一化/连接保持/成功后清除；切歌与 `trackEnded` 刷新队列并忽略旧队列 revision；旧进度/状态事件丢弃与错误事件映射 |
| `PlaybackControls.test.tsx`（新增） | RTL 适配器驱动控制台测试：play、pause、seek、next/previous、volume、mute、repeat、shuffle 全部落到 Lyrion 命令 |
| `capabilities.ts` | `player.transport` / `player.queue` / `player.volume_device` / `player.errors` 更新为 `supported` 并注明 F3 边界（队列细粒度编辑仍归 `library.queue_edit` unsupported / F5） |
| `featureFlags.ts` | `playerTransport: true`、`playerQueueWrite: true`（整队列替换）；其余音频特性（automix、audioEffects、replayGain、audioAnalysis 等）保持 `false` |
| `foliaBoot.ts` | 注释与导出契约更新为 F3 运行时接线；行为不变（非 Tauri 返回 `null`，Tauri 中安装 facade 并启动 `playerAdapter`） |
| `electronFacade.ts` | 仅类型断言修正（`as unknown as ElectronFacade` / `WindowWithTauri["electron"]`），满足 `typecheck:folia`；无运行时行为变化 |
| `client.test.ts` | 原 F1-B 断言 `player.transport = not-connected` 更新为 F3 能力断言（transport/queue/volume_device/errors = supported，settings.write/library.queue_edit 仍 unsupported 并抛错） |

### 2.2 Folia 侧（均登记在 `folia/UPSTREAM.md` “Modified upstream files”）

| 文件 | 改动摘要 |
| --- | --- |
| `folia/src/services/lyrionPlaybackBridge.ts`（新增） | 运行时注册表/惰性边界：`isLyrionPlaybackActive` 与 `lyrionPlay / pause / seek / next / previous / playSong / setVolume / setMuted / setRepeat / setShuffle / toggleShuffle / setOutputDevice / listOutputDevices / clearQueue / playbackView / playbackTimeSeconds`；无 Tauri 时全部惰性 |
| `folia/src/services/lyrionPlaybackRuntime.ts`（新增） | 订阅 `playerAdapter`，把投影镜像进 `usePlaybackStore` / `useAudioSettingsStore`，通过 `sayStatusResult` 展示错误与禁用提示，实现命令派发（`playSong` 走 `player_set_queue`；下一首/上一首边界安静返回 `false`；`clearQueue` 提示暂不支持） |
| `folia/src/index.tsx` | 启动时若 `installLyrionFoliaBridge()` 返回 bridge，则安装 `installLyrionPlaybackRuntime(bridge)` |
| `folia/src/App.tsx` | Tauri 模式：automix 强制禁用；`useStemMixer` 旁路；`handlePreviewVolume` 空操作；`seekMainAudio` 走 `lyrionSeek`；不渲染 `<audio>` decks（`audioElement={null}`） |
| `folia/src/components/app/presentation/buildPlayerViewFlags.ts` | 增加 `lyrionPlaybackActive`，使没有 `audioSrc` 时播放/暂停按钮仍可用 |
| `folia/src/components/app/playback/bridges/usePlaybackTransportController.ts` | `resumePlayback` / `pausePlayback` 走 `lyrionPlay()` / `lyrionPause()` |
| `folia/src/components/app/playback/bridges/usePlaybackInteractionBridge.ts` | 空格播放暂停基于 Lyrion 状态；左右方向键 ±5s 走 `lyrionSeek` |
| `folia/src/components/app/playback/bridges/usePlaybackVisualizerBridge.ts` | Lyrion 模式下 `currentTime` / 歌词时钟来自适配器外推 |
| `folia/src/components/app/playback/bridges/usePlaybackAudioBridge.ts` | Lyrion 模式下跳过 `setupAudioAnalyzer` 与本地自动播放副作用（不建 AudioContext、不 `play()`） |
| `folia/src/components/app/playback/bridges/useTransportCommandRefs.ts` | 无本地 `audioRef` 时仍允许任务栏/媒体键传输动作 |
| `folia/src/components/app/playback/start/usePlaybackQueueController.ts` | `playSong → lyrionPlaySong`；上一首/下一首 → `lyrionPrevious/Next`；随机 → Lyrion shuffle；清空 → 禁用提示 |
| `folia/src/components/app/playback/restore/useSessionRestoreController.ts` | Tauri 模式跳过 Folia IndexedDB 会话恢复（Rust 持有状态） |
| `folia/src/components/app/player-panel/createQueueMutations.ts` | Tauri 模式阻止增/删/移动/批处理队列操作并给出状态提示（F5 再接入） |
| `folia/src/stores/useAudioSettingsStore.ts` | 音量/静音/循环处理器派发 Lyrion 命令并保留本地提示 |
| `folia/src/hooks/useAudioOutputDevice.ts` | 跳过浏览器 `setSinkId`；切换设备调用 `lyrionSetOutputDevice` |
| `folia/src/hooks/useAudioOutputDevices.ts` | Tauri 模式 `isSupported = true`，设备列表来自 `lyrionListOutputDevices`，跳过 `devicechange` 订阅 |
| `folia/src/components/modal/settings/pages/AudioOutputDeviceRow.tsx` | 跳过 `navigator.mediaDevices.selectAudioOutput`，直接触发设备切换回调 |
| `folia/src/hooks/useLocalLibraryAutoScan.ts` | 跳过 FileSystemObserver 本地文件夹监听（曲库扫描归 F4/Rust） |
| `folia/src/utils/colorExtractor.ts` | `crossOrigin = "anonymous"` 小写化，修正 `typecheck:folia` 类型（运行值不变） |

> 对照上游 `G:/tmp/folia-major-audit/src` 的差异核对结果：`folia/src` 下仅上述 19 个修改文件 + 2 个新增文件，其余为逐字节拷贝。Folia 版权头、`folia/LICENSE`、`UPSTREAM.md` 补丁表均保留并更新。

---

## 3. 静态检查与单元测试

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 前端类型检查 | `npm run typecheck` | PASS |
| Folia 类型检查 | `npm run typecheck:folia` | PASS |
| 前端单测 | `npm test` | PASS：12 文件 / 73 用例（F1-C.1 时 67；新增 `playerCommands.test.ts` 5 + `PlaybackControls.test.tsx` 1） |
| 前端构建（Lyrion 壳） | `npm run build` | PASS |
| Folia 独立构建 | `npm run build:folia` | PASS（`dist-folia/`） |
| 前端许可证门禁 | `npm run license:check` | PASS：285 包（116 runtime/other，169 dev-only） |
| Rust 许可证门禁 | `node scripts/check-rust-licenses.mjs` | PASS：357 registry 包 |
| Rust 格式检查 | `cargo fmt --all -- --check` | PASS |
| Rust 工作区测试 | `cargo test --workspace` | PASS（`lyrion_lib` 53 + `lyrion_core` 13 + `lyrion_db` 23 + `lyrion_providers` 13 + 其它 crate 全部通过） |
| Rust clippy | `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| Tauri Folia 调试构建 | `npx tauri build --debug --no-bundle --config src-tauri/tauri.folia.conf.json` | PASS → `target\debug\lyrion.exe`（21:19:07 构建，随后所有真实桌面验证均使用该可执行文件） |

本轮 F3 未修改任何 Rust 文件（`git diff --name-only -- '*.rs'` 仅有 F1-C 遗留的 `src-tauri/src/lib.rs` opener 注册，F3 未触碰）。

---

## 4. 真实 Tauri / WebView2 验收

### 4.1 运行环境与种子数据

| 项 | 值 |
| --- | --- |
| OS / 屏幕 | Windows 11 专业版 10.0.26300 64 位 / 1920×1080 |
| WebView2 | `159.0.4402.72` |
| Tauri CLI | `2.13.1`；应用为 `target\debug\lyrion.exe`，通过 `src-tauri/tauri.folia.conf.json` 嵌入 `dist-folia` |
| 启动方式 | `LYRION_DATA_DIR=<scratch>\f3-data`；`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 --remote-allow-origins=*` |
| 数据种子（scratch，未提交） | `scratch\f3_seed.mjs` 创建 `f3-data\lyrion.db`：本地专辑 `F3 Test Album`、艺人 `F3 Artist`，两首 WAV：`f3-track-1`「F3 Tone A」6 秒 440 Hz（`audio\f3-tone-a.wav`）、`f3-track-2`「F3 Tone B」4 秒 660 Hz（`audio\f3-tone-b.wav`） |
| 观测方式 | 真实 WebView2 CDP（`Runtime.evaluate` 读取 DOM 与 `window.__TAURI_INTERNALS__.invoke('player_get_state'/'player_get_queue')` 原始 IPC 状态作为权威对照；`Input.dispatchMouseEvent` / `dispatchKeyEvent` 触发真实 UI 交互；`Page.captureScreenshot` 留证） |

> 说明：CDP 中的 `invoke` 仅用于**只读核对** Rust 权威状态，以及定位阶段对照 UI；所有被测动作均由真实鼠标/键盘事件或 Folia 页面内按钮点击驱动，Folia 源码中没有任何 `__TAURI_INTERNALS__` 直接调用。

### 4.2 逐项验证结果

证据文件均位于 `scratch\tauri-evidence-f3\`（JSON 记录每次操作后的 UI DOM 摘要 + Rust `player_get_state`/`player_get_queue` 快照；PNG 为对应窗口截图）。

#### A. 启动、队列投影与“无本地音频路径”

- `f3_recon.mjs` 首次读取：页面加载 `Folia`（`http://tauri.localhost/`），`player_get_queue` 返回 2 首本地曲目（`revision=3`，`currentIndex=1`），`player_get_state` 为 `ended` / `f3-track-2` / `4000ms`；UI 显示 `F3 Tone B` 与 `00:04 / 00:04`。
- 全程检查 `document.querySelectorAll('audio').length === 0`（每次快照均为 `0`）。
- 在页面内用 Proxy 包装 `window.AudioContext` / `webkitAudioContext` 计数（`window.__f3AudioCtxCount`），在后续所有播放/暂停/切歌/设备/错误测试中始终保持 `0`。
- `player-page.png`、`home-hover.png` 为播放页与首页悬浮胶囊截图。

#### B. 播放 / 暂停 / 进度 / Seek（`01-transport-evidence.json`、`02-play-pause-evidence.json`）

| 操作（真实 UI 点击/按键） | Rust `player_get_state` 观察 | UI 观察 |
| --- | --- | --- |
| 基线（上一轮 seek 后暂停） | `paused` / `f3-track-2` / `2000ms` / `req=4` / `rev=9` | `F3 Tone B`，`00:02 / 00:04`，播放图标 `play` |
| 点击播放页浮动播放键（48×48，`381,731`） | `playing` / `3398ms` / `req=5` / `rev=10` | 图标变 `pause`，进度 `00:03 / 00:04` |
| 播到曲尾（4s）后点击（竞态） | `ended` / `4000ms` / `rev=11` | `00:04 / 00:04`，图标恢复 `play` |
| 点击进度条 75% | `paused` / `3100ms` / `req=7` / `rev=13` | `00:03 / 00:04`，range 值 `3.1` |
| 点击进度条 10% | `paused` / `300ms` / `req=8` / `rev=15` | `00:00 / 00:04`，range `0.3` |
| 点击浮动播放键 | `playing` / `1078ms` / `req=9` / `rev=16` | 图标 `pause`，`00:01 / 00:04` |
| 再次点击浮动暂停键 | `paused` / `1868ms` / `req=10` / `rev=17` | 图标 `play`，`00:01 / 00:04` |

> 曲尾自动续播：首轮播放结束自动切到队列下一首（`f3-track-2` `ended 4000ms`），第二轮队列播放结束停在 `ended`；UI 标题与时长随之切换（见 `01-playing.png`、`02-paused-seek.png`、`03-playing-again.png`、`04-paused-by-ui.png`）。

#### C. 键盘交互：方向键 Seek 与空格播放/暂停（`07-transport-queue-evidence.json`）

| 操作 | Rust 观察 | 说明 |
| --- | --- | --- |
| 播放页按 `ArrowRight`（+5s，位于 `1457ms` 暂停态） | `paused` / `6000ms` / `req=20` / `rev=33` | 钳制到曲目时长 `6000ms`；UI range `6`，`00:06 / 00:06` |
| 按 `Space`（暂停于末尾） | `playing` → 立即 `ended` → 自动切曲：`playing` / `f3-track-2` / `447ms` / `req=22` / `idx=1` | 与 Rust 结束/自动续播语义一致；UI 切到 `F3 Tone B` |
| 按 `Space` 暂停 | `paused` / `f3-track-2` / `857ms` / `req=23` | 图标 `play` |
| 按 `Space` 恢复 | `playing` / `f3-track-2` / `1335ms` / `req=24` | 图标 `pause` |

#### D. 上一首 / 下一首（`07-transport-queue-evidence.json`、`08-next-prev-evidence.json`）

| 操作 | Rust 观察 | UI 观察 |
| --- | --- | --- |
| 队列末尾 `ended` 状态点击“上一首” | `playing` / `f3-track-1` / `967ms` / `req=18` / `idx=0` / `qrev=12` | 标题 `F3 Tone A`，`00:01 / 00:06`，range max `6` |
| 在 `track-1` 播放时定位到“下一首”按钮（`715,719`，`hit=true`）并点击 | `playing` / `f3-track-2` / `757ms` / `req=26` / `idx=1` / `qrev=15` | 标题 `F3 Tone B`，`00:00 / 00:04` |
| 暂停后再次在队尾点击“上一首” | `playing` / `f3-track-1` / `658ms` / `req=25` / `qrev=14` | 标题 `F3 Tone A`，`00:00 / 00:06` |

边界行为：队列处在首曲时“上一首”按钮不出现、末曲时“下一首”按钮不出现（`f3_transport_inspect.mjs` 实测底部按钮列表在 `idx=1` 时无 `下一首`），因此用户界面不会触发 `NOT_FOUND: queue empty or at boundary`；运行时对边界的安静处理由 `playerCommands.test.ts` 覆盖。

#### E. 队列 UI 点歌（`06-shuffle-playqueue-evidence.json`、`12-play-track-a.png`）

- 在 PlayerPanel → `播放列表` tab（`P` 打开面板；面板底部有 `封面 / 本地 / 控制 / 播放列表 / 音质`）点击 `F3 Tone A` 行（`988,576`，`hit=true`）。
- Rust：`playing` / `f3-track-1` / `1177ms` / `req=16` / `rev=24` / `qrev=10` / `idx=0`；UI：`00:01 / 00:06`，range max `6`。
- 说明：`playSong` 将当前播放列表映射为 `trackIds` 并调用 `player_set_queue(startIndex=0, autoplay=true)`；队列快照 revision 由 8 → 10，UI 列表保持 `F3 Tone A`、`F3 Tone B` 两行。

#### F. 音量 / 静音 / 循环 / 随机（`04-panel-controls-evidence.json`、`05-shuffle-queue-evidence.json`、`06-shuffle-playqueue-evidence.json`）

| 操作（PlayerPanel `控制` tab） | Rust 权威变化 | UI 变化 |
| --- | --- | --- |
| 拖动/点击音量滑块到约 40% | `volume 1 → 0.39`，`req=11`，`rev=18`（仍在 `paused`） | `39%`，静音/音量图标 `volume-1` |
| 点击音量图标（静音） | `muted=false → true`，`req=12`，`rev=19`；`volume` 保留 `0.39` | 显示 `0%`，图标 `volume-x` |
| 静音状态下点击滑块到约 60% | `volume 0.39 → 0.61`，随后自动 `muted=false`：`req=14`，`rev=21` | `61%`，图标 `volume-2`（自动取消静音路径生效） |
| 点击循环磁贴 | `queue.repeat`: `off → all`，UI `列表循环`；再次点击 `all → one`，UI `单曲循环`；再次点击回到 `off`，UI `关闭循环`（`qrev` 6） | 文案/aria-label 同步；无错误提示 |
| 悬浮胶囊快捷操作 `随机队列` | `queue.shuffle`: `false → true`（`qrev 7`），再点 `true → false`（`qrev 8`） | 图标状态切换 |
| 队列 tab 标题 `打乱队列` | 同样走 Lyrion shuffle 开关：`qrev 16`，`shuffle=true`；再次点击恢复 `false`（`qrev 17`） | 显示 Folia 提示“播放队列已打乱”；队列条目顺序不变（随机由 Rust 引擎在导航时应用） |
| 恢复音量 | 点击滑块到 ~99% → `volume 1`，`req=15`，`rev=22` | `100%` |

#### G. 输出设备切换（`09-output-device-evidence.json`、`16-device-realtek.png`、`17-device-restored.png`）

| 步骤 | Rust 权威变化 | UI 变化 |
| --- | --- | --- |
| 打开 设置 → `播放控制`（设置对话框由页面内“设置”按钮触发打开；顶边标题栏存在覆盖层，鼠标点击会被自绘标题栏拦截，故该入口使用 DOM click；后续组合框与选项均为真实鼠标点击） | `paused` / `f3-track-2` / `777ms` / `req=27` / `rev=45`；设备 `耳机 (EDIFIER MT6 Pro)` | 组合框显示当前声卡 |
| 打开组合框 | 无状态变化 | 选项：`系统默认`、`耳机 (EDIFIER MT6 Pro)`、`扬声器 (Realtek(R) Audio)`、`H24F8 (NVIDIA High Definition Audio)`（由 `player_list_output_devices` 实时列出本机 3 个真实设备） |
| 选择 `扬声器 (Realtek(R) Audio)` | `req=28` / `rev=47`；`outputDevice.id = wasapi:{…34cd7443…}`，name `扬声器 (Realtek(R) Audio)`；`paused` / `f3-track-2` / `777ms` 保持 | 组合框显示新设备；无 `<audio>`，无 AudioContext |
| 打开组合框并选回 `耳机 (EDIFIER MT6 Pro)` | `req=29` / `rev=49`；设备 id 恢复 `wasapi:{…2e437182…}`；曲目/位置保持 | 组合框恢复；Escape 关闭设置对话框 |

#### H. 不支持特性的禁用与降级（`04-panel-controls-evidence.json`、`10-queue-edit-blocked-evidence.json`、`18-queue-edit-blocked.png`）

| 操作 | 结果 |
| --- | --- |
| 点击 `智能过渡`（automix）磁贴 | 无效果：无对话框、无状态变化（`req=14` / `rev=21` 不变）、无报错；automix 标志 `isEnabled=false` |
| 点击 `音频效果器` 磁贴 | 仅打开 Folia 既有 EQ 对话框（UI 只读）；分轨区显示“这台设备用不了：需要 WebGPU 和内置的分轨模型”；无 `AudioContext`、无音频状态变化；Escape 关闭 |
| 队列 tab 行内“从队列中删除”（hover 后点击） | 状态提示：`Queue editing is not available with Lyrion yet`；`queue.revision=16`、items 仍为 `[f3-track-1, f3-track-2]`，未调用任何队列写命令 |
| 队列 tab `保存为歌单`、收藏等写操作 | 仍为 Folia 原版未接线状态（F5/F6 范围），本轮不宣称可用 |
| 启动时 Folia IndexedDB 会话恢复 | `useSessionRestoreController` 在 Tauri 下跳过；启动队列/状态来自 Rust 持久化 |

#### I. 播放错误提示与恢复（`11-error-recovery-evidence.json`、`19-missing-file-error.png`、`20-recovery-play.png`）

1. 在系统层把 `f3-data\audio\f3-tone-b.wav` 临时改名为 `.bak`。
2. 在面板 `播放列表` tab 点击 `F3 Tone B` 行（`988,624`，`hit=true`），触发 `playSong → player_set_queue`。
3. Rust：`status = error`，`trackId = f3-track-2`，`requestId = 30`，`revision = 50`，`error = { code: "AUDIO_SOURCE_NOT_FOUND", message: "audio source unavailable: …\\f3-tone-b.wav", retryable: false }`；`queue.revision = 19`。
4. UI：状态条出现“播放出错 / audio source unavailable: …\\f3-tone-b.wav”（运行时订阅 `lastError` 后由 `sayStatusResult` 显示）；页面存活、无崩溃、`<audio>` 数 `0`、`AudioContext` 计数 `0`、无未捕获异常。
5. 恢复文件名后，点击 `F3 Tone A` 行：Rust `playing` / `f3-track-1` / `1447ms` / `req=31` / `error=null` / `qrev=21`；UI 恢复 `F3 Tone A` 与 `00:01 / 00:06`。
6. 关闭面板并按 `Space` 暂停：Rust `paused` / `f3-track-1` / `2517ms` / `req=32` / `error=null`；UI `00:02 / 00:06`。

#### J. 最终状态（`21-final-state.png`）

- Rust：`paused` / `f3-track-1` / `2517ms` / `duration 6000ms` / `volume 1` / `muted false` / `outputDevice 耳机 (EDIFIER MT6 Pro)` / `error null`；`queue.revision = 21`，`currentIndex = 0`，`repeat = off`，`shuffle = false`，items `[f3-track-1, f3-track-2]`。
- UI：`F3 Tone A`，`00:02 / 00:06`，进度条 `2.5 / 6`，`<audio>` 数 `0`。
- 控制台尾部无未捕获异常（仅 Folia 既有歌词/Nebbia 日志；测试期间唯一错误为上述故意的缺失文件错误）。

---

## 5. 限制与未验证项（NOT VERIFIED）

1. **非本地音源**：在线平台（酷狗等）、Navidrome、歌单/FM/历史上下文均未接入；`playSong` 在 F3 仅支持本地曲库曲目（`sourceRef.kind === 'local'` / `localRef.songId`），其它来源会报 `Lyrion F3 only plays local library tracks`。属于 F4/F5/F6 范围。
2. **队列细粒度编辑**：新增/删除/移动/下一首播/清空/拖拽排序仍禁用并给出提示（`Queue editing is not available with Lyrion yet`）；当前支持整队列替换（`player_set_queue`）、上一首/下一首、循环、随机。属于 F5，需要后端新命令与审批。
3. **音频分析与效果**：automix、HiFi、ReplayGain、EQ 预览、分轨调音台、频谱可视化均未接入；Folia 歌词/进度仅由 Rust 快照外推驱动。EQ 对话框本身仍可打开（原版 UI），但不会作用于 Rust 输出；分轨区显示设备不支持提示。
4. **浏览器回退播放未实测**：所有 F3 分支由 `isLyrionPlaybackActive()`（无 Tauri 桥时为 `false`）守卫，`npm run build` 与 `npm run build:folia` 通过；但本轮未在普通 Chrome 中重新执行浏览器 `<audio>` 播放回归。按设计浏览器路径与 F1-A 一致。
5. **Rust 边界错误的本机真实调用**：`player_previous` / `player_next` 在队列边界的 `NOT_FOUND` 安静处理由 `playerCommands.test.ts` 覆盖；真实 UI 在边界隐藏按钮，未从界面直接触发该错误路径。
6. **`player_load` / `player_stop`**：适配器已实现并单测，但 Folia F3 界面未提供独立 stop 按钮，点歌走整队列替换；`player_load` 未在真实桌面点击路径中使用。
7. **`ended` 语义**：Rust `ended` 映射为 Folia `IDLE`（显示播放键，`00:04 / 00:04`）。暂停在曲尾后恢复会立即结束并按 Rust 规则推进（实测自动切到下一首）；这是引擎既有语义，F3 未改动 Rust 状态机。
8. **输出设备切换的音频听感**：设备切换实际重建了 Rust 输出后端（`requestId` 递增，设备 id 改变且状态/位置保持），但本轮未做物理听感/录音验证；只验证了命令成功、状态与设备枚举。

---

## 6. 回滚说明

- 本阶段全部为前端与文档改动，无 Rust/DB/Schema/IPC 语义变更。
- 回滚到 F1-B/F1-C.1 只读状态：
  1. 还原 `src/adapters/lyrion/playerAdapter.ts`、`capabilities.ts`、`featureFlags.ts`、`foliaBoot.ts`、`client.test.ts`、`playerAdapter.test.ts`，删除 `playerCommands.test.ts`、`PlaybackControls.test.tsx`；
  2. 还原 `folia/src` 中 F3 补丁文件并删除 `lyrionPlaybackBridge.ts`、`lyrionPlaybackRuntime.ts`（`folia/UPSTREAM.md` 表已逐项列出）；
  3. 重新 `npm run build:folia` 与 `npx tauri build --debug --no-bundle --config src-tauri/tauri.folia.conf.json`。
- 因 F3 仅通过 `installLyrionPlaybackRuntime(bridge)` 注入，移除该安装调用即可使 Tauri 应用退回 F1-B 的“只读状态 + 静态 UI”，不影响普通浏览器构建。

---

## 7. 审计 F3 验收标准对照

| 审计 F3 验收标准 | 结论 |
| --- | --- |
| Folia 原版播放器 UI/歌词/进度条由 Lyrion Rust 引擎驱动 | **PASS**：真实 Tauri 中播放页、浮动播放器、PlayerPanel、队列 tab、设置页均由 Rust 状态/事件驱动；歌词时钟走适配器位置外推 |
| 前端不再直接解码/输出音频 | **PASS**：`<audio>` 数量恒为 0，`AudioContext` 构造计数为 0；automix/stem-mixer/本地预览旁路 |
| 状态/队列/进度与 `player_get_state`/事件一致 | **PASS**：逐操作快照对照，标题/时长/图标/range/音量/循环/随机/设备均与 Rust 权威一致 |
| 无重复播放、无旧事件污染 | **PASS（单元 + 实测）**：新鲜度过滤、队列 revision 校验、错误签名去重均由单测覆盖；实测切歌/自动续播未重复推进 |
| 未支持音频特性明确禁用 | **PASS**：automix 无效、EQ 对话框只读且分轨不支持、队列编辑提示禁用、会话恢复跳过 |
| `cargo test --workspace` 与前端测试通过 | **PASS**：全部通过（见 §3） |
| 不触碰 `crates/lyrion-audio/src/stream.rs`、`src-tauri/src/player/**`、SQLite Schema、既有 IPC 语义 | **PASS**：本轮未修改任何 Rust 文件 |

---

## 8. 证据文件索引（scratch，未提交）

目录：`C:\Users\18408\.gemini\antigravity\brain\765bbe0f-8698-4fe4-9ac7-4c0c14252292\scratch\tauri-evidence-f3\`

- JSON：`01-transport-evidence.json`、`02-play-pause-evidence.json`、`03-panel-dom.json`、`04-panel-controls-evidence.json`、`05-shuffle-queue-evidence.json`、`06-shuffle-playqueue-evidence.json`、`07-transport-queue-evidence.json`、`08-next-prev-evidence.json`、`09-output-device-evidence.json`、`10-queue-edit-blocked-evidence.json`、`11-error-recovery-evidence.json`
- 截图：`home-hover.png`、`player-page.png`、`01-playing.png`、`02-paused-seek.png`、`03-playing-again.png`、`04-paused-by-ui.png`、`05-panel-open.png`、`06-after-p.png`、`07-panel-open.png`、`08-panel-open.png`、`09-panel-controls.png`、`10-queue-tab.png`、`11-shuffle-on.png`、`12-play-track-a.png`、`13-after-prev.png`、`14-after-arrow-seek.png`、`15-after-next.png`、`16-device-realtek.png`、`17-device-restored.png`、`18-queue-edit-blocked.png`、`19-missing-file-error.png`、`20-recovery-play.png`、`21-final-state.png`
- 辅助脚本（scratch）：`f3_cdp.mjs`、`f3_seed.mjs`、`f3_recon*.mjs`、`f3_transport_test.mjs`、`f3_playpause_panel.mjs`、`f3_panel_test.mjs`、`f3_shuffle_playqueue.mjs`、`f3_transport_queue_test.mjs`、`f3_next_test.mjs`、`f3_device_test.mjs`、`f3_queue_block_test.mjs`、`f3_error_test3.mjs`、`f3_final_check.mjs`
