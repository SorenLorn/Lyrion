# Lyrion — 最终架构（FINAL_ARCHITECTURE）

> 日期：2026-12-27
> 仓库：`G:\Github-Warehouse\Lyrion`
> 依据：当前实际代码（`main` + FINAL CLOSURE 轮）。本文档与真实代码一致，不描述尚未实现的能力。

## 1. 项目总体架构

Lyrion 是 Tauri 2 + Rust 核心 + React/TypeScript 前端的混合架构音乐播放器。**Rust 是 Tauri 模式的核心业务控制者与权威状态来源**；TypeScript 负责展示、交互与 IPC 适配。原始 Folia/Electron 前端被复用为 UI，在 Tauri 模式下经适配层路由到 Rust 核心，Web 模式保持上游回退。

```mermaid
flowchart TD
    subgraph UI["前端 (React/TS)"]
        TauriUI["src/ App (Tauri 外壳)"]
        FoliaUI["folia/ UI (复用)"]
    end
    subgraph ADAPTER["适配层 (TS)"]
        Ipc["src/lib/ipc.ts (唯一 IPC 边界)"]
        PlayerAd["playerAdapter"]
        LibraryAd["libraryAdapter"]
        SettingsAd["settingsAdapter"]
        FoliaRuntime["folia lyrionPlayback/Library Runtime"]
    end
    subgraph RUST["Rust 核心 (src-tauri + crates)"]
        CMD["Tauri Commands (薄封装)"]
        PS["PlayerService (事件循环/队列权威)"]
        AE["AudioEngine (播放状态权威)"]
        SM["ScanManager (扫描)"]
        DB[("SQLite lyrion-db")]
        PROV["lyrion-providers (本地扫描/元数据)"]
        LYR["lyrion-lyrics (LRC 解析)"]
    end

    TauriUI --> Ipc
    FoliaUI --> FoliaRuntime
    FoliaRuntime --> PlayerAd
    FoliaRuntime --> LibraryAd
    PlayerAd --> Ipc
    LibraryAd --> Ipc
    SettingsAd --> Ipc
    Ipc -->|"invoke / events"| CMD
    CMD --> PS
    CMD --> SM
    CMD --> DB
    PS --> AE
    PS --> DB
    SM --> PROV
    PROV --> DB
    LYR -.->|"歌词解析核心"| PS
    AE -.->|"不接触 DB/IPC"| DB
```

## 2. Rust Workspace 结构

`Cargo.toml`（resolver 2）包含：`crates/lyrion-core`、`crates/lyrion-db`、`crates/lyrion-audio`、`crates/lyrion-lyrics`、`crates/lyrion-providers`、`src-tauri`。

## 3. 各 crate 职责

| Crate | 职责 | 核心类型 |
| :--- | :--- | :--- |
| `lyrion-core` | 领域 DTO、错误、路径、`ProviderRepository` trait（无 I/O） | `PlaybackStateSnapshot`、`QueueSnapshot`、`QueueItemId`、`TrackSummary`、`ApiError`、`HistoryEntry` |
| `lyrion-db` | SQLite 访问、迁移、仓储 | `Db`、`repo_library`、`repo_scan`、`repo_provider`、`migration` |
| `lyrion-audio` | 解码、音频输出、播放时钟、Epoch、诊断 | `AudioEngine`、`AudioEngineHandle`、`AudioDiagnostics`、`stream`/`decoder`/`output` |
| `lyrion-lyrics` | LRC/plain 歌词解析与时间轴 | `LyricTimeline`、`LyricLine`、`parse_lrc`、`parse_plain` |
| `lyrion-providers` | 本地文件扫描、元数据、指纹 | `local::scanner`、`local::metadata`、`local::fingerprint` |
| `src-tauri` | Tauri 宿主：命令薄封装 + PlayerService + ScanManager | `AppState`、`PlayerService`、`QueueModel`、`ScanManager`、42 个 command |

## 4. TypeScript 前端结构

- **`src/lib/ipc.ts`**：唯一 IPC 边界，`IpcBridge` 接口 + `realBridge`（Tauri invoke/listen）+ 测试注入（`setIpcBridge`）+ 事件订阅与新鲜度辅助。
- **`src/adapters/lyrion/`**：`playerAdapter`（播放状态/队列投影与命令）、`libraryAdapter`（曲库/扫描）、`settingsAdapter`、`lyricsAdapter`（歌词解析，F-01 接线）、`foliaBoot`（Tauri 模式桥接入口）、`client`、`capabilities`、`featureFlags`。
- **`src/stores/`**：`playerStore`（M1 外壳状态）、`playbackFreshness`（事件→状态纯函数）。
- **`folia/`**：原始前端 UI（components/services/stores/mods/utils），Tauri 模式下经 `lyrionPlaybackRuntime`/`lyrionPlaybackBridge`/`lyrionLibraryRuntime`/`lyrionLibraryBridge` 适配到 Rust IPC。

## 5. Rust / TS 职责边界

| 维度 | Rust（权威） | TypeScript（展示/适配） |
| :--- | :--- | :--- |
| 播放状态 | `AudioEngine` 权威维护 | 镜像 + 事件投影，不自行推断 |
| 队列 | `PlayerService`/`QueueModel` 权威 | 展示 + 编辑命令参数组装，不本地改队列 |
| 数据库 | `lyrion-db` 唯一访问 | 不直接访问 |
| 扫描/元数据 | `lyrion-providers` + `ScanManager` | 不直接遍历/解析 |
| 歌词 | `lyrion-lyrics` 解析核心（`lyrics_parse` IPC 已接线，F-01） | 展示与滚动，不自行解析 |
| Provider | 核心逻辑应属 Rust（在线 Provider 迁移中） | 展示 |
| IPC | 命令薄封装 + 事件发出 | 桥接 + 订阅 + DTO 转换 |

## 6. IPC 调用流程

```mermaid
sequenceDiagram
    participant UI as 前端组件
    participant B as ipc.ts (IpcBridge)
    participant C as Tauri Command
    participant PS as PlayerService
    participant E as AudioEngine
    UI->>B: playerPlay()
    B->>C: invoke("player_play")
    C->>C: 参数校验
    C->>PS: PlayerCommand::Play
    PS->>E: play(request_id)
    E-->>PS: ack (快照)
    PS-->>C: PlaybackStateSnapshot
    C-->>B: 快照
    B-->>UI: 快照
    E--)PS: AudioEvent (StateChanged/Progress/...)
    PS--)B: player:state / player:progress 事件
    B--)UI: 订阅回调
```

## 7. 播放器状态流

- **权威**：`AudioEngine` 控制线程维护 `PlaybackStatus`（9 态）、position、epoch、buffering、volume/muted、error。
- **队列权威**：`PlayerService` 维护队列顺序、current_index、repeat/shuffle、queue_revision、request_id。
- **事件归因**：引擎事件携带 `epoch/revision/request_id`；`player:state` 按 `(epoch, revision)` 严格递增去重；`player:progress` 1 Hz（仅 Playing）；TrackEnded/Error 有补偿对账。
- **前端**：以 `player_get_state` 为基线，事件增量更新，按 `epoch/revision` 过滤过期事件。

## 8. 队列状态同步流程

```mermaid
flowchart LR
    A["前端渲染队列 (QueueTab)"] --> B["编辑命令<br/>remove/move + expectedRevision"]
    B --> C["playerAdapter.runQueueEdit<br/>串行 Promise 链"]
    C --> D["IPC player_remove/move_queue_item"]
    D --> E["Rust QueueModel<br/>校验 revision → 定位 QueueItemId → 变更"]
    E --> F["返回完整 QueueSnapshot"]
    F --> C
    C --> G["applyFreshQueue<br/>单调 revision，旧快照拒绝"]
    G --> A
    E -.->|"D1: 删除当前项全状态拒绝"| X["CONFLICT"]
```

- 编辑**不触碰 AudioEngine**：不加载/停止/重置 position/epoch。
- 前端失败不乐观修改；冲突触发权威刷新，不自动重试。

## 9. 数据库访问流程

- 唯一入口：`lyrion-db::Db`（rusqlite，bundled）。Tauri 命令经 `Db` 访问，前端不直接接触。
- 表：providers、library_roots、cover_assets、artists、albums、tracks、track_artists、album_artists、lyrics、playlists、playlist_tracks、playback_history、app_settings、scan_tasks（14 表）。
- 迁移：`migrations/0001_init.sql`，事务内执行，`schema_version` 可查。
- 已知缺口：播放历史有读无写、歌单有读无写、队列无表（见审计决策记录）。

## 10. 文件扫描流程

- `ScanManager`（`src-tauri/src/scan.rs`）协调扫描生命周期（状态机：traverse/parse/persist/finalize）。
- 核心算法在 `lyrion-providers::local::scanner`（walkdir 遍历、fingerprint、metadata 经 lofty/symphonia）。
- 结果经 `Db` 落库（tracks/artists/albums/cover_assets/scan_tasks）；进度经 `scan:progress`/`scan:state` 事件上报。
- 前端经 `libraryAdapter` + `scanStart/scanCancel/scanGet/scanLatest` + 订阅扫描事件，不直接遍历。

## 11. Provider 流程

- `providers` 表存配置（无密钥，secret_ref 引用）。
- 本地 Provider：扫描 + 元数据由 Rust 完成。
- **在线 Provider（Navidrome/HTTP）尚未在 Rust 实现**：`lyrion-providers` 目前仅本地；在线音乐/歌词业务仍在 folia TS（审计 F-01，迁移中）。

## 11.1 歌词解析流程（F-01 已接线）

- **权威**：`lyrion-lyrics` 的 `parse_lrc` / `parse_plain` 生成 `LyricTimeline`（`LyricMeta` + 带时间戳的 `LyricLine`）。
- **IPC**：`lyrics_parse` 命令（`src-tauri/src/lib.rs`）经 `run_blocking` 调用解析核心，DTO 以 camelCase 序列化；错误映射为 `ApiError::validation`。
- **前端**：`lyricsAdapter.parseLyrics` 经 `ipc.lyricsParse` 走 IPC，仅做空内容校验与错误归一化，不重新实现解析。
- **能力**：`capabilities.ts` 的 `lyrics.read` 已更正为 supported。

## 12. Folia Web / Tauri 双模式关系

- **构建入口**：根 `vite.config.ts`（Tauri 模式，`src/`）、`folia/vite.config.ts`（Web 模式）、`tauri.conf.json`（Tauri 加载 `dist`）、`tauri.folia.conf.json`（Tauri 加载 folia）。
- **Tauri 模式**：`foliaBoot.installLyrionFoliaBridge` 安装 Electron facade + 适配器，复用 folia UI，业务经 IPC 路由到 Rust。
- **Web 模式**：非 Tauri 时 `installLyrionFoliaBridge` 返回 `null`，folia 使用上游浏览器回退行为。
- 边界：Web 模式兼容代码不渗透到 Tauri 模式形成双重核心。

### 12.1 Tauri 下旧业务路径的运行时隔离（F-03）

- **歌单 Dexie 直读**：`foliaPlaylistService` / `foliaPlaylistStorage` 在 `isLyrionLibraryActive()` 时跳过 `local_music` Dexie 读取，避免与 Rust/SQLite 权威冲突。
- **元数据补全**：`fillAllMissingLocalMetadata` 在 Lyrion 模式下直接返回，不执行联网补全（Dexie 驱动，属 Web 模式）。
- **同步协调器**：`initializeSyncCoordinator` 仅在非 Lyrion 播放时初始化（Web 模式功能）。
- **`isElectronWindow`**：`App.tsx` 与 `useElectronWindowChrome` 的判定加 `&& !isTauriRuntime()`，防止 facade 注入 `window.electron` 后在 Tauri 内误触发 Electron 自绘窗体 chrome；原生窗口按钮仍由 Tauri 提供。

## 13. 资源生命周期

- **AudioEngine**：启动时惰性打开设备（首次 Load）；`shutdown` 非阻塞引导 + 有界等待，超时 detach。
- **PlayerService**：独立事件循环线程；`shutdown` 置标志 + 非阻塞引导 + 6s 有界等待 + 完成后再停引擎。
- **AppState Drop**：退出时调用 `player.shutdown()`。
- **前端**：`playerAdapter.stop()` / `foliaBoot` stop 释放订阅与适配器。

## 14. 错误处理机制

- 统一 `ApiError { code, message, retryable, details }` + `ApiErrorCode`（`Validation/NotFound/Conflict/Audio*` 族）。
- 命令失败返回 `ApiError`；异步错误经 `player:error` 事件（有界去重，补偿对账）。
- 错误分类：状态变更类（进入 Error）、反馈型（不改状态）、请求级（命令直接返回）。
- 内部错误（DB/Audio）经 `to_api_error` 映射；映射语义损耗为已知 P2（审计 R-10）。

## 15. 测试架构

- **Rust**：各 crate 内联 `#[cfg(test)]` + `tests/`；`src-tauri` 含 service/queue/scan/lib 测试；`FakeEngine` 测试替身注入确定性事件。
- **前端**：Vitest + Testing Library + jsdom；`mockIpc` 注入桥接；覆盖 adapter、store、队列编辑、身份保护、Web 回归。
- **门禁**：`cargo fmt` / `cargo clippy -D warnings` / `cargo test --workspace`；`tsc --noEmit` / `vitest` / `vite build`。
- **覆盖缺口**：真实 Windows Tauri 桌面端到端为 NOT VERIFIED；歌词 IPC 已接入并有单元测试覆盖（F-01）。
