# M1_REPORT.md — Lyrion M1 实施报告

- 日期：2026-12-20（Asia/Shanghai）
- 范围：M1-T1 … M1-T6（领域 DTO/错误、SQLite 基础设施、Repository/ProviderRepository、本地扫描基础设施、Tauri Host 启动/数据目录/最小 IPC、Vitest/RTL/jsdom）
- 状态：**M1 六项任务已实现并通过本地验收；未开始 M2**。所有音频、性能与运行时目标仍未验证（`TARGET / NOT VERIFIED` 口径未变）。
- 相关：`Folia-Research/architecture/M1_CHANGELOG.md`（完整修改清单/偏差/风险）、`OPEN_DECISIONS.md`（O-32 待追认）、`M0_REPORT.md`。

---

## 0. 执行摘要

| 任务 | 结果 | 核心验证 |
| --- | --- | --- |
| M1-T1 领域 DTO 与错误 | 完成 | `lyrion-core` 9 tests PASS |
| M1-T2 SQLite 基础设施 | 完成 | `lyrion-db` 17 tests PASS（迁移/失败回滚/备份/外键） |
| M1-T3 Repository 与 ProviderRepository | 完成（Navidrome 未实现） | mock 仓储 + SQLite 仓储/歌单保护测试 PASS |
| M1-T4 本地扫描基础设施 | 完成（扫描 IPC 未暴露） | `lyrion-providers` 13 tests + 2 集成 tests PASS |
| M1-T5 Tauri Host 启动/数据目录/最小 IPC | 完成（debug 实机启动验证） | 窗口/数据目录/日志/WebView2/app_bootstrap 实测 |
| M1-T6 Vitest/RTL/jsdom | 完成 | 4 frontend tests PASS；typecheck/build/license PASS |

- 未新增未经批准的外部 crate/npm 运行时依赖；新增测试 devDependencies 已由负责人批准；`symphonia-opus` 未加入。
- 唯一需要负责人追认的事项：`jsdom@31.3.0 -> lru-cache@11.6.3` 的 `BlueOak-1.0.0`（dev-only 传递依赖，见 O-32）。

---

## 1. M1-T1：领域 DTO 与基础错误类型

### 修改文件
- 新增 `crates/lyrion-core/src/error.rs`
- 新增 `crates/lyrion-core/src/types.rs`
- 新增 `crates/lyrion-core/src/paths.rs`
- 新增 `crates/lyrion-core/src/domain.rs`
- 修改 `crates/lyrion-core/src/lib.rs`

### 设计与架构文档对应
- `TAURI_API_CONTRACT.md` §2 公共类型、§2.1 核心领域 DTO、§2.2 `PlaybackStateSnapshot`/`QueueSnapshot`、§3 错误码全表、§4.1 `BootstrapData`/`SettingValues`/`DiagnosticsData`、§9 契约测试。
- `CONTRACT_MAPPING.md` §1–§9：IPC 字段名、枚举字符串（小写/kebab）、`ApiError`、camelCase、ID/时间戳类型。
- `DATABASE_SCHEMA.md` §3.1 `ScanInfo`/`ScanRootResult` 字段映射；§1 设计原则（core 无 IO/SQLite/Tauri）。
- `ARCHITECTURE.md` §3：`lyrion-core` 不依赖 `rusqlite`/`cpal`/`symphonia`/`reqwest`/Tauri。

### 测试命令与真实结果
```powershell
cargo test -p lyrion-core
```
结果：**9 passed; 0 failed**（`paths` 3、`types` 5、`domain` mock 1）。覆盖：
- `PageQuery` 校验/钳制（offset<0、limit≤0 返回 `VALIDATION`；limit>200 钳制 200）。
- `ApiError` camelCase、`VALIDATION`/`PROVIDER_NETWORK` 码、retryable。
- `TrackSummary` 序列化字段快照（camelCase 与 null 值）。
- 枚举字符串（`playing`、`auth-required`、`range`、`cancelled`、`unsupported` 等）。
- `BootstrapData` 不含 `window`/`shouldShowNow` 字段。
- 路径键（大小写、分隔符、`\\?\` 前缀、嵌套判断）；`sort_title`/`search_text`。

### 未通过项 / 风险
- 最终无失败测试。
- **规范化偏差**：未引入 `unicode-normalization`（避免未批准依赖），`normalize_lower`/`path_key` 未做完整 Unicode NFC；与 `DATABASE_SCHEMA.md` 的 NFC 说明存在已知差距。
- 前端 TS 类型为手工同步（按契约 §9 未引入 codegen）；后续字段变更需同步维护并依赖快照测试。
- `PlaybackStateSnapshot` 等播放器 DTO 仅完成类型与 `idle` 默认，无播放器行为。

### 对后续任务影响
- 为 DB 仓储、扫描结果、IPC 命令与前端 mock 提供统一类型/错误基础；`lib/paths.rs` 供本地扫描/根目录使用。
- 后续任务无需改动 DTO 结构即可继续；修改契约字段须同步 Rust 快照测试/TS 类型。

---

## 2. M1-T2：SQLite 基础设施（迁移、外键、事务、Backup API）

### 修改文件
- 新增 `crates/lyrion-db/migrations/0001_init.sql`
- 新增 `crates/lyrion-db/src/error.rs`
- 新增 `crates/lyrion-db/src/migration.rs`
- 新增 `crates/lyrion-db/src/db.rs`
- 新增 `crates/lyrion-db/src/repo_scan.rs`
- 新增 `crates/lyrion-db/src/tests.rs`
- 修改 `crates/lyrion-db/src/lib.rs`、`crates/lyrion-db/Cargo.toml`（仅加入 workspace 已有 `thiserror`、`serde_json`、`uuid`）

### 设计与架构文档对应
- `DATABASE_SCHEMA.md` §1 设计原则、§1.1 统一连接 PRAGMA、§3 14 表规范 DDL、§3.2 跨 Provider 复合外键、§4 约束/索引、§5 迁移与 Backup API、§7.2 Root 级 missing、§7.3 根移除、§7.4 Provider 保护、§9 连接/备份/故障、§10 测试清单。
- `ARCHITECTURE.md` §2.1 线程模型（单写者/WAL）、§4 启动开库/迁移、§8 测试。
- `OPEN_DECISIONS.md` O-17（未引入 FTS5，保持 LIKE）、O-24 无关。

### 测试命令与真实结果
```powershell
cargo test -p lyrion-db
```
结果：**17 passed; 0 failed**。覆盖：
- 迁移：空库→v1（14 表）、二次迁移为 no-op、未版本化旧库拒绝、降级拒绝、失败迁移事务回滚（`user_version` 保持 1、半成品表不存在）、v1→v2 升级前生成 Backup API 备份且 `integrity_check=ok` 并包含数据、失败升级回滚、备份保留策略。
- 连接：写入连接 PRAGMA 全部生效（`foreign_keys=1`、`journal_mode=wal`、`synchronous=1`、`busy_timeout=5000`、`cache_size=-16000`、`temp_store=MEMORY`、`query_only=0`）与 local provider 种子；只读连接 `query_only=1` 且写入失败、未迁移库拒绝；手动 `backup_to` 一致副本。
- 约束：外键强制；跨 Provider 复合外键拒绝（track→album、track→library_root、track_artists→artist）；`playlist_tracks` 同时强制 `PK(playlist_id, track_id)` 与 `UNIQUE(playlist_id, position)`（并验证两阶段重排可行）；删曲目→lyrics/playlist_tracks CASCADE、`playback_history.track_id` SET NULL 且快照保留；`providers` 行 RESTRICT 不可删除、local provider CHECK。
- 扫描持久化：根添加重复/嵌套拒绝；`apply_root_scan_outcome` 仅 Completed Root 标 missing，Failed/Cancelled 不改 availability；`scan_tasks` 往返；设置读写。

### 未通过项 / 风险
- 最终无失败测试。
- 当前只有 v1 schema 迁移；无真实历史版本 v0→v1 生产数据（M0 无库）；升级路径用合成 v1→v2 迁移测试验证。
- `Db` 用单个 `Mutex<Connection>`，尚未实现读连接池/独立 DB 写线程；WAL 已开启但并发读池是 M1 后续/性能阶段工作。
- `OPEN_DECISIONS` O-17：未引入 FTS5；搜索性能未测（`TARGET / NOT VERIFIED`）。
- `repo_scan::apply_root_scan_outcome` 中 album/artist upsert 为 M1 基础实现，尚无封面/歌词写入；封面/歌词持久化后续任务。

### 对后续任务影响
- M1-T3/T4/T5 均以 `Db` 为唯一入口；ProviderRepository/扫描持久化可直接复用。
- 后续如需连接池、`library_start_scan` 写线程/事务批处理，需在不绕过 `Db` 的前提下扩展；`Db` 是唯一打开连接的位置。

---

## 3. M1-T3：Repository 接口与 ProviderRepository

### 修改文件
- `crates/lyrion-core/src/domain.rs`（`ProviderRepository` trait、模型、mock 测试）
- 新增 `crates/lyrion-db/src/repo_provider.rs`（`Db` 实现 trait）
- `crates/lyrion-db/src/tests.rs`（Provider 解除连接/purge/歌单与历史保护测试）
- `crates/lyrion-db/src/repo_scan.rs`（`add_root` 等库仓储基础方法）

### 设计与架构文档对应
- `PLUGIN_SYSTEM_DESIGN.md` 开头持久化边界、§3 数据模型、§5 Provider 生命周期、§6 LocalProvider、§7.6 解除连接与缓存清理、§10 测试计划。
- `DATABASE_SCHEMA.md` §7.4（不物理删除 providers；解除连接字段/曲目标记；`purge` 保留歌单引用曲目；历史 SET NULL）。
- `CONTRACT_MAPPING.md` §5 Provider/SecretRef（`ProviderRecord` 不发 `secret_ref` 明文，`hasStoredCredential` 仅布尔）。
- `OPEN_DECISIONS.md` O-27。

### 测试命令与真实结果
```powershell
cargo test -p lyrion-core provider_repository_is_usable_without_sqlite_types
cargo test -p lyrion-db
```
结果：**通过**。覆盖：
- mock 仓储经 `Box<dyn ProviderRepository>` 调用（对象安全、无 SQLite 类型）；upsert/disconnect 后清连接字段。
- SQLite 实现：启用状态下 purge 返回 `VALIDATION`；`disconnect_provider` 清 `base_url`/`username`/`secret_ref`、`enabled=false`、`removed_at`，Provider 行仍存在；曲目标记 `unavailable/provider_disconnected`；`purge_provider_cache` 删除未引用曲目并保留歌单引用曲目为 `unavailable/provider_removed_cache`，保留被引用曲目引用的专辑，保留 tombstone 行；历史行 `track_id=NULL` 但快照保留；歌单条目仍存在。
- 依赖边界：`crates/lyrion-providers/Cargo.toml` **不含** `rusqlite`；Provider 层不导入 SQLite 类型。

### 未通过项 / 风险
- 未实现 Navidrome（按要求）与任何 `providers_*` 命令/UI/keyring 删除；`disconnect_provider` 仅做 DB tombstone，keyring 清理属 M4。
- tombstone 重新配置语义：`upsert_provider` 可复用同一 id 行（更新 `removed_at` 等），但“重新添加/重连”流程与命令尚未实现/验收（O-27 仍留待 M4 确认）。
- `purge_provider_cache` 未做可选 `cover_assets` 清理与 LRU；`list_tracks_for_provider` 查询 artists 为逐条加载（N+1），后续列表查询应批量化。
- Provider 行/曲目写入未做参数长度/URL 校验（属命令层/后续 M4）。

### 对后续任务影响
- M4 可直接实现 NavidromeProvider 并通过 `ProviderRepository` 注入；不得让 `lyrion-providers` 依赖 `rusqlite`。
- 命令层需补 keyring 删除、重新配置流程、输入校验与事件。

---

## 4. M1-T4：本地扫描基础设施

### 修改文件
- 新增 `crates/lyrion-providers/src/local/fingerprint.rs`
- 新增 `crates/lyrion-providers/src/local/metadata.rs`
- 新增 `crates/lyrion-providers/src/local/scanner.rs`
- 新增 `crates/lyrion-providers/src/local/mod.rs`
- 修改 `crates/lyrion-providers/src/lib.rs`、`crates/lyrion-providers/Cargo.toml`（加入 workspace 已有 `sha2`、`uuid`、`symphonia`；未加 `symphonia-opus`）
- 新增 `src-tauri/tests/scan_to_db.rs`

### 设计与架构文档对应
- `ARCHITECTURE.md` §5.1 本地扫描流程（遍历→解析→批写入→Root 完整性→终态）；§2.1 扫描工作线程职责。
- `DATABASE_SCHEMA.md` §6 元数据更新/`incremental`/`full`；§7.1 指纹 v1 与同根移动规则；§7.2 仅 completed Root 标 missing；§7.4；§8 不再重复解析。
- `V0.1_SCOPE.md` §2 格式/元数据（Opus 条件性）；`OPEN_DECISIONS.md` O-26/O-31。
- `PLUGIN_SYSTEM_DESIGN.md` §6 LocalProvider 能力（扫描、标签、probe）；`M2_OPUS_POC_PLAN.md`（O-31 不在 M1 引入）。

### 测试命令与真实结果
```powershell
cargo test -p lyrion-providers
cargo test --test scan_to_db -p lyrion
```
结果：**13 passed**（providers）+ **2 passed**（`scan_to_db` 集成）。覆盖：
- 指纹 v1：已知 SHA-256 向量（`v1:3:ce91...`）、确定性/格式、>256 KiB 只哈希首尾 64 KiB（中间字节变化不影响、尾部变化影响）、恰好 256 KiB 全文件哈希。
- 元数据：扩展名分类（MP3/OGG 支持；OPUS→`opus_candidate_pending_poc`；WMA→`unsupported_format`；TXT/JPG 忽略）；年份解析；真实合成 WAV（lofty+Symphonia probe）解析时长/采样率/声道；不支持/损坏文件。
- 扫描：
  - 首次扫描添加 2 个 WAV、忽略 TXT；标题/格式/fallback Unknown Artist/Unknown Album；无候选时不算指纹。
  - incremental 跳过未变 playable 文件；full 强制重解析；文件大小变化触发更新。
  - 删除文件后仅 completed Root 输出 missing id；root 路径不存在时 `Failed` 且不标 missing。
  - 取消：预取消与中途取消均 `Cancelled` 且不标 missing。
  - 同根移动：候选 fingerprint 与新文件唯一匹配 → `Moved`，保留 `track.id`，不标 missing；重复 fingerprint 不猜测（2 Added + 旧记录 missing）。
  - `.wma`/`.opus` 标记 `Unsupported` + 对应 reason；损坏 `.wav` 标记 `probe_failed` 且 `errors=1`，不崩溃。
- 集成（真实扫描器+SQLite）：扫描新增落库；incremental 跳过；移动保留 track id 与歌单引用（测试种子）；删除后 completed 扫描标 `missing` 且 `track.id` 保留。

### 未通过项 / 风险
- 测试最初失败于测试夹具选择/断言（已修正）；最终全部通过。
- **`.opus` 在 M1 扫描中为 `unsupported`（`opus_candidate_pending_poc`）**，因 O-31 未正式采用；`V0.1_SCOPE.md` 仍将其列为条件性支持，需 M2 POC 决定。
- **未实现并行 4 工作线程/批事务/扫描任务编排与 `library_start_scan` IPC**；当前 `scan_root` 同步逐文件处理，但正确性/约束规则已实现并有测试；性能未测（`TARGET / NOT VERIFIED`）。
- 未提取内嵌封面、旁挂歌词或写入 lyrics/cover_assets；仅解析基础标签/属性；ALAC/AAC/FLAC/MP3 的真实标签解析未用真实夹具完全覆盖（WAV 合成夹具覆盖主流程）。
- 移动识别仅同根且依赖旧记录已有 fingerprint；首次扫描无候选不读指纹（遵循性能优化），因此首次扫描后的旧记录若无 fingerprint 无法参与移动识别（设计权衡，记录为风险）。
- Windows 权限 ACL 失败场景未做真实 ACL 注入测试；用不存在根路径覆盖 root failure 行为。
- 未做 NFC 归一化（同 T1）。

### 对后续任务影响
- `scan_root` 返回 `RootScanOutcome`，Host 可直接调用 `Db::apply_root_scan_outcome`（集成测试已证明）。
- 后续需补：异步/并发扫描编排、进度事件、取消令牌（当前用闭包轮询）、扫描命令、封面/歌词解析、Opus POC 后再放开。
- 不得在扫描模块提前引入 `symphonia-opus` 或 libopus。

---

## 5. M1-T5：Tauri Host 启动、WebView2、应用数据目录与最小 IPC

### 修改文件
- 修改 `src-tauri/src/lib.rs`
- 修改 `src-tauri/tauri.conf.json`
- 修改 `src/lib/types.ts`（新增）
- 修改 `src/lib/ipc.ts`
- 修改 `src/app/App.tsx`
- 修改 `src/styles/base.css`

### 设计与架构文档对应
- `ARCHITECTURE.md` §4 应用启动流程（app_data_dir、日志、开库/迁移/读设置/渲染壳；禁止启动扫描/音频/网络）；§2.1 线程模型；§4 启动禁止项。
- `TAURI_API_CONTRACT.md` §1 契约原则（Rust 唯一权威、前端无系统权限、`ipc.ts` 唯一边界）、§4.1 `app_bootstrap`/`diagnostics_get`/`settings_get`、§7 capabilities/CSP（未放宽权限/CSP）。
- `DATABASE_SCHEMA.md` 顶部位置：`%APPDATA%\Lyrion\lyrion.db`；测试隔离路径。
- 负责人决策：Windows 数据目录通过 Tauri `app_data_dir()` 获取并运行时验证 `%APPDATA%\Lyrion`。
- `CONTRACT_MAPPING.md` §1：Rust 权威、前端仅保存快照。

### 实现要点
- `app.data.appDirectoriesOverride`：
  - `data: "$DATA/Lyrion"` → `app.path().app_data_dir()` 返回 `%APPDATA%\Lyrion`（保持 identifier `com.sorenlorn.lyrion` 不变）。
  - `localData: "$LOCALDATA/Lyrion"`（WebView2 数据实际落在 `%LOCALAPPDATA%\Lyrion\EBWebView`）。
  - `cache: "$CACHE/Lyrion"`、`log: "$DATA/Lyrion/logs"`。
- `LYRION_DATA_DIR` 环境变量仅作为测试/自动化覆盖；正常路径始终调用 Tauri `app_data_dir()`。
- 启动只做：创建数据目录/日志目录 → 本地滚动日志 → `Db::open_write`（WAL/迁移/种子）→ 读设置；**不打开音频设备、不联网、不启动扫描**。
- 最小 IPC（5 个命令）：`app_bootstrap`、`settings_get`、`library_list_roots`、`providers_list`、`diagnostics_get`。
- 前端 `src/lib/ipc.ts` 封装 `invoke` 且支持 `setIpcBridge` mock；`App.tsx` 只调用一次 `app_bootstrap` 并显示 M1 后端状态；不直接访问文件系统/SQLite/网络/凭据。

### 测试命令与真实结果
```powershell
cargo test -p lyrion
cargo build -p lyrion
```
- 单元测试：`tests::data_dir_override_only_used_when_non_empty` PASS（校验 `tauri.conf.json` 的 `appDirectoriesOverride.data` 为 `$DATA/Lyrion`）。
- 运行时实测（debug 可执行文件 `target\debug\lyrion.exe` + Vite dev server）：
  - 进程：`Id=8648 lyrion`，`MainWindowTitle=Lyrion`，`Responding=True`（窗口真实创建并可响应）。
  - 数据目录：创建 `C:\Users\18408\AppData\Roaming\Lyrion\lyrion.db`（及 `-wal`/`-shm`）、`logs\lyrion.log.2026-12-20`（431 bytes），**即 `%APPDATA%\Lyrion`**；未使用 `com.sorenlorn.lyrion` 子目录。
  - 日志内容：
    - `INFO Lyrion host started (M1 startup path: offline, no audio device opened) data_dir=C:\Users\18408\AppData\Roaming\Lyrion db_path=... schema_version=1`
    - `INFO IPC app_bootstrap served track_count=0 root_count=0 provider_count=1`（dev StrictMode 两次调用）
  - WebView2：子进程命令行 `--user-data-dir="C:\Users\18408\AppData\Local\Lyrion\EBWebView"`、`--webview-exe-name=lyrion.exe`、`--webview-exe-version=0.1.0`；证明 WebView2 启动并加载前端。
  - 测试结束后已终止 lyrion/Vite 进程树；运行数据保留在 `%APPDATA%\Lyrion` / `%LOCALAPPDATA%\Lyrion`（位于仓库外）。

### 未通过项 / 风险
- 窗口配置仍 `visible=true`；**O-24（首帧/超时显示、防闪烁）未实现**，属 M3。
- 运行时验证使用 **debug 构建 + Vite dev server**；未做 Release 打包/Release 启动验证；`cargo build` 直接双击 debug 二进制可能因 devUrl 无 dev server 而白屏（Tauri dev 模式行为）。生产验证需 `tauri build`（M5）。
- 5 个命令均为同步命令（直接占用 Tauri 命令线程做 DB 查询），尚未采用 `spawn_blocking`/读连接池/单写线程；M1 数据量最小，性能目标 `TARGET / NOT VERIFIED`。
- 尚未实现 `lyrion-cover` 协议、事件发射、窗口可见性心跳（O-23/O-25 属 M3）。
- 日志 `data_dir`/db 完整路径写入本地日志（本地诊断可接受；不发送远程）；无凭据日志（当前无凭据）。
- 没有在 CI 中运行 GUI 启动（Windows runner 无交互桌面）；运行时验证为本地实机记录。

### 对后续任务影响
- 后续命令/事件必须注册到 `invoke_handler` 并沿用 `AppState`/`Db`；前端必须经 `src/lib/ipc.ts`。
- 数据目录与 `app_data_dir()` 已实测为 `%APPDATA%\Lyrion`，后续备份/缓存/日志路径直接基于此。
- 后续需补异步调度、扫描命令、事件契约实现、`lyrion-cover` 与首帧显示。

---

## 6. M1-T6：Vitest、React Testing Library、jsdom

### 修改文件
- 修改 `package.json`、`package-lock.json`（新增 devDeps：`vitest@5.1.2`、`@testing-library/react@16.3.3`、`@testing-library/jest-dom@8.0.0`、`jsdom@31.3.0`；新增 `test`/`test:watch` 脚本）
- 新增 `vitest.config.ts`（jsdom 环境、setupFiles、include）
- 新增 `src/test/setup.ts`（jest-dom matchers + cleanup）
- 新增 `src/test/mockIpc.ts`（内存 mock IPC）
- 新增 `src/app/App.test.tsx`、`src/lib/ipc.test.ts`
- 修改 `scripts/check-licenses.mjs`（BlueOak-1.0.0 dev-only 单独例外，O-32）

### 设计与架构文档对应
- `FRONTEND_ARCHITECTURE.md` §2 依赖（Vitest 5.1.2、RTL 16.3.3、jest-dom 8.0.0、jsdom 31.3.0；未引入状态/路由/CSS/图标库）；§3 目录结构（`src/lib/types.ts`、`ipc.ts`、`src/test/mockIpc.ts`）；§13 测试策略（Vitest 单测/组件测试、mock IPC 不 mock Tauri 内部模块）。
- `TAURI_API_CONTRACT.md` §9 前端 ipc mock 注入与契约快照测试。
- 负责人决策：批准 Vitest/RTL/jsdom 作为前端测试 devDependencies。

### 测试命令与真实结果
```powershell
npm run test
npm run typecheck
npm run build
npm run license:check
```
结果：
- `npm run test`：**2 test files passed, 4 tests passed**（`src/lib/ipc.test.ts` 2；`src/app/App.test.tsx` 2）。覆盖 IPC bridge 注入/调用记录/错误归一化；App 通过 `app_bootstrap` 加载并显示曲库根/曲目/Provider 状态；bootstrap 失败显示结构化 `DB_ERROR`。
- `npm run typecheck`：PASS。
- `npm run build`：PASS（19 modules；`index-*.js` 221.40 kB / gzip 69.53 kB；CSS 0.74 kB）。
- `npm run license:check`：PASS（159 packages；MPL-2.0 `lightningcss` 系列单列；`lru-cache (BlueOak-1.0.0)` 作为单独 dev-only 例外列出）。

### 未通过项 / 风险
- **新增传递许可证**：`jsdom@31.3.0` 依赖 `lru-cache@^11.6.0` → `lru-cache@11.6.3`（`BlueOak-1.0.0`）。该依赖只在 devDependencies 树（不进 `dist/`），已加入 npm 脚本的单独例外并在 `OPEN_DECISIONS.md` 新增 O-32 待负责人追认；若拒绝需替换 jsdom 或 DOM 环境并重新审计。
- 尚未有 store/列表/播放器组件测试（相关功能未在 M1 实现）；测试基础设施已就绪。
- Vitest/RTL/jsdom 在 CI 中运行需 GitHub Actions 验证（见 §8）。

### 对后续任务影响
- M2/M3 可直接新增前端单测/组件测试；任何新测试依赖须先审计许可证（尤其注意 BlueOak 之外的其他传递许可证）。
- 前端仍不得直接访问 Tauri 以外系统能力；所有测试通过 `setIpcBridge` mock IPC。

---

## 7. 全量验证汇总（真实执行）

| 命令 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS（0 warnings） |
| `cargo test --workspace` | **PASS：42 tests**（host lib 1 + `scan_to_db` 2 + core 9 + db 17 + providers 13；其余 0） |
| `cargo check --workspace` / `cargo build -p lyrion` | PASS |
| `node scripts/check-rust-licenses.mjs` | PASS（353 registry packages；MPL-2.0 单列；19 个 `Unicode-3.0` 单独例外） |
| `cargo deny check licenses` | PASS（`licenses ok`；本地 0.22.3 与 CI 0.21.0 均验证；CI 用 0.21.0 因 0.22.3 要求 rustc 1.95 高于项目固定 1.94） |
| `cargo deny check bans` | PASS（`bans ok`；有重复版本等 warning，无 deny） |
| `cargo audit` | PASS exit 0（扫描 565 crate deps；4 条允许的 unmaintained 警告：`paste 1.0.15`（经 lofty）、`zbus_names 4.3.5`、`zvariant 5.15.1`、`zvariant_derive 5.15.1`；**无漏洞通告**） |
| `npm run typecheck` | PASS |
| `npm run test` | PASS（4/4） |
| `npm run build` | PASS |
| `npm run license:check` | PASS（159 packages；含 BlueOak 单独例外） |
| 桌面运行时（debug exe + Vite dev server） | PASS（窗口 `Lyrion` 可响应；`%APPDATA%\Lyrion\lyrion.db`；日志显示 schema v1 与 `app_bootstrap` 服务；WebView2 使用 `%LOCALAPPDATA%\Lyrion\EBWebView`；进程树已清理） |

### 未通过项
- **当前无失败测试/构建项**。
- 需负责人决策：O-32（BlueOak-1.0.0 dev-only 例外追认）。
- 未开始/未验证：M2 音频引擎与 Opus POC、播放器、Navidrome、歌词、插件、Release 打包与全部性能目标（`TARGET / NOT VERIFIED`）。

---

## 8. CI 状态与后续

- `.github/workflows/ci.yml` 已更新：backend 增加 `cargo test --workspace`、`cargo-deny`（licenses/bans）、`cargo-audit`；frontend 增加 `npm run test`。
- 本地已验证 `cargo-deny`、`cargo-audit`、Node 许可证脚本与全部测试。
- **GitHub Actions 已运行验证**：run `50640406842`（commit `2f5cb09`，`main`）**SUCCESS** — Rust checks（Windows）16m39s（fmt、clippy、cargo test、cargo check、Rust license gate、cargo deny licenses/bans、cargo audit 全通过；主要耗时来自首次源码安装 `cargo-deny 0.21.0`/`cargo-audit 0.23.0`），Frontend checks 33s（typecheck、Vitest、Vite build、license gate 全通过）。仅保留 `actions/checkout@v4` 的 Node.js 20 弃用提示（无失败）。
- 说明：`cargo-deny 0.22.3` 要求 rustc 1.95（高于项目固定 1.94），因此 CI 固定 `cargo-deny 0.21.0`（本地同时以 0.22.3 与 0.21.0 验证通过）；后续可评估用预编译安装 action 缩短 CI 时间，但本 M1 未新增第三方 action。
- 下一步：等待负责人验收；**M1 完成后停止，不自动开始 M2**（O-31 仍阻塞 Opus 正式采用；M2 需单独批准启动）。

---

## 9. M1 收尾（2026-12-20 晚，负责人决策落实）

### 9.1 O-32 — BlueOak-1.0.0（批准为 dev-only 独立例外）

- 修改 `scripts/check-licenses.mjs`：`APPROVED_EXCEPTIONS` 支持作用域；`BlueOak-1.0.0` 标记 `devOnly: true` 且仅允许包名 `lru-cache`；从 `package-lock.json` 读取 `dev` 标志，生产依赖（非 `dev=true`）或其他包使用 BlueOak 一律失败；输出单独列出 `lru-cache (BlueOak-1.0.0) — BlueOak-1.0.0 [dev-only] ...`。未加入 `ALLOWED`，不进入运行时依赖。
- 当前结果：`npm run license:check` → PASS，159 packages（5 runtime/other、154 dev-only），仅 `lru-cache` 使用该例外。
- 作用域守卫验证（临时锁文件模拟）：`lru-cache dev=false` → exit 1（拒绝生产使用）；`other dev=true` → exit 1（拒绝未列名包）；`lru-cache dev=true` → exit 0（允许并单列）。
- 架构文档：`OPEN_DECISIONS.md` O-32 标记 RESOLVED/CLOSED；`DEPENDENCY_LICENSE_AUDIT.md` 增补 O-32 例外与作用域说明。CI 现有 `npm run license:check` 步骤自动执行该检查。

### 9.2 NFC — `unicode-normalization 0.1.26`（审计后引入）

- 审计：许可证 `(MIT OR Apache-2.0) AND Unicode-3.0`（Unicode-3.0 走既有单独例外）；MSRV 1.36（兼容固定 1.94.0）；features `default=[std]`/`std=[]`，项目显式 `default-features=false, features=["std"]`；运行时传递依赖仅 `tinyvec ^1` → 解析 `tinyvec 1.13.3`（`Zlib OR Apache-2.0 OR MIT`，`alloc` feature；1.13.3 不再引入 `tinyvec_macros`）。未通过则停止；本次审计通过。
- 修改：`Cargo.toml`（workspace 依赖 `unicode-normalization = { version="0.1.26", default-features=false, features=["std"] }`）、`crates/lyrion-core/Cargo.toml`、`deny.toml`（新增 `{ allow=["Unicode-3.0"], crate="unicode-normalization" }`）、`crates/lyrion-core/src/paths.rs`。
- 实现：新增 `normalize_nfc`；`normalize_lower`/`sort_title`/`search_text`/`path_key` 先 NFC 再执行原有规则；**保持原路径大小写/分隔符策略与文件身份策略**（track id 为 UUID，内容身份为 fingerprint v1，NFC 仅用于文本相等）。
- 测试（`cargo test -p lyrion-core`：**12 passed**）：组合/预组合（e + U+0301 ↔ é）、大小写不混同于 NFC、中文、英文、艺术家（Beyoncé NFD/NFC）、专辑名（Café del Mar NFD/NFC）、混合路径/文件名（路径键一致但不同目录仍不同；é 与 e 不同）、sort/search 规范化。
- 验证：`node scripts/check-rust-licenses.mjs` → PASS 354 registry packages（`unicode-normalization` 单列为 Unicode-3.0 例外）；`cargo deny check licenses` 本地 0.22.3 与 0.21.0 均 `licenses ok`。
- 架构文档：`DEPENDENCY_LICENSE_AUDIT.md` 新增 §2.6 审计表、更新 §1/§5/§9；`M1_CHANGELOG.md` 收尾记录；`M2A_CHANGELOG.md`。

### 9.3 M1 收尾验证汇总

| 命令 | 结果 |
| --- | --- |
| `cargo test --workspace` | 53 tests PASS（core 12 + db 17 + providers 13 + audio 8 + host 3） |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| `cargo fmt --all -- --check` | PASS |
| `node scripts/check-rust-licenses.mjs` | PASS（354 packages；Unicode-3.0 单独例外含 `unicode-normalization`） |
| `cargo deny check licenses` / `bans` | PASS（本地 0.22.3；0.21.0 亦验证 licenses ok） |
| `npm run license:check` | PASS（159 packages；BlueOak 仅 dev-only lru-cache） |
| `npm run test` / `typecheck` / `build` | 4 tests PASS / PASS / PASS |

> M2-A 结果与报告见 [M2A_POC_REPORT.md](M2A_POC_REPORT.md)；本阶段未开始 M2-B。
