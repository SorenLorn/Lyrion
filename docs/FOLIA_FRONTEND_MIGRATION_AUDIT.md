# Lyrion × Folia Major 原版前端迁移审计（Phase F0）

> 文档性质：只读审计报告。本阶段未修改任何业务代码、`package.json`、`Cargo.toml`、SQLite Schema、Tauri Commands/Events、Rust 音频引擎或既有报告；未执行 `git commit` / `push` / `merge`；未安装或升级依赖。
>
> 审计基线：
> - Lyrion：分支 `main`，HEAD `495ba3b1a2213f89e3fdcc1d4782f49d0103146d`（工作区干净）
> - Folia Major 上游：`https://github.com/chthollyphile/folia-major`，本机无现成副本，已克隆到独立临时目录 `G:\tmp\folia-major-audit`（未写入 Lyrion）
> - Folia 检出 commit：`20381e2ad5faa65f5effd6419c918ab10c8d1761`（2026-12-20 12:45:03 +0000，`chore(dev): 同步代码地图 [skip ci]`）
>
> 核查限制：Folia 依赖未安装，未运行其 `npm test`/`npm run build`/`tsc`；Lyrion 本轮未重跑测试，引用的是提交 `495ba3b` 前一轮本地验证结果；GitHub Actions 对 `495ba3b` 的 check-runs 查询被 GitHub API 403 限流，**未声称 CI 通过**。

---

## 1. 当前 Lyrion 状态

### 1.1 Git 与最近提交

- 分支：`main`；HEAD：`495ba3b1a2213f89e3fdcc1d4782f49d0103146d`；工作区干净（`git status --short` 无输出）。
- 最近提交：
  - `495ba3b` `feat(m2d): add player store and library read IPC (phases 1-2)`
  - `e7abb68` `docs(m2c3): close final acceptance gates and record CI errata`
  - `75eb0c7` `fix(m2c3): fix P1-07 error attribution and stabilize timing tests`
  - `20deeb5` `docs(p13): add real Tauri desktop validation report and facilities`
- M2-C.3 仍为 **CONDITIONAL PASS**，不是正式 PASS（见 `docs/M2C3_FINAL_GATE_CLOSURE_REPORT.md`）。

### 1.2 M2-D 实际完成情况（以当前 HEAD 代码为准）

- **已完成 Phase 1**：前端播放状态层
  - `src/stores/playbackFreshness.ts`：按 `docs/M2C3_DESIGN.md` §5.2 实现 6 类事件的新鲜度/合并纯函数 reducer。
  - `src/stores/playerStore.ts`：`useSyncExternalStore` store，`player_get_state` 初始化 + 6 类事件订阅，事件先于快照时缓存回放，卸载取消订阅。
  - `src/app/App.tsx`：接入 store，卸载时停止订阅。
- **已完成 Phase 2**：后端资料库只读查询 IPC
  - `crates/lyrion-core/src/types.rs`：新增 `TrackQuery` / `AlbumQuery` / `ArtistQuery` 及过滤/排序枚举（约 L392-L478）。
  - `crates/lyrion-db/src/repo_library.rs`：新增 12 个只读查询方法（`list_tracks` L125、`get_track` L213、`list_albums` L222、`get_album` L300、`list_artists` L351、`get_artist` L420、`list_album_tracks` L451、`list_artist_tracks` L494、`list_playlists` L538、`get_playlist` L553、`list_playlist_tracks` L578、`list_history` L640）。
  - `src-tauri/src/lib.rs`：注册 12 个 `library_*` 只读命令（L228-L350），宿主命令总数由 21 增至 33。
  - `src/lib/types.ts` / `src/lib/ipc.ts` / `src/test/mockIpc.ts`：补齐类型与桥接。
- **未开始**：M2-D Phase 3-7（`libraryStore` 与资料库页面、`PlayerBar`/队列 UI、`settings_update` 与设置页、根目录/扫描编排、验收收口）。`src/pages`、`src/components`、`src/features` 仍只有 `.gitkeep`。
- **本地验证（提交前一轮）**：`cargo test --workspace` 全部通过；`cargo clippy -p lyrion-core -p lyrion-db -p lyrion --all-targets -- -D warnings` 通过；`cargo fmt --check` 通过；`npm run typecheck`、`npm test`（36/36）、`npm run build` 通过。
- **CI**：`.github/workflows/ci.yml` 在 push 到 `main` / PR 时运行 Rust 与前端门禁；`495ba3b` 的 GitHub Actions 实际结果本轮未能独立核实（API 403），不描述为已通过。

### 1.3 现有 Rust Commands / Events / DTO

**已注册的 33 个 Tauri Commands**（`src-tauri/src/lib.rs`，全部 `async` + `run_blocking`）：

- 应用/设置/诊断：`app_bootstrap`（L167）、`settings_get`（L216）、`providers_list`（L352）、`diagnostics_get`（L358）
- 资料库只读：`library_list_roots`（L222）、`library_list_tracks`（L228）、`library_get_track`（L237）、`library_list_albums`（L246）、`library_get_album`（L255）、`library_list_artists`（L264）、`library_get_artist`（L273）、`library_get_album_tracks`（L282）、`library_get_artist_tracks`（L297）、`library_list_playlists`（L312）、`library_get_playlist`（L318）、`library_get_playlist_tracks`（L327）、`library_get_history`（L342）
- 播放控制：`player_get_state`（L439）、`player_get_queue`（L445）、`player_load`（L451）、`player_play`（L471）、`player_pause`（L477）、`player_stop`（L483）、`player_seek`（L489）、`player_set_volume`（L502）、`player_set_muted`（L517）、`player_set_output_device`（L526）、`player_next`（L542）、`player_previous`（L548）、`player_set_repeat`（L554）、`player_set_shuffle`（L563）、`player_set_queue`（L569）、`player_list_output_devices`（L594）

**已实现的 6 类事件**（`src-tauri/src/player/service.rs`，前端经 `src/lib/ipc.ts` 的 `PLAYER_EVENT_NAMES` L49-L56 订阅）：

| 事件 | 发射位置 | 关键载荷 |
| --- | --- | --- |
| `player:state` | `service.rs:681` | `PlaybackStateSnapshot`（含 `epoch`/`revision`/`requestId`/`errorRevision`/`error`） |
| `player:progress` | `service.rs:710` | `trackId`/`positionMs`/`durationMs`/`atUnixMs`/`epoch`/`revision`/`requestId`（1Hz 位置 tick） |
| `player:error` | `service.rs:736,850,965,987` | `code`/`message`/`trackId`/`epoch`/`revision`/`requestId` 等 |
| `player:device` | `service.rs:747` | `deviceId`/`name`/`epoch`/`revision` |
| `player:underrun` | `service.rs:757` | `countDelta`/`epoch`/`revision` |
| `player:track-ended` | `service.rs:813,869` | `trackId`/`epoch`/`revision`/`requestId` |

**DTO**：`crates/lyrion-core/src/types.rs` 已包含 `PlaybackStateSnapshot`、`QueueSnapshot`、`PlayerStateView`、`TrackSummary/TrackDetail`、`AlbumSummary/AlbumDetail`、`ArtistSummary/ArtistDetail`、`PlaylistSummary/PlaylistDetail/PlaylistTrackItem`、`HistoryEntry`、`LibraryRoot`、`ScanInfo`、`SettingValues`、`ProviderInfo`、`OutputDevice`、`BootstrapData`、`DiagnosticsData` 等。

### 1.4 当前 React 前端目录、依赖与测试/构建

- `src/` 实际只有：`main.tsx`、`app/App.tsx`（M1 壳 + playerStore 订阅）、`lib/ipc.ts`/`types.ts`、`stores/playerStore.ts`/`playbackFreshness.ts`、`styles/base.css`、`test/mockIpc.ts`，以及 `components/pages/features` 的 `.gitkeep`。
- 依赖（`package.json`）：`@tauri-apps/api`、`@tauri-apps/plugin-dialog`、`react`、`react-dom`；开发依赖 `@tauri-apps/cli`、`@testing-library/*`、`jsdom`、`typescript`、`vite`、`vitest`、`@vitejs/plugin-react`。无状态库、无路由、无 CSS 框架、无动画库。
- 构建：Vite 8 + TypeScript 7；`index.html` 单入口；`tauri.conf.json` 的 `frontendDist: "../dist"`、`devUrl: "http://localhost:5173"`。
- Tauri 配置：`src-tauri/tauri.conf.json` 配置了严格 CSP（`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: lyrion-cover: http://lyrion-cover.localhost; connect-src ipc: http://ipc.localhost; font-src 'self'; ...`）；`src-tauri/capabilities/default.json` 权限仅 `core:default` 与 `dialog:allow-open`。
- 测试：前端 Vitest 36 个测试（`src/lib/ipc.test.ts` 6、`src/stores/playbackFreshness.test.ts` 19、`src/stores/playerStore.test.ts` 8、`src/app/App.test.tsx` 3）。

---

## 2. Folia 上游版本、commit 与许可证

| 项 | 实际值 | 来源 |
| --- | --- | --- |
| 上游仓库 | `https://github.com/chthollyphile/folia-major` | 任务说明 / `package.json` |
| 检出 commit | `20381e2ad5faa65f5effd6419c918ab10c8d1761` | `git rev-parse HEAD`（临时克隆） |
| 提交时间/标题 | 2026-12-20 12:45:03 +0000，`chore(dev): 同步代码地图 [skip ci]` | `git log -1` |
| 版本 | `0.8.4` | `package.json:11` |
| 许可证 | `AGPL-3.0`（package.json 声明）；根目录 `LICENSE` 为 GNU AGPL v3 全文（34523 字节） | `package.json:12`、`LICENSE` |
| 作者 | `chthollyphile`（`package.json:6-9`）；源码中大量 `Copyright (c) 2026 chthollyphile`（如 `src/components/visualizer/hanabi/mg/*.ts:1`） | 源码 |
| 仓库规模 | 检出约 5887 个文件；`src` 下 2923 个 `.ts/.tsx`（components 1719、library 366、services 311 文件、stores 57、hooks 77、utils 217、types 24） | 本机只读统计 |
| 测试规模 | `test/` 下约 1543 个测试文件；配置 `vitest.config.ts`、`playwright.config.ts` | 本机只读统计 |
| 其他入口 | `index.html`、`stage-client.html`、`mod-export.html`、`wallpaper-input.html`、`dev-probe.html`、`qq-diag.html` | 根目录 |

---

## 3. Folia 前端结构分析

### 3.1 入口、路由与主布局

- **入口**：`index.html` → `src/index.tsx` / `src/bootstrap.tsx` → `src/App.tsx`（2998 行）。`App.tsx` 导入并编排大量控制器 hooks（L1-L190），在 L2732-L2980 渲染 `AppShell`、`Home`、`Lattice`、`SceneHost`、`PlayerPanel`、`CommandPalette`、`AppDialogs` 等。
- **无 URL 路由 / 无 react-router**：视图由 `src/stores/useAppViewStore.ts:17` 定义：`AppView = 'home' | 'player' | 'lattice'`；`view`、`isPanelOpen`、`panelTab` 均由该 store 管理（L73-L135）。`Lattice` 另有 `LatticeSource = 'queue' | 'explore'`（L20）。导航通过 `src/hooks/useAppNavigation.ts` 与 `src/components/app/navigation/createPanelNavigation.ts` 等命令式切换。
- **主布局（`src/components/app/AppShell.tsx`，324 行）**：全屏 `fixed inset-0 flex flex-col`（L215-L226）；无传统侧边栏；顶部是 Electron 自绘标题栏/窗口控制区（`usesCustomWindowChrome`、`TitlebarDragZone`、`WindowControls`、`ClickThroughMediaControls`、`ClickThroughPinButton`，L227-L310）；`audioElement` 插槽（L312）由 `App.tsx:2454` 的两个 `<audio data-playback-deck>` 提供；`children` 为页面/面板。
- **首页 / 资料库**：`src/components/app/Home.tsx` 通过 `resolveLibrarySurface('home', suiteId)`（`src/library/registry.ts`）选择资料库套件；`src/library/suites/` 有 `bravais`（151 文件）、`grid`（57）、`tui`（20）三套 UI。集合/专辑/歌手/歌单页面在 `src/library/core/collection/*` 与 `src/library/app/GridViewOverlayHost.tsx` 中实现，由 `Home` 的 `GridViewOverlayHost` 承载（`Home.tsx` 中段）。
- **播放页 / 播放器面板**：`src/components/app/PlayerPanel.tsx` 只是 `UnifiedPanel` 的包装；`src/components/UnifiedPanel.tsx:40` 定义 `PanelTab = 'cover' | 'controls' | 'queue' | 'account' | 'local' | 'navi' | 'onlineLyrics'`，L255-L269 注册 tab。tab 实现位于 `src/components/panelTab/`（`ControlsTab.tsx`、`QueueTab.tsx`、`LocalTab.tsx`、`OnlineLyricsTab.tsx`、`NaviTab.tsx`、`AccountTab.tsx`、`FmTab.tsx`、`AudioEqualizerDialog.tsx`、`ReplayGainControl.tsx`、`ThemeQuickEditor.tsx` 等）。
- **底部播放控制栏**：`src/components/floating-player/`（15 个文件，`PlayerBottomBarPositioner.tsx`、`PlayerControlSlotButton.tsx`、`CapsuleQuickActions.tsx`、`TrackTitleNavigator.tsx` 等）与 `src/components/FloatingPlayerControls.tsx`、`ProgressBar.tsx`。
- **可视化/歌词舞台**：`src/components/visualizer/` 共 724 文件、28 个模式目录（`classic`、`monet`、`pendolo`、`hanabi`、`cappella`、`nebbia`、`tempera`、`diorama`、`pixi` 等），由 `SceneHost`（`src/components/scenes/engine/SceneHost`）渲染；`src/components/scenes/` 另有 35 个场景引擎/设置文件。
- **命令面板 / 搜索**：`src/components/command-palette/`（116 文件）；搜索工作区 `src/components/app/search/SearchWorkspace.tsx`、`SearchTabs.tsx`、`SearchResultsList.tsx`、`searchSources.ts`；状态在 `src/stores/useSearchNavigationStore.ts`（29KB）。
- **设置**：`src/components/modal/SettingsModal.tsx`（26 处 `window.electron`）；页面注册在 `src/components/modal/settings/pages/index.ts`，17 个分类：`appearance`、`ai`、`player`、`home`、`playback`、`lyrics`、`localLibrary`、`sources`、`general`、`interaction`、`integration`、`storage`、`desktop`、`remote`、`graphics`、`mods`、`developer`。
- **弹窗/通知/浮层**：`src/components/modal/`（195 文件，含 `UserGuideModal`、`ReleaseNotesDialog`、`LegacyModelsPrompt`、`LyricFilterSettingsModal`、`LyricsTimelineModal`、`ThemePark` 等）；`src/components/app/overlays/`、`src/components/app/dialogs/`、`src/components/ponder/`（155 文件）、`src/components/scratchpad/`、`src/components/song-notes/`；状态消息由 `src/stores/useStatusMessageStore.ts`（17KB）管理。
- **其它独立窗口/模式**：`src/components/remote/`（远程遥控窗口，32 文件）、`src/components/login/`（登录）、`src/components/hifi/`（HiFi/mpv 信号路径）、`src/components/systemMediaControls/`（SMTC）、`src/components/wall/`（墙工具）、`src/components/app/lattice/`（歌词墙/可视化）、`src/components/app/stage/`（Stage 模式）、`src/components/obs/`、`src/components/perfCheck/`。
- **动画/视觉依赖**：`framer-motion` 在 233 个文件导入；`lucide-react` 399 个；`pixi.js` 87 个；`three` 63 个；`animejs` 3 个；`@paper-design/shaders-react` 3 个；`@react-three/fiber` 4 个。CSS 由 `src/index.css`、各组件 CSS 与 Tailwind v4（`tailwind.config.js`、`postcss.config.js`）组成。

### 3.2 Store、hooks 与共享类型

- **Zustand Store**：`src/stores/` 57 个文件，154 个文件导入 `zustand`。核心：
  - `usePlaybackStore.ts`（241 行）：`currentSong`、`audioSrc`、`lyrics`、`duration`、`playerState`（`IDLE/PLAYING/PAUSED`，见 `src/types.ts:1390-1394`）、`playQueue`、`activePlaybackContext`、`replayGain*`、`playbackRoute`（`web`/`hifi`）、`transitionDisplay` 等；注释明确“raw vs display”两层，显示层用 selector（L18-L34、L201-L241）。
  - `useAppViewStore.ts`（视图/面板）、`useAudioSettingsStore.ts`（30KB，音量/静音/循环/输出设备/EQ/缓存/队列行为等，持久化在 localStorage，L2-L5、L169-L233）、`useDesktopSettingsStore.ts`（33KB，桌面/窗口/托盘/远程/更新设置，L307-L386 调用 `window.electron.saveSettings`）、`usePlayerChromeSettingsStore.ts`、`useThemeSettingsStore.ts`、`useLyricSettingsStore.ts`、`useTypographySettingsStore.ts`、`useVisualizerSettingsStore.ts`、`useSearchNavigationStore.ts`、`useFoliaPlaylistsStore.ts` 等。
  - 逐帧/高频值不放 store：`src/stores/motionSignals.ts` 导出 `currentTime` 等 MotionValue（`usePlaybackStore.ts:31-33`）。
- **Hooks**：`src/hooks/` 77 个文件，覆盖导航、媒体会话、主题、播放器布局、本地库、歌词/字体、快捷键、视频导出等。
- **共享类型**：`src/types.ts`（约 1600+ 行，含 `LyricData`/`Line`/`Word`/`Syllable`、`SongResult`/`UnifiedSong`、`LocalSong`、`PlayerState`、`SettingValues` 对应物、`PlaybackContext` 等）；`src/types/` 24 个文件（localLibrary、localCover、remoteControl、hifi、onlineMusic 等）。

### 3.3 可直接保留 vs 依赖 Electron/原后端

| 类别 | 判定 | 依据 |
| --- | --- | --- |
| 展示组件、CSS、Framer Motion 动画、设置弹窗、命令面板、面板外壳、搜索 UI | **可直接保留（高）** | `src/components` 1719 个 TS/TSX 文件中仅 52 个引用 `window.electron`；组件大量只读 Zustand store |
| 28 套可视化与场景引擎 | **视觉层可保留，音频响应受限** | 724 个文件；`usePlaybackVisualizerBridge.ts:257-290` 依赖 `AnalyserNode.getByteFrequencyData` 驱动频谱/节拍 |
| 歌词渲染与排版 | **视觉层可保留，数据层需替换** | `src/utils/lyrics/` 81 文件 + `src/workers/lyricsParser.worker.ts`；输入来自 `LyricData`（`createLyricsSetter.ts:58-100`） |
| 资料库 UI（bravais/grid/tui、集合/专辑/歌手页面） | **UI 可保留，数据源需替换** | `src/library` 366 个 TS/TSX 中仅 5 个引用 `window.electron`、5 个引用 db/dexie；数据入口在 `useLibraryPlaybackController.ts:257,297,346` 与 `useLocalLibraryCatalog.ts:38` |
| 播放状态/传输/队列控制器 | **需要适配替换** | `usePlaybackStore` 被 90 个组件文件读取；`usePlaybackQueueController.ts` 106KB、`useLibraryPlaybackController.ts` 100KB、`usePlaybackAudioBridge.ts` 22KB 承担原播放状态机 |
| 本地文件访问、导入/扫描、本地音频 blob、封面/缓存 | **需要替换** | `localMusicService.ts`（1887 行）使用 `FileSystemDirectoryHandle`、`showDirectoryPicker`（L310、L1993）、`createObjectURL`、`Dexie/IndexedDB`；`appDatabase.ts:27-37` |
| Electron 窗口/托盘/快捷键/系统媒体/远程/Stage/OBS/壁纸/导出/更新/Mods/AI | **需要替换或暂时禁用** | 集中在 `window.electron`（115 文件）、`electron/main.cjs`（7623 行、110 个 `ipcMain` 注册）、`electron/preload.cjs`（567 行） |
| 在线 Provider / Navidrome / 在线歌词 / AI 主题 | **暂时无法迁移（除非新增后端）** | `src/services/onlineMusic/providerRegistry.ts:19` 内置源 `netease/kugou/qq/bodian/ytm/spotify/appleMusic/fnmusic/lxmusic`；Lyrion 仅本地 Provider |

---

## 4. Electron / Node API 调用清单

### 4.1 总览

- **渲染进程（`src/`）**：
  - `window.electron`：371 处、115 个文件；`window.api`：0；`contextBridge`：0；直接 `ipcRenderer`：仅注释提及（`src/services/aiText.ts:151`、`src/components/command-palette/surfaces/LyricSegmentationSurfaceView.tsx:121`）。
  - Node 模块 `node:fs` / `fs` / `path` / `os` / `electron-store`：`src/` 下 **0 处**（只读全文搜索）。Node/Electron 主进程能力全部通过 `window.electron` 或浏览器 API（File System Access、IndexedDB、Web Audio、fetch）完成。
- **Preload（`electron/preload.cjs`）**：L1 `require('electron')`，L3 `contextBridge.exposeInMainWorld('electron', {...})`；258 处 `ipcRenderer.invoke/send/on`，暴露约 100+ 方法（含 `mods`、`hifi` 子对象）。
- **Electron 主进程（`electron/main.cjs` 7623 行 + `electron/` 子目录）**：`require('electron')`（L1）、`electron-store`（L10、L293）、`ipcMain.handle/on` 110 处；子目录规模：`modSystem` 32 文件、`hifi` 14、`wallpaper` 10、`analysis` 7、`acoustics` 3、`alphaExport` 4、`transcode` 4、`systemMediaControls` 4、`debug` 5、`ai` 4、`netease`/`qq`/`scenes` 各 1。

### 4.2 调用清单（按功能）

| # | 能力/API | 源文件与行号 | 实际用途 | 所属功能 | 是否阻碍 Tauri 迁移 | 建议替换方式 |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | `window.electron` 全局桥（`contextBridge`） | `electron/preload.cjs:3-567`；渲染侧 115 文件（如 `App.tsx:286`） | 所有桌面能力的统一入口；`isElectronWindow = Boolean(window.electron)`（`App.tsx:286`） | 全局 | **是（基础）** | 在 Tauri 侧提供兼容 facade（只映射已支持能力，未支持方法不暴露）；不要让前端直接 import Node/Tauri 原生 API |
| 2 | `ipcRenderer.invoke/send/on` | `preload.cjs:11-566`（258 处）；`main.cjs` 110 个 handler | 主进程 RPC/事件 | 全局 | 是 | 全部经 `src/adapters/lyrion/` 映射到 Lyrion Commands/Events；无对应能力的先禁用 |
| 3 | 设置持久化 `getSettings`/`saveSettings` | `preload.cjs:116-117`；`useDesktopSettingsStore.ts:307-386`；`SettingsModal.tsx:609-652`；`buildSettingsDialogModel.ts` | Electron 主进程 electron-store 读写桌面设置 | 设置/桌面 | 是（非播放） | 核心设置走 Lyrion `settings_get` + 未来 `settings_update`；UI-only 偏好可留 localStorage；桌面专用键在 facade 中降级/不暴露 |
| 4 | 窗口控制：最小化/最大化/全屏/关闭/置顶/透明/点击穿透/圆角/红绿灯 | `preload.cjs:232-272`；`WindowControls.tsx:26`；`AppShell.tsx:107-223`；`App.tsx:1694-1728,2751-2753`；`useElectronWindowChrome.ts` | 自绘标题栏、无边框窗口、点击穿透、透明播放窗口 | 窗口/外观 | 是 | 用 Tauri window API + 权限实现；Lyrion 当前 capabilities 仅 `core:default` + `dialog:allow-open`，需新增权限并注意 P2-07（`getCurrentWindow().close()` 曾被 ACL 拒绝）；F1/F2 可先隐藏标题栏/按钮或使用系统标题栏 |
| 5 | 托盘、任务栏缩略图、全局快捷键、显示休眠阻止、声音输入暂停 | `preload.cjs:180-186,311-323`；`useGlobalShortcuts.ts:27,57,76`；`useElectronDisplaySleepBlocker.ts`；`useElectronPlaybackBridge.ts:437-471,476-504` | 托盘菜单、任务栏播放控制、全局快捷键、系统事件 | 桌面集成 | 是 | F1-F5 默认禁用/隐藏；后续用 Tauri 插件（tray/global-shortcut）或 Rust 实现，需依赖审批 |
| 6 | 系统媒体控制（SMTC/MPRIS/MediaSession） | `useNativeSmtc.ts:28-29`；`useHifiMpris.ts`；`useMediaSessionBridge.ts:41-...` | Windows SMTC、Linux MPRIS、浏览器 MediaSession 元数据/控制 | 系统媒体 | 部分（MediaSession 可在 WebView 用，SMTC/MPRIS 需后端） | MediaSession 适配器映射到 Lyrion 命令；SMTC/MPRIS 后续 Rust/Tauri 实现或禁用 |
| 7 | 远程遥控窗口 | `preload.cjs:324-354`；`useElectronPlaybackBridge.ts:529-570,605-724`；`src/components/remote/*` | 第二窗口遥控播放/队列/歌词 | 远程控制 | 是（高级功能） | 后续 Tauri 多窗口 + Lyrion 状态/命令；F1-F5 禁用 |
| 8 | Stage 模式 / 外部播放器 / 歌词 API / OBS Browser Source | `preload.cjs:273-286,374-418`；`useStagePlaybackController.ts:1112-1251`；`useLyricApiPublisher.ts`；`useObsBrowserSourcePublisher.ts` | 舞台模式、OBS 浏览器源、歌词 HTTP 发布、外部播放 | 直播/外部集成 | 是（高级） | 暂不迁移/隐藏；后续按需 Rust HTTP server/插件实现 |
| 9 | Discord Presence | `preload.cjs:287-305`；`useElectronPlaybackBridge.ts:389-397,574-583` | 发布当前播放到 Discord | 桌面集成 | 是（可选） | 禁用或后续 Rust 实现 |
| 10 | 本地文件/目录选择：`webUtils.getPathForFile` | `preload.cjs:4-8`；`ModsWorkbench.tsx:243` | 拖入 Mod zip 取真实路径 | Mods | 是（仅 Mods） | F1-F6 禁用 Mods；文件选择改走 Tauri dialog + Rust |
| 11 | 本地目录访问：File System Access API | `localMusicService.ts:309-310,1992-1993`（`showDirectoryPicker`）；`localMusicService.ts:1662-1690`（`getAudioFromLocalSong`）；`localLibraryAutoScan.ts:232-237`（`FileSystemObserver`）；`localMusicAvailability.ts:18` | 用户选目录、遍历文件、读元数据/歌词/封面、blob URL 播放、自动监听 | 本地资料库/播放 | **是（核心）** | 禁止前端直接读文件；改为 Lyrion Rust 扫描（`lyrion-providers::scan_root` + DB）与 `player_load`/`player_set_queue`；前端只收 TrackSummary/DTO；`showDirectoryPicker` 可能在某些 WebView 不可用，且违反“Rust 唯一权威”约束 |
| 12 | 本地文件读取（renderer） | `localMusicService.ts:688,1174,1667`（`fileHandle.getFile()`）；`workers/metadataParser.worker.ts:1`（`music-metadata` 解析） | 读取音频/嵌入标签/歌词/封面、计算时长 | 本地资料库 | 是 | 元数据解析留在 Rust（`lyrion-providers` 已用 `lofty`）；前端不再读文件 |
| 13 | IndexedDB / Dexie 数据库 | `src/services/appDatabase.ts:27-137`（`KineticPlayerDB`：`session/api_cache/user_cache/media_cache/metadata_cache/local_music/theme_registry/local_library_entities/local_library_assignments/local_cover_assets`）；`src/services/db.ts`（读写入口）；`localCoverBinaryStore.ts`、`foliaPlaylistStorage.ts` | 本地曲库、实体、封面、缓存、会话、主题、歌单 | 数据层 | **是（权威数据冲突）** | 权威曲库/歌单/历史/歌词迁移到 Lyrion SQLite + IPC；前端 IndexedDB 仅保留纯 UI 缓存/设置（如允许），不得形成第二套权威曲库 |
| 14 | 音频播放：`<audio>` 双 deck + Web Audio | `App.tsx:2454-2720`（`<audio>` L2455，`onPlay/onTimeUpdate/onEnded` 等）；`usePlaybackAudioBridge.ts:179-191`（`AudioContext`、`createAnalyser`）、L384（`audio.play()`）；`usePlaybackTransportController.ts:88,236,295`；`audioOutputSink.ts:15-30`（`setSinkId`） | 播放/暂停/seek/进度/音量/输出设备/EQ/ReplayGain/automix | 播放核心 | **是（最大架构差异）** | 改为 Lyrion `player_*` 命令 + `player:*` 事件；不再由前端 `<audio>` 或 Web Audio 播放；保留 Folia UI/store 作为视图层，由适配器写入 |
| 15 | 本地音频 blob URL | `songAudioSource.ts:34-48`；`localMusicService.ts:1662-1690`；`playbackBlobUrls.ts` | 将本地 File 变为 `blob:` URL 给 `<audio>` | 播放核心 | 是 | Lyrion `player_load(trackId)`/`player_set_queue(trackIds)` 由 Rust 解析 `tracks.file_path`；前端不接触路径/文件 |
| 16 | 可视化音频分析（AnalyserNode） | `usePlaybackVisualizerBridge.ts:257-290`（`getByteFrequencyData` → `audioBands`）；`usePlaybackAudioBridge.ts:191` | 频谱/节拍/低中高音驱动 28 套可视化 | 视觉效果 | **是（阻塞音频响应可视化）** | 需要 Lyrion 后端新增 PCM/FFT 音频 tap 事件（新 IPC，需审批/设计），或 F3-F6 先以时间/歌词驱动、频谱降级为 idle；不得在前端偷偷保留第二套播放来喂 analyser |
| 17 | 音频缓存/封面缓存/本地封面资产 | `preload.cjs:191-224`；`audioCache.ts`；`binaryAssetStore.ts`；`db.ts:47-54,147-153,167-173`；`localCoverBinaryStore.ts`；`localCoverAssetUrl.ts` | 缓存下载音频/封面、本地封面存取、缓存统计/清理 | 缓存/封面 | 是 | Lyrion 已有 `cover_assets` 表与 `tracks.cover_key`，但当前无封面协议/命令；需新增 `lyrion-cover` 协议或命令；音频缓存对本地曲库可不需要，在线缓存后续再做 |
| 18 | 歌词获取/代理/AI 分段 | `preload.cjs:225-229`；`lyricProxy.ts:42-43`；`services/lyricFallback/*`；`aiText.ts:79,116,160,176-193`；`electron/lyricApi.cjs`、`ai/*` | 在线歌词代理、AI 主题/分词/连接测试 | 歌词/AI | 是 | F1-F5 禁用在线歌词/AI；本地歌词读取迁移到 Rust 命令；Folia 解析/渲染可保留（需数据源） |
| 19 | 在线音乐 Provider / 登录 | `src/services/onlineMusic/providerRegistry.ts:19`（9 个内置源）；`services/onlineMusic/omni.ts`；`electron/netease`、`electron/qq`、`loginBackendIpc.cjs`；`providerRegistry.ts` 等 | 搜索/播放/登录/歌单/歌词/封面 | 在线音乐 | 是（范围外） | Lyrion 当前仅 `local` Provider（`crates/lyrion-providers/src/lib.rs:4`）；F1-F6 隐藏/禁用在线源；后续单独设计 Rust Provider |
| 20 | Mods 系统 | `preload.cjs:420-508`；`src/mods/*`；`electron/modSystem/*`（32 文件） | 加载 Mod、RPC、存储、市场、文件选择 | 插件系统 | 是（范围外） | 明确不在 F1-F6；UI 入口隐藏/禁用 |
| 21 | HiFi（mpv）引擎 | `preload.cjs:509-566`；`services/hifi/hifiEngine.ts:39`；`components/hifi/*`；`electron/hifi/*`（14 文件） | 通过主进程 mpv 播放、HiFi 信号路径/设备 | HiFi | 是 | F1-F6 禁用 HiFi 路由；Lyrion 音频引擎为 cpal/symphonia；HiFi 作为后续独立需求 |
| 22 | 自动混音/分轨/节拍/场景声学 | `preload.cjs:11-53`；`services/analysis/*`；`services/automix/*`；`services/stemMixer/*`；`electron/analysis/*`；`electron/acoustics/*` | BeatThis/htdemucs/Strokes 模型、stem 分离、房间声学 | 高级播放/可视化 | 是（范围外） | 禁用；Lyrion 无对应能力/模型/GPU 管线 |
| 23 | 视频导出/Alpha 导出/壁纸/桌面歌词 | `preload.cjs:118-142,160-179,355-373`；`electron/alphaExport`、`wallpaper`、`videoExport*` | 透明/MP4 导出、壁纸模式、桌面歌词输入窗 | 高级/桌面 | 是 | 禁用/隐藏；后续按需 Rust/FFmpeg |
| 24 | 更新机制 | `preload.cjs:194-205`；`SettingsModal.tsx:510-534,635-652`；`useUpdateIndicator.ts`；`electron-updater` | 检查/下载/安装更新 | 桌面发布 | 是 | Tauri updater 未配置；F1-F6 禁用或后续 Tauri updater |
| 25 | 外部链接 | `preload.cjs:198`；`utils/system/outsideLink.ts` | 打开浏览器链接 | 桌面集成 | 否（小） | Tauri opener/plugin 或 Rust command；注意 URL 白名单校验（上游有 `externalUrlPolicy.cjs`） |
| 26 | 文件选择（视频层/字体/封面） | `videoLayerFile.ts:17-45`（`showOpenFilePicker`）；`FontPicker.tsx:302`（`<input type=file>`） | 导入用户字体/图层图片 | 视觉资产 | 部分 | 纯 UI 资产可由浏览器 File API 读取为内存数据（不写盘），或后续后端存储；不涉及权威曲库 |
| 27 | 网络请求（renderer fetch） | 41 个文件含 `fetch(`；`services/onlineMusic/*`、`prefetchService.ts`、`analysis/*`、`lyricFallback/*`、`syncClient.ts` 等 | 在线音频/歌词/元数据/模型/同步 | 在线/同步 | 是（范围外） | Lyrion 当前 CSP `connect-src` 仅 `ipc: http://ipc.localhost`，外部 fetch 会被拦截；在线能力后续由 Rust Provider 代理，前端不直连 |
| 28 | 浏览器通知/Service Worker/PWA | 未发现 `new Notification`；`vite-plugin-pwa`、`public/folia-cover-sw.js`、`public/runtime-config.js` | 离线缓存/封面 Service Worker/运行时配置 | 构建/离线 | 部分 | Tauri 构建建议关闭 PWA/Service Worker（避免与 `tauri://`/CSP 冲突）；Folia 的通知主要是应用内 `useStatusMessageStore` toast |

### 4.3 Node/Electron 侧功能规模（需替换或裁剪）

- `electron/main.cjs`：应用生命周期、单实例、窗口、托盘、`electron-store`、全局快捷键、协议注册、更新、安全策略、`firstParty` IPC 白名单等。
- 原生/二进制依赖：`koffi`（FFI）、`@lox-audioserver/node-librespot`（可选）、`ffmpeg`、`windowtolayer`、wallpaper helper、Steam Audio、MNN/模型、`@koromix/koffi`；这些不属于 React 前端，迁移时应视为后端/桌面集成缺口。

---

## 5. 依赖审计结果

### 5.1 实际导入统计（`src/` 内）

| 依赖 | 类别 | 实际导入文件数 | 用途/备注 |
| --- | --- | --- | --- |
| `react` / `react-dom` | A | 1079 / 23 | 核心 UI |
| `zustand` | A | 154 | 状态 store |
| `framer-motion` | A | 233 | 动画/布局过渡 |
| `lucide-react` | A | 399 | 图标（ISC） |
| `i18next` / `react-i18next` | A | 40 / 420 | 国际化 |
| `react-window` | A | 27 | 虚拟列表 |
| `react-colorful` | A | 2 | 颜色选择器 |
| `pixi.js` | A | 87 | 可视化渲染（MIT） |
| `three` | A | 63 | 3D 可视化（MIT） |
| `@react-three/fiber` | A | 4 | React Three 集成（MIT） |
| `twgl.js` | A | 1 | WebGL 辅助（MIT） |
| `animejs` | A | 3 | 动画（MIT） |
| `@paper-design/shaders-react` | A | 3 | 着色器背景（Apache-2.0） |
| `@chenglou/pretext` | A | 19 | 文本排版（MIT） |
| `@applemusic-like-lyrics/ttml` | A（许可证需纳入合规） | 2 | TTML 歌词解析（**AGPL-3.0-only**） |
| `@xmldom/xmldom` | A | 1 | XML 解析（MIT） |
| `blueimp-md5` | A | 2 | 哈希（MIT） |
| `budoux` | A | 1 | 断句（Apache-2.0） |
| `buffer` | A | 1 | 浏览器 Buffer polyfill（MIT） |
| `fflate` | A | 4 | 压缩（MIT） |
| `file-type` | A | 1 | 文件类型识别（MIT） |
| `music-metadata` | A/B（worker） | 2 | 本地元数据/歌词标签解析（MIT；仅 `workers/metadataParser.worker.ts`、`services/hifi/sourceSpec.ts`） |
| `opencc-js` | A | 1 | 繁简转换（MIT AND Apache-2.0） |
| `wanakana` | A | 1 | 假名处理（MIT） |
| `pinyin-pro` | B（构建期） | 0（`dev/pinyin/pinyinTerms.mjs:1`） | Vite 插件生成拼音命令数据，不进运行时 |
| `dexie` | C（需替换权威数据层） | 7 | IndexedDB 本地库/缓存（Apache-2.0） |
| `electron` | C（仅 dev/类型） | 0（`src/` 无 import） | 桌面运行时；Tauri 构建移除 |
| `electron-store` / `electron-updater` | C（主进程） | 0（`src/`） | Electron 主进程专用，Tauri 替换/禁用 |
| `@google/genai`、`axios`、`youtubei.js`、`googlevideo`、`bgutils-js`、`@xhayper/discord-rpc`、`@yakult-green-tea/qq-music-api`、`bodian-music-api`、`kugoumusicapi`、`ws`、`busboy`、`koffi` | D/C（主进程/在线） | 0（`src/` 直接 import；由主进程或 web API 使用） | 在线源、Discord、网络/原生 FFI；Lyrion 当前不支持，F1-F6 不引入运行时路径；其中 `bodian-music-api` 为 AGPL-3.0 |
| `vite`、`@vitejs/plugin-react`、`typescript`、`vitest`、`@playwright/test`、`tailwindcss`、`@tailwindcss/postcss`、`postcss`、`autoprefixer`、`rolldown`、`jsdom`、`fake-indexeddb`、`concurrently`、`cross-env`、`wait-on`、`electron-builder`、`@electron/asar` | B（开发/构建） | — | 构建/测试工具；Folia 的 Vite 配置还依赖 `dev/` 下自定义插件 |

### 5.2 分类结论

- **A. 可直接保留（运行时前端）**：React/React DOM、Zustand、Framer Motion、lucide-react、i18next/react-i18next、react-window、react-colorful、pixi.js、three、@react-three/fiber、twgl.js、animejs、@paper-design/shaders-react、@chenglou/pretext、@applemusic-like-lyrics/ttml、@xmldom/xmldom、blueimp-md5、budoux、buffer、fflate、file-type、music-metadata（如保留浏览器侧解析）、opencc-js、wanakana。
- **B. 需要配置或适配**：Tailwind v4/PostCSS、Folia 的 `vite.config.ts` 自定义插件（`dev/pinyin`、`dev/i18n`、`dev/sources`、`dev/icuFolia`、`dev/nebbia`、`dev/lyricRelay`、`dev/build/*`）、多 HTML 入口、`@` 别名、`__APP_VERSION__` 等 define、`vite-plugin-pwa`（Tauri 下建议关闭）、`index.html` 的 CDN importmap（与 Lyrion CSP `script-src 'self'` 冲突，需移除/改为打包）、`public/runtime-config.js`、`pinyin-pro`（构建期）、Folia 的字体/图标生成插件。
- **C. 需要替换**：`dexie`/IndexedDB 权威曲库与封面/歌词缓存；`window.electron` 全部桌面 API；`<audio>` + Web Audio 播放链路；`music-metadata` 浏览器 worker（若改为 Rust 解析）；在线 Provider/代理/登录；`electron`/`electron-store`/`electron-updater`/主进程依赖；PWA Service Worker（Tauri 下）。
- **D. 暂时无法迁移（需后端/桌面能力或明确禁用）**：在线音乐源（9 个内置 + Mods 源）、Navidrome 流媒体、HiFi mpv、automix/分轨/节拍模型、Steam Audio 场景声学、Mods 系统、AI 主题/歌词分词、OBS/Stage/远程窗口/壁纸/桌面歌词/视频导出、Discord、SMTC/MPRIS、托盘/全局快捷键、自动更新、音频 analyser 频谱（需后端音频 tap）。
- **E. 需要进一步确认**：`@applemusic-like-lyrics/ttml`（AGPL-3.0-only）与 `bodian-music-api`（AGPL-3.0）在 Lyrion 合规策略下是否纳入；`@react-three/drei` / `@react-three/postprocessing` 声明但 `src/` 未直接 import（可能由场景/动态加载或残留，需构建时确认）；`music-metadata` 是否随 Rust 扫描替代而移除；`dexie` 是否仅保留 UI 缓存；Folia 自带 `img/`（11.3MB 预览图）、`assets/`（占位封面）、`src` 内 `.png` 25 个/`.fpx` 1 个、`public/icon.svg` 等素材的版权/署名；`dev/` 插件的生成物是否可脱离 Node 构建脚本预生成。

### 5.3 许可证兼容性（依赖层）

- 从 `package-lock.json`（lockfileVersion 3，1159 个 packages）读取直接依赖许可证：多数为 MIT / Apache-2.0 / ISC；需特别关注：
  - `@applemusic-like-lyrics/ttml@1.0.1`：`AGPL-3.0-only`
  - `bodian-music-api@0.1.2`：`AGPL-3.0`
  - `opencc-js@1.4.2`：`MIT AND Apache-2.0`
  - `budoux@0.9.3`、`dexie@4.4.6`、`fake-indexeddb@6.2.5`、`typescript@7.0.2`、`@paper-design/shaders*`：Apache-2.0
  - `lucide-react`：ISC
- 源码内还有第三方代码片段/资源声明：`src/components/visualizer/backgrounds/nomand/ascii/asciiGlyphAtlas.ts:2`、`livingAscii.LICENSE.txt`（MIT，Copyright (c) 2026 Yusen）；`nebbiaRaindrop.LICENSE.txt`；`src/components/app/overlays/now-playing-toast/pulsingBorderProgressShader.ts:6`（Paper，Apache-2.0）；`build/steamAudio.LICENSE.md`、`build/strokesModels.LICENSE.md`、`dev/icuFolia/jieba/LICENSE`；`mods/visualizer52hz/vendor/PIXI-LICENSE`。迁移时必须原样保留这些声明，不并入 Lyrion 的 MIT 声明。

---

## 6. Folia → Lyrion 接口映射矩阵

> Lyrion 侧只列**实际存在**的命令/事件/方法（来源 `src-tauri/src/lib.rs`、`src-tauri/src/player/service.rs`、`crates/lyrion-db/src/repo_library.rs`、`src/lib/ipc.ts`）；未实现的标为“缺失/未实现”。

| Folia 原接口/能力 | Folia 使用位置 | Lyrion 对应接口 | 迁移方式 | 当前状态 |
| --- | --- | --- | --- | --- |
| 播放控制（play/pause/toggle/stop） | `usePlaybackTransportController.ts:88,236,295`；`App.tsx:1370-1386`；`usePlaybackAudioBridge.ts:384` | `player_play`（lib.rs:471）、`player_pause`（L477）、`player_stop`（L483） | Adapter：Folia `resumePlayback/pausePlayback/togglePlay` 改派命令；状态由 `player:state` 回填 `usePlaybackStore`；禁止前端 `<audio>` 发声 | 命令已有；**尚未接入** |
| 暂停与恢复 | 同上；`usePlaybackStore` `playerState`（`IDLE/PLAYING/PAUSED`） | `player_pause` / `player_play`；`PlaybackStateSnapshot.status`（9 值） | Adapter 状态映射：`playing/ready/seeking`→`PLAYING`，`paused`→`PAUSED`，`idle/loading/ended/stopped/error`→`IDLE`（错误另走状态消息）；`isLoadingToPlay` 对应 `loading` | 命令已有；映射未实现 |
| 播放进度 | `App.tsx:2533-2578`（`onTimeUpdate` → `currentTime`）；`usePlaybackVisualizerBridge.ts:310-376`；`useLyricReadHead.ts` | `player:progress`（service.rs:710，1Hz，`positionMs`/`durationMs`/`atUnixMs`/`epoch`/`revision`）；`player_seek`（lib.rs:489） | Adapter 订阅 `player:progress`，用 `atUnixMs` 外推（播放中）驱动 `motionSignals.currentTime`；`seekMainAudio`/歌词 seek 改派 `player_seek`；1Hz 精度与 Folia 原有 `<audio>` 事件频率不同，需实测歌词/可视化同步 | 事件/命令已有；**需适配与精度验证** |
| 播放队列（读取/切换/循环/随机） | `usePlaybackStore.ts:61`；`usePlaybackQueueController.ts:546,1373,1509`；`QueueTab.tsx` | `player_get_queue`（L445）、`player_set_queue`（L569）、`player_next`（L542）、`player_previous`（L548）、`player_set_repeat`（L554）、`player_set_shuffle`（L563）；事件 `player:track-ended`（service.rs:813/869） | Adapter：`QueueSnapshot.items`→Folia `playQueue: SongResult[]`（`TrackSummary` 映射）；`set_queue` 接收 Lyrion trackId 列表 + `QueueContext`；`next/prev` 由 Rust 队列推进；Folia 本地 shuffle round/queue 顺序逻辑需停用或改由后端队列决定 | 读取/切歌/循环/随机已有；**队列编辑/持久化缺失** |
| 队列编辑（移除/拖拽/下一首/批量） | `createQueueMutations.ts:67-135`；`QueueTab.tsx:37-40,107-110`；`wholeQueueWrites.ts`；`useRemoteQueueCommands.ts` | 无 `queue_*` 写命令；仅 `player_set_queue` 可整体替换 | 方案 A（推荐）：新增后端队列变更命令（需审批/新 IPC）；方案 B（临时）：前端计算新顺序后调用 `player_set_queue(ids, context, startIndex, autoplay)` 整体重建，注意会改变 revision/可能重启当前曲；不得只改前端 `playQueue` 造成双权威 | **缺失（后端）** |
| 曲库查询（列表/搜索/筛选/排序） | `useLocalLibraryCatalog.ts:38`；`useLibraryPlaybackController.ts:257,297,346`；`src/library/core/collection/*`；`SearchWorkspace.tsx` | `library_list_tracks`（lib.rs:228）、`library_list_albums`（L246）、`library_list_artists`（L264）、`library_get_*`（L237-273）、`library_get_album_tracks`（L282）、`library_get_artist_tracks`（L297） | Adapter：`TrackSummary/AlbumSummary/ArtistSummary` → Folia `SongResult`/`UnifiedSong`/实体目录；Folia `q`/排序/分页映射到 `TrackQuery/AlbumQuery/ArtistQuery`；本地曲库数据不再从 Dexie 读 | 只读查询已有（Phase 2）；**实体/收藏/元数据模型映射缺失** |
| 专辑/歌手/歌单/历史详情 | `src/library/core/collection/*`；`useLocalLibraryCatalog`；`useFoliaPlaylistsStore` | `library_get_album`/`artist`、`library_get_album_tracks`/`artist_tracks`、`library_list_playlists`、`library_get_playlist`、`library_get_playlist_tracks`、`library_get_history`（lib.rs:255-350） | Adapter 映射 DTO；播放列表只读；写操作缺失 | 只读已有；**播放列表 CRUD/收藏/历史写入缺失** |
| 扫描管理（添加/移除根目录、开始/取消/进度） | `localMusicService.ts:1336,1349,2027,2064`；`localLibraryAutoScan.ts:232-237`；`LocalFolderAccessPrompt.tsx` | 仅 `library_list_roots`（lib.rs:222）、`app_bootstrap.activeScan`/`LibrarySummary.lastScan`；DB 有 `add_root`（repo_scan.rs:49）、`upsert_scan_task`（L197）、`apply_root_scan_outcome`（L128），`lyrion-providers::scan_root` 存在；**无 IPC 命令/事件** | 需先新增后端 `library_add_root/remove_root/start_scan/cancel_scan/get_scan/get_active_scan` + 扫描事件（M2-D Phase 6 计划）；前端只调用命令/订阅事件，不再用 File System Access | **缺失（需后端）** |
| 歌词（读取/解析/匹配/翻译/样式） | `createLyricsSetter.ts:58-100`；`workers/lyricsParser.worker.ts:9,20-32`；`utils/lyrics/parserCore.ts:7-11`；`components/panelTab/OnlineLyricsTab.tsx`、`LocalTab.tsx`、`LyricFileDialog.tsx`；`components/modal/lyric-match/*` | `crates/lyrion-lyrics/src/lib.rs` 仅骨架（“LRC parsing is not implemented yet”）；DB 有 `lyrics` 表；**无 `library_get_lyrics` 命令** | 需新增后端歌词读取命令/DTO（可先返回原始内容，前端保留 Folia TS 解析/渲染以最大化视觉一致；或 Rust 解析为结构化 `LyricData`，需对齐 Folia 类型）；在线匹配/翻译/AI 后续 | **缺失（需后端 + 适配）** |
| 设置（读取/修改/持久化） | `useDesktopSettingsStore.ts:307-386`；`SettingsModal.tsx:444,609-652`；`SettingsModal` 17 页面；92 个文件使用 `localStorage` | `settings_get`（lib.rs:216）、`app_bootstrap.settings`、`db.load_settings/save_settings`（repo_scan.rs:276/293）；**无 `settings_update`** | 核心设置（音量/静音/设备/循环/随机/主题/减少动效/歌词开关/自动扫描）走 Lyrion `settings_get` + 未来 `settings_update`；Folia 大量 UI/视觉/桌面设置保留前端 localStorage 或后续扩展 `SettingValues`；不要用 `saveSettings` 直接写 electron-store | **部分（只读；更新缺失）** |
| 搜索 | `components/app/search/SearchWorkspace.tsx`；`useSearchNavigationStore.ts`（29KB）；`searchSources.ts` | 本地搜索：`library_list_tracks/albums/artists` 的 `q`（`TrackQuery` 等，core types L392+）；在线搜索缺失 | Adapter：本地搜索映射到 `library_list_*`；在线源隐藏/禁用；Folia 搜索 UI/历史/命令面板保留 | **部分（本地只读；在线缺失）** |
| 音量/静音/输出设备 | `useAudioSettingsStore.ts:169-233`；`useAudioOutputDevice.ts`；`audioOutputSink.ts:15-30`；`SettingsModal` AudioOutputDeviceRow | `player_set_volume`（lib.rs:502）、`player_set_muted`（L517）、`player_set_output_device`（L526）、`player_list_output_devices`（L594）；`player:state` 的 `volume/muted/outputDevice`；`player:device` | Adapter 派发命令并用快照回填；Folia 本地 `volume/isMuted` 只作显示，不再驱动 Web Audio gain；设备列表来自 `player_list_output_devices` | 命令已有；**未接入** |
| 循环/随机 | `useAudioSettingsStore` `loopMode`；`usePlaybackQueueController.ts` shuffle/round；`QueueTab` shuffle | `player_set_repeat(RepeatMode off/all/one)`、`player_set_shuffle(bool)`；`QueueSnapshot.repeat/shuffle` | Adapter 映射；Folia 的 `shuffleRoundNoRepeat` 客户端轮次逻辑需关闭或与后端队列语义对齐 | 部分（后端 shuffle 为布尔；轮次语义缺失） |
| 封面/专辑图 | `localCoverAssetUrl.ts`；`coverCache.ts`；`binaryAssetStore.ts`；`useLocalCoverPreloader.ts`；`playbackAdapters.ts:270-292` | `tracks.cover_key` / `cover_assets` 表；**无封面命令/协议处理器**（`tauri.conf.json` CSP 列了 `lyrion-cover:`，但 `src-tauri/src/lib.rs` 未注册 `register_uri_scheme_protocol`） | 需新增封面协议或命令（读 `cover_assets`/文件）并适配 Folia `coverUrl`；F1-F5 可用占位封面 | **缺失（需后端）** |
| 本地音频源/解码/输出 | `App.tsx:2455` `<audio>`；`songAudioSource.ts:34-48`；`localMusicService.ts:1662-1690`；`usePlaybackAudioBridge.ts:186-191` | `player_load`（lib.rs:451）、`player_set_queue`（L569）；Rust `lyrion-audio`（cpal + symphonia + rubato） | Adapter 以 Lyrion trackId 调用命令；前端不再创建/控制 `<audio>` 或 `AudioContext`；`audioSrc` 在 Folia store 中改为占位/不可用（组件不应依赖其发声） | **架构替换（核心）** |
| 可视化音频频谱/节拍 | `usePlaybackVisualizerBridge.ts:257-290`；`usePlaybackAudioBridge.ts:191`；`components/visualizer/*` 28 套 | 无 PCM/FFT 事件；仅 `player:progress` 1Hz | 需后端新增音频 tap（PCM/频谱/能量）事件或在前端降级为时间/歌词驱动；不得保留第二套 Web Audio 播放来产生频谱 | **缺失（阻塞音频响应可视化）** |
| 媒体会话/系统控制/快捷键 | `useMediaSessionBridge.ts`；`useNativeSmtc.ts:28-29`；`useGlobalShortcuts.ts:27,57,76`；`useElectronPlaybackBridge.ts:437-471` | 无；`src-tauri/capabilities/default.json` 仅 `core:default` + `dialog:allow-open` | MediaSession 可保留（动作改派 Lyrion 命令）；SMTC/MPRIS/全局快捷键/托盘需 Tauri 插件或 Rust 实现，否则禁用 | **缺失（后续/可选）** |
| 在线音乐/Navidrome/在线歌词/元数据 | `services/onlineMusic/*`（47 文件）；`providerRegistry.ts:19`；`lyricProxy.ts`；`localMetadataFill.ts` 等 | 仅 `local` Provider（`lyrion-providers/src/lib.rs:4`）；`providers_list` 仅返回配置信息；无网络流/登录/在线歌词 | F1-F6 禁用在线入口；后续单独设计 Rust Provider（网络、凭据 keyring、缓存、流式播放） | **缺失（范围外）** |
| AI 主题/歌词分段 | `aiText.ts:79,116,160,176-193`；`preload.cjs:225-229`；`electron/ai/*`；`components/modal/settings/pages/AiServicePage.tsx` | 无 | 禁用 AI 入口；Folia 主题系统默认主题/本地主题仍可用 | **缺失（范围外）** |
| 播放历史/最近播放 | `useRecentPlaysRecorder.ts`；`usePlaybackReporter.ts`；`services/playedTrackCache.ts` | `library_get_history`（lib.rs:342，只读）；DB `playback_history` 表；**无写入路径** | 若需要保留 Folia 历史/最近播放 UI，需后端新增历史记录写入（由播放事件驱动）或先禁用；不得前端直接写 DB | **部分（只读，无写入）** |
| 收藏/喜欢/歌单 | `useFoliaPlaylistsStore.ts`；`services/foliaPlaylist/*`（12 文件）；`foliaHeart.ts`；`AddToPlaylistHost.tsx` | 只读 `library_list_playlists/get_playlist/get_playlist_tracks`；无 CRUD/收藏表 | 后续新增后端歌单/收藏命令；F1-F5 隐藏写操作或只读展示 | **缺失（写）** |

---

## 7. 当前后端能力缺口（汇总）

1. **扫描/根目录管理 IPC 缺失**：`library_list_roots` 已有（lib.rs:222），但 `add_root`/`remove_root`/`start_scan`/`cancel_scan`/`get_scan`/`get_active_scan` 未注册；扫描事件未定义。DB/Provider 底层已有 `add_root`、`scan_root`、`apply_root_scan_outcome`、`upsert_scan_task` 等（`repo_scan.rs:49,128,197`；`crates/lyrion-providers/src/local/mod.rs`）。
2. **`settings_update` 缺失**：仅有 `settings_get`；`SettingValues` 只覆盖少量字段（`types.rs:753-812`），Folia 有 57 个 store 和大量 localStorage 设置。
3. **歌词能力缺失**：`lyrion-lyrics` 仅骨架；无 `library_get_lyrics`；无嵌入式/侧载歌词读取、翻译/罗马音、在线匹配、逐字时间轴。
4. **封面能力缺失**：有 `cover_assets` 表与 `cover_key` 字段，但无封面协议/命令；CSP 已声明 `lyrion-cover:`，未注册 handler。
5. **队列写操作/持久化缺失**：无 `queue_add/remove/move/clear` 等命令；`restore_queue_on_startup` 配置存在但队列未持久化（O-M2C-05/10 延期）；Folia 队列编辑 UI 无后端支撑。
6. **播放列表/收藏/历史写入缺失**：只有只读查询；`playback_history` 无写入路径；Folia 的 Folia 歌单/收藏/最近播放无法落库。
7. **音频分析/频谱能力缺失**：Lyrion 只有 1Hz `player:progress` 与状态事件，无 PCM/FFT/能量数据；Folia 可视化（28 套）依赖 `AnalyserNode`。
8. **音频高级特性缺失**：无 EQ、ReplayGain、crossfade/automix、gapless、mpv/HiFi、节拍/分轨/场景声学；Folia 相关 UI/设置需禁用或后端另行设计。
9. **在线 Provider/Navidrome 缺失**：Lyrion 只有 `local`；无网络流式播放、登录、凭据管理、在线歌词/元数据/封面缓存。
10. **桌面/系统集成缺失**：无托盘、全局快捷键、SMTC/MPRIS、远程控制窗口、Stage/OBS/壁纸/视频导出/自动更新/Mods/AI；Tauri 权限目前仅 `core:default` + `dialog:allow-open`。
11. **数据模型差异**：Folia 本地库有实体/别名/合并/重定向/元数据覆盖/在线匹配/歌词匹配/封面资产等（`src/types.ts:1572+`、`localLibraryCatalogService.ts`），Lyrion 当前 14 表与只读 DTO 只覆盖基础浏览；需要适配或后端扩展。
12. **CSP 与外部资源**：Lyrion CSP `script-src 'self'`、`connect-src ipc: http://ipc.localhost` 会阻断 Folia `index.html` 的 CDN importmap、远程图片/网络请求；F1 需打包/移除 importmap，在线能力后续由后端代理。

---

## 8. 原版 UI 保留程度评估

| 区域 | 保留程度 | 说明与证据 |
| --- | --- | --- |
| 整体视觉/布局/CSS/动画 | **高（可原样）** | `AppShell.tsx`、组件 CSS、Tailwind、Framer Motion（233 文件）；不依赖 Electron 的纯展示层占绝大多数 |
| 首页资料库套件（bravais/grid/tui） | **高（视觉），中（数据）** | `src/library` 366 个 TS/TSX 仅 5 个引用 `window.electron`、5 个引用 db/dexie；数据入口需替换为 Lyrion IPC；封面/实体模型需适配 |
| 播放页/可视化/歌词舞台 | **高（渲染），低-中（音频响应）** | 28 套可视化、724 文件可保留；但 `usePlaybackVisualizerBridge.ts:257-290` 依赖 AnalyserNode，需后端音频 tap 或降级；歌词渲染保留，歌词数据管道需后端 |
| 播放器面板/队列/命令面板/搜索 | **高（组件），中（逻辑）** | `UnifiedPanel` 7 个 tab、`QueueTab`、`CommandPalette` 116 文件；90 个组件依赖 `usePlaybackStore`，只要保持该 store 的 selector/字段形状并改由适配器驱动，组件无需重写 |
| 设置弹窗（17 分类） | **高（UI），部分（功能）** | 页面/组件可保留；桌面/在线/AI/Mods/HiFi/远程/更新等设置项在 F1-F6 隐藏或禁用；核心设置映射到 Lyrion |
| 播放控制/队列编辑/本地导入 | **中** | 控制器（`usePlaybackQueueController.ts` 106KB、`useLibraryPlaybackController.ts` 100KB）不应照搬到 Tauri；需以适配器替换其命令派发/数据来源，UI 层保留 |
| Electron 专属高级功能（HiFi/Mods/在线/远程/Stage/OBS/壁纸/导出/更新/SMTC/快捷键） | **低/不可直接迁移** | 依赖主进程与原生能力；建议 F1-F6 隐藏入口/禁用并保留源码以便后续阶段评估 |
| 量化结论 | **UI 主体高保留** | 1719 个组件 TS/TSX 中仅 52 个（约 3%）引用 `window.electron`；2923 个 `src` TS/TSX 中 115 个引用 `window.electron`。最大风险不在页面重写，而在播放/数据/音频分析/系统集成后端缺口与许可证 |

---

## 9. Tauri 迁移技术方案（F1 不实现，仅设计）

### 9.1 推荐目录结构（保持上游可同步）

```text
Lyrion/
  folia/                              # 新增：Folia 上游前端 vendored 子树（AGPL-3.0）
    src/                              # 原样保留 Folia src/ 结构（组件/页面/store/service/utils）
    public/                           # 原样保留（icon.svg、folia-cover-sw.js、runtime-config.js）
    dev/                              # 仅保留 Vite 构建必需插件（pinyin/i18n/sources/icuFolia/nebbia/lyricRelay/build）
    shared/                           # 上游 shared/（lyric fallback、模型清单等）
    packages/                         # 上游 packages/（folium-source-kit、lyric-fallback、coven 等）
    img/ assets/                      # 上游预览/占位素材（保留版权/来源记录）
    index.html                        # Folia 入口（Tauri 构建需处理 importmap/CSP）
    LICENSE                           # 上游 AGPL-3.0 原文
    UPSTREAM.md                       # commit SHA、版本、同步步骤、本地补丁清单
  src/                                # 现有 Lyrion 前端壳（F1-F3 保持可构建）
    lib/ipc.ts, lib/types.ts          # 现有 IPC 边界（共享给适配器）
    stores/playbackFreshness.ts       # 现有事件新鲜度规则（适配器复用）
    adapters/lyrion/                  # 新增：唯一 Tauri 适配层（不放在 folia/ 内，避免污染上游）
      client.ts                       # 包装现有 ipc.ts + listen
      playerAdapter.ts                # Commands/Events → Folia 视图模型
      libraryAdapter.ts               # Lyrion DTO → Folia SongResult/UnifiedSong/实体目录
      settingsAdapter.ts              # settings_get + 未来 settings_update
      electronFacade.ts               # window.electron 兼容 shim（仅支持项）
      featureFlags.ts                 # 未迁移功能禁用开关
  vite.config.ts                      # 现有 Lyrion 配置（F1 不改或仅最小扩展）
  vite.folia.config.ts                # 新增：独立 Folia 构建入口，输出 dist-folia/
  tauri.folia.conf.json               # 可选：F1/F2 桌面验证用 Tauri 配置（frontendDist=../dist-folia）
  scripts/                            # 现有脚本 + 未来同步/构建脚本
  docs/FOLIA_UPSTREAM.md              # 同步与补丁说明（可与 folia/UPSTREAM.md 合并）
```

> 也可选择 `frontend/folia/` 作为根目录；关键是**保留 Folia 内部相对目录结构**，把 Lyrion 适配层放在子树之外，并用最小补丁（入口、import 适配、feature flag）接入。F1 不应直接覆盖 `src/` 或替换 Lyrion 现有入口。

### 9.2 构建与运行接入

- F1 新增独立 Vite 配置（root 指向 `folia/`），保留 Folia 的 alias（`@` → `folia/src`）、自定义插件、define（版本/构建标识）和 `worker.format='es'`；输出 `dist-folia/`，避免影响现有 `dist/`。
- Tauri 验证阶段用独立配置（如 `tauri.folia.conf.json`）把 `frontendDist` 指向 `../dist-folia`，或使用 `devUrl` 指向 Vite 的 Folia 页面；不要同时修改 Lyrion 主配置直到 F3/F4 验证通过。
- **CSP/importmap**：移除或本地化 `index.html` 的 CDN importmap（`script-src 'self'` 会拦截）；将外部 `runtime-config.js` 改为本地文件或移除；Tauri 构建关闭 `vite-plugin-pwa` 的 Service Worker（或单独验证其与 `tauri://`/CSP 兼容性）。
- **依赖策略**：Folia 的 React/Zustand/Framer Motion 等运行时依赖需进入 Lyrion `package.json`（或 `folia/package.json` 工作区），并按实际 import 而非 package.json 声明决定是否保留；Electron/主进程专用依赖（`electron-store`、`electron-updater`、`koffi`、在线源 SDK 等）不进入 Tauri 运行时依赖。许可证门禁需先更新策略（见 §10）。
- **同步上游**：`folia/UPSTREAM.md` 记录上游 commit `20381e2...` 与每次同步的 patch 清单；优先通过 adapter/facade/feature flag 接入，减少对 Folia 源文件的修改；本地补丁集中记录，升级时按清单重放。

### 9.3 适配器与状态流

1. **唯一 IPC 出口**：适配器复用/封装 Lyrion `src/lib/ipc.ts`（所有命令经 `invoke`，事件经 `listen`），不引入第二套 IPC 客户端；Folia 组件不得直接 `import { invoke }` 或访问文件系统/SQLite/音频设备。
2. **播放状态（关键）**：
   - 保留 Folia `usePlaybackStore` 的**字段与 selector 形状**（`currentSong`、`playQueue`、`playerState`、`duration`、`currentLineIndex`、`playbackRoute` 等）作为**派生视图模型**；适配器在启动时调用 `player_get_state`，并订阅 `player:state/progress/track-ended/error/device/underrun`（复用 `src/stores/playbackFreshness.ts` 的分类新鲜度规则），把 Lyrion 快照/队列映射到该 store。
   - **不保留** Folia 原有本地权威逻辑：不再由 `usePlaybackQueueController`/`usePlaybackTransportController`/`usePlaybackAudioBridge` 维护独立状态机；播放动作改由 `playerAdapter` 调用 Lyrion 命令；命令返回/事件到达后再更新视图（可做短暂 loading 标记，但不得把前端乐观状态当作权威）。
   - **禁止双播放**：适配器激活时，不挂载 `<audio>` deck、不建立用于播放的 `AudioContext`（避免与 Rust 输出叠加）；若保留 `<audio>` 仅用于可视化 analyser，必须静音且不得输出声音（更推荐等后端音频 tap，F1-F3 先不启用频谱）。
   - **位置时钟**：`player:progress` 1Hz；适配器在播放状态用 `atUnixMs` + `positionMs` 外推 `motionSignals.currentTime`，在 `player:state`/seek/暂停时校准；需与 `player:state.atUnixMs` 同步，避免漂移。Folia 的歌词行索引 `currentLineIndex` 可由 `createLyricsSetter`/现有 lyric clock 基于 `currentTime` 计算，保留原有渲染。
   - **状态映射**：`PlaybackStatus` 9 值 → Folia `PlayerState` 3 值 + `isLoadingToPlay`/`statusMessage`；`durationMs` → `duration`（秒）；`volume` 0..1、`muted`、`outputDevice`、`repeat`（off/all/one 同名）、`shuffle` 直接映射。
3. **曲库数据**：
   - 用 `libraryAdapter` 把 Lyrion `TrackSummary/AlbumSummary/ArtistSummary/PlaylistSummary/HistoryEntry` 转为 Folia `UnifiedSong/SongResult`（保留 Folia 的数值 `id` 哈希策略 `getLocalSongId`，`localRef.songId = track.id`，`sourceRef={kind:'local', mediaId: track.id}`）与实体目录/集合模型。
   - 替换 `useLibraryPlaybackController` 的 `getLocalSongs()`/`loadLocalSongs()` 来源（当前 `useLibraryPlaybackController.ts:297,346`）为 Lyrion `library_list_tracks` 分页聚合；替换 `useLocalLibraryCatalog` 的 `ensureLocalLibraryInitialized`/`getLocalLibraryEntities`/`getLocalLibraryAssignments` 为适配器返回的目录（或先以派生实体映射）；禁用 `localMusicService` 导入/扫描/文件句柄路径，待后端扫描命令落地后接入 `library_start_scan` 等。
   - 封面：在封面协议/命令实现前，`coverUrl` 返回占位图（`assets/placeholder_cover.jpg`）或 null；不要继续用 IndexedDB 封面作为权威。
4. **`window.electron` 兼容 facade（降低改动量）**：
   - 在 Folia 入口最早注入 `window.electron`（或通过 Vite define/import 前置模块），实现**已支持子集**：窗口控制（`minimizeWindow/toggleMaximizeWindow/toggleFullscreenWindow/closeWindow/isWindowMaximized/isWindowFullscreen` → Tauri window API）、`openExternalUrl`（校验 URL 后打开）、`platform`（`navigator.platform`/Tauri OS）、`saveSettings/getSettings`（映射 Lyrion settings/localStorage）、`webUtils.getPathForFile` 不暴露（Mods 禁用）、`hifi/mods/remote/stage/obs/wallpaper/updates/AI/cache` 等不暴露或返回明确的 disabled 结果。
   - Folia 代码大量使用 `window.electron?.xxx` 可选链（如 `App.tsx:1694,1716,1723`、`AppShell.tsx:115,147`、`useDesktopSettingsStore.ts:307`），未暴露的方法会自然降级为 Web 行为；需在 F1/F2 逐一验证关键路径不会因缺少方法抛错。
   - **严禁** facade 暴露 Node `fs`/`path`/`child_process` 或直接操作 SQLite/音频设备；所有数据/播放均走 Lyrion 命令/事件。
5. **设置**：
   - `settingsAdapter` 启动调用 `settings_get`（或 `app_bootstrap.settings`）；播放相关设置（音量/静音/设备/循环/随机）由 `player:state`/`QueueSnapshot` 回填；修改时调用对应 `player_*` 命令，不直接改 localStorage 作为权威。
   - 主题/减少动效/歌词显示偏好等可在 `settings_update` 落地前先由前端 store/localStorage 持有（UI 偏好），但一旦 `settings_update` 可用应迁移到 Rust；`useDesktopSettingsStore` 中桌面专用键（托盘/透明窗口/全局快捷键等）在 F1-F6 不生效。
6. **歌词**：
   - 短期（F6 前）适配器让 `lyrics=null`/显示“暂无歌词”，保留 `createLyricsSetter` 与所有渲染组件不崩；F6 新增后端 `library_get_lyrics`（返回原始 LRC/TTML/纯文本或结构化 `LyricData`）后，适配器调用并交给 Folia 现有解析器（`workers/lyricsParser.worker.ts`/`utils/lyrics/parserCore.ts`）生成 `LyricData`，保持渲染完全一致；在线匹配/AI/翻译后续再议。
7. **未迁移功能处理**：
   - 用 `featureFlags.ts` 统一关闭：HiFi、automix/stems、在线源、Navidrome、Mods、AI、远程/Stage/OBS、壁纸、视频导出、更新、SMTC/MPRIS/托盘/全局快捷键、EQ/ReplayGain（若后端未支持）。
   - 对 Folia 已有入口，优先通过配置/条件渲染隐藏或显示“暂不支持”状态，而不是删除组件；避免用户点击后静默失败。保留源码以便后续阶段开启。
8. **避免重复播放状态机**：
   - 禁止把 Folia 的 `usePlaybackQueueController`/`usePlaybackTransportController` 的逻辑翻译到 Rust 或保留为第二权威；Rust 已有 `PlayerService`/`AudioEngine` 状态机（M2-C.3），前端只做命令派发与事件投影。Folia 的队列选择/下一首/循环/随机语义与 Lyrion `QueueModel` 不同（例如 Folia 有客户端 shuffle round、FM 模式），需以 Lyrion 语义为准，必要时通过新增后端命令/字段扩展（需评审），不能双写。

---

## 10. AGPL 合规检查清单

### 10.1 现状

- **Folia 上游**：
  - `LICENSE`：GNU AGPL v3 全文（`LICENSE` 根目录，34523 字节；末尾为标准 AGPL 说明，无项目版权行）。
  - `package.json:12`：`"license": "AGPL-3.0"`；`package.json:6-9` 作者 `chthollyphile`。
  - 源码版权头：如 `src/components/visualizer/hanabi/mg/*.ts:1` `// Copyright (c) 2026 chthollyphile`；`asciiGlyphAtlas.ts:2` 含第三方 MIT 声明（Yusen）；`livingAscii.LICENSE.txt`、`nebbiaRaindrop.LICENSE.txt` 等。
  - 第三方素材：`img/` 11 个文件约 11.3MB（预览图/截图）；`assets/placeholder_cover*.jpg`；`src` 内 `.png` 25、`.fpx` 1；`public/icon.svg`；`build/steamAudio.LICENSE.md`、`build/strokesModels.LICENSE.md`、`dev/icuFolia/jieba/LICENSE`、`mods/visualizer52hz/vendor/PIXI-LICENSE`。
  - 依赖：`@applemusic-like-lyrics/ttml`（AGPL-3.0-only）、`bodian-music-api`（AGPL-3.0）；其余多数 MIT/Apache-2.0/ISC。
- **Lyrion 现有**：
  - 根 `LICENSE`：MIT（Copyright (c) 2026 SorenLorn）。
  - `package.json:5`：`"license": "MIT"`；`Cargo.toml:15`：`license = "MIT"`（workspace 全部 Rust crate 继承）。
  - `scripts/check-licenses.mjs:46` 与 `scripts/check-rust-licenses.mjs:27` 均将 `AGPL` 列入 `DENY_TOKENS`；`check-licenses.mjs` 还会扫描 `package-lock.json` 许可证。
  - 现有 `scripts/check-licenses.mjs` 注释说明例外须单独列出；当前无 AGPL 例外。

### 10.2 迁移必须处理的合规项

1. **保留 Folia 许可证与版权**：`folia/LICENSE` 原样保留；不得删除源码中 `Copyright (c) 2026 chthollyphile` 及第三方版权声明；不得把 Folia 代码标为 MIT。
2. **新增/调整文件（需负责人/法务确认）**：
   - `NOTICE` / `THIRD_PARTY_NOTICES.md`：列明 Folia Major 来源、commit、AGPL-3.0、版权人、修改说明（如本地补丁）；列出第三方依赖许可证（含 AGPL-3.0-only 的 `@applemusic-like-lyrics/ttml`、`bodian-music-api`）及素材/字体/图标来源。
   - `LICENSES/` 或 `LICENSE-FOLIA`（保留 AGPL 全文）；Lyrion 根 `LICENSE` 是否改为 AGPL-3.0 或保留 MIT + 组件说明，属于法律/产品决策，**不得擅自修改**。
   - 发布包内提供完整对应源代码（AGPL §13 / 分发义务）：包含 Folia 前端源码、修改后的源码、构建脚本、许可证/版权声明，以及网络交互场景的源代码获取方式（若适用）。
3. **许可证门禁**：`scripts/check-licenses.mjs` 当前会拒绝 AGPL 依赖；需经批准调整策略（如允许 `AGPL-3.0`/`AGPL-3.0-only` 并强制列入 NOTICE，或区分前端/后端），否则 CI 的 `npm run license:check` 会失败；`check-rust-licenses.mjs`/`cargo deny` 是否受影响取决于是否把 AGPL 代码/依赖放入 Rust workspace（Folia 是 TS 前端，但 `package.json` 许可证字段/前端依赖会触发 `check-licenses.mjs`）。
4. **独立 Rust crate 的 MIT**：不要擅自把 `crates/*`、`src-tauri` 的 MIT 改为 AGPL；若整体分发构成 AGPL 组合作品，需法律评估组合分发义务；独立组件与整合分发物的边界存在法律不确定性，单独列出待法务确认（本审计不构成法律意见）。
5. **Folia README 的非商业声明**：`README.md:245-249` 提到仅供个人学习/非营利测试；AGPL-3.0 本身允许商业使用，需确认是否保留上游声明及是否与分发策略冲突（记录为待确认项，不擅自改写上游 README）。
6. **上游素材**：`img/`、`assets/`、`src` 内图片/字体、`build/*.LICENSE.md`、第三方模型/音频（Steam Audio、Strokes、BeatThis 等）若随迁移进入仓库/安装包，需逐一核对许可证与署名；不在 F1 默认迁移与播放无关的 `electron/` 原生二进制/模型。
7. **修改标注**：对 Folia 源码的本地补丁（入口、adapter import、feature flag）需在 `folia/UPSTREAM.md` 与 NOTICE 中注明“已修改”，保留原始版权与许可证；优先把改动放在 Lyrion 侧 `src/adapters/`，减少对上游文件修改。

### 10.3 合规检查清单（可勾选）

- [ ] `folia/LICENSE`（AGPL-3.0 全文）随源码与发布包保留
- [ ] `folia/UPSTREAM.md` 记录上游 URL、commit、版本、同步方式、本地补丁
- [ ] `NOTICE`/`THIRD_PARTY_NOTICES` 列出 Folia 及全部第三方依赖/素材许可证
- [ ] `@applemusic-like-lyrics/ttml`、`bodian-music-api` 等 AGPL 依赖被记录并在许可证门禁策略中处理
- [ ] 未删除/改写任何 Folia 版权头与第三方 LICENSE 文件
- [ ] Lyrion 根 `LICENSE`、`package.json`、`Cargo.toml` 的许可证变更经过负责人/法务批准（本阶段不改）
- [ ] 发布物提供完整对应源代码与构建脚本（含修改后的 Folia 源码）
- [ ] 未把 Folia 代码标记为 MIT；MIT Rust crate 与 AGPL 前端组合分发边界已记录待确认
- [ ] 上游图片/字体/模型/二进制素材的许可证与署名已核对

---

## 11. 分阶段迁移计划（F1-F7）

> 顺序说明：原建议 F1-F7 基本合理，但根据实际源码，**F1 应先完成源码 vendoring、独立构建入口与许可证基线**（因为 Folia 的 Vite 构建依赖多个 `dev/` 自定义插件、多 HTML 入口和 AGPL 门禁，且 `window.electron` 可选链使其可在无 Electron 环境下先渲染）；**F2 再建立 Tauri 适配层与 Electron facade**；F3 播放；F4 曲库；F5 队列/搜索/详情；F6 歌词/设置/封面；F7 缺口与合规收口。F4/F5/F6 部分功能依赖尚不存在的后端命令，必须作为前置门禁，不得在前端造第二套权威。

### F1：迁移 Folia 前端源码与静态资源，建立独立构建入口

- **修改范围**：新增 `folia/` vendored 子树（上游 `src/`、`public/`、必要的 `dev/` 插件、`shared/`、`packages/`、`img/`、`assets/`、`LICENSE`、`index.html`、`UPSTREAM.md`）；新增独立 Vite 配置/脚本；新增/调整 `NOTICE`/许可证说明；不改 Rust/DB/IPC、不改 Lyrion 现有 `src/` 业务逻辑。
- **预计文件**：`folia/**`（大量上游文件）、`vite.folia.config.ts`、`package.json`（scripts/deps，需审批）、`docs/FOLIA_UPSTREAM.md`、`NOTICE`/`THIRD_PARTY_NOTICES.md`、`scripts/check-licenses.mjs`（策略调整需单独批准，可延后至 F1.1）。
- **前置条件**：负责人批准 AGPL 合规方案与许可证门禁策略；确定 vendoring 目录名；确认 Folia 运行时依赖清单；不安装/升级依赖的审计阶段不执行。
- **测试方式**：在独立构建中运行 Folia 原 `vitest`（或先跑核心 smoke 测试）；`npm run build` 生成 `dist-folia`；`tsc`/Vite 构建通过；在浏览器/Tauri 测试壳加载 Folia 首页/播放页/设置/命令面板，检查无致命控制台错误；Lyrion 现有 `npm test`/`npm run build` 保持通过。
- **验收标准**：Folia 原版 UI（首页/资料库套件、播放页可视化壳、PlayerPanel、设置弹窗、命令面板）可在独立入口渲染，CSS/动画/布局与上游一致；无 `window.electron` 未处理异常（浏览器模式降级）；`folia/LICENSE` 与 `UPSTREAM.md` 存在；Lyrion 现有测试/构建不回归；无 Rust/DB/IPC 改动。
- **回滚方法**：F1 全部为新增文件 + 独立配置/脚本；回滚删除 `folia/` 与新增配置即可，不影响 Lyrion 现有功能。
- **不允许触碰**：`crates/**`、`src-tauri/src/**`、`src-tauri/tauri.conf.json`（主配置）、`crates/lyrion-audio/src/stream.rs`、现有 Lyrion 测试/报告；不修改 Folia 上游版权头与 LICENSE。

### F2：建立 Tauri IPC Adapter，替换最基础的 Electron 接口

- **修改范围**：新增 `src/adapters/lyrion/`（client/player/library/settings/electronFacade/featureFlags）；在 Folia 入口注入兼容 facade；接入 `app_bootstrap`/`settings_get`/`player_get_state` 读取与 6 类事件订阅（可复用 `src/stores/playbackFreshness.ts`）；替换窗口控制/外部链接/基础设置读写；未支持 Electron API 一律禁用/不暴露。
- **预计文件**：`src/adapters/lyrion/*`、`folia/src/index.tsx`（最小入口补丁）、`folia/src/App.tsx`（最小导入补丁或 facade 注入）、`folia/UPSTREAM.md`（补丁记录）、`src-tauri/capabilities/default.json`（如需窗口权限，需审批）；不改 Rust 命令语义。
- **前置条件**：F1 完成；确认 `window.electron` facade 行为与缺失方法降级；确认 Tauri 窗口权限（注意 P2-07 `close()` ACL）。
- **测试方式**：适配器单测（mock IPC，验证命令/事件路由、状态映射、未支持 API 不暴露）；Folia 组件 smoke；真实桌面验证窗口最小化/最大化/关闭、外部链接、设置读取；Lyrion 现有测试/构建不回归。
- **验收标准**：Folia 在 Tauri 中启动无 `window.electron` 相关崩溃；窗口控制/外部链接/设置读取可用；播放状态读取/事件订阅能到达适配器（不改变前端权威）；所有未支持入口有明确禁用/降级；无 Node/fs/SQLite/音频设备直连。
- **回滚方法**：适配器/facade 为新增层，回滚到 F1 的纯静态渲染；不改 Rust 后端，风险低。
- **不允许触碰**：`crates/lyrion-audio/**`、`src-tauri/src/player/**`、现有 `player_*` 命令语义、SQLite Schema。

### F3：接通播放器状态、播放、暂停、上一首、下一首

- **修改范围**：`playerAdapter` 完整映射 Lyrion `player_get_state`/`player_get_queue`/`player_play`/`player_pause`/`player_stop`/`player_seek`/`player_next`/`player_previous`/`player_set_volume`/`player_set_muted`/`player_set_output_device`/`player_set_repeat`/`player_set_shuffle`/`player_set_queue` 与 6 类事件；将 Folia `usePlaybackStore` 改为适配器驱动的派生视图；停用/绕过 Folia `<audio>`、Web Audio 播放与 `usePlaybackTransportController`/`usePlaybackQueueController` 的本地权威逻辑；保留 UI 组件/selector；禁用 automix/HiFi/EQ/ReplayGain/频谱（或仅时间/歌词驱动）。
- **预计文件**：`src/adapters/lyrion/playerAdapter.ts`、`folia/src/stores/usePlaybackStore.ts`（最小补丁/适配注入）、`folia/src/App.tsx`（不挂载/不播放 `<audio>` deck）、`folia/src/components/app/playback/**`（通过适配器替换关键入口）、`folia/src/stores/motionSignals.ts`（progress 外推）、`folia/UPSTREAM.md`、适配器测试。
- **前置条件**：F2 完成；确认 Lyrion 播放命令/事件语义与 Folia UI 所需字段映射；确认本地已扫描曲目（或测试种子库）存在；明确 `TrackSummary` → `SongResult` 映射与 queue context。
- **测试方式**：适配器/状态映射单测（状态 9→3、进度外推、seek/pause/next/prev、旧 epoch/revision 事件丢弃、错误事件映射）；RTL 播放控制组件测试；真实桌面 CDP 播放本地 WAV/FLAC、暂停/恢复/seek/上一首/下一首/音量/静音/输出设备；回归 Lyrion 既有 Rust 播放测试（不得修改音频引擎）。
- **验收标准**：Folia 原版播放器 UI/歌词/进度条由 Lyrion Rust 引擎驱动；前端不再直接解码/输出音频；状态/队列/进度与 `player_get_state`/事件一致；无重复播放、无旧事件污染；未支持音频特性明确禁用；`cargo test --workspace` 与前端测试通过。
- **回滚方法**：F3 播放适配为独立开关/提交，回滚到 F2（仅读取状态/静态 UI）；不修改 Rust 引擎，回滚风险可控。
- **不允许触碰**：`crates/lyrion-audio/src/stream.rs` 与实时回调安全、`src-tauri/src/player/**` 的 M2-C.3 错误归因/去重/补偿逻辑、SQLite Schema、既有 IPC 命令语义。

### F4：接通曲库查询和资料库页面

- **修改范围**：`libraryAdapter` 将 `library_list_tracks/albums/artists`、`get_*`、`get_album_tracks`/`get_artist_tracks` 映射到 Folia `UnifiedSong/SongResult`/实体目录/集合页面；替换 `useLibraryPlaybackController` 的 `getLocalSongs` 与 `useLocalLibraryCatalog` 的 Dexie 数据源；替换本地导入/扫描 UI 为后端命令（若后端扫描命令尚未实现，F4 先只读已有扫描库，F4b 单独接入扫描）。
- **预计文件**：`src/adapters/lyrion/libraryAdapter.ts`、`folia/src/services/playbackAdapters.ts`（映射扩展）、`folia/src/components/app/playback/start/useLibraryPlaybackController.ts`（数据源替换）、`folia/src/hooks/useLocalLibraryCatalog.ts`、`folia/src/library/**`（数据/cover 适配）、`folia/src/services/db.ts`/`appDatabase.ts`（仅保留 UI 缓存或降级）、`folia/UPSTREAM.md`。
- **前置条件**：F3 完成；后端已有本地扫描库/种子数据；若需“导入文件夹/扫描”则需先完成后端根目录/扫描命令（M2-D Phase 6 或独立后端阶段，需审批）；封面/实体模型缺口需确认（先占位封面/基础实体映射）。
- **测试方式**：libraryAdapter 单测（分页/搜索/排序/空库/错误/NOT_FOUND）；RTL 资料库套件/集合页面测试；真实桌面 CDP 浏览/搜索/打开专辑/歌手/播放曲目；回归 Lyrion 只读查询测试。
- **验收标准**：Folia 原版首页/资料库套件/专辑/歌手页面使用 Lyrion 曲库数据；前端不再把 IndexedDB 作为权威曲库；搜索/分页/筛选可用；扫描/导入未实现时有明确禁用/提示；封面缺失时占位图不崩溃；既有测试通过。
- **回滚方法**：数据源适配独立开关；回滚到 F3（UI 空库/静态数据）；不涉及 DB schema/Rust 改动。
- **不允许触碰**：`crates/lyrion-audio/**`、`src-tauri/src/player/**`、数据库迁移；不在前端直接读写 SQLite/文件系统；不删除 Folia 原始组件。

### F5：接通队列、搜索和详情页面

- **修改范围**：队列 tab/底栏/墙面队列读取 Lyrion `QueueSnapshot`，切歌/循环/随机派发命令；搜索页接 `library_list_tracks/albums/artists` 的 `q`；专辑/歌手/歌单详情接已有只读命令；队列编辑（移除/拖拽/下一首）按决策接后端新命令或暂时禁用；播放列表写操作/收藏/历史写操作按缺口禁用或后续阶段。
- **预计文件**：`src/adapters/lyrion/libraryAdapter.ts`、`playerAdapter.ts`（队列映射/编辑）、`folia/src/components/panelTab/QueueTab.tsx`、`folia/src/components/app/player-panel/createQueueMutations.ts`、`folia/src/components/app/search/*`、`folia/src/library/core/collection/**`、`folia/UPSTREAM.md`。
- **前置条件**：F4 完成；明确队列编辑/歌单写/收藏/历史的后端方案（若需新增 Rust 命令，单独立项/审批，不塞进 F5 偷偷实现）。
- **测试方式**：队列映射/切歌/循环/随机/编辑单测；搜索防抖/分页/空态 RTL；桌面验证队列展示/切歌/搜索/详情；回归播放与曲库测试。
- **验收标准**：队列、搜索、专辑/歌手/歌单详情 UI 正常；队列状态与 Rust 权威一致；不支持的写操作（队列编辑/歌单 CRUD/收藏）明确禁用或按批准的后端方案实现；无前端双权威。
- **回滚方法**：F5 独立提交/开关，回滚到 F4（资料库浏览 + 播放）；后端新增命令单独回滚。
- **不允许触碰**：`crates/lyrion-audio/**`、`src-tauri/src/player/**` 既有状态机、数据库迁移（如需 schema 变更必须另立审批项）。

### F6：逐步迁移歌词、设置、封面及其他功能

- **修改范围**：
  - F6a 设置：`settingsAdapter` 接入 `settings_get` + 未来 `settings_update`；把 Folia 设置页的核心音频/播放/外观/歌词/库设置映射到 Lyrion；桌面/在线/AI/Mods/HiFi 等页面禁用或保留 UI-only。
  - F6b 封面：实现后端封面协议/命令（需新增 IPC，审批）并接入 Folia `coverUrl`/封面缓存。
  - F6c 歌词：实现后端 `library_get_lyrics`（读取 `lyrics` 表/文件/嵌入标签）并接入 Folia 解析器/渲染器；在线歌词匹配/AI 分段暂缓。
  - 其他：按优先级决定历史写入、播放列表 CRUD、队列持久化等（需单独后端设计）。
- **预计文件**：`src/adapters/lyrion/settingsAdapter.ts`、`lyricsAdapter.ts`、`coverAdapter.ts`、`folia/src/components/modal/SettingsModal.tsx`（最小补丁）、`folia/src/components/modal/settings/pages/*`、`folia/src/utils/lyrics/*`、`folia/src/components/visualizer/*`（歌词数据）、`src-tauri/src/lib.rs`（若新增命令，需审批）、`crates/lyrion-db/**`（若新增查询/协议）。
- **前置条件**：F5 完成；后端新增接口（`settings_update`、`library_get_lyrics`、封面协议/命令）经设计/审批；确认歌词解析放在 Rust 还是保留 Folia TS 解析器（建议后端返回原始内容、前端保留解析以最大化渲染一致，但需对齐安全/契约）。
- **测试方式**：设置读写持久化 Rust/前端测试；歌词解析/渲染回归（使用上游样例/现有测试）；封面协议/缓存测试；真实桌面验证设置/歌词/封面；回归全量测试。
- **验收标准**：核心设置可持久化并驱动 Lyrion；歌词可显示并与播放进度同步（含逐字/翻译/罗马音按已支持范围）；封面正常显示；未支持项明确禁用；无前端直接访问文件/SQLite/音频设备。
- **回滚方法**：按 F6a/F6b/F6c 拆分为独立提交；新增后端命令可独立回滚；前端保留 feature flag 回退到 F5。
- **不允许触碰**：`crates/lyrion-audio/src/stream.rs`、`src-tauri/src/player/**` 既有播放语义、SQLite 迁移（除非单独立项）；不删除 Folia 原始版权/许可证。

### F7：处理剩余功能缺口、许可证和完整验收

- **修改范围**：整理并最终决定范围外功能（在线 Provider/Navidrome、HiFi/mpv、automix/stems、Mods、AI、远程/Stage/OBS、壁纸、视频导出、更新、系统媒体/托盘/快捷键、音频分析 tap 等）——实现或明确禁用/延期；完善 `NOTICE`/`THIRD_PARTY_NOTICES`、许可证门禁、发布源码提供流程；完整桌面验收与性能/回归测试；文档更新。
- **预计文件**：`NOTICE`/`THIRD_PARTY_NOTICES.md`、`LICENSE*`、`package.json`/`Cargo.toml`（许可证字段需审批）、`scripts/check-*-licenses.mjs`（策略需审批）、`docs/**`、测试/验证脚本；按需新增后端模块（独立评审）。
- **前置条件**：F1-F6 完成；法务/负责人对许可证与组合分发作出决定；对范围外功能有明确产品取舍。
- **测试方式**：全量 `cargo test --workspace`、clippy/fmt、前端 typecheck/Vitest/build、桌面 CDP 全流程、许可证扫描、发布包内容检查（含源码/许可证）。
- **验收标准**：原版 UI 核心路径（首页/资料库/播放/队列/搜索/歌词/设置）在真实桌面可用；未支持功能有明确禁用/延期记录；许可证合规清单全部关闭或有负责人签核的例外；无回归。
- **回滚方法**：按功能/文档/门禁拆分提交；如许可证未获批，回退 Folia 子树与相关依赖，不影响 Lyrion 原 Rust/壳。
- **不允许触碰**：未获批准的许可证/法务决定不得擅自落地；不得删除上游版权声明；不得用忽略测试/降低断言通过验收。

---

## 12. 风险、阻塞项和回滚策略

### 12.1 阻塞项（必须解决/确认才能推进）

1. **许可证门禁冲突（高，立即）**：`scripts/check-licenses.mjs:46` 与 `check-rust-licenses.mjs:27` 将 `AGPL` 列为 deny；Folia 自身是 AGPL-3.0，且前端依赖含 `@applemusic-like-lyrics/ttml`（AGPL-3.0-only）、`bodian-music-api`（AGPL-3.0）。F1 引入源码/依赖前必须由负责人/法务确认门禁策略与 NOTICE；否则 `npm run license:check` 必失败。注意 `package.json:5` 与 `Cargo.toml:15` 当前为 MIT，不能擅自改。
2. **播放架构冲突（高）**：Folia 以 `<audio>` + Web Audio 为播放/分析核心（`App.tsx:2455`、`usePlaybackAudioBridge.ts:186-191`），Lyrion 以 Rust `lyrion-audio` 为唯一音频输出；F3 必须替换播放链路，且不得保留第二套发声路径。
3. **音频频谱可视化（高，影响 28 套可视化）**：`usePlaybackVisualizerBridge.ts:257-290` 依赖 `AnalyserNode.getByteFrequencyData`；Lyrion 无 PCM/FFT 事件。需决定：新增后端音频 tap（新 IPC/性能/实时安全设计）或接受可视化降级（时间/歌词驱动）。
4. **后端缺口（高）**：扫描命令、`settings_update`、`library_get_lyrics`、封面协议/命令、队列写/持久化、播放列表/收藏/历史写入、音频 tap、在线 Provider 均未实现；F4/F5/F6 部分验收依赖这些命令，不能前端造权威或绕过 Rust。
5. **CSP/构建冲突（中高）**：Lyrion CSP `script-src 'self'` 阻断 Folia `index.html` CDN importmap；`connect-src` 仅 IPC 阻断 Folia 外部 fetch；Folia Vite 依赖多个 `dev/` 自定义插件与多 HTML 入口、PWA Service Worker；F1 需处理构建与 CSP。
6. **Tauri 权限/窗口（中）**：Lyrion capabilities 仅 `core:default` + `dialog:allow-open`；Folia 窗口控制需要新增权限；历史 P2-07 显示 `getCurrentWindow().close()` 曾被 ACL 拒绝，需验证。
7. **WebView File System Access API（中）**：Folia 本地导入/播放依赖 `showDirectoryPicker`/`FileSystemDirectoryHandle`/`FileSystemObserver`（`localMusicService.ts:310,1993`、`localLibraryAutoScan.ts:232`）；Tauri WebView2 支持度需实测，且即使可用也违反“前端不直接访问文件系统/权威在 Rust”的约束，应替换为 Rust 扫描。
8. **进度精度（中）**：Lyrion `player:progress` 1Hz vs Folia 原 `<audio>` 高频时间更新/歌词同步/可视化；适配器外推需验证漂移、seek、暂停、缓冲。

### 12.2 其它风险

- **依赖/构建膨胀**：Folia 2923 个 TS/TSX、1543 个测试、Pixi/Three 等大依赖；Lyrion 当前构建仅 230KB JS，合并后需重新做 chunk 拆分/性能基线（Folia 已有 `vite.config.ts` codeSplitting，但需适配）。
- **上游同步漂移**：Folia 迭代快；修改其源码过多会导致同步困难。缓解：vendoring + `UPSTREAM.md` + 最小补丁 + adapter/facade 隔离。
- **测试覆盖与真实桌面**：Folia 测试依赖 jsdom/Playwright/Electron 假设；迁移后需区分“原 UI 测试”与“Lyrion 适配器测试”；不能把原测试通过当作 Tauri 桌面通过。
- **数据模型不一致**：Folia 实体/别名/合并/在线匹配/收藏/歌单/歌词匹配数据远超 Lyrion 14 表；F4 仅能映射基础浏览，功能缺口需明确标注。
- **许可/素材**：`img/`、`assets/`、第三方模型/字体/图标/代码片段版权需逐一核对；不要随 F1 盲目复制整个上游 `electron/`、模型、二进制/预览大图（除非确认需要与许可）。

### 12.3 回滚策略

- 所有阶段保持 **Folia 子树 + 适配层 + 独立构建入口** 与 Lyrion 现有壳解耦；F1 仅新增文件/独立配置，回滚删除即可。
- F2 起用 feature flag（如 `LYRION_FOLIA_BACKEND`/`foliaAdapterEnabled`）在“Folia 原浏览器模式”与“Lyrion 适配模式”间切换；异常时回退到上一阶段构建。
- 不修改 Rust 音频引擎/DB Schema/既有命令语义；需要新增后端命令的 F4/F5/F6 项单独提交、单独回滚；Folia 前端改动与后端命令不混在同一不可回滚提交。
- 若许可证方案未获批准：不进入 F1 落地；已本地试验的 `G:\tmp\folia-major-audit` 仅为临时克隆，可删除，不影响 Lyrion 仓库。
- 不删除 Folia 上游 `LICENSE`/版权头；不通过修改上游许可证来规避门禁。

---

## 13. 最终建议的 F1 执行范围

**F1 目标（建议）**：只做“Folia 原版前端 vendoring + 独立构建入口 + 许可证/来源基线 + 最小适配脚手架”，不接播放/曲库业务，不改 Rust/DB/IPC。

**必须包含**：

1. 在 `Lyrion/folia/`（或负责人确认的目录）放入 Folia 上游前端子集：
   - `src/`、`public/`、`index.html`、`LICENSE`、必要的 `dev/` Vite 插件、`shared/`、`packages/`、`assets/`（按需，先不含 `electron/`、原生二进制、模型、大体积预览 `img/` 或确认后再加）。
   - `folia/UPSTREAM.md`：上游 URL、commit `20381e2ad5faa65f5effd6419c918ab10c8d1761`、版本 `0.8.4`、AGPL-3.0、同步命令、本地补丁清单。
2. 新增独立构建入口（如 `vite.folia.config.ts` + `npm run build:folia` / `dev:folia`），输出 `dist-folia/`；保留 Folia 的 alias/插件/worker 配置；处理 `index.html` 的 CDN importmap（移除/本地化）与 Tauri 下关闭 PWA/Service Worker；不改现有 Lyrion `vite.config.ts` 主构建。
3. 最小适配脚手架（不接业务）：`src/adapters/lyrion/` 的 `featureFlags.ts`、`client.ts` 类型/占位、`electronFacade.ts` 安全空壳（或先依赖 Folia 浏览器降级）；记录 F1 不改 Rust 命令。
4. 许可证基线文件：保留 `folia/LICENSE`；新增 `NOTICE`/`THIRD_PARTY_NOTICES.md`（Folia 来源/AGPL/第三方依赖/素材）；提出 `check-licenses.mjs` 策略变更方案（**需负责人批准后实施**，不擅自改许可证字段）。
5. 验收验证：Folia 独立构建成功并在浏览器/Tauri 测试壳中渲染首页/播放页/设置/命令面板（无致命错误、无 Electron 未处理异常）；Lyrion 现有前端测试/构建、Rust 测试不回归；确认无业务代码/Rust/DB/IPC 改动（除新增独立配置/脚本）。

**明确不包含（F1 不做）**：

- 不修改 `src-tauri/src/lib.rs` 命令/事件、`crates/**`、SQLite Schema、`stream.rs`；
- 不接入 `player_*` 播放命令、不替换 `<audio>`/Web Audio、不实现曲库适配/扫描/歌词/设置写入/封面协议/队列编辑；
- 不引入在线 Provider、Navidrome、HiFi、Mods、AI、远程/Stage/OBS/壁纸/导出/更新；
- 不修改 Lyrion 现有 `src/` 壳（保持可回滚），不 commit/push（本轮 F0 只读；F1 待批准后单独实施）。

**F1 前置决策（需负责人/架构师确认）**：

1. 许可证：是否批准 Folia AGPL-3.0 与 Lyrion MIT 的组合分发方案；根 `package.json`/`LICENSE` 如何处理；`check-licenses.mjs` 是否允许 AGPL 并强制 NOTICE；独立 Rust crate 许可证是否保持 MIT（法务确认）。
2. Folia 源码放置目录与同步机制（`folia/` vs `frontend/folia/`；vendoring vs git subtree）；是否允许修改上游 `src/` 入口（最小补丁）或完全通过 facade/alias 注入。
3. F1 是否允许把 Folia 运行/构建依赖加入 Lyrion `package.json`（审计阶段未安装/未修改）；许可证门禁与依赖审计是否同步更新。
4. F1 的 Tauri 验证方式：使用独立 `tauri.folia.conf.json` 还是浏览器 Vite 验证；是否允许在 F1 调整 `tauri.conf.json`（建议不允许，F2 再动）。
5. F1 是否先不迁移 `img/`、`electron/`、原生/模型资源（建议不迁移，仅保留 UI 所需静态资源并记录来源）。

---

**审计结论**：Folia 原版前端主体（组件、CSS、动画、28 套可视化、设置/命令面板/资料库套件 UI）具备高保留度，迁移的最大工作量不在重写页面，而在（1）用 Lyrion Tauri IPC Adapter 替换 Electron/Node 与本地音频/IndexedDB/File System Access 数据层；（2）补齐 Lyrion 当前缺失的扫描、歌词、封面、设置写入、队列写/持久化、播放列表/历史写入、音频分析等后端能力；（3）解决 AGPL 许可证门禁与合规文件。建议按 F1 → F7 推进，F1 仅做源码/独立构建/许可证基线与最小脚手架，不触碰 Rust 后端。
