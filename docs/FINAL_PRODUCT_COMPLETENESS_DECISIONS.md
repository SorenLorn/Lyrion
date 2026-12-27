# Lyrion — Final Product Completeness Decisions

**Repository**: `SorenLorn/Lyrion`
**Task**: FINAL CLOSURE — R-02 / R-03 / R-04 评估与决策
**Status**: Decision record (final round)

---

## 1. 决策原则

本轮是项目收尾轮，核心目标是确认 Rust / TypeScript 架构迁移完成，而非扩大为新的产品开发。

R-02 / R-03 / R-04 均为**产品功能补齐**项，不是架构边界缺陷。对每一项都基于当前代码事实评估，并给出明确裁决：

- `IMPLEMENTED`：已实现并接线。
- `IMPLEMENT NOW`：必要且可在本轮回填，风险可控。
- `DEFERRED BY PRODUCT SCOPE`：属独立产品功能，需单独设计，本轮不扩大范围。
- `NOT APPLICABLE`：不适用。

裁决必须附证据，不得把未实现写成已实现，不得把计划写成交付。

---

## 2. R-02 播放历史写入

### 现状（代码事实）

- `crates/lyrion-db/migrations/0001_init.sql:198-215`：`playback_history` 表已存在，append-only，含 `track_id / track_title / artist_display / album_title / provider_id / started_at / ended_at / played_ms / completed / skipped / context_kind / context_id`。
- `crates/lyrion-db/src/repo_library.rs:640-680`：`list_history` 读取方法已实现。
- `src-tauri/src/lib.rs`：`library_get_history` 命令已注册并接线。
- `src/lib/ipc.ts`：`libraryGetHistory` 前端桥接已存在。
- `src/adapters/lyrion/capabilities.ts`：`library.read` 能力包含 `library_get_history`。
- **写入方缺失**：`src-tauri/src/` 中没有任何 `record_history` / 历史写入命令；`playback_history` 只有读、没有写。

### 评估

- 表、读取、IPC、前端桥接均已就位，唯独缺少写入，属于**半实现**状态。
- 写入需要追踪播放会话：曲目开始时间、播放时长、是否播完、是否跳过、去重语义。这些数据需要进入播放器热路径（`handle_track_ended` / `apply_ended_queue_action`），涉及 `PlayerLoopState` 的状态追踪与设计决策（什么算“已播放”、跳过与播完的区分、重复结束去重）。
- 这是产品功能设计，不是架构边界问题；当前架构（Rust 持有 DB、播放器循环持有 `Arc<Db>`）已具备实现条件，但实现本身需要独立的会话追踪设计。

### 裁决

**DEFERRED BY PRODUCT SCOPE**

- 理由：表、读、IPC、前端桥接均已就位，写入属独立的播放会话追踪产品设计，需单独设计 started_at / played_ms / completed / skipped 的语义与去重策略。
- 不构成架构迁移阻塞：架构已支持在 `PlayerLoopState`（持有 `Arc<Db>`）中补写入，后续实现无需改变架构。
- 不得将“有表有读”写成“历史功能已完成”。

---

## 3. R-03 歌单写入

### 现状（代码事实）

- `crates/lyrion-db/migrations/0001_init.sql:185-196`：`playlists` / `playlist_tracks` 表已存在。
- `crates/lyrion-db/src/repo_library.rs:542-637`：`list_playlists` / `get_playlist` / `list_playlist_tracks` 只读查询已实现。
- `src-tauri/src/lib.rs`：`library_get_playlist` / `library_get_playlist_tracks` 命令已注册（只读）。
- `src/adapters/lyrion/capabilities.ts`：`library.playlist_write` 标记 **unsupported**（只读）。
- **写入方缺失**：无 `playlist_create` / `playlist_delete` / `playlist_rename` / `playlist_add_tracks` / `playlist_remove_tracks` 等写入命令。

### 评估

- 歌单 CRUD 是完整的产品功能（建 / 删 / 改名 / 增删曲目 / 重排），需要 Rust 侧 CRUD + IPC + 前端适配。
- Folia 自身在 Web 模式使用 Dexie 歌单系统（`foliaPlaylistService` / `foliaPlaylistStorage`）；Tauri 模式下歌单读已走 Rust，但写仍无落点。
- 这是大型产品功能，超出架构迁移收尾范围；强行在本轮回填会引入大量新接口与前端改动，违背“不扩大为新平台开发”的约束。

### 裁决

**DEFERRED BY PRODUCT SCOPE**

- 理由：歌单 CRUD 是独立产品功能，需单独设计 Rust CRUD + IPC + 前端适配，超出收尾轮范围。
- 当前只读链路（表 + 查询 + IPC + 前端）已完整，架构边界清晰，不构成迁移阻塞。

---

## 4. R-04 队列 / 会话持久化

### 现状（代码事实）

- 无 `queue` / 会话持久化表。
- 重启后队列为空（`QueueModel::empty()`）。
- 审计历史明确推迟（O-M2C-05）：需 schema + 保存 / 恢复 + `restore_queue_on_startup` 语义，单独设计。

### 评估

- 队列持久化需要：持久化表设计、保存时机（队列变更 / 播放会话结束）、启动恢复语义、与 `player_set_queue` / 队列编辑的一致性。
- 这是独立的会话状态设计，历史已明确推迟，属产品功能而非架构边界缺陷。

### 裁决

**DEFERRED BY PRODUCT SCOPE**

- 理由：历史明确推迟（O-M2C-05），需 schema + 保存 / 恢复 + 启动恢复语义的独立设计。
- 不构成架构迁移阻塞。

---

## 5. 汇总

| 项 | 现状 | 裁决 | 理由 |
| :--- | :--- | :--- | :--- |
| R-02 播放历史写入 | 表 + 读 + IPC 就位，无写入 | **DEFERRED BY PRODUCT SCOPE** | 写入需播放会话追踪设计，架构已支持，后续可补 |
| R-03 歌单写入 | 表 + 只读查询就位，无写入 | **DEFERRED BY PRODUCT SCOPE** | 歌单 CRUD 是独立产品功能，超出收尾范围 |
| R-04 队列/会话持久化 | 无表，重启空队列 | **DEFERRED BY PRODUCT SCOPE** | 历史明确推迟，需独立 schema + 恢复设计 |

**结论**：R-02 / R-03 / R-04 均为产品功能补齐项，非架构边界缺陷。架构迁移本身（Rust 持有权威状态、IPC 边界、前端适配）不因这三项未完成而受阻。三项均记录为 DEFERRED BY PRODUCT SCOPE，留待后续产品迭代，不构成本轮项目完成的阻塞。
