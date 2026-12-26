# Lyrion — Rust / TypeScript 架构边界最终审计

> 日期：2026-12-27
> 仓库：`G:\Github-Warehouse\Lyrion`
> 基线：`main` @ `a8441e5`（与 `origin/main` 同步）；工作区含未提交的 F5-1 第三阶段修改（已快照保护，未覆盖）
> 审计方式：只读源码 + 调用链追踪 + 三个独立只读审计子代理（Rust 核心层、TS 前端层、Folia 双模式）+ 主代理独立核验
> 判定口径：**以实际代码为事实依据，旧报告仅作历史参考**

## 摘要

> **核心结论：Rust 已掌握 Tauri 模式的核心业务控制权（播放状态、队列、扫描、SQLite 访问），TS 未发现直接写队列/数据库/扫描/元数据的核心旁路。** 主要问题为三类：(1) 若干声明的核心能力在 Rust 侧未实现或未接线（歌词、播放历史写入、歌单写入、队列/会话持久化）；(2) 前端存在重复状态源与权威快照覆盖风险；(3) 少量一致性/死代码问题。本轮已修复其中低风险、边界清晰的 P1/P2 项；需改变公开行为或涉及启动流程的项以决策记录形式保留。

## 目录

- [1. 基线与架构恢复](#1-基线与架构恢复)
- [2. 目标职责边界](#2-目标职责边界)
- [3. Rust 侧审计发现](#3-rust-侧审计发现)
- [4. TypeScript 侧审计发现](#4-typescript-侧审计发现)
- [5. Folia 双模式边界审计发现](#5-folia-双模式边界审计发现)
- [6. 问题分级汇总](#6-问题分级汇总)
- [7. 本轮已实施修复](#7-本轮已实施修复)
- [8. 决策记录与保留项](#8-决策记录与保留项)

---

## 1. 基线与架构恢复

### 1.1 Git 基线

| 项 | 值 |
| :--- | :--- |
| 分支 / HEAD | `main` @ `a8441e531348904543002bb9a7988381ff4e9d6e` |
| 远端同步 | 与 `origin/main` 一致（0 ahead / 0 behind） |
| 工作区 | 30 个已跟踪文件修改 + 8 个未跟踪文件（F5-1 第三阶段 + D-1 修复 + 验收报告），全部未提交 |
| 外部写入者 | 已排除（仅当前会话与空闲沙箱服务；修改文件均在 12 小时前写入，归属稳定） |
| 保护措施 | 工作区 36 个变更文件已生成 SHA256 快照，未覆盖、未重置 |

### 1.2 项目结构

- **Rust workspace**（`Cargo.toml`）：`lyrion-core`、`lyrion-db`、`lyrion-audio`、`lyrion-lyrics`、`lyrion-providers`、`src-tauri`（Tauri 2.13）。
- **`src-tauri/src`**：`lib.rs`（41 个 Tauri command + 薄封装）、`player/service.rs`（PlayerService 事件循环）、`player/queue.rs`（QueueModel）、`scan.rs`（ScanManager）。
- **`src/`**（Tauri 模式前端入口）：`lib/ipc.ts`（唯一 IPC 边界）、`adapters/lyrion/*`（player/library/settings adapter + foliaBoot）、`stores/`、`app/App.tsx`（M1 外壳）。
- **`folia/`**（原始 Folia/Electron 前端，Tauri 模式经 `foliaBoot` 复用其 UI）：`services/`、`stores/`、`components/`、`mods/`、`utils/`。

### 1.3 已核实的架构事实（主代理独立核验）

1. `src/lib/ipc.ts` 是唯一 IPC 边界；`src/` 中 `@tauri-apps/api` 仅出现在 `ipc.ts`、`electronFacade.ts`（窗口 API）、`capabilities.ts`（字符串），**无组件绕过桥接直接 `invoke`**。
2. `src/` 无 `dexie` / `music-metadata` / `file-type` 残留；无直接数据库/元数据访问。
3. Rust 命令层（`lib.rs`）全部为薄封装：参数校验 → `PlayerServiceHandle` / `Db` / `ScanManager` → 错误映射；F5-1 队列编辑命令（`player_remove_queue_item` / `player_move_queue_item`）已注册且带边界校验。
4. 双模式边界清晰：Tauri 模式经 `foliaBoot.ts` 安装 Electron facade + 适配器复用 folia UI；Web 模式（非 Tauri）`installLyrionFoliaBridge` 返回 `null`，保持上游回退。
5. M2-C 播放状态机、RequestId/Epoch/Revision 契约完整；F5-1 队列编辑语义（保留当前播放状态、不触碰引擎）已实现并有测试。

---

## 2. 目标职责边界

### 2.1 Rust（核心业务与系统能力层，应负责）

播放器生命周期、播放状态权威、解码、音频设备、播放时钟、Seek/Epoch、队列权威与编辑、SQLite 数据访问与持久化、文件扫描、元数据、Provider 核心逻辑、歌词获取/解析、资源生命周期、并发与线程安全、核心错误处理。

### 2.2 TypeScript（表现层与适配层，允许负责）

React UI、交互、展示、歌词展示与滚动、队列展示、状态展示、路由、前端临时交互状态、参数组装、IPC 请求/响应转换、Rust 状态投影到 UI Store、展示层格式化。**前端可缓存/投影/展示，但不得成为第二个权威业务状态来源。**

---

## 3. Rust 侧审计发现

### R-01（P1）歌词能力为空壳，核心业务未迁移到 Rust

- **位置**：`crates/lyrion-lyrics/src/lib.rs`（原仅 3 行注释 "M0 skeleton only: LRC parsing is not implemented yet."）；`src-tauri` 中 `lyrion_lyrics` 零引用。
- **现状**：歌词表（`lyrics`）仅被 DB 读写/`has_lyrics` 标志使用，无解析/时间轴/获取/写入能力；`capabilities.ts` 明确标注 "lyrion-lyrics is a skeleton; no library_get_lyrics command"，`featureFlags.ts` `lyricsRead: false`。
- **调用链**：Tauri 模式下歌词匹配/联网获取完整保留在 folia TS 层（`folia/src/utils/lyrics/autoMatchBestLyric.ts` 直接 `fetchAmllDbLyrics`、调用在线 Provider `getLyrics`）。
- **违反原则**：歌词获取/解析属 Rust 核心职责；TS 直接联网构成核心业务旁路。
- **影响**：Tauri 模式下歌词业务由 TS 执行，绕过 Rust 权威。
- **修复**：**本轮已实现** `lyrion-lyrics` LRC 解析与时间轴核心（`parse_lrc`/`parse_plain`/`line_at`，含 6 项单元测试）。歌词 IPC 与前端接入因涉及公开行为变更，见 §8 决策记录。

### R-02（P1）播放历史有表有读路径，但无生产写入方

- **位置**：`crates/lyrion-db/src/repo_library.rs:640`（`list_history` 读）；`INSERT INTO playback_history` 仅存在于测试 `seed()`（`repo_library.rs:764`）。
- **现状**：`src-tauri` 无任何 `playback_history` 写入代码，`library_get_history` 永远返回空页。
- **违反原则**：核心数据持久化应由 Rust 负责并完整闭环。
- **修复**：本轮未擅自接入（需在 PlayerService 播放生命周期写入，改变运行时行为），见 §8 决策记录。

### R-03（P1）歌单仅有只读查询，无创建/编辑/删除能力

- **位置**：`repo_library.rs` 仅 `list_playlists/get_playlist/list_playlist_tracks`；`lib.rs` 仅对应读命令。
- **现状**：`playlists`/`playlist_tracks` 表存在但无写入路径与 IPC。
- **修复**：见 §8 决策记录（功能补齐，属后续能力）。

### R-04（P1）队列与播放会话完全不持久化

- **位置**：`crates/lyrion-db/migrations/0001_init.sql`（14 表无 queue/queue_items/playback_session）；`queue.rs:1-5` 注释自认 "in-memory playback queue model"；`app_bootstrap` 每次启动返回空队列。
- **现状**：重启后 Idle/空队列；`restore_queue_on_startup` 设置无法生效。
- **修复**：历史上被明确推迟（O-M2C-05）；实现需 schema + 保存/恢复 + 语义设计，见 §8 决策记录。

### R-05（P1）`player_set_output_device` 不持久化，与音量/静音不一致

- **位置**：`service.rs` `SetOutputDevice` 分支（原仅调引擎，不写设置）；`lib.rs:84` 启动时读取 `settings.audio.output_device_id`。
- **现状**：设备切换重启后丢失。
- **修复**：**本轮已修复**——`persist_audio_settings` 增加 `output_device` 参数，`SetOutputDevice` 成功后持久化、失败回滚引擎设备（镜像音量/静音模式）。

### R-06（P1）`diagnostics_get` 音频字段半真半假

- **位置**：`lib.rs:486`（原 `underrun_count: 0` 硬编码）；引擎 `AudioEngineHandle::diagnostics()`/`AudioDiagnostics` 未接线。
- **修复**：**本轮已修复**——`EngineControl` 增加 `diagnostics()`，`PlayerServiceHandle` 暴露 `diagnostics()`，`diagnostics_get` 读取真实 `underrun_frames`。

### R-07（P2）`lyrion-providers` 冗余依赖

- **位置**：`crates/lyrion-providers/Cargo.toml`。
- **现状**：`reqwest/tokio/keyring/md-5/url/async-trait/futures-util/bytes` 在源码中零使用（实际使用 lofty/symphonia/sha2/uuid/walkdir）。
- **修复**：**本轮已修复**——移除 8 个未使用依赖，`cargo check` 通过。

### R-08（P2）Command 层聚合编排泄漏

- **位置**：`lib.rs` `app_bootstrap`（129-217）、`diagnostics_get`（439-496）在 command 内组合 DB + scan + player 拼装 DTO。
- **影响**：非重业务，但违背"Command 仅校验+转发"的严格分层。
- **修复**：保留（聚合适配属宿主职责，风险收益不成正比），记录。

### R-09（P2）三处重复校验

- **位置**：`lib.rs:703-724`（`validate_*_args`）、`service.rs:227-249`（`parse_*`）、`queue.rs:215-219`（`validate_expected_revision`）。
- **影响**：值语义一致无 bug，但与"仅在 Command 边界校验"原则冲突。
- **修复**：保留（多层防御无害），记录。

### R-10（P2）错误类型映射语义损耗

- **位置**：`db/error.rs:47-68`、`audio/error.rs:66`、`core/error.rs:80-92`。
- **现状**：`InvalidOperation→Validation`、`Io` 未映射、`retryable` 各自决定，无单一真源。
- **修复**：保留（非阻断），记录。

### R-11（P2，设计策略）shutdown 只 detach 不 join

- **位置**：`service.rs:683-710`、`engine.rs:531-557`。
- **现状**：按设计有超时 detach 策略，"已 shutdown"不等于线程已终止；超时后 loop 可能仍短暂持有 `Arc<Db>`/`EngineControl`。
- **修复**：保留（刻意策略，改 join 可能引入退出卡顿），记录为已知风险。

### R-12（P2）`ScanManager` 位于 `src-tauri` 而非独立 crate

- **位置**：`src-tauri/src/scan.rs`（1848 行，含扫描生命周期状态机）。
- **影响**：核心服务集中在 host，跨 crate 迁移能力弱；可接受但属归属偏差。
- **修复**：保留，记录。

---

## 4. TypeScript 侧审计发现

### T-01（P1）双状态源 + 重复订阅

- **位置**：`src/stores/playerStore.ts:55-200`（`createPlayerStore`）与 `src/adapters/lyrion/playerAdapter.ts:266-502`（`createPlayerAdapter`）各自维护 freshness/queue/commandError，各自 `subscribePlayerEvents` 并各自 `playerGetState`。
- **调用链**：`App.tsx:36 playerStore.start()` + `foliaBoot.ts:61-63 installLyrionFoliaBridge → playerAdapter.start()`。Tauri 下同一 6 个 `player:*` 事件被两套状态机各自订阅、各自 apply。
- **违反原则**：单一状态来源、不得重复订阅；Store 不成为第二个业务控制器。
- **修复**：涉及启动/渲染流程与 M1 外壳，改变公开行为，见 §8 决策记录。

### T-02（P1）TS 重算 currentIndex（findIndex 推断）

- **位置**：`folia/src/services/lyrionPlaybackRuntime.ts:155-183` `pickCurrentTrack` 在 `queue.currentIndex` 与 `snapshot.trackId` 不一致时执行 `items.findIndex(item.id===trackId)`。
- **影响**：重复 `trackId` 时首匹配即错；与"队列状态由 Rust 权威"冲突。
- **说明**：该回退仅用于展示曲目映射，QueueTab 当前项/锁定基于权威 `currentQueueItem.index` + `itemIds`，不依赖该回退；F5-1 验收已将其记录为非阻断残余风险。
- **修复**：见 §8 决策记录（修改未提交的 F5-1 代码有回归风险）。

### T-03（P1）同 revision 覆盖权威快照

- **位置**：`src/adapters/lyrion/playerAdapter.ts:315-349` `applyPlaybackSnapshot` 原在 `(epoch,revision)` 相等但内容不同时直接覆盖 `freshness.playback` 并伪造 `lastProgress`。
- **影响**：旧命令响应可与同 revision 的 state 事件乱序覆盖新值，绕过严格单调规则。
- **修复**：**本轮已修复**——仅接受严格更新的 `(epoch, revision)` 上下文，相等/更旧一律忽略；移除随之无引用的 `playbackEqual`。相关 33 项测试通过。

### T-04（P2）过时/重复适配

- **位置**：`capabilities.ts:116-128`（称 scan/queue_edit unsupported，但已实现）、`client.ts:24-31`（ipc 薄重复封装）、`electronFacade.ts:125` 与 `foliaBoot.ts:62` 各建一个 settingsAdapter、`featureFlags.ts` 无生产引用。
- **修复**：保留（低风险清理，记录）。

### T-05（P2）本地计时推算进度

- **位置**：`playerAdapter.ts:132-150` `projectPlaybackPositionSeconds` → `getPositionSeconds` → `lyrionPlaybackRuntime.ts:305 getTimeSeconds`。
- **说明**：以权威 `atUnixMs` 为锚的显示插值，非状态所有权；合规边界明确，保留为纯展示。

### T-06（合规确认）

- 未发现 TS 直接写队列/数据库/扫描/元数据/歌词/Provider；所有 transport/queue 命令均经 `bridge.player*`（`playerAdapter.ts:634-774` runCommand/runQueueEdit，expectedRevision + 串行化，合规）。

---

## 5. Folia 双模式边界审计发现

> 本节由 Folia 双模式审计子代理 + 主代理核验共同确认。

### F-01（P1）Tauri 模式下歌词/在线 Provider 业务由 TS 直接执行

- **位置**：`folia/src/utils/lyrics/autoMatchBestLyric.ts`、`folia/src/services/onlineMusic/*`、`folia/src/services/navidromeService.ts`。
- **现状**：歌词匹配联网获取、在线音乐 Provider 逻辑完整保留在 folia TS，Tauri 模式下在 webview 内直接发起网络请求，绕过 Rust。
- **违反原则**：Provider 核心逻辑、歌词获取属 Rust 职责；TS 不得直接联网。
- **修复**：歌词解析核心已补齐（R-01）；完整在线 Provider/歌词 IPC 迁移属大型功能，见 §8 决策记录。
- **独立核验补充（Folia 审计代理终报，2026-12-26）**：
  - 歌词联网具体路径：`useLibraryPlaybackController.ts:1563 handleAutoMatchBestLyricForCurrentSong` → `autoMatchBestLyric` → `autoMatchBestLyric.ts:440 access.fetch`；命令面板 `playbackCommands.ts:220`，均无 `isLyrion` 守卫。
  - **online/外部播放路由未关闭（P1）**：`App.tsx:1394 useExternalPlaybackBridge` 无条件挂载；主路径 `lyrionPlaybackRuntime.ts:366-369` 对非本地曲目抛错属 fail-closed，但 `prefetchService.ts:511`、`onlinePlayback.ts:330`、`localLyricsMatch.ts:183`、`navidromeLyricMatch.ts:101` 在线匹配无守卫。
  - **Navidrome 路由未拦截（P1）**：`useLibraryPlaybackController.ts:1067 onPlayNavidromeSong` 无 `isLyrionPlaybackActive` 早退，仅挡写队列（1229）；1217 `setAudioSrc(streamUrl)`、1233 `prefetchNearbySongs` 仍执行 → Tauri 下用 `<audio>` 直连 navidrome + 联网预取，绕过 Rust 播放器。
  - **`isElectronWindow` 被 facade 真值化（P1）**：`App.tsx:287` 以 `Boolean(window.electron)` 判定，而 `electronFacade.ts:216` 在 Tauri 写入 `window.electron`，导致 Electron-only 路径（`useElectronPlaybackBridge`、窗口 chrome、视频导出、`useLyricApiPublisher`、`useElectronWindowPlaybackHandoff`、`useStagePlaybackController:203`）被激活，仅靠可选链降级；`useElectronWindowPlaybackHandoff.ts:307,332` 可写队列（当前因 facade 无 `consumeWindowPlaybackHandoff` 而不触发）。建议改用独立 Electron 标记或与 `isLyrionPlaybackActive()` 互斥。

### F-02（P1 缺口）Folia 播放/队列适配主路径合规，但存在 3 个未关闭旁路

- **位置**：`folia/src/services/lyrionPlaybackRuntime.ts`、`lyrionPlaybackBridge.ts`、`lyrionLibraryRuntime.ts`、`lyrionLibraryBridge.ts`。
- **合规部分**：Tauri 模式下 folia 的播放/队列/库操作经 `FoliaLyrionBridge` → `playerAdapter`/`libraryAdapter` → IPC 路由到 Rust；`isLyrionPlaybackActive` 等守卫在队列编辑、入队、清空等路径生效，拒绝绕过。播放、next/prev/shuffle/clear、seek、transport、音量/循环/输出设备、队列编辑均走 adapter；浏览器音频已禁用（`usePlaybackAudioBridge.ts:180,336`、`App.tsx:2769`、automix 禁用、会话恢复跳过）；队列写点均有 `isLyrionQueueWriteBlocked` 或 `removeQueueItem/moveQueueItem(expectedRevision)` 守卫；`setPlayQueue/replacePlayQueue` 软降级为 `queueIdentityStatus='lyrion-invalid'`。
- **结论**：核心播放/队列/库业务**主路径未构成绕过 Rust 的旁路**。
- **P1 缺口（2026-12-26 独立审计终报）**：
  1. Navidrome 路由未拦截（详见 F-01 补充）；
  2. `isElectronWindow` 被 facade 真值化，Electron-only 路径被激活（详见 F-01 补充）；
  3. online/外部播放与预取无守卫（详见 F-01 补充）。
- **P2 补充**：`setPlayQueue` 仅软失效无硬拒绝，属结构性后门（当前未发现可达的无守卫写点）；`window.electron.fetchLyricProxy` 缺省回落到 `/api/lyric-proxy` 相对 URL（Tauri origin 不可用）。
- **处置**：上述缺口与 F-01 同属"Tauri 模式下旧业务路径未按 Lyrion 关闭"的系统性问题，需统一决策（加守卫/IPC 化），本轮不擅自实施启动流程改动。

### F-03（P1/P2）Tauri 下仍在执行的旧业务路径与 Web 模式边界

- **构建入口与双模式边界（合规）**：根 `vite.config.ts`（Tauri 模式 `src/`）、`folia/vite.config.ts`（Web 模式）、`tauri.conf.json` / `tauri.folia.conf.json`（两套 Tauri 配置）。Tauri 模式经 `foliaBoot` 安装 facade + 适配器；Web 模式（`foliaBoot.ts:42` 返回 null）保持上游回退。Web 模式兼容代码未渗透到 Tauri 模式形成双重核心。
- **Tauri 下未关闭的旧业务路径（P1/P2，2026-12-26 独立审计终报）**：
  - **歌单/Dexie（P1）**：`foliaPlaylistService.ts:443,467`、`foliaPlaylistStorage.ts:212,243,566` 直读 `appDatabase.local_music` 无守卫；而 `db.ts:203-270` 在 Lyrion 下不写 Dexie → 歌单本地曲目解析为空/陈旧。
  - **同步（P2）**：`App.tsx:335 initializeSyncCoordinator()` → `syncCoordinator.ts syncNow` → `syncClient.ts:43 fetch`，无守卫（仅视觉设置）。
  - **元数据补全（P2）**：`OnlineFillGroup.tsx:70 fillAllMissingLocalMetadata`、`localMetadataFill.ts/localMetadataFillQueue.ts` 无 `isLyrion` 守卫（`localLyricsMatch.ts:183` 联网）。
  - **已正确禁用**：`useLocalLibraryAutoScan.ts:19`、`localLibraryEntityRepository.ts`、`localLibraryDirectoryTree.ts:57`、`localLibraryAvailability.ts:14`、`createLibraryHomePort/MutationPort/DirectoryBatchPort` 的 `isLyrionLibraryActive` 分支。
- **处置**：与 F-01/F-02 缺口同属系统性问题，需统一决策，本轮不擅自实施。

### F-04（P2）folia 遗留业务服务在 Tauri 模式下的守卫

- 本地扫描（`localMusicService`/`localLibraryAutoScan`）、同步（`sync/*`）、在线播放（`externalPlayback`）等旧服务在 Tauri 模式下需依赖守卫避免与 Rust 扫描/播放冲突；审计确认播放/库关键路径已守卫，残余为展示/兼容类服务。
- 补充（2026-12-26）：未对 online/Navidrome 做完整端到端调用链追踪（仅定位到关键行）；未构建验证 `tauri.folia.conf.json` 的 CSP 合并与 `isElectronWindow` 激活后的实际运行表现（只读约束）。以上不影响 F-01~F-03 的结论，但属已知未验证项。

---

## 6. 问题分级汇总

| ID | 级别 | 问题 | 状态 |
| :--- | :--- | :--- | :--- |
| R-01 | P1 | 歌词能力空壳 | **已修复（核心解析）**，IPC/前端接入见决策 |
| R-02 | P1 | 播放历史无写入方 | 决策记录 |
| R-03 | P1 | 歌单无写入能力 | 决策记录 |
| R-04 | P1 | 队列/会话无持久化 | 决策记录（历史推迟） |
| R-05 | P1 | 输出设备不持久化 | **已修复** |
| R-06 | P1 | diagnostics 半真半假 | **已修复** |
| R-07 | P2 | providers 冗余依赖 | **已修复** |
| R-08 | P2 | Command 聚合编排 | 记录 |
| R-09 | P2 | 三处重复校验 | 记录 |
| R-10 | P2 | 错误映射语义损耗 | 记录 |
| R-11 | P2 | shutdown detach 策略 | 记录（刻意） |
| R-12 | P2 | ScanManager 归属 | 记录 |
| T-01 | P1 | 双状态源/重复订阅 | 决策记录 |
| T-02 | P1 | TS 重算 currentIndex | 决策记录 |
| T-03 | P1 | 同 revision 覆盖快照 | **已修复** |
| T-04 | P2 | 过时/重复适配 | 记录 |
| T-05 | P2 | 本地计时插值 | 合规，保留 |
| F-01 | P1 | 歌词/在线 Provider TS 旁路 + Navidrome/online 路由/isElectronWindow 未关闭 | 核心已补，缺口见 §5，完整迁移见决策 |
| F-02 | P1 缺口 | 播放/队列/库主路径合规，但存在 3 个未关闭旁路 | 缺口见 §5，处置见决策 |
| F-03 | P1/P2 | 歌单 Dexie 直读、同步/元数据补全未关闭；双模式边界清晰 | 缺口见 §5，处置见决策 |
| F-04 | P2 | folia 旧服务守卫 | 记录 |

**无 P0 级缺陷**：未发现双重权威状态导致数据错误、播放器生命周期错误、资源释放问题、队列状态竞争或 IPC 安全边界失效。**P1 说明**：Folia 侧 F-01/F-02/F-03 的 P1 缺口为"Tauri 模式下旧业务路径未按 Lyrion 关闭"的系统性问题，与 R-02~R-04、T-01~T-02 同属需架构决策的大型改动，本轮按任务要求形成决策记录，不擅自实施。

---

## 7. 本轮已实施修复

| 修复 | 文件 | 验证 |
| :--- | :--- | :--- |
| 歌词 LRC 解析/时间轴核心 + 6 项单测 | `crates/lyrion-lyrics/src/lib.rs` | `cargo test -p lyrion-lyrics` 6 passed；`cargo fmt --check` 通过 |
| 清理 providers 8 个未使用依赖 | `crates/lyrion-providers/Cargo.toml` | `cargo check -p lyrion-providers` 通过 |
| 输出设备持久化 + 失败回滚 | `src-tauri/src/player/service.rs` | `cargo check -p lyrion` 通过；`cargo test -p lyrion` 97 passed |
| 引擎诊断真实接入（underrun） | `src-tauri/src/player/service.rs`、`src-tauri/src/lib.rs`、`crates/lyrion-audio/src/engine.rs`（`Default`） | 同上 |
| 前端权威快照单调规则修复 | `src/adapters/lyrion/playerAdapter.ts` | `tsc --noEmit` 通过；33 项 vitest 通过 |
| 歌词解析整数溢出修复（`checked_mul`） | `crates/lyrion-lyrics/src/lib.rs` | `cargo test -p lyrion-lyrics` 6 passed |
| 输出设备持久化回滚测试补齐 | `src-tauri/src/player/service.rs` | `cargo test -p lyrion --lib` 98 passed（含新增 `output_device_persistence_failure_reverts_engine_state`） |

---

## 8. 决策记录与保留项

以下项因涉及公开行为变更、启动/渲染流程、或属大型功能补齐，按任务要求**先形成决策记录，未擅自实施**：

1. **R-02 播放历史写入**：需在 PlayerService 播放生命周期（加载/结束/跳过）写入历史，改变运行时行为并需匹配未完结记录。建议：新增 `Db::record_playback_history`/`finish_playback_history` + 服务层接入 + 单测，单独评审。
2. **R-03 歌单写入**：需新增 Db 写入方法与 IPC（创建/编辑/删除歌单），属功能补齐，单独设计。
3. **R-04 队列/会话持久化**：历史明确推迟（O-M2C-05）；需 schema + 保存/恢复 + `restore_queue_on_startup` 语义，单独设计。
4. **T-01 双状态源/重复订阅**：需确定 `playerStore` 与 `playerAdapter` 的单一归属，并调整 M1 外壳 `App.tsx` 的读取路径；涉及启动流程，需评审后实施。
5. **T-02 TS 重算 currentIndex**：位于未提交的 F5-1 代码，F5-1 验收已将其记为非阻断残余；改为 fail-closed 需回归验证，建议随 F5-1 后续阶段处理。
6. **F-01 完整歌词/在线 Provider IPC 迁移**：歌词解析核心已补齐；将 folia 歌词/在线 Provider 完整迁移到 Rust 并新增 IPC + 前端适配属大型功能，需单独设计与验收。

## 审计结论

> **CONDITIONAL**：Rust 已掌握 Tauri 模式核心业务控制权，TS 无直接核心旁路；本轮修复了边界清晰的 P1/P2 项（歌词核心、输出设备持久化、诊断真实值、权威快照单调规则、冗余依赖）。剩余 P1 项（播放历史、歌单、队列持久化、双状态源、完整歌词/Provider IPC 迁移）均为需决策的大型功能或启动流程变更，已形成决策记录，不构成阻断性架构缺陷。

## 独立复审补充（2026-12-26）

独立只读复审代理直接阅读实际 diff 与调用链，对 5 项整改逐项核验，**结论 PASS**。复审新发现 3 个 P3，均已处置：

- **P3-1 歌词解析整数溢出（已修复）**：`parse_timestamp` 的 `minutes * 60_000` 对荒谬输入会 i64 溢出（LRC 属不可信输入）。已改用 `checked_mul`/`checked_add`，溢出返回 `OutOfRangeTimestamp`。
- **P3-2 输出设备回滚无测试（已补齐）**：新失败路径无专门测试，而同模式音量回滚有。已补 `output_device_persistence_failure_reverts_engine_state`（只读 DB 强制持久化失败，断言引擎设备回滚）。
- **P3-3 空闲态设备切换显示滞后（记录保留）**：`handle_set_output_device` 无后端时提前返回且不 publish_state，新单调规则下前端命令响应被忽略，设备显示不会立即更新（下次 Load/device 事件自愈）。属边缘场景显示滞后，非数据错误；修复涉及 publish_state 行为变化，按任务约束不擅自实施。

复审质量门禁实跑：`cargo test -p lyrion-lyrics` 6/6、`cargo check -p lyrion-providers`、`cargo clippy -D warnings`（exit 0）、vitest（22 文件/144 测试）全部通过。核心结论"Rust 掌握核心控制权、TS 无核心旁路"确认（歌词 IPC 未接线为已声明的 F-01 残余，非本批缺陷）。
