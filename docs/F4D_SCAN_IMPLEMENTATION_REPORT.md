# F4-D.1 扫描生命周期并发修复与最终验收报告

- **阶段**：F4-D.1（F4-D 的定向修复，非新功能）
- **基线 commit**：`cd5840fae526138dd39aa75bd01a71863432ab84`
- **仓库**：`G:\Github-Warehouse\Lyrion`
- **验收日期**：2026-12-24
- **状态**：代码完成、质量门禁通过、真实 Tauri/WebView2 与 Chrome 浏览器验收完成；**未 commit、未 push**，等待审查。

---

## 1. 目标与范围

定向修复 F4-D 本地目录扫描的并发竞态，不新增功能、不重构、不修改 AudioEngine/播放链路：

- **P1-A**：取消与数据库提交边界（`src-tauri/src/scan.rs`、`crates/lyrion-db/src/repo_scan.rs`、`crates/lyrion-providers/src/local/scanner.rs`）。
- **P1-B**：root 删除与扫描注册并发（`ScanManager`、`scan_start`、`library_remove_root`、`Db::remove_root`）。
- **回归**：启动恢复残留任务、单文件错误隔离、扫描失败不误标 missing、删除 root 不删磁盘文件、Chrome 模式不被 Tauri 改动破坏。

---

## 2. 实现文件清单

| 文件 | 改动性质 | 说明 |
| :--- | :--- | :--- |
| `src-tauri/src/scan.rs` | 重写并发协调层 | 新增 `CommitPhase`、`ScanControl`、`ScanState`、`ScanReservation`、`RootRemovalGuard`、`ScanHooks`、`ScanEventSink`；重写 `begin_scan`、`remove_root_guarded`、`run_scan_job_with_sink`；新增 15 个确定性并发测试 |
| `src-tauri/src/lib.rs` | 接入守卫 | `library_remove_root` → `scan::remove_root_guarded`；`scan_start` → `scan::begin_scan`；移除不再使用的 `uuid::Uuid`/`ScanStatus` 导入 |
| `crates/lyrion-db/src/repo_scan.rs` | 纵深防御 + 返回值 | `remove_root` 事务内检查 `queued`/`running` 扫描任务引用；`apply_root_scan_outcome` 返回 `ApiResult<u64>`（实际新标记 missing 数） |
| `crates/lyrion-db/src/error.rs` | 新增错误变体 | `DbError::ScanInProgress(String)` → `ApiErrorCode::ScanInProgress` |
| `crates/lyrion-db/src/tests.rs` | 新增 2 测试 | `remove_root_refuses_while_queued_or_running_scan_references_root`、`apply_root_scan_outcome_returns_actual_newly_missing_count`（共 28 测试） |
| `crates/lyrion-providers/src/lib.rs` | `cargo fmt` 格式化 | 仅 re-export 换行，无逻辑改动 |
| `crates/lyrion-providers/src/local/scanner.rs` | `cargo fmt` 格式化 | 仅 import/条件换行，无逻辑改动；扫描器取消安全语义保持（仅 `Completed` 产出 `missing_track_ids`） |

---

## 3. IPC 契约

扫描相关命令（`src-tauri/src/lib.rs`，参数名为 Tauri v2 camelCase）：

| 命令 | 参数 | 返回 | 说明 |
| :--- | :--- | :--- | :--- |
| `library_list_roots` | — | `Vec<LibraryRoot>` | 列出已添加目录 |
| `library_add_root` | `path: String` | `LibraryRoot` | 校验并添加目录 |
| `library_remove_root` | `rootId: String` | `()` | 守卫式删除（见 §6） |
| `scan_start` | `rootIds?: Vec<String>`, `mode?: ScanMode` | `ScanInfo` | 保留→校验→激活→持久化 queued |
| `scan_cancel` | `scanId: String` | `()` | 请求取消（见 §5） |
| `scan_get` | `scanId: String` | `Option<ScanInfo>` | 查活动/历史任务 |
| `scan_latest` | — | `Option<ScanInfo>` | 最近任务（活动优先） |

事件（`scan.rs`）：

- `scan:state`：每次状态/进度变化发布完整 `ScanInfo`。
- `scan:progress`：节流（100ms）的进度建议事件，不改变语义。

`ScanInfo` 关键字段：`id`、`rootIds`、`mode`、`status`（`queued|running|completed|failed|cancelled`）、`phase`、`discovered/processed/added/updated/moved/missingMarked/skipped/errors`、`rootResults`。

> 注：Tauri v2 将 Rust 蛇形参数名转 camelCase。验收中发现 `scan_id`/`root_id`/`root_ids` 须以 `scanId`/`rootId`/`rootIds` 传入；`scan_start` 的 `root_ids` 误传时被当作缺失→`None`→扫描全部根，恰好通过，属巧合，已修正为 `rootIds`。

---

## 4. 扫描状态机

```text
Queued ──(job 启动)──> Running ──(全部 root 完成)──> Completed
                        │
                        ├──(任一 root 失败且无成功)──> Failed
                        └──(取消请求在提交边界前/中获胜)──> Cancelled
```

- 单一活动扫描：`ScanManager.active` 仅容纳一个，终态即清除。
- 每个 root 的持久化边界是 `ScanControl::try_begin_commit` 下的原子过渡。

---

## 5. P1-A：取消与数据库提交边界

`ScanControl` 用单一互斥锁保护 `CommitPhase`（`Active | Committing{root_index,root_count} | Finished`）与 `cancel_requested`。取消语义：

| 时机 | 行为 |
| :--- | :--- |
| 提交声明前取消 | 获胜，root 降级为 `Cancelled`：清空 `tracks`/`missing_track_ids`，`missing_marked=0`，**不持久化、不标 missing** |
| 非最终 root 提交中取消 | 延迟，提交完成后应用于后续 root（当前 root 正常提交） |
| 最终 root 提交中取消 | 拒绝（`Conflict`："scan is committing its final root; cancellation is too late"） |
| 提交完成后（finalize）取消 | 拒绝（`Finished` 阶段） |

- `apply_root_scan_outcome` 仅对 `Completed` root 持久化曲目与 missing 标记；`Failed`/`Cancelled` 不触碰已有 `availability`。
- 返回值改为实际新标记 missing 的数量，使 `ScanRootResult.missing_marked` 反映 DB 真实变化，避免对已缺失曲目重复计数。
- 未使用“简单增加一次 AtomicBool 检查”的方案；采用 `ScanHooks` 确定性屏障（`Gate`/`Condvar`）在提交前/中/后精确复现竞争。

**确定性测试（15 个，`scan.rs`）** 覆盖：提交前取消、非最终/最终 root 提交中取消、提交后取消、多 root 中途取消、取消后重启扫描、重复完成扫描仅报新 missing 等。

---

## 6. P1-B：root 删除与扫描注册并发

- `scan_start`（`begin_scan`）**先保留**目标 roots（`ScanManager.reserve_scan`），再校验 DB，再原子激活。保留期间并发 `remove_root` 被拒。
- `remove_root`（`remove_root_guarded`）**先声明** root（`try_claim_remove`），再运行 `Db::remove_root` 事务。声明期间 `scan_start` 无法注册该 root，第二次删除声明被拒（`Conflict`）。
- 无全局长锁：所有持锁时间均为短临界区，DB 事务在管理器/控制锁之外执行。
- **DB 纵深防御**：`Db::remove_root` 事务内查询 `scan_tasks WHERE status IN ('queued','running')`，若 root 被引用返回 `ScanInProgress`，闭合绕过管理器的直接调用路径。
- 删除 root 删除其曲目记录并清理无引用的专辑/歌手，**磁盘文件永不修改**；其他 root 数据不受影响。

---

## 7. 质量门禁（已执行并通过）

| 门禁 | 命令 | 结果 |
| :--- | :--- | :--- |
| Rust 格式 | `cargo fmt --all -- --check` | 通过 |
| Rust 静态检查 | `cargo clippy --workspace --all-targets -- -D warnings` | 通过 |
| Rust 测试 | `cargo test --workspace --quiet` | 通过（lyrion 67 + scan_to_db 2 + lyrion-db 28 + providers 等） |
| 串行测试 | `cargo test -p lyrion --no-fail-fast -- --test-threads=1` | 67 + 2 通过 |
| 前端类型 | `npm run typecheck` / `npm run typecheck:folia` | 通过 |
| 前端测试 | `npm test -- --run` | 14 文件 / 107 测试通过 |
| 前端构建 | `npm run build` / `npm run build:folia` | 通过（folia 6986 模块） |
| 许可证 | `node scripts/check-licenses.mjs` / `check-rust-licenses.mjs` | 通过（285 npm / 357 Rust 包） |
| Tauri 构建 | `npx tauri build --debug --no-bundle --config src-tauri/tauri.folia.conf.json` | 通过，产出 `target\debug\lyrion.exe` |

> 注：验收用的带 CDP 端口二进制通过临时完整配置（含 `additionalBrowserArgs --remote-debugging-port=9333`）构建，该临时配置已删除，未纳入仓库。

---

## 8. 真实 Tauri/WebView2 验收证据

环境：Windows，WebView2（Edg/159.0.4402.78），`LYRION_DATA_DIR` 隔离数据目录，CDP 9333 驱动。证据存于 `scratch/tauri-evidence-f4d/`。

### 8.1 应用加载与扫描

- 页面 URL `http://tauri.localhost/`（生产式内嵌 `dist-folia`），`APP_READY=true`，`__TAURI_INTERNALS__` 可用。
- `app_bootstrap`：`trackCount=0, rootCount=0, activeScan=null`（初始空库）。
- `library_add_root`：成功，root `41812bc8-…`，路径为种子音乐目录。
- `scan_start`（incremental）：成功，scan `baaaab63-…`，状态 `queued`。
- **扫描终态**：`status=completed`，`discovered=81, processed=81, added=81, errors=1, missingMarked=0`。
  - 81 = 80 可播放 WAV + 1 故意损坏 WAV；损坏文件被隔离为 `errors=1`，未阻断整根扫描，未入库。
- 曲库校验：`library_list_tracks` total=80（首曲 `track-001`，format=wav，availability=playable）；albums=1（Unknown Album）；artists=1（Unknown Artist）。
- 控制台：0 error / 0 warning / 0 exception / 0 failed request。

### 8.2 取消边界（500 文件聚焦测试）

- **立即取消**（`scan_cancel` 在 `scan_start` 返回后立即调用）：`scan_cancel` 成功（返回 null）。
  - 终态：`status=cancelled`，`discovered=400, processed=0, added=0, missingMarked=0`，`errorMessage="cancelled"`。
  - **验证**：取消在提交前获胜 → root 降级 Cancelled，零入库、零 missing 标记。
- **延迟取消**（扫描已进入最终 root 提交）：`scan_cancel` 被拒，错误 `"scan is committing its final root; cancellation is too late"`。
  - 终态：`status=completed`，500 全量完成。
  - **验证**：最终 root 提交期取消被正确拒绝（Conflict），扫描正常完成。

### 8.3 删除 root

- `library_remove_root`：成功。
- `library_list_roots`：`[]`（root 已删除）。
- `library_list_tracks`：total=0（曲目随 root 清除）。
- **磁盘文件**：删除前 501 / 删除后 501，**unchanged=true** —— 磁盘文件未被删除。

### 8.4 重启恢复

- 直接向 DB 种子一条 `status=running` 的 `scan_tasks` 行与 `last_scan_status=running` 的 root。
- 重启应用后：
  - 应用日志：`WARN recovered interrupted scans from previous run recovered=1`。
  - `scan_latest`：该任务 `status=failed`，`errorMessage="scan interrupted by application exit"`。
  - `library_list_roots`：root `lastScanStatus=failed`，`lastScanError="scan interrupted by application exit"`。
- **验证**：残留 queued/running 任务在启动时被收敛为 failed。

---

## 9. Chrome 浏览器回归证据

环境：普通 Chrome（headless），`dist-folia` 经 `serve_dist.mjs` 在 `127.0.0.1:4173` 提供。证据存于 `scratch/chrome-evidence-f4d/`。

- **加载**：`loaded=true`，title=`Folia`，书库页正常，loadMs≈11s。
- **无 Tauri 污染**：`window.__TAURI_INTERNALS__` 与 `window.__TAURI__` 均为 `undefined`；`ipcNetworkCount=0`、`ipcFetch=[]`、`fetchLogLen=0` —— **未触发任何 Tauri IPC**。
- **无运行时缺失**：console errors=[]，无 "Lyrion Runtime not installed"。
- **原版本地曲库 UI 完整**：进入「本地」页签后，`hasEmptyLocal=true`（"还没有导入本地音乐 / 暂无本地音乐"）、`hasImportButton=true`（"导入文件夹"）、`hasInterfaceChooser=true`（"资料库用哪种界面？"）。
- **Dexie/IndexedDB 完整**：`KineticPlayerDB`、`FoliaPlaylistsDB`、`FoliaSongNotesDB` 均存在（version 10）。
- **原版本地目录访问链**：日志 `[LocalFolderAccess] all 0 imported folder(s) reachable; not checking again`，原版 Dexie/OPFS 路径未受 Tauri 改动影响。

---

## 10. NOT VERIFIED 与遗留问题

| 项 | 状态 | 说明 |
| :--- | :--- | :--- |
| 系统原生目录选择对话框 | **NOT VERIFIED** | headless/CDP 无法操作系统文件选择器；验收通过 IPC `library_add_root` 直接添加 root 绕过。真实用户点击「导入文件夹」→系统对话框的端到端路径未自动化。 |
| Chrome 下真实 OPFS 文件夹导入 | **NOT VERIFIED** | `showDirectoryPicker` 需要真实用户手势，headless 无法自动化；已验证导入 UI、Dexie DB、无 Tauri IPC 均完整，实际文件导入未执行。 |
| Tauri 下真实播放链路 | **未在本阶段执行** | F4-D.1 不修改 AudioEngine/播放链路；播放回归属 F3/F4 既有范围，本阶段未重复。 |
| 多 root 中途取消的真实时序 | 部分覆盖 | 单 root 取消边界已在真实应用验证；多 root 中途取消由 15 个确定性单元测试覆盖（`cancel_mid_multi_root_scan_...`），真实应用多 root 取消未单独跑（单 root 已充分验证提交边界）。 |

无遗留代码缺陷。临时验收配置（`src-tauri/tauri.f4d.full.conf.json`）已删除，未纳入仓库。

---

## 11. Git diff 摘要

工作区仅含 F4-D.1 相关改动，无无关文件：

```diff
 M crates/lyrion-db/src/error.rs
 M crates/lyrion-db/src/repo_scan.rs
 M crates/lyrion-db/src/tests.rs
 M crates/lyrion-providers/src/lib.rs        (cargo fmt 格式化)
 M crates/lyrion-providers/src/local/scanner.rs  (cargo fmt 格式化)
 M src-tauri/src/lib.rs
 M src-tauri/src/scan.rs
```

`git diff --stat`：7 文件，+1508 / -183。新增本报告 `docs/F4D_SCAN_IMPLEMENTATION_REPORT.md`。

**未 commit、未 push**，等待审查。
