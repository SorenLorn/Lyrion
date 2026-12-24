# F4-D 本地目录扫描与曲库导入 — 阶段一架构审计

## 1. 审计范围与基线

- 仓库：`G:\Github-Warehouse\Lyrion`
- 基线：`80b4b516c6824a4f6b8acf33b9d40bc6ddbb3853`
- 审计时 `git rev-parse HEAD` 与基线一致，`git status --short` 为空。
- 本报告仅做只读审计，**未修改任何源码、未进入阶段二、未创建提交或推送**。
- 本报告结论均来自当前源码的实际路径与行号；命令名、参数和返回结构均以当前注册的 IPC 与 DTO 为准。

## 2. 真实源码映射表

### 2.1 Rust 扫描与元数据能力

| 模块 | 路径与行号 | 当前事实 |
| --- | --- | --- |
| 本地扫描核心 | `crates/lyrion-providers/src/local/scanner.rs:110` | `scan_root(root_id, root_path, existing, mode, cancel)` 负责文件遍历与扫描结果构建，**不直接落库**。 |
| 目录遍历 | `crates/lyrion-providers/src/local/scanner.rs:141` | 使用 `WalkDir` 遍历；根路径不存在、非目录或遍历失败会使整个 root 失败（`121-158`）。 |
| 单文件解析 | `crates/lyrion-providers/src/local/scanner.rs:173-184` | 单文件 metadata 读取错误当前可能导致整根失败；**尚未完全做到严格单文件错误隔离**。 |
| 损坏音频处理 | `crates/lyrion-providers/src/local/scanner.rs:309-335` | 受支持但无法 probe 的文件保留 fallback metadata，标记 `availability=Unsupported`、`reason=probe_failed` 并计数，不使整批失败。 |
| 取消语义 | `crates/lyrion-providers/src/local/scanner.rs:353-362` | 取消返回空 `Cancelled` outcome，已解析数据不落库；仅 `Completed` 生成 `missing_track_ids`。 |
| 增量与移动检测 | `crates/lyrion-providers/src/local/scanner.rs:427-641` | 已有首次/增量扫描、指纹匹配、同名重复指纹不猜测移动等逻辑及测试覆盖。 |
| 支持格式 | `crates/lyrion-providers/src/local/metadata.rs:27-45` | 支持 `mp3/flac/wav/m4a/aac/alac/ogg/oga`；`opus` 为 `opus_candidate_pending_poc`；`wma/ape/wv/dsf/dff/aiff/aif/mpc/tak` 为 unsupported；其他扩展名 ignored。 |
| 元数据结构 | `crates/lyrion-providers/src/local/metadata.rs:49-66`、`:88` | `ParsedAudio` 与 fallback metadata 定义。 |
| 扫描模型 | `crates/lyrion-core/src/domain.rs` | 扫描任务、root 状态、结果等领域模型。 |
| 扫描 DTO | `crates/lyrion-core/src/types.rs:282-293`、`:481`、`:505`、`:538`、`:558`、`:591-626` | `LibraryRoot`、`ScanMode`、`ScanStatus`、`ScanPhase`、`ScanRootStatus`、`ScanRootResult`、`ScanInfo`。 |

### 2.2 Rust / SQLite 扫描与目录持久化

| 功能 | 路径与行号 | 当前事实 |
| --- | --- | --- |
| root 查询与添加 | `crates/lyrion-db/src/repo_scan.rs:19-97` | 已有 `list_roots`、`get_root`、`add_root`；`add_root` 使用 Immediate 事务检查重复/嵌套 root，但**不检查路径是否存在、是否为目录或是否绝对路径**。 |
| 扫描 track 读取 | `crates/lyrion-db/src/repo_scan.rs:99` | `list_tracks_for_scan` 供 scanner 获取现有曲目。 |
| 扫描结果落库 | `crates/lyrion-db/src/repo_scan.rs:128-195` | `apply_root_scan_outcome` 在一个 Immediate 事务内逐条 `persist_scanned_track`，更新 root 的最后扫描信息；仅 `Completed` 标记 missing。 |
| scan task 读写 | `crates/lyrion-db/src/repo_scan.rs:197-274` | `upsert_scan_task`、`get_scan_task`、`latest_scan_task`；`ON CONFLICT` 不更新 `created_at`、`root_ids_json`、`mode`。 |
| 设置读写 | `crates/lyrion-db/src/repo_scan.rs:276-293` | `load_settings`、`save_settings`。 |
| 单条 track 落库 | `crates/lyrion-db/src/repo_scan.rs:436` | 私有 `persist_scanned_track`。 |
| 表结构 | `crates/lyrion-db/migrations/0001_init.sql:24-38,90-135,225-247` | `library_roots`、`tracks`、`scan_tasks` 及索引；`tracks.library_root_id` 为 `ON DELETE RESTRICT`（`:127`）。 |
| 数据库连接 | `crates/lyrion-db/src/db.rs` | 当前只有一个 `Mutex<Connection>`，所有 DB 操作共享同一连接锁。 |

**缺失的数据库能力：**

- 没有 `remove_root` 方法。
- 没有删除 root 时对关联 tracks、孤儿专辑/歌手的明确清理流程。
- 没有扫描任务中断恢复机制；进程退出后 `scan_tasks` 可残留 `queued/running`。
- 没有分块提交或取消时的部分安全提交策略；当前整根结果一次事务提交。

### 2.3 Tauri IPC 现状

| 项目 | 路径与行号 | 当前事实 |
| --- | --- | --- |
| 状态初始化 | `src-tauri/src/lib.rs:64` | `setup_state` 创建 `AppState`（数据库/播放器等）。 |
| 阻塞任务封装 | `src-tauri/src/lib.rs:427` | `run_blocking` 将阻塞任务移到调用线程之外，并将 panic 映射为内部错误。 |
| IPC 注册 | `src-tauri/src/lib.rs:612-658` | `Builder::default().invoke_handler(...)` 当前注册 33 个命令，均通过 `run_blocking`。 |
| 启动状态摘要 | `src-tauri/src/lib.rs:117-121,166-213` | `app_bootstrap` 读取 `latest_scan_task`，写入 `library_summary.last_scan` 与 `active_scan`；残留的 running 任务会被视为 active。 |
| 诊断 | `src-tauri/src/lib.rs:357-413` | `diagnostics_get` 读取当前扫描任务信息。 |
| 测试断言 | `src-tauri/src/lib.rs:689`、`:907-971` | 测试断言当前命令数量与注册集合，新增 IPC 必须同步更新测试。 |
| Dialog 插件 | `src-tauri/src/lib.rs:614`、`src-tauri/capabilities/default.json` | `tauri_plugin_dialog` 已初始化，权限已有 `dialog:allow-open`。 |
| 前端依赖 | `package.json` | 已有 `@tauri-apps/plugin-dialog` 2.9.0 与 `@tauri-apps/api` 2.13.0。 |
| Rust 依赖 | `src-tauri/Cargo.toml:22` | 已依赖 `lyrion-providers`，可直接调用 scanner。 |
| 数据目录隔离 | `src-tauri/src/lib.rs:38-48` | `LYRION_DATA_DIR` 可覆盖数据目录，可用于独立临时 SQLite 验证。 |
| 当前缺口 | `src-tauri/src/lib.rs:624-658` | 通用 IPC 没有注册 `add_root`、`remove_root`、`scan_start`、`scan_cancel`、`scan_get` 等命令；`src-tauri/src/lib.rs` 当前没有调用 scanner。 |

### 2.4 前端 Adapter 与运行时现状

| 功能 | 路径与行号 | 当前事实 |
| --- | --- | --- |
| IPC 桥接 | `src/lib/ipc.ts:69-129,131-?,200-?,252-293,324-340` | 已有 `IpcBridge`、真实桥接、命令调用、播放事件订阅和错误归一化；**没有 scan 方法或 scan 事件**。 |
| Adapter 映射 | `src/adapters/lyrion/libraryAdapter.ts:32-102,280,329,362,375,399` | 已有 `FoliaSong` / `FoliaLocalSong` 等映射、`mapTrackToFoliaSong`、`mapTrackToFoliaLocalSong`、`mapTracksToFoliaLocalSongs`、专辑/歌手映射。 |
| 分页读取 | `src/adapters/lyrion/libraryAdapter.ts:480-522,524` | `collectPages` 按后端原始返回行数推进 offset，含去重、空页与最大分页保护；仅覆盖只读曲库接口。 |
| Adapter 类型 | `src/adapters/lyrion/types.ts:1-36` | 当前只有 capability、错误与边界类型，**没有扫描 DTO/ScanInfo 类型**。 |
| Folia 启动接线 | `folia/src/index.tsx:2,4,15-23` | 仅在 Tauri 下安装 bridge、F3 播放运行时、F4-A 曲库运行时；浏览器静态模式下为空操作。 |
| 库桥接 | `folia/src/services/lyrionLibraryBridge.ts:23,44,93,97,101,105,109,116,147,152` | Snapshot、runtime 接口、`isLyrionLibraryActive`、歌曲/专辑/歌手读取和 hooks；**没有扫描状态与扫描方法**。 |
| 曲库运行时 | `folia/src/services/lyrionLibraryRuntime.ts:57-236` | 已有初始 snapshot、`loadSongs` 单飞请求、`force` 清缓存并重读、并行加载 tracks/albums/artists、错误状态和详情缓存；扫描完成后刷新需处理 in-flight 竞态。 |
| 首页数据 port | `folia/src/library/app/createLibraryHomePort.ts:38-43,44-51,57-63` | Lyrion active 时 `importFolder` 直接抛错、`resyncAllFolders` 只调用刷新并返回 0；`subscribeScanProgress` 只监听浏览器自定义事件 `LOCAL_MUSIC_SCAN_PROGRESS_EVENT`。 |
| 首页模型契约 | `folia/src/library/core/home/homeModel.contract.ts:162-167` | `LibraryHomeScanProgress = {active, folderName, totalSongs, completedSongs}` 可直接承载扫描进度映射。 |
| 首页模型 | `folia/src/library/core/home/localHomeModel.ts:295-314` | 使用 `snapshot.scan?.active` 与 `refreshingFolders` 驱动导入/刷新按钮状态。 |
| 首页动作 | `folia/src/library/core/home/libraryHomeActions.service.ts:44-46,73-107` | 接收 scan progress 并驱动 import/refresh。 |
| 变更 port | `folia/src/library/app/createLibraryMutationPort.ts:49,58-73` | 当前直接调用浏览器侧 `resyncFolder` / `resyncAllFolders` 等。 |
| 目录批量 port | `folia/src/library/app/createLibraryDirectoryBatchPort.ts:1-41` | 直接依赖 `localMusicService` 的 `resyncFolder`、`removeImportedRoot`、`deleteFolderSongs` 等 Dexie 浏览器实现。 |

### 2.5 浏览器原版导入与自动扫描现状

| 功能 | 路径与行号 | 当前事实 |
| --- | --- | --- |
| 目录选择 | `folia/src/services/localMusicService.ts:309-310,1992-1993` | 使用 `window.showDirectoryPicker`。 |
| 原版导入 | `folia/src/services/localMusicService.ts:1336` | `importFolder` 基于 File System Access API + Dexie。 |
| 原版重同步 | `folia/src/services/localMusicService.ts:2027,2064` | `resyncFolder`、`resyncAllFolders` 基于 Dexie。 |
| 原版移除 | `folia/src/services/localMusicService.ts:1839` | `removeImportedRoot` 基于 Dexie。 |
| 自动扫描 | `folia/src/services/localLibraryAutoScan.ts` | 基于 FileSystemObserver + Dexie `getDirHandles`。 |
| 自动扫描 hook | `folia/src/hooks/useLocalLibraryAutoScan.ts:16-24` | 在 `isLyrionPlaybackActive()` 时不启动。 |
| hook 挂载 | `folia/src/App.tsx:119,296` | 首页挂载 `useLocalLibraryAutoScan`。 |
| 浏览器能力检测 | `folia/src/services/localLibraryAvailability.ts:9-22` | 只检测 `showDirectoryPicker` / OPFS；Tauri WebView2 下会被误判为不支持。 |
| 目录权限检查 | `folia/src/components/local-folder-access/localFolderAccessCheck.ts:47-54` | `probeLocalRootAccess()` 依赖 Dexie 目录句柄，Tauri 下应跳过或隔离。 |
| 设置页文件夹监视 UI | `folia/src/components/modal/settings/pages/localLibrary/FolderWatchGroup.tsx:18-82` | 已有原版 Settings 分组/行/状态/按钮结构；`!autoScan.supported` 时返回 null。 |
| 进度事件 | `folia/src/services/localMusicService.ts:199,230` | 浏览器侧通过自定义事件 `LOCAL_MUSIC_SCAN_PROGRESS_EVENT` 派发进度。 |

## 3. 已有能力总结

1. **Rust 扫描器核心已存在**：目录遍历、格式过滤、元数据解析、fallback、增量扫描、移动检测、取消回调、损坏文件 fallback 和 root 失败语义均有实现。
2. **SQLite 扫描持久化已存在**：root 的添加/查询、扫描前现有曲目读取、扫描结果落库、scan task 读写、设置读写及初始表结构均已具备。
3. **Tauri Dialog 插件可用**：前端可发起原生目录选择，且不需要前端直接读取文件系统内容。
4. **Folia 本地曲库展示链路已存在**：F4-A/F4-B 已把 tracks/albums/artists 接到 Rust Adapter，F3 播放链路和 `SongResult` 映射可用。
5. **Folia 原版首页已有扫描进度 UI 契约**：`LibraryHomeScanProgress`、`scan.active`、导入/刷新按钮状态和进度订阅点已经存在。
6. **设置页已有文件夹监视视觉组件**：`FolderWatchGroup` 可复用现有 Group/Row/Status/Button 样式，不必重新设计页面。
7. **Tauri 与 Chrome 已有基础隔离**：`installLyrionFoliaBridge()` 在非 Tauri 环境返回 null；`lyrionLibraryRuntime` 仅在 Tauri 安装；浏览器 Dexie 原路径仍独立存在。

## 4. 缺失能力

1. **Rust 侧扫描任务管理缺失**：没有后台扫描线程/任务管理器、当前任务互斥、取消标志、扫描进度事件、进度回调或状态转换。
2. **Tauri IPC 缺口**：没有 root 添加/移除、扫描启动/取消/查询/最新状态命令，也没有 scan 事件。
3. **目录路径校验缺失**：`add_root` 只校验非空与重复/嵌套，不校验路径存在性、目录类型、绝对路径或可访问性。
4. **root 移除能力缺失**：`repo_scan` 没有 `remove_root`，且 `tracks.library_root_id` 为 `ON DELETE RESTRICT`，直接删除会失败。
5. **扫描恢复缺失**：崩溃或退出后残留的 `queued/running` 任务会被 `app_bootstrap` 当作 active，需启动时收敛。
6. **单文件完全隔离不足**：scanner 遍历/单文件 metadata 读取错误当前可能使整根失败，阶段二需在文件级跳过或明确记录错误并继续。
7. **进度回调缺失**：`scan_root` 只有取消回调，没有进度回调；需要在不改 DB schema 的前提下扩展内部扫描 API。
8. **前端 Tauri 扫描接入缺失**：`createLibraryHomePort` 在 Lyrion active 时 `importFolder` 抛错、`resyncAllFolders` 仅刷新；无 Rust 扫描启动/取消/进度订阅。
9. **前端扫描状态桥接缺失**：`libraryAdapter`、`ipc.ts`、`lyrionLibraryBridge.ts`、`lyrionLibraryRuntime.ts` 无 ScanInfo、root 列表、scan 事件订阅。
10. **扫描完成后刷新协调缺失**：`lyrionLibraryRuntime.loadSongs` 的 in-flight 单飞逻辑在扫描完成时可能复用在途请求，不能保证拿到新数据；需要 pending refresh/强制后置刷新。
11. **Tauri 能力判定缺失**：`localLibraryAvailability.ts` 会因 WebView2 没有 `showDirectoryPicker` 而误判不支持；`probeLocalRootAccess()` 也依赖 Dexie。
12. **扫描写入与目录写操作分流缺失**：`createLibraryMutationPort`、`createLibraryDirectoryBatchPort` 仍直接调用 Dexie 浏览器服务。

## 5. 可复用代码

| 可复用资产 | 用途 |
| --- | --- |
| `crates/lyrion-providers/src/local/scanner.rs` | 直接复用 `scan_root` 的遍历、格式过滤、解析、增量与移动检测逻辑；阶段二仅扩展进度回调与文件级错误隔离。 |
| `crates/lyrion-providers/src/local/metadata.rs` | 复用格式判断、`ParsedAudio` 与 fallback metadata。 |
| `crates/lyrion-db/src/repo_scan.rs` | 复用 `list_roots`、`get_root`、`add_root`、`list_tracks_for_scan`、`apply_root_scan_outcome`、`upsert_scan_task`、`get_scan_task`、`latest_scan_task`。 |
| `crates/lyrion-core/src/types.rs` 的 `LibraryRoot`、`ScanInfo`、`ScanMode`、`ScanStatus`、`ScanPhase`、`ScanRootResult` | 作为新增 IPC 返回与事件 payload 的基础 DTO，不重复造模型。 |
| `src-tauri/src/lib.rs` 的 `run_blocking` 与 `AppState` | 作为新增 IPC 执行与后台任务状态管理入口。 |
| `src/lib/ipc.ts` 的桥接与事件订阅模式 | 新增 scan 命令与事件监听。 |
| `src/adapters/lyrion/libraryAdapter.ts` 的类型映射与分页模式 | 复用 track/album/artist 映射，保持 F3 真实 track ID。 |
| `folia/src/library/core/home/homeModel.contract.ts:162-167` | 复用现有 `LibraryHomeScanProgress`，把 `ScanInfo` 映射到首页 UI。 |
| `FolderWatchGroup.tsx:18-82` | 复用原版设置页样式显示 Rust roots、扫描状态和取消按钮。 |
| `folia/src/services/localMusicService.ts` 浏览器路径 | 保持 Chrome 模式原样；Tauri 分支旁路即可。 |
| `folia/src/index.tsx` 的 Tauri guard 与 `isLyrionLibraryActive` | 作为 Tauri/Chrome 隔离边界。 |

## 6. 阶段二必须新增的接口设计

> 以下为设计建议，**阶段一未实施**。优先复用现有 DTO；若实现时发现需要修改数据库 schema，应停止并另行提交设计，不自行扩展。

### 6.1 目录管理与扫描命令

| IPC 命令 | 建议签名 | 行为与要求 |
| --- | --- | --- |
| `library_add_root` | `(path: String) -> ApiResult<LibraryRoot>` | 在 `run_blocking` 中校验路径存在、为目录、为绝对路径且可访问，再调用 `repo_scan::add_root`；重复/嵌套返回 `CONFLICT`。仅添加目录，不自动启动扫描。前端路径由 `@tauri-apps/plugin-dialog` 的 `open({ directory: true })` 选择。 |
| `library_remove_root` | `(root_id: String) -> ApiResult<()>` | 需新增 `repo_scan` 方法。先检查是否存在 active scan 引用该 root；在事务内按明确语义移除 root 及其关联 tracks，并清理不残留的专辑/歌手/关联表；注意 `library_root_id` 的 `ON DELETE RESTRICT`。不得在扫描运行中直接删除。 |
| `scan_start` | `(root_ids: Option<Vec<String>>, mode: Option<ScanMode>) -> ApiResult<ScanInfo>` | 校验至少一个 root（缺省为全部 roots）；若已有 active scan 返回忙/冲突；创建 `queued` ScanInfo，设置后台任务与取消标志，异步逐根扫描并更新 scan task。 |
| `scan_cancel` | `(scan_id: String) -> ApiResult<()>` | 仅允许取消当前 active 或匹配 scan_id 的任务；置取消标志，scanner 回调返回 true；取消后不标记 missing，任务收敛为安全的 cancelled/failed 状态。 |
| `scan_get` | `(scan_id: String) -> ApiResult<Option<ScanInfo>>` | 读取指定任务状态；不存在返回 `Ok(None)` 或明确错误，供前端恢复与去重。 |
| `scan_latest` | `() -> ApiResult<Option<ScanInfo>>` | 获取最新任务，配合 `app_bootstrap.active_scan` 和页面恢复。 |

### 6.2 扫描事件

建议通过 Tauri `Emitter` 发送两类事件，沿用 `@tauri-apps/api/event` 的 listen 模式：

- `scan:progress`：包含 `scan_id`、`status`、`phase`、当前 root、已完成文件数、总文件数/已发现文件数、当前 root 索引；仅做 UI 进度，不替代权威查询。
- `scan:state`：包含完整 `ScanInfo`（`types.rs:607-626`）或等价轻量结构，用于 queued/running/completed/failed/cancelled 状态转换和前端刷新触发。

要求：
- 事件必须带 `scan_id`，前端忽略非当前任务事件，防止旧任务覆盖新状态。
- 高频进度事件需节流/合并；路径和文件名应按隐私和 UI 需要裁剪。
- 事件只是通知，最终状态以 `scan_get` / `scan_latest` 与数据库为准。
- 扫描完成后发送终态事件，前端只触发一次曲库刷新；重复刷新需由 runtime 去重。

### 6.3 后台任务、取消与恢复

- `AppState` 增加扫描管理器：当前 active scan 的 `Mutex`/原子状态、取消标志（`AtomicBool` 或等价结构）和任务 ID。
- `scan_start` 在后台线程/阻塞任务中逐根执行，**I/O 期间不持 DB 连接锁**；每根完成后获取 DB 锁写入 outcome 和 scan task，再发事件。
- 同一时刻只允许一个 active scan；重复 `scan_start` 返回明确忙错误，不创建第二个并行写任务。
- 启动恢复：`setup_state` / `app_bootstrap` 检测数据库中残留 `queued/running` 任务，将其标记为 `failed` 或 `interrupted`（按现有 DTO 能力选择），避免永久 active；实际是否有后台任务以内存扫描管理器为准。
- 取消与落库的竞态：取消标志必须在根 outcome 落库前检查；若已经进入 DB 事务则等待事务完成并将结果标为 cancelled，不允许部分数据被错误标记 missing。
- 进度回调：扩展 `scanner.rs` 的 `scan_root` 内部签名增加进度回调（不改 DB schema）；按遍历/解析批次回调，由 Tauri 侧节流为事件。
- 文件级错误隔离：将根路径枚举错误与单文件 metadata 错误分离；单文件错误计入 root 错误/警告并继续扫描，只有根不可访问等致命错误才使该 root 失败。

## 7. 数据库事务与并发风险

| 风险 | 依据 | 影响 | 建议 |
| --- | --- | --- | --- |
| 单连接 Mutex 锁竞争 | `crates/lyrion-db/src/db.rs` | 大目录整根 `apply_root_scan_outcome` 事务长时间持锁，阻塞其他 IPC（曲库读取、播放记录等）。 | I/O 不持锁；评估分块提交或批量 upsert；明确“单事务原子性 vs 大目录锁时间”的权衡，优先保证取消/崩溃不损坏数据。 |
| 多 scan 并发 | `src-tauri/src/lib.rs` 当前无扫描管理器 | 同一 root 并行扫描互相覆盖、重复写 track、active 状态错乱。 | AppState 全局互斥，只允许一个 active scan；`scan_start` 忙时拒绝。 |
| 删除 root 与扫描并发 | `0001_init.sql:127` FK RESTRICT，`repo_scan` 无 remove | 删除失败或扫描中 root 消失，产生悬挂结果。 | remove 前检查 active scan 引用；事务化删除并处理 tracks/孤儿实体；扫描期间禁止删除。 |
| 添加 root 与扫描并发 | `repo_scan.rs:49-97` | 新 root 加入嵌套/重复关系或扫描期间 roots 变更。 | root 写操作与 scan 启动互斥；`add_root` 增加路径存在/目录/绝对路径校验。 |
| 崩溃后残留 running | `src-tauri/src/lib.rs:117-121`、`repo_scan.rs:197-274` | `app_bootstrap` 永久返回 active_scan，前端无法再启动扫描。 | 启动恢复标记 interrupted/failed；以内存任务管理器为实际 active 依据。 |
| 取消与落库竞态 | `scanner.rs:353-362`、`repo_scan.rs:128-195` | 取消后仍可能落库或误标 missing。 | 取消标志在落库前校验；取消不生成 missing；事务中完成状态收敛；前端按 scan_id 忽略旧事件。 |
| 同一根重复扫描幂等性 | `scanner.rs` 增量逻辑与 `persist_scanned_track` | 重复入库或错误去重。 | 复用现有 `external_id/path_key` 及指纹逻辑；同 root 串行化；验收重复扫描不产生重复卡片。 |
| 单文件错误导致整根失败 | `scanner.rs:121-184` | 一个坏文件或 metadata 读取失败会让整个目录扫描失败，不符合单文件隔离目标。 | 阶段二将文件级错误转为 warning/error count 并跳过，不可解析音频仍保留既有 fallback 策略。 |
| 大目录事务与取消原子性 | `repo_scan.rs:128-195` | 全量落库中断可能丢失整根结果，但避免半写。 | 先保证事务安全与幂等；如分块提交需增加任务进度/幂等恢复，不牺牲数据一致性。 |
| 残留 scan task 字段 | `repo_scan.rs:197-246` | `upsert_scan_task` 不更新 `created_at/root_ids_json/mode`，复用任务行时可能误导 UI。 | 新任务以新 ID 插入；或明确 upsert 语义并只在恢复同一任务时使用。 |

## 8. 前端需要修改的位置

### 8.1 类型、桥接与适配器

1. `src/adapters/lyrion/types.ts`
   - 增加 `LibraryRoot`、`ScanInfo`、`ScanMode`、`ScanStatus`、`ScanPhase`、`ScanRootResult` 等与 Rust DTO 一致的类型。
2. `src/lib/ipc.ts`
   - 增加 `library_add_root`、`library_remove_root`、`scan_start`、`scan_cancel`、`scan_get`、`scan_latest` 方法。
   - 增加 `scan:progress`、`scan:state` 事件订阅，保持错误归一化和返回值校验。
3. `src/adapters/lyrion/libraryAdapter.ts`
   - 增加目录/扫描方法，保持 Rust 权威：添加/移除 root、启动/取消/查询 scan、订阅扫描事件。
   - 不在此处伪造扫描状态或本地曲目；失败直接返回归一化错误。
4. `folia/src/services/lyrionLibraryBridge.ts`
   - 扩展 snapshot/runtime 接口，暴露 roots、当前 scan 状态与扫描操作方法；保持 `isLyrionLibraryActive()` 与 Tauri guard。
5. `folia/src/services/lyrionLibraryRuntime.ts`
   - 接入扫描生命周期；在终态事件后触发一次强制刷新。
   - **修复 in-flight 与 force 竞态**：当前 `loadSongs` 在 `force` 清缓存前会直接返回已有 `inFlight`，扫描完成时可能无法拿到新数据。需增加 pending refresh 或在途完成后再次执行强制加载，保证新数据不被旧请求覆盖，并避免重复请求。

### 8.2 Folia 原版首页与目录入口

6. `folia/src/library/app/createLibraryHomePort.ts`
   - 在 `isLyrionLibraryActive()` / Tauri 分支：
     - `importFolder`：调用原生目录选择（`@tauri-apps/plugin-dialog`）获取路径 → `library_add_root` → `scan_start`（或按阶段二定义的最小流程）；不再抛错。
     - `resyncAllFolders`：调用 `scan_start` 启动全量扫描，返回真实任务/状态而不是 0。
     - `subscribeScanProgress`：订阅 Rust scan 事件并把 `ScanInfo` 映射为现有 `LibraryHomeScanProgress`；浏览器分支继续使用 `LOCAL_MUSIC_SCAN_PROGRESS_EVENT`。
   - 普通 Chrome 分支保持原有 Dexie/File System Access 调用不变。
7. `folia/src/library/core/home/localHomeModel.ts` 与 `homeModel.contract.ts`
   - 尽量复用现有 `scan.active`、`refreshingFolders`、`LibraryHomeScanProgress` 契约，不重新设计页面；确认扫描中按钮禁用、空状态和错误状态可呈现。
8. Folia 本地首页组件/空状态
   - 继续使用原版组件与空状态；仅在 Lyrion active 时把数据源指向 Adapter/Runtime。
   - 加载失败显示明确错误状态；空曲库显示原版空状态；不显示伪造曲目或本地假数据。
   - 扫描完成事件只驱动一次刷新，避免重复卡片和全量重复加载。

### 8.3 设置页与自动扫描隔离

9. `folia/src/components/modal/settings/pages/localLibrary/FolderWatchGroup.tsx`
   - 增加 Tauri/Lyrion 分支，复用现有 Group/Row/Status/Button 视觉结构显示 Rust 管理的 roots、扫描状态、进度和取消操作。
   - 浏览器分支保留原 FileSystemObserver 自动扫描设置。
10. `folia/src/hooks/useLocalLibraryAutoScan.ts`、`folia/src/services/localLibraryAutoScan.ts`
    - Tauri 下不启动 FileSystemObserver/Dexie watcher；保持现有 `isLyrionPlaybackActive()` 隔离并确认普通 Chrome 不受影响。
11. `folia/src/services/localLibraryAvailability.ts`
    - Tauri/Lyrion active 时返回可用，不再仅依赖 `showDirectoryPicker`/OPFS。
12. `folia/src/components/local-folder-access/localFolderAccessCheck.ts`
    - Tauri 下跳过 Dexie 目录句柄探针；Chrome 保持原逻辑。
13. `folia/src/library/app/createLibraryMutationPort.ts`、`createLibraryDirectoryBatchPort.ts`
    - 对 `resyncFolder`、`resyncAllFolders`、`removeImportedRoot`、删除等操作按 `isLyrionLibraryActive()` 分流到 Rust IPC；Tauri 下禁止 Dexie 写入权威曲库。
14. `folia/src/index.tsx`
    - 现有 Tauri 安装顺序可复用；确认 runtime/bridge 安装后扫描事件监听与启动恢复接线。
15. `src-tauri/src/lib.rs`
    - 注册上述新增命令/事件，更新命令数量与注册测试；确保所有阻塞命令通过 `run_blocking`。
    - `app_bootstrap` 与 `diagnostics_get` 使用恢复后的扫描状态，避免把残留 running 当 active。

## 9. Tauri 与 Chrome 隔离方案

- **Tauri 模式**：`installLyrionFoliaBridge()` 返回 bridge → 安装 F3/F4 runtime；F4-D 只在 `isLyrionLibraryActive()` 或明确 Tauri guard 下走 Rust 目录选择、IPC 扫描和事件刷新。禁止 Dexie 作为曲库权威，前端不直接读取文件系统、不直接访问 SQLite；原生 dialog 仅返回路径字符串。
- **普通 Chrome 模式**：bridge 为 null，`isLyrionLibraryActive()` 为 false；`localMusicService.ts`、Dexie/OPFS、`showDirectoryPicker`、`localLibraryAutoScan`、`resyncFolder` 等保持原调用链不变，不因 F4-D 新增分支改变行为。
- **回归重点**：Chrome 原版首页导入、重同步、删除、自动扫描设置、空状态均与基线一致；Tauri 下不挂载浏览器 watcher，不执行 `probeLocalRootAccess()` 的 Dexie 依赖。

## 10. 推荐的最小实施顺序

1. **Rust 数据与校验基础**
   - `repo_scan` 增加 `remove_root` 及明确的事务/级联清理语义。
   - `library_add_root` 路径校验；接入目录列表查询（可复用 `list_roots`）。
2. **Rust 扫描任务管理器**
   - `AppState` 增加 active scan、互斥与取消标志；实现启动恢复。
   - 扩展 scanner 进度回调与单文件错误隔离。
   - 实现单任务后台执行：逐根扫描、I/O 不持 DB 锁、逐根落库、更新 scan task、发节流事件。
3. **Tauri IPC 与事件**
   - 注册 `library_add_root`、`library_remove_root`、`scan_start`、`scan_cancel`、`scan_get`、`scan_latest` 及 scan 事件。
   - 更新命令注册测试与 `app_bootstrap` 恢复逻辑。
4. **前端桥接与 Adapter**
   - 补全 `types.ts`、`ipc.ts`、`libraryAdapter.ts`、`lyrionLibraryBridge.ts`、`lyrionLibraryRuntime.ts`；处理扫描完成后强刷与 in-flight 竞态。
5. **Folia 原版入口接线**
   - `createLibraryHomePort` Tauri 分支、`FolderWatchGroup` Tauri 分支、能力检测与 Dexie port 分流；保留原版视觉与空状态/错误状态。
6. **完整验收**
   - 使用临时 SQLite（`LYRION_DATA_DIR` 隔离）执行阶段二测试矩阵，再回归普通 Chrome 模式。

## 11. 阶段二测试矩阵

| 场景 | 验证要点 |
| --- | --- |
| 空目录 | 扫描成功、0 曲目、不报错、不标 missing、空状态正常显示。 |
| 正常音乐目录 | 支持格式曲目入库，元数据与真实 track ID 正确，Folia 原版 UI 展示且点击走 F3。 |
| 多层子目录 | 递归遍历完整，路径/相对位置正确，无遗漏。 |
| 重复扫描 | 不重复入库、不产生重复卡片、已有文件去重、指纹/增量逻辑正确。 |
| 文件名和路径含中文 | 路径校验、遍历、DB 存储、IPC、UI 展示均正常。 |
| 不支持格式 | 按现有规则 ignored/unsupported 策略处理，不崩溃、不误入库。 |
| 损坏/无法解析音频 | 保留 fallback 或跳过并计数；单文件错误不导致整根失败，不产生不可播放伪状态。 |
| 文件丢失 | 完成扫描时正确标记 missing；missing 曲目展示但不可播放。 |
| 扫描过程中取消 | 及时停止、不标记 missing、状态收敛、不损坏已有曲库；可重新启动扫描。 |
| 扫描中并发/重复启动 | 第二次 `scan_start` 被明确拒绝，无并行写入、无状态错乱。 |
| 扫描中删除/添加 root | 被互斥保护或返回明确冲突，不产生 FK 错误或悬挂数据。 |
| 崩溃/退出后重启 | 残留 running 任务被恢复为中断状态，不永久 active。 |
| 扫描完成后刷新 | 终态事件只触发一次有效刷新；无旧数据覆盖新数据，无重复请求/卡片。 |
| 大目录 >200 曲目 | 分页读取完整，总数与 Rust 查询一致，首/中/末页正确。 |
| 并发守护（Tauri/WebView2） | 真实 Tauri/WebView2 + `LYRION_DATA_DIR` 临时 SQLite：目录选择、进度、取消、完成刷新全链路通过。 |
| 普通 Chrome 回归 | 原版 Dexie/OPFS、`showDirectoryPicker` 导入、重同步、删除、自动扫描设置及空状态与基线一致，无 F4-D 副作用。 |

## 12. 阶段一结论

- 当前后端已有可复用的扫描解析与 SQLite 落库基础，但**缺少扫描任务管理、目录删除、路径校验、进度/事件、启动恢复及部分并发保护**。
- 前端已有 Tauri 隔离边界、Folia 原版曲库链路、首页扫描进度契约和设置页视觉组件，可在不重新设计 UI 的前提下接入。
- 阶段二必须坚持：Rust/SQLite 为唯一曲库权威；Tauri 下不使用 Dexie 作为曲库源；Chrome 模式保留原版 Dexie/File System Access 路径；播放继续复用 F3；单文件错误隔离、取消安全与事务一致性优先。
- 本阶段未修改任何源码，等待审核后再进入阶段二。
