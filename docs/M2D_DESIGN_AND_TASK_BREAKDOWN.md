# Lyrion M2-D 前置调研、架构设计与任务拆分

> 文档性质：设计规划文档（只读调研产出）。本轮**未修改任何业务代码、测试代码或既有报告**，未新增依赖、未改动数据库 schema、未改动 IPC 契约。
>
> 基线：分支 `main`，HEAD `e7abb6897a9bf7dc271be45eb745b0c3c58692ed`（与 `origin/main` 一致），工作区干净。
>
> 状态声明：M2-C.3 当前验收状态为 **CONDITIONAL PASS**（见 `docs/M2C3_FINAL_GATE_CLOSURE_REPORT.md`），**不是**正式 PASS。本文档不改变该结论。
>
> 注：本文引用的 `TAURI_API_CONTRACT.md`、`PERFORMANCE_TARGETS.md`、`FRONTEND_ARCHITECTURE.md` 为**仓库外研究文档**（位于 `Folia-Research/architecture/`），不在本仓库内，链接需以该外部路径为准。

---

## 1. 当前项目状态

| 项目 | 实际状态 | 依据 |
| --- | --- | --- |
| 当前分支 / HEAD | `main` / `e7abb6897a9bf7dc271be45eb745b0c3c58692ed` | `git rev-parse HEAD`、`git status --short`（干净） |
| 最近提交 | `e7abb68`（关闭 M2-C.3 最终门禁并记录 CI 勘误）、`75eb0c7`（P1-07 修复 + 时序测试修复）、`20deeb5`（P1-3 桌面验证）、`7393111`（P1-2 测试）、`531cd95`（P1-1 测试） | `git log` |
| M2-C.3 验收 | CONDITIONAL PASS；本地验证通过；GitHub Actions Run #18（`51060758448`，commit `75eb0c7`）已 SUCCESS；Run #19（`51065578259`，commit `e7abb68`）为文档提交，以实际结果为准 | `docs/M2C3_FINAL_GATE_CLOSURE_REPORT.md`、`docs/M2C3_CI_FAILURE_INVESTIGATION.md` |
| 后端播放链路 | 已实现本地文件播放、播放状态机、队列（内存）、错误归因与去重、输出设备枚举/切换 | `crates/lyrion-audio`、`src-tauri/src/player` |
| 前端 | 仅 M1 壳（`App.tsx` 调用 `app_bootstrap`），**未订阅任何播放事件**，无页面/组件/Store | `src/app/App.tsx`、`src/stores/.gitkeep` |
| 自动化测试（HEAD 基线） | Rust：lyrion_lib 53、scan_to_db 2、lyrion-audio 76 + callback_realtime 1 + engine_callback_alloc 4 + engine_callback_stress 3、lyrion-core 12、lyrion-db 17、lyrion-providers 13、lyrion-lyrics 0；前端 Vitest 7（`ipc.test.ts` 5 + `App.test.tsx` 2） | 既有报告与源码清单（本轮未重跑） |
| 桌面验证设施 | `scripts/p13_validation/`（CDP 驱动、Tauri 测试配置、种子数据、冒烟脚本），`docs/p13_validation/final_gate/raw/` 留存 47/47 检查、645 IPC 采样 0 超时、11 张截图 | `docs/M2C3_FINAL_GATE_CLOSURE_REPORT.md` |

---

## 2. 路线图中的 M2-D 定义与证据

**结论：原始路线图没有正式定义 "M2-D"。**

- 已核对研究路线图 `G:\Github-Warehouse\Folia\Folia-Research\architecture\V0.1_SCOPE.md` §5：里程碑为 **M0（脚手架）、M1（骨架）、M2（本地音频播放核心）、M3（歌词与前端体验）、M4（远程 Provider 与设置完善）、M5（打磨与发布）**，不存在 M2-A/M2-B/M2-C/M2-D 的命名。
- M2-A / M2-B / M2-B.1 / M2-C / M2-C.1 / M2-C.2 / M2-C.3 是仓库执行过程中在报告里追加的子里程碑拆分（见根目录 `M2A_POC_REPORT.md`、`M2B_REPORT.md`、`M2B1_CALLBACK_SAFETY_REPORT.md`、`docs/M2C_REPORT.md` 等）。
- 仓库内对 "M2-D" 的引用是**事实性指向"前端播放 UI / 生产 UI 集成"**，而非正式路线图条目：
  - `docs/M2C_REPORT.md`：M2-D（前端播放 UI）可消费 `player:*` 事件与 `player_*` 命令。
  - `docs/M2C2_INDEPENDENT_REVIEW.md`：M2-D 生产 UI 集成、M2-D 需重新实现前端事件分类规则。
  - `docs/M2C3_SECOND_REVIEW.md` P2-2：M2-C.3 设计 §5.2 的前端分类新鲜度规则尚未实现，应在 M2-D 实现并测试。
  - `docs/M2C2_DESKTOP_SMOKE_TEST_PLAN.md`：生产 UI 目前没有播放入口，M2-D 接入。
  - `docs/M2C_OPEN_DECISIONS.md`：O-M2C-10（队列编辑）、O-M2C-11（播放历史）、O-M2C-12（歌词联动）延期至后续（未明确归属 M2-D）。
- 路线图 **M3** 明确包含：前端 `AppShell`/路由/stores/资料库页面/播放器/队列/设置/主题；歌词样式与同步；无障碍与减少动效；验收场景 1–8、11（本地部分）人工通过；L1 初始测量；前端单测/组件测试通过。
- 因此本文档把 M2-D 的**实际目标**定义为：**"生产前端应用壳 + 本地资料库浏览 + 播放控制 UI + 设置/扫描管理 UI，以及为支撑它们所必需的只读资料库/设置/扫描后端 IPC 能力"**（即路线图 M3 的前端与本地资料库部分在 M2-C.3 播放内核之后的落地阶段）。**该目标及边界等待项目负责人/架构师确认**，本文档不将其视为已批准计划。
- 明确**不**将以下内容擅自归入 M2-D：Opus 支持、Navidrome 远程 Provider、HTTP Range 流式播放、插件系统、歌词样式/同步、播放队列编辑、播放历史、播放队列持久化（这些要么属于 M4/后续，要么在 O-M2C 决策中延期，需负责人单独裁决）。

---

## 3. 当前架构现状（基于源码核实）

### 3.1 Rust Workspace 职责与依赖

| Crate | 职责（源码核实） | 状态 |
| --- | --- | --- |
| `crates/lyrion-core` | 无 I/O；DTO/领域类型/错误/路径/设置模型；`API_VERSION = 1`。`types.rs` 已定义 `TrackSummary/TrackDetail/AlbumSummary/AlbumDetail/ArtistSummary/ArtistDetail/PlaylistSummary/PlaylistDetail/HistoryEntry/ScanInfo/PlaybackStateSnapshot/QueueSnapshot/PlayerStateView/SettingValues/BootstrapData` 等 | 【已实现】DTO；【未实现】与 UI 浏览对应的全部命令绑定 |
| `crates/lyrion-db` | rusqlite bundled；单 `Mutex<Connection>`；迁移 v1 共 14 张表（providers、library_roots、cover_assets、artists、albums、tracks、track_artists、album_artists、lyrics、playlists、playlist_tracks、playback_history、app_settings、scan_tasks），已有 album/disc/track、sort_title、artist_display、search_text、availability、playlist 顺序等索引 | 【已实现】连接/迁移/设置/根目录/扫描写入/Provider 元数据读写/备份；【未实现】资料库浏览/搜索/播放列表 CRUD/历史查询/扫描编排查询 |
| `crates/lyrion-audio` | cpal 输出、symphonia 解码、rubato 重采样、ringbuf、crossbeam-channel；控制线程 `lyrion-audio-control`；`AudioEngineHandle` 同步命令（发送超时 500ms、确认超时 5s）；事件 `StateChanged/PositionTick(1Hz)/TrackEnded/Error/DeviceChanged/Underrun`；`AudioSource::LocalFile` 为唯一来源；`shutdown` 有界 2s detach | 【已实现】本地文件播放/暂停/停止/seek/音量/静音/设备/1Hz 进度；【部分实现】仅本地文件源；【约束】`stream.rs` 实时回调安全自 `56ed336` 起未改，M2-D 禁止触碰 |
| `crates/lyrion-providers` | 本地扫描（目录遍历、元数据解析、指纹、封面提取）；`ProviderRepository` trait；Navidrome 仅枚举/能力声明占位 | 【已实现】`local::scan_root` 同步逐文件扫描；【未实现】扫描任务编排/后台工作线程/进度事件、Navidrome、远程流 |
| `crates/lyrion-lyrics` | 仅骨架（`LRC parsing is not implemented yet`） | 【未实现】 |
| `src-tauri`（`lyrion` 宿主） | `lib.rs` 注册 21 个 `async` 命令（全部经 `run_blocking` 包装 `spawn_blocking`，`JoinError → INTERNAL`）；`player/service.rs` 为 `lyrion-player-loop` 事件循环，维护队列、状态快照、去重集合（`RecentEndedSet` 64、`RecentErrorSet` 128、`RecentCommandErrorSet` 64）、`Repeat::One`、`shutdown` 6s；`player/queue.rs` 为内存 `QueueModel`（items/current_index/repeat/shuffle 固定顺序/revision），无持久化、无编辑 | 【已实现】播放命令 + 事件 + 状态/队列快照；【部分实现】错误归因/去重；【未实现】资料库浏览/扫描/设置写入/队列编辑/持久化/历史 |

### 3.2 Tauri IPC 边界

- 当前注册命令（`src-tauri/src/lib.rs`，共 21 个）：`app_bootstrap`、`settings_get`、`library_list_roots`、`providers_list`、`diagnostics_get`、`player_get_state`、`player_get_queue`、`player_load`、`player_play`、`player_pause`、`player_stop`、`player_seek`、`player_set_volume`、`player_set_muted`、`player_set_output_device`、`player_next`、`player_previous`、`player_set_repeat`、`player_set_shuffle`、`player_set_queue`、`player_list_output_devices`。 【已实现】
- 事件（前端 `src/lib/ipc.ts` 的 `subscribePlayerEvents`）：`player:state`、`player:progress`、`player:track-ended`、`player:error`、`player:device-changed`、`player:underrun`。 【已实现】
- 路线图契约 `TAURI_API_CONTRACT.md` 中的资料库浏览/搜索/播放列表/历史/根目录增删/扫描启停/`settings_update`/`providers_*`/`audio_*` 等命令**尚未在宿主注册**。 【未实现】
- 命名差异需在实现前裁决：契约使用 `audio_list_devices`/`audio_set_device`，当前实现为 `player_list_output_devices`/`player_set_output_device`；契约 `queue_*` 与当前 `player_set_queue` 并存；`resolve_track` 语义在 `M2C3_DESIGN.md` §4.2.8 与 `M2C_IPC_CONTRACT.md` §3.4 间存在 P2-03 未决歧义。 【待验证/待裁决】
- 能力/安全：`tauri.conf.json` 配置了 CSP，capabilities 仅 `core:default`；`getCurrentWindow().close()` 被 ACL 拒绝（P2-07）。 【已实现/已知限制】

### 3.3 播放状态、事件与请求关联

- `PlaybackStateSnapshot` 字段：`status/buffering/track_id/position_ms/at_unix_ms/duration_ms/epoch/request_id: Option<u64>/revision/error_revision/volume/muted/output_device/error`。`PlayerStateView = { playback, queue }`。 【已实现】
- P1-07 修复后 `emit_command_error` 仅在 `snapshot.error` 存在、code 与 message 相同且 `snapshot.request_id == Some(request_id)` 时复用旧 `ErrorSig/error_revision`；不同 `request_id` 的失败产生新错误版本。 【已实现】
- 前端当前只有 `isStalePlaybackEvent` 纯函数（`src/lib/ipc.ts`），**没有**实现 `M2C3_DESIGN.md` §5.2 要求的按事件类别的新鲜度规则（`player:state` 严格较新；`player:progress` 仅拒绝更旧上下文、允许同 revision；`track-ended` 忽略更旧 epoch；`error` 不被 revision 丢弃、旧 epoch 不污染当前 UI、按 ErrorSig 幂等；`device` 按序应用最新；`underrun` 累加 `countDelta`；`requestId` 不用于新鲜度）。 【未实现】

### 3.4 数据层与扫描

- 14 张表与所需索引已覆盖 M2-D 的只读浏览/搜索/播放列表/历史读取，**无需 schema 变更**。 【已实现】
- `lyrion-db` 仅有写入/扫描/设置/根目录方法，无分页浏览、搜索、详情、播放列表 CRUD、历史查询。 【未实现】
- `lyrion-providers` 仅同步 `scan_root`，无扫描任务生命周期（queued/running/cancelled）、无进度事件、无取消机制。 【部分实现】

### 3.5 前端状态层与事件订阅

- `src/app/App.tsx` 仅调用 `ipc.appBootstrap()` 并展示摘要，**不订阅** `player:*` 事件；`src/stores`、`src/pages`、`src/components`、`src/features` 仅 `.gitkeep`。 【未实现】
- `src/lib/ipc.ts` 提供完整 21 命令桥接与 6 事件订阅（返回取消函数），`src/lib/types.ts` 镜像 DTO；`src/test/mockIpc.ts` 提供测试桩；Vitest + React Testing Library + jsdom 已配置；未引入状态库（`FRONTEND_ARCHITECTURE.md` 设计为 `useSyncExternalStore`）。 【已实现】

### 3.6 音频解码/线程/关闭

- 控制线程 + 音频回调线程分离；命令有界超时；`shutdown` 有界；1Hz 进度事件；`stream.rs` 实时回调安全（M2-B.1）。 【已实现】
- 生产应用关闭路径受 ACL 限制（P2-07）；`tauri dev` 空白页（P2-06）。 【待验证/已知问题】

### 3.7 现有自动化测试与桌面验证覆盖

- Rust：核心/DB/Provider/音频引擎/回调安全/宿主命令辅助函数均有测试；缺失：资料库浏览/搜索/扫描编排（功能未实现）；P2-01 `RecentErrorSet` 128 淘汰测试、P2-02 `Repeat::One` Prepared 失败端到端测试。 【已实现/部分覆盖】
- 前端：仅 `ipc.ts` 路由与 `App` 引导测试；无 Store、无播放 UI、无分类新鲜度测试。 【部分实现】
- 桌面验证：`scripts/p13_validation/` 可通过 CDP 驱动真实 Tauri 应用并留存原始证据；生产 UI 目前无播放入口，M2-C.3 验证依赖测试专用页面 `scripts/p13_validation/web/p13-smoke.ts`。 【已实现设施/待扩展】

---

## 4. 已完成能力与缺失能力

### 4.1 已完成（M2-C.3 及之前）

- 本地音频播放核心：加载/播放/暂停/停止/seek/音量/静音/输出设备/1Hz 进度/结束与 underrun 事件。 【已实现】
- 播放状态机、队列模型（加载、next/previous、repeat/shuffle、revision）、状态快照与补偿。 【已实现】
- 错误归因与去重（含 P1-07 修复）、`Repeat::One` 失败归因、旧 epoch 隔离。 【已实现】
- 本地资料库扫描写入（根目录 → tracks/albums/artists/cover）、设置 KV 读取、Provider 列表、诊断、bootstrap。 【已实现】
- 回调实时安全（无分配/无锁）与压力测试。 【已实现】
- 桌面 CDP 验证设施与证据链。 【已实现】

### 4.2 缺失（面向生产 UI 的差距）

| 缺口 | 现状 | 影响 |
| --- | --- | --- |
| 前端事件分类新鲜度与播放 Store | 【未实现】 | 生产 UI 无法安全消费事件，易被旧 revision/epoch 污染 |
| 前端 AppShell/路由/主题/页面 | 【未实现】 | 仅有 M1 摘要页 |
| 资料库浏览/搜索 IPC 与 DB 查询 | 【未实现】 | UI 无法列出/搜索本地曲目、专辑、艺术家 |
| 播放器 UI（传输控制、进度、音量、设备、队列） | 【未实现】 | 用户无法从生产 UI 播放 |
| 根目录管理与扫描编排/进度 | 【部分实现】 | 无法在 UI 添加根目录、触发/取消扫描、查看进度 |
| `settings_update` 与设置页 | 【未实现】 | 主题/减少动效/播放设置无法持久化 |
| 播放列表 CRUD、历史记录、队列编辑/持久化、歌词 | 【未实现/延期】 | O-M2C-05/10/11/12 已延期，默认不纳入 M2-D 必做 |
| 性能基线（前端包体/首屏/TTI） | 【待验证】 | 尚无 M2-D 目标测量 |

---

## 5. M2-D 目标与非目标

### 5.1 拟定目标（待负责人确认）

1. 建立前端权威消费层：按 `M2C3_DESIGN.md` §5.2 实现事件分类新鲜度规则与 `playerStore`，Rust 仍为唯一权威状态源，前端不做乐观权威状态。 【待实现】
2. 补齐生产 UI 必需的**只读**资料库 IPC（tracks/albums/artists 分页列表、详情、搜索、播放列表读取、历史读取），复用现有 14 表与索引，不新增 schema。 【待实现】
3. 实现生产 UI：`AppShell`（侧栏 + 主区 + 底部 `PlayerBar`）、资料库/专辑/艺术家/搜索/队列/设置页面，播放操作全部经既有 `player_*` 命令。 【待实现】
4. 实现设置更新（主题、减少动效、音频/播放偏好）与根目录/扫描管理（含进度与取消）。 【待实现】
5. 可验证性：每阶段具备 Rust 单测、Vitest/RTL 测试、真实桌面 CDP 验证；形成 M2-D 验收矩阵与性能基线测量。 【待实现】

### 5.2 明确非目标

- 不修改 `crates/lyrion-audio/src/stream.rs` 实时回调路径与 M2-B.1 保证。
- 不修改 M2-C.3 的 P1-07 修复逻辑与既有 Error 去重/补偿语义（除非发现真实缺陷并单独立项）。
- 不实现 Opus、Navidrome、HTTP Range/流式播放、插件系统、歌词解析与三种歌词样式（除非负责人另行批准）。
- 不实现播放队列持久化（O-M2C-05）、队列编辑（O-M2C-10）、播放历史写入/页面（O-M2C-11）、歌词联动（O-M2C-12），默认列为"延期/待裁决"。
- 不新增第三方依赖（状态管理用 React 内置 `useSyncExternalStore`；路由优先轻量自研或现有依赖，需评审）；不修改数据库 schema；不破坏既有 IPC 契约语义。
- 不将 M2-C.3 标记为正式 PASS。

---

## 6. 总体技术设计

### 6.1 分层与权威边界

```text
React 组件 (pages/components)
   │  只读订阅 + 命令派发
Store 层 (useSyncExternalStore, 无外部库)
   ├─ playerStore   ← player_get_state 初始快照 + 6 类事件（分类新鲜度规则）
   ├─ libraryStore  ← library_* 只读命令（分页/搜索/详情），扫描完成后失效重取
   ├─ settingsStore ← settings_get / settings_update
   ├─ providersStore / uiStore（路由、主题、通知）
   │
src/lib/ipc.ts（唯一 IPC 出口，命令白名单 + 事件订阅）
   │
Tauri 命令层 src-tauri/src/lib.rs（全部 run_blocking）
   ├─ player/*     既有，不改语义
   ├─ library/*    新增只读查询 + 根目录/扫描编排（Phase 5/6）
   └─ settings_update（Phase 5）
   │
lyrion-db（只读查询方法，无 schema 变更） / lyrion-providers（扫描任务） / lyrion-audio（不改）
```

- **Rust 权威**：前端所有播放状态以 `player_get_state` 与 `player:*` 事件为准；命令返回错误时只做展示与重取，不自行推断最终状态。
- **事件新鲜度**：在 `src/stores/playbackFreshness.ts` 实现纯 reducer，按 §5.2 规则逐类处理；`requestId` 不参与新鲜度比较；`error` 按 `(epoch, errorRevision, code, message)` 幂等；旧 epoch 错误只记录不覆盖当前上下文。
- **事件先于/后于 Snapshot 到达**：`playerStore` 先以 bootstrap/`player_get_state` 快照初始化，事件到达时按规则合并；若事件上下文比当前快照新则应用，否则丢弃（`error` 除外）。重复调用 `subscribePlayerEvents` 必须在卸载时调用返回的取消函数，避免热重载/测试泄漏。
- **资料库分页**：复用 `lyrion-core::Page<T>` 与 `PageQuery`（offset/limit，limit ≤ 200），列表使用轻量虚拟滚动（固定行高，仅渲染可视窗口，不引入依赖）。
- **搜索**：基于 `tracks.search_text`/`title`/`artist_display`/`albums.title` 的 `LIKE`/前缀匹配（SQLite 无 FTS5，schema 注释明确不使用 FTS5），按相关度简单排序 + 分页。
- **播放动作**：页面点击曲目/专辑/播放列表 → 组装 `TrackSummary` 列表与 `QueueContext` → `player_set_queue` → `player_play`（具体命令顺序按 `M2C3_DESIGN.md`/`M2C_IPC_CONTRACT.md` 既有语义，不新增命令）；"播放单曲"走单曲队列上下文。
- **扫描**：后端新增扫描任务管理器（单活跃任务，状态写 `scan_tasks`，复用 `lyrion-providers::local::scan_root` 与 `lyrion-db::apply_root_scan_outcome`），通过 `run_blocking` 启动后台线程并发出扫描进度事件；前端 `libraryStore` 在扫描完成/取消后刷新当前页。**不改变播放线程与音频回调**。
- **设置**：`settings_update` 局部更新 `app_settings` KV；主题/减少动效在前端根节点应用 `data-theme`/`prefers-reduced-motion` 样式；音量/静音变更仍走 `player_set_volume`/`player_set_muted`，并同步写入设置。
- **错误 UX**：`player:error` 与命令 `ApiError` 以非阻塞提示展示，带 `code` 可读文本；不覆盖权威状态。

### 6.2 IPC 契约增量（实现前需批准）

优先沿用 `TAURI_API_CONTRACT.md` 既有命名与 DTO；如需与当前实现对齐（如 `player_list_output_devices` 已存在），以"不破坏既有 21 命令"为原则。拟新增命令（分阶段引入，每阶段单独评审）：

- Phase 2：`library_list_tracks`、`library_list_albums`、`library_list_artists`、`library_get_track`、`library_get_album`、`library_get_artist`、`library_search`（名称/参数以契约为准）。
- Phase 5：`settings_update`。
- Phase 6：`library_add_root`、`library_remove_root`、`library_start_scan`、`library_cancel_scan`、`library_get_active_scan`、`library_get_scan`，及扫描事件（名称待定，需更新 `M2C_IPC_CONTRACT.md` 与前端类型）。

> 本设计文档**不**实际修改契约；上述增量仅为提案。

### 6.3 性能目标（区分口径）

- 已测量（M2-C.3 桌面验证，非 M2-D 验收）：rAF 心跳 2767 样本 p50 5.6 / p95 6.5 / p99 8.5 / max 32.3 ms；IPC 645 样本 0 超时；`set_queue` 1000 项约 429 ms。
- 设计目标（待验证，来自 `PERFORMANCE_TARGETS.md`/`FRONTEND_ARCHITECTURE.md`）：初始 JS ≤ 200KB gzip、CSS ≤ 30KB gzip、TTI 达标、列表滚动无明显掉帧。
- 【待验证】：M2-D 完成后在真实桌面环境用 CDP 采集首屏、包体与滚动指标，不得引用 M2-C.3 数据替代。

---

## 7. 分阶段任务拆分

> 原则：每阶段可独立编译、可独立测试、可独立回滚、按依赖串行；每阶段结束工作区应可构建且不破坏既有测试。

### Phase 1：前端播放状态层（分类新鲜度 + playerStore + 事件订阅）

- **目标**：在无后端/IPC 契约改动的前提下，建立可测试的播放状态消费层，为后续所有 UI 提供权威播放数据。
- **当前问题与源码位置**：`src/app/App.tsx` 不订阅事件；`src/lib/ipc.ts` 仅有 `isStalePlaybackEvent`；`src/stores/` 为空；`M2C3_DESIGN.md` §5.2 分类规则未实现（`M2C3_SECOND_REVIEW.md` P2-2）。
- **涉及文件**：
  - 新增：`src/stores/playbackFreshness.ts`（纯函数/reducer）、`src/stores/playerStore.ts`（`useSyncExternalStore` store + 事件订阅/取消）、对应测试 `src/stores/playbackFreshness.test.ts`、`src/stores/playerStore.test.ts`。
  - 修改：`src/app/App.tsx`（初始化 store、订阅/取消订阅，不新增页面）、`src/app/App.test.tsx`、`src/test/mockIpc.ts`（如需补齐事件模拟辅助）。
- **具体实现**：
  1. 定义 `PlaybackUiState`（playback snapshot、queue snapshot、连接状态、最近错误列表/当前错误）。
  2. 实现分类规则：`player:state` 仅当 `(epoch, revision)` 严格更新时应用；`player:progress` 仅拒绝更旧上下文、允许同 revision；`track-ended` 忽略更旧 epoch；`error` 不被 revision 丢弃、旧 epoch 不污染当前 UI、按 ErrorSig 幂等；`device` 按序应用最新；`underrun` 累加 `countDelta`；`requestId` 不用于新鲜度。
  3. 初始加载调用 `ipc.playerGetState()`（必要时 `ipc.playerGetQueue()`），失败时记录错误并可重试。
  4. 订阅 `subscribePlayerEvents`，在卸载/测试清理时取消；处理"事件先于快照到达"（缓冲或按规则比较）与"快照先于事件到达"。
- **禁止修改**：`src-tauri/**`、`crates/**`、`src/lib/ipc.ts`（如确需导出类型只允许类型级补充，不得改行为）、`crates/lyrion-audio/src/stream.rs`、任何已有报告。
- **自动化测试要求**：Vitest 覆盖上述 7 类规则与竞态顺序（事件先/快照先）、重复订阅取消、错误幂等与旧 epoch 隔离；`App.test.tsx` 验证订阅建立与卸载清理；不降低既有 7 个前端测试。
- **验收标准**：`npm run typecheck`、`npm run test`（或仓库既有脚本）通过；新增测试全绿；`git diff` 仅限前端文件；真实桌面冒烟确认引导页仍正常且无未处理 Promise 错误。
- **回归风险**：中低——仅新增前端层；风险在事件合并规则写错导致后续 UI 状态陈旧。缓解：纯函数 reducer 全面单测。
- **回滚方案**：单次提交可整体 revert（仅前端新增/小改），不影响 Rust 与 M2-C.3。
- **前置依赖**：无。
- **小步拆分**：1a 纯函数规则 + 测试；1b store 与订阅 + App 接入；1c 桌面冒烟。

### Phase 2：后端资料库只读查询 IPC

- **目标**：为 UI 提供分页浏览与搜索能力，不改 schema、不改播放链路。
- **当前问题与源码位置**：`crates/lyrion-db/src/` 无浏览/搜索查询；`src-tauri/src/lib.rs` 未注册 `library_*` 查询命令；`lyrion-core::types` 已有 DTO 但未绑定。
- **涉及文件**：
  - 修改：`crates/lyrion-db/src/`（新增只读查询模块/方法 + 测试）、`src-tauri/src/lib.rs`（注册命令，`run_blocking` 包装 + 纯函数测试）、`src/lib/types.ts`/`src/lib/ipc.ts`（类型与桥接，若命令名需对齐契约则同步）、`src/test/mockIpc.ts`、`docs/M2C_IPC_CONTRACT.md`（仅追加已批准的命令说明，需负责人批准）。
  - 不改：数据库迁移文件、播放/音频代码。
- **具体实现**：实现 tracks/albums/artists 分页列表（`Page<T>` + `PageQuery` 校验）、`get_track/album/artist` 详情与专辑/艺术家曲目列表、搜索（LIKE + 分页，限定 playable 可选过滤）、播放列表与历史只读查询（如负责人批准纳入）。参数校验复用 `ApiError::validation`。
- **禁止修改**：`crates/lyrion-audio/**`、`src-tauri/src/player/**`、`crates/lyrion-db/migrations/**`、既有命令语义。
- **自动化测试要求**：DB 单测（分页边界、limit 上限、空库、缺失曲目、搜索匹配、排序稳定）；宿主纯函数/集成测试（参数校验错误码、`run_blocking` 行为）；前端 `ipc.ts` 桥接测试；`cargo test --workspace` 全绿。
- **验收标准**：新命令可被前端调用并返回契约 DTO；`cargo clippy`/`cargo fmt --check` 通过；不改变既有 21 命令行为。
- **回归风险**：中——DB 锁竞争（单 `Mutex<Connection>`）在扫描期间可能阻塞；只读查询需短事务、分页上限；IPC 契约命名冲突（`resolve_track` P2-03）。
- **回滚方案**：独立提交 revert；命令未被前端调用前无副作用。
- **前置依赖**：Phase 1 可并行，但契约评审需先完成。

### Phase 3：前端资料库 Store 与浏览页面

- **目标**：在生产 UI 中浏览/搜索本地资料库并发起播放。
- **当前问题与源码位置**：`src/pages`、`src/components`、`src/stores` 为空；无 `libraryStore`。
- **涉及文件**：新增 `src/stores/libraryStore.ts`、`src/pages/LibraryPage.tsx`、`AlbumPage.tsx`、`ArtistPage.tsx`、`SearchPage.tsx`、`src/components/library/*`（虚拟列表、封面占位、空态/加载/错误态）及测试；修改 `src/app/App.tsx`（AppShell 路由切换）、`src/styles/base.css`。
- **具体实现**：分页加载与缓存（按查询键）、滚动触底加载/虚拟滚动、搜索防抖、点击曲目/专辑 → `player_set_queue` + `player_play`（按既有契约顺序）；不可用曲目禁用并显示原因；扫描完成后（Phase 6 前可手动刷新）重取。
- **禁止修改**：`src-tauri/**`、`crates/**`、`crates/lyrion-audio/src/stream.rs`。
- **自动化测试要求**：RTL 覆盖加载/空态/错误/分页/搜索防抖/播放派发（mock IPC 断言命令与参数）；虚拟列表仅渲染可视项；既有测试不回归。
- **验收标准**：种子资料库在真实桌面应用中可浏览/搜索并触发播放；`typecheck`/Vitest 全绿；无控制台错误。
- **回归风险**：中——大资料库渲染性能；播放派发与 store 状态竞态。缓解：虚拟滚动、命令结果以事件为准。
- **回滚方案**：前端独立 revert；Phase 2 命令保留无害。
- **前置依赖**：Phase 1、Phase 2。

### Phase 4：PlayerBar 与队列 UI

- **目标**：生产 UI 完整播放控制与队列展示。
- **当前问题与源码位置**：无播放组件；`src/app/App.tsx` 无布局。
- **涉及文件**：新增 `src/components/player/PlayerBar.tsx`、`QueuePanel.tsx`、进度/音量/设备选择/错误提示组件及测试；修改 `src/app/App.tsx`、`src/styles/base.css`。
- **具体实现**：绑定 `playerStore`：播放/暂停/停止/上一首/下一首/seek（拖动预览 + 提交 `player_seek`，以 `player:state`/`progress` 校准）/音量/静音/输出设备/循环/随机；队列列表点击切歌（`player_set_queue` 或既有命令）；错误展示与关闭；键盘可操作与 ARIA。
- **禁止修改**：`crates/**`、`src-tauri/src/player/**`、`src-tauri/src/lib.rs`（仅使用既有命令）。
- **自动化测试要求**：RTL 覆盖控件状态映射、命令参数、错误展示、事件更新（含陈旧事件丢弃）；组件可访问性断言；不降低既有测试。
- **验收标准**：真实桌面应用可完整执行播放生命周期并正确反映快照；`typecheck`/Vitest 全绿；M2-C.3 播放语义不回归（抽样回归既有 Rust 测试）。
- **回归风险**：中——前端重复/竞态命令导致状态抖动；seek 与 1Hz 进度冲突。缓解：以权威快照为准，命令节流。
- **回滚方案**：前端 revert；不影响后端。
- **前置依赖**：Phase 1、Phase 3（用于选择曲目）。

### Phase 5：设置更新与设置页

- **目标**：主题/减少动效/播放与音频设置可修改并持久化。
- **当前问题与源码位置**：无 `settings_update` 命令；`lyrion-db` 已有 `load_settings/save_settings`；`src/lib/ipc.ts` 无对应桥接；无设置页。
- **涉及文件**：修改 `src-tauri/src/lib.rs`（`settings_update` + 测试）、`crates/lyrion-db/src/`（如需局部更新辅助）、`src/lib/ipc.ts`/`types.ts`/`mockIpc.ts`；新增 `src/stores/settingsStore.ts`、`src/pages/SettingsPage.tsx` 及测试；修改 `src/app/App.tsx`（应用主题/减少动效）、`src/styles/base.css`。
- **具体实现**：`settings_update` 校验并持久化 `SettingValues` 子集；音量/静音变更同步 `player_set_*`；主题写 `data-theme`，减少动效写 `data-reduced-motion` 并尊重系统偏好。
- **禁止修改**：`crates/lyrion-audio/**`、`src-tauri/src/player/**`、数据库迁移。
- **自动化测试要求**：Rust 设置校验/持久化测试；RTL 设置页交互与持久化调用测试；主题应用测试。
- **验收标准**：重启后设置保留；真实桌面验证主题切换；全量既有测试通过。
- **回归风险**：低中——设置与播放器音量双写不一致。缓解：以播放器快照回写为准。
- **回滚方案**：独立 revert；新命令未被调用时无副作用。
- **前置依赖**：Phase 1、Phase 4。

### Phase 6：根目录管理与扫描编排（最高后端风险）

- **目标**：UI 添加/移除根目录、启动/取消扫描、查看进度与结果。
- **当前问题与源码位置**：`lyrion-providers::local::scan_root` 为同步单次；`lyrion-db` 有 `upsert_scan_task/get_scan_task/latest_scan_task/apply_root_scan_outcome`；宿主未注册扫描命令、无扫描事件；`library_list_roots` 仅只读。
- **涉及文件**：修改 `crates/lyrion-providers/src/local/`（扫描任务编排辅助/取消令牌，尽量不改扫描算法）、`src-tauri/src/lib.rs` 或新增 `src-tauri/src/library/scan.rs`（单活跃任务管理器、后台线程、事件发射、状态落库 + 测试）、`src/lib/ipc.ts`/`types.ts`/`mockIpc.ts`、`docs/M2C_IPC_CONTRACT.md`（需批准）；新增 `src/pages/LibraryRootsPage.tsx`（或设置内区块）、`src/stores/scanStore.ts` 及测试；修改 `src/app/App.tsx`。
- **具体实现**：`library_add_root`（dialog 选目录，校验路径/去重）、`library_remove_root`（不删除已入库曲目或按既有语义，需裁决）、`library_start_scan`（`mode` full/incremental，单活跃任务互斥）、`library_cancel_scan`、`library_get_active_scan/get_scan`；后台线程按根目录调用 `scan_root` 并更新 `scan_tasks` 与 `library_roots.last_scan_*`；事件节流推送进度；完成/失败/取消后前端刷新资料库摘要。
- **禁止修改**：`crates/lyrion-audio/**`（含 `stream.rs`）、`src-tauri/src/player/**`、数据库迁移（如确需新列必须单独立项并获批准）、既有扫描写入语义。
- **自动化测试要求**：Rust 集成测试覆盖单活跃互斥、取消、失败落库、根目录校验、并发扫描拒绝、事件载荷；前端 RTL 覆盖进度/取消/完成刷新；真实桌面验证（种子目录扫描）。
- **验收标准**：真实桌面可添加根目录并完成扫描，曲目出现在资料库页；取消后状态正确；`cargo test --workspace` 与前端测试全绿；扫描期间播放不中断。
- **回归风险**：**高**——后台线程与 SQLite 单连接竞争可能影响播放命令延迟；取消语义与扫描结果一致性；扫描事件风暴。缓解：扫描写库批量/短事务、进度事件节流、取消令牌检查点、单独性能测试。
- **回滚方案**：独立提交 revert；扫描任务表字段已存在，不涉及迁移。
- **前置依赖**：Phase 2、Phase 3。

### Phase 7：验收收口（无障碍/主题打磨/性能基线/桌面全流程验证/文档）

- **目标**：完成 M2-D 验收矩阵与证据。
- **涉及文件**：`src/styles/base.css`、相关组件、`scripts/p13_validation/`（扩展 M2-D 冒烟脚本）、新增 `docs/M2D_*` 报告（实现阶段产出）。
- **具体实现**：键盘导航/焦点可见/ARIA、减少动效覆盖、主题三态、空/错/加载态统一；CDP 全流程脚本（启动 → 浏览 → 播放 → 设置 → 扫描）；采集首屏/包体/滚动指标；整理 NOT VERIFIED 清单。
- **禁止修改**：不得降低既有测试与断言；不得修改 M2-C.3 历史报告（仅追加新报告）。
- **自动化测试要求**：全量 `cargo test --workspace`、`cargo clippy`、`cargo fmt --check`、前端 `typecheck` + Vitest；桌面 CDP 验证留存原始日志与截图。
- **验收标准**：验收矩阵全部通过或有明确 NOT VERIFIED 记录；性能指标有实测数据且区分目标/实测。
- **回归风险**：低。
- **回滚方案**：文档/脚本独立提交；UI 调整按 Phase 回滚。
- **前置依赖**：Phase 1–6。

### 7.1 明确延期（不进入默认阶段）

- 队列编辑（O-M2C-10）、播放历史写入与页面（O-M2C-11）、歌词解析/样式/联动（O-M2C-12）、队列持久化（O-M2C-05）、播放列表 CRUD、`resolve_track` 歧义（P2-03）、P2-01/P2-02/P2-04/P2-06/P2-07 既有遗留项——均需负责人裁决是否另立阶段，不在本轮擅自定义。

---

## 8. 文件修改范围汇总

| 阶段 | 预计修改/新增 | 明确禁止 |
| --- | --- | --- |
| Phase 1 | `src/stores/playbackFreshness.ts`、`src/stores/playerStore.ts`、`src/app/App.tsx`、相关测试与 `src/test/mockIpc.ts` | `src-tauri/**`、`crates/**`、`src/lib/ipc.ts` 行为 |
| Phase 2 | `crates/lyrion-db/src/**`、`src-tauri/src/lib.rs`、`src/lib/types.ts`、`src/lib/ipc.ts`、`src/test/mockIpc.ts`、契约文档（需批准） | `crates/lyrion-audio/**`、`src-tauri/src/player/**`、`migrations/**` |
| Phase 3 | `src/stores/libraryStore.ts`、`src/pages/**`、`src/components/library/**`、`src/app/App.tsx`、`src/styles/base.css` | 后端代码 |
| Phase 4 | `src/components/player/**`、`src/app/App.tsx`、`src/styles/base.css` | 后端播放/音频代码 |
| Phase 5 | `src-tauri/src/lib.rs`、`crates/lyrion-db/src/**`、`src/lib/*`、`src/stores/settingsStore.ts`、`src/pages/SettingsPage.tsx`、`src/app/App.tsx`、`src/styles/base.css` | 播放/音频代码、迁移 |
| Phase 6 | `crates/lyrion-providers/**`、`src-tauri/src/lib.rs`（或新 `library/scan.rs`）、`src/lib/*`、`src/stores/scanStore.ts`、`src/pages/**`、契约文档（需批准） | `crates/lyrion-audio/**`、`src-tauri/src/player/**`、迁移 |
| Phase 7 | `scripts/p13_validation/**`、样式/组件、`docs/M2D_*` | 既有报告、既有测试断言 |

---

## 9. 测试与验收矩阵

| 能力 | 自动化测试（新增/既有） | 桌面/人工验证 | 验收口径 |
| --- | --- | --- | --- |
| 事件分类新鲜度与幂等 | `playbackFreshness.test.ts`、`playerStore.test.ts`（7 类规则 + 顺序竞态） | CDP 事件注入/观察状态 | 单测全绿；陈旧事件不覆盖新状态；error 幂等 |
| 播放状态初始化与订阅清理 | `playerStore.test.ts`、`App.test.tsx` | 启动/关闭无报错 | 快照与事件一致；卸载取消订阅 |
| 资料库浏览/搜索 | DB 单测、宿主命令测试、`ipc.test.ts`、`libraryStore.test.ts`、页面 RTL | 种子库浏览/搜索 | 分页/边界/错误码正确；UI 展示正确 |
| 播放控制与队列 | `PlayerBar.test.tsx`、`QueuePanel.test.tsx` | CDP 播放/暂停/seek/音量/设备/队列切换 | 命令参数正确；状态与快照一致；无回归 |
| 设置持久化 | Rust 设置测试、`SettingsPage.test.tsx` | 重启后设置保留、主题切换 | 持久化正确；不破坏播放器设置 |
| 根目录与扫描 | Rust 扫描编排测试、`scanStore.test.ts`、页面 RTL | CDP 添加目录 → 扫描 → 曲目出现；取消 | 单活跃、取消正确、播放不中断 |
| 无障碍/减少动效/主题 | RTL 可访问性断言 | 键盘操作、系统减少动效 | 键盘可达、对比度/焦点可见 |
| 性能基线 | —（测量） | CDP 采集首屏/包体/滚动 | 实测数据留存；区分目标与实测 |
| 回归保护 | `cargo test --workspace`、`cargo clippy`、`cargo fmt --check`、`typecheck`、Vitest | M2-C.3 播放冒烟抽样 | 既有测试数不减少；M2-C.3 语义不变 |

---

## 10. 风险与回滚策略

| 风险 | 等级 | 缓解 | 回滚 |
| --- | --- | --- | --- |
| 扫描后台线程与 SQLite 单连接竞争导致播放命令延迟 | 高 | 短事务批量写入、进度节流、扫描期间测量 `player_*` 命令延迟 | Phase 6 独立 revert |
| 前端事件合并规则错误导致 UI 陈旧或抖动 | 中高 | 纯 reducer 全规则单测；以 Rust 快照为准；`requestId` 不参与新鲜度 | Phase 1 独立 revert |
| IPC 契约命名/语义分歧（P2-03、`audio_*` vs `player_*`） | 中 | 实现前冻结契约增量；不破坏既有 21 命令；文档记录 | 仅撤回新增命令 |
| 大资料库列表渲染性能 | 中 | 分页 + 虚拟滚动 + 搜索防抖；实测滚动帧率 | Phase 3 前端 revert |
| 误触 M2-B.1 回调安全或 M2-C.3 错误归因 | 中 | 明确禁止修改 `stream.rs`、`player/**`；CI/本地全量回归 | 按阶段 revert，不跨阶段耦合 |
| 既有 P2 遗留（`tauri dev` 空白页、关闭 ACL）阻塞桌面验证 | 中 | 使用既有 `scripts/p13_validation` 构建配置；将 P2-06/P2-07 列为待裁决 | 不影响生产逻辑 |
| 范围蔓延（歌词/队列编辑/历史/Navidrome） | 中 | 本文档列为非目标/延期；需负责人书面批准 | 不进入默认阶段 |

---

## 11. 需负责人/架构师确认的决策

1. **M2-D 范围定义**：是否批准将 M2-D 定义为"路线图 M3 的前端 + 本地资料库浏览/播放 UI + 必需的只读/扫描/设置后端 IPC"，而非路线图原有里程碑？
2. **后端能力归属**：资料库只读查询（Phase 2）、`settings_update`（Phase 5）、扫描编排（Phase 6）是否纳入 M2-D，还是拆为独立里程碑？
3. **IPC 契约增量**：新增命令是否沿用 `TAURI_API_CONTRACT.md` 命名？`audio_list_devices/audio_set_device` 与现有 `player_list_output_devices/player_set_output_device` 如何统一？`resolve_track` 的 P2-03 歧义是否在 M2-D 前解决？
4. **延期项边界**：队列编辑（O-M2C-10）、历史（O-M2C-11）、歌词联动（O-M2C-12）、队列持久化（O-M2C-05）、播放列表 CRUD 是否全部排除在 M2-D 之外？
5. **根目录移除语义**：移除根目录是否保留已入库曲目（标记 unavailable/missing）或删除？需产品裁决。
6. **既有 P2 项**：P2-01/P2-02/P2-04/P2-06/P2-07 是否在 M2-D 顺带修复，还是保持现状仅记录？
7. **前端依赖与路由**：是否坚持零新增依赖（`useSyncExternalStore` + 轻量自研路由/虚拟列表），还是允许评审后引入小型库？
8. **性能目标**：M2-D 验收是否采用 `PERFORMANCE_TARGETS.md` 的 JS ≤ 200KB gzip、CSS ≤ 30KB gzip、TTI 等指标，以及桌面验证的采样口径？
9. **CI/验收门槛**：M2-D 是否以本地验证优先、最终统一 CI 的方式推进（延续 M2-C.3 做法）？

---

## 12. 建议实施顺序

`Phase 1（前端状态层，零后端风险） → Phase 2（资料库只读 IPC，需先冻结契约） → Phase 3（资料库 UI 与播放入口） → Phase 4（PlayerBar 与队列 UI） → Phase 5（设置更新与设置页） → Phase 6（根目录与扫描编排，最高风险，单独评审与性能测试） → Phase 7（验收收口与性能基线）`

- 推荐先获得第 11 节决策 1–3 的批准再进入 Phase 2；Phase 1 不依赖后端改动，可在决策等待期间先行实施与验证。
- 每个阶段独立提交、独立回滚；任一阶段验收未通过不得进入下一阶段；不得将 M2-C.3 描述为正式 PASS。
