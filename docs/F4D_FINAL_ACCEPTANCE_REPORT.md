# F4-D.2 本地曲库导入真实用户路径验收报告

- **阶段**：F4-D.2（只补齐 F4-D 的真实用户操作验收，不扩展功能）
- **基线 commit**：`03791bb948afbca4f0ba5797c58c44bb0cd14ca3`（`feat(folia): add F4-D local folder scan and library import`，8 文件 +1713 / -183）
- **仓库**：`G:\Github-Warehouse\Lyrion`，分支 `main`，与 `origin/main` 同步（0 ahead / 0 behind）
- **验收日期**：2026-12-24 ～ 2026-12-25
- **结论**：Tauri 原生目录选择 **PASS**；Chrome OPFS 真实导入 **NOT VERIFIED**
- **代码改动**：无。本轮未修改任何业务代码，未绕过首次运行引导，未 commit、未 push。

---

## 1. 验收目标

只验证两条真实用户路径，不新增功能：

| 路径 | 目标 |
| :--- | :--- |
| Tauri / WebView2 | 点击原版「导入文件夹」→ 真实 Windows 原生目录对话框 → Rust 添加 root → 扫描 → 曲库刷新 → 播放 |
| Chrome（普通浏览器） | 点击原版「导入文件夹」→ 真实 `showDirectoryPicker()` → 原版 Dexie / OPFS 导入 → 刷新仍存在 → 浏览器播放 |

---

## 2. Tauri 原生目录选择：PASS

**环境**：Windows，WebView2（Edg/159.0.4402.78），`LYRION_DATA_DIR` 指向隔离数据目录 `scratch\f4d-tauri-native-data`，CDP 9333 驱动。二进制 `target\debug\lyrion.exe`。

**测试素材**：`scratch\f4d-final-music`，42 个文件 = 41 个 `.wav` + 1 个 `.txt`；8 个子目录（`Alpha`、`Beta`、`Beta\Disc1`、`Gamma`、`Gamma\Disc2`、`Delta`、`Delta\Deep`、`Delta\Deep\Nested`），含 1 个故意损坏的 `Alpha\corrupt.wav`（16 字节）。

### 2.1 真实对话框路径

| 步骤 | 证据字段 | 结果 |
| :--- | :--- | :--- |
| 打开「本地」页签 | `sections.openLocalTab.found` | `true`（count=1） |
| 点击原版「导入文件夹」 | `sections.clickImportFolder.found` | `true`（count=1） |
| 真实原生对话框弹出 | `sections.uiaDialogDump` | 捕获完整 `#32770` 结构（`文件夹:` 标签 + `Edit` + `选择文件夹` + `取消`） |
| 操作真实对话框 | `sections.uiaOperateDialog` | `ok=true`，按钮名 `选择文件夹`，路径写入正确 |
| root 添加成功 | `sections.rootsAfterPicker.value[0]` | `da2a7837-7bfa-427d-8392-84a5878e24c9`，`displayName=f4d-final-music`，`trackCount=41`，`lastScanStatus=completed` |

> 说明：Tauri 侧用的是 `@tauri-apps/plugin-dialog` 的 `open({ directory: true })`（`folia/src/library/app/createLibraryHomePort.ts:39-45`），打开的是 Windows 原生文件夹选择器，**不是**浏览器 `showDirectoryPicker`。因此该路径可以用 UIA 操作真实对话框完成，未使用任何 IPC 直连替代。

### 2.2 扫描终态

`sections.scanTerminal`（scan `e294dfa9-a650-4e54-98e7-8aefaa4ff40f`，`mode=incremental`）：

| 字段 | 值 |
| :--- | :--- |
| `status` / `phase` | `completed` / `finalize` |
| `discovered` / `processed` | 41 / 41 |
| `added` / `updated` / `moved` | 41 / 0 / 0 |
| `missingMarked` / `skipped` | 0 / 0 |
| `errors` | **1** |

**单文件错误隔离成立**：`Alpha\corrupt.wav` 解析失败被隔离为 1 条 error，未使整根扫描失败，`status` 仍为 `completed`。这与扫描器代码一致——`crates/lyrion-providers/src/local/scanner.rs:406-432` 对 probe 失败的文件保留轻量 fallback 元数据、标 `TrackAvailability::Unsupported` 且 `availability_reason="probe_failed"`，仅把该文件计 1 次 error；单测 `unsupported_and_corrupt_files_are_marked_without_extra_dependencies`（同文件 L726-761）覆盖该行为。

### 2.3 曲库数量一致性（含逐项核对）

扫描报告 `added=41`，而 UI/IPC 曲库显示 `total=40`。为确认这不是缺陷，直接读取隔离数据目录的 SQLite（`scratch\f4d-tauri-native-data\lyrion.db`，含 WAL）核对：

| 核对项 | SQL 结果 |
| :--- | :--- |
| `tracks` 总行数 | **41** |
| 按 `availability` 分组 | `playable` = **40**，`unsupported` = **1** |
| 该 1 行内容 | `Alpha\corrupt.wav`，`availability=unsupported`，`duration_ms` 为空，`format=wav` |
| `library_roots` | 1 行，`last_scan_status=completed`，`last_scan_error` 空 |
| `scan_tasks` | 1 行，`total_files=41, processed_files=41, added_count=41, error_count=1, missing_marked_count=0, status=completed` |
| `albums` / `artists` | 1 / 1 |
| `playable` 行中时长为空或 0 的行 | **0** |

**结论**：数据库确实写入了 41 行（含 1 行 `unsupported`），UI 的 `total=40` 是可播放曲目计数。`added=41` 与 `total=40` 的差异完全由那 1 个损坏文件解释，**不存在数据丢失或数量不一致**。

### 2.4 播放验证

`sections.playerLoad` / `sections.playerStateAfterLoad`：

- 加载成功：`player_load` 返回 `status=loading`，`trackId=81ed3d83-…`，输出设备 `耳机 (EDIFIER MT6 Pro)`（WASAPI）。
- 播放终态：`status=ended`，`positionMs=500`，`durationMs=500`（该 WAV 时长 500ms，已播完），`revision=3`，`error=null`。
- 队列：`currentIndex=0`，单曲 context `{type:'single'}`，条目 `title=song-001`、`format=wav`、`availability=playable`、`isLocal=true`。

### 2.5 控制台

`sections.console`：`consoleErrors=[]`，`exceptions=[]`。

### 2.6 证据文件

| 文件 | 内容 |
| :--- | :--- |
| `scratch/tauri-evidence-f4d/f4d-tauri-native.json` | 上述全部结构化字段（19.7 KB） |
| `scratch/tauri-evidence-f4d/f4d-tauri-native.log` | 完整运行日志（16.6 KB） |
| `scratch/tauri-evidence-f4d/tauri-01-local.png` ～ `tauri-04-playing.png` | 本地页、对话框后、扫描完成、播放中截图 |

> 早期 F4-D.1 阶段证据（`f4d-scan-acceptance.json`、`f4d-cancel-remove.json`、`f4d-recover-acceptance.json` 及对应日志/截图）保留未改动，见 `docs/F4D_SCAN_IMPLEMENTATION_REPORT.md` §8。

---

## 3. Chrome OPFS 真实导入：NOT VERIFIED

### 3.1 已完成且成立的部分

环境：普通 Chrome（**headed**，`Chrome/159.0.8154.113`），`dist-folia` 经 `scratch\serve_dist.mjs` 在 `http://127.0.0.1:4173` 提供。证据见 §3.4。

| 检查项 | 结果 |
| :--- | :--- |
| 页面加载 | `loaded=true`，title=`Folia` |
| 模式确认为浏览器路径 | `hasTauriInternals=false`、`hasShowDirectoryPicker=true` |
| 原版本地曲库 UI 完整 | 「还没有导入本地音乐」「导入文件夹」按钮存在（`button.bravais-wide-row`） |
| Dexie 库存在 | `KineticPlayerDB@10`、`FoliaPlaylistsDB@10`、`FoliaSongNotesDB@10` |
| 导入前 `local_music` 计数 | **0** |
| 未触发 Tauri IPC | `hasTauriInternals=false`，无 IPC 调用 |

### 3.2 未完成的真实用户路径

**没有完成一次真实的人工导入**，因此下列各项全部未取得证据：

| 待验证项 | 状态 |
| :--- | :--- |
| `showDirectoryPicker()` Promise 正常 resolve | **NOT VERIFIED** |
| 导入任务正常结束、不停留在「导入中」 | **NOT VERIFIED** |
| 目录音频被正确识别、数量与实际一致 | **NOT VERIFIED** |
| Dexie 元数据记录正确 | **NOT VERIFIED** |
| OPFS 文件实际存在且可读 | **NOT VERIFIED** |
| 刷新页面后曲库仍存在 | **NOT VERIFIED** |
| 浏览器内实际播放 | **NOT VERIFIED** |

### 3.3 阻塞原因（实测，非推断）

首次运行引导遮罩阻止了「导入文件夹」按钮交互：

1. 页面进入「本地」页签后，「导入文件夹」按钮存在但 `document.elementFromPoint` 命中遮罩而非按钮（`hit=false`），遮罩元素为 `DIV.fixed inset-0 z-[200]`。
2. 依次出现的引导步骤：
   - 版本更新弹窗（`v0.8.4 Fresco Update SP1`）——已通过其自身「关闭」按钮关闭；
   - 「资料库用哪种界面？」——保留默认选中项（Bravais，与当时显示的界面一致）后点「下一步」；
   - 「点击播放后进入哪个视图？」——保留默认选中项（可视化）后点「就这样」；
   - **「认识思索模式」**——文案为「按住 Ctrl + G，等进度走满，打开当前页面介绍」「完成一次页面思索后才能继续」。
3. 该步骤为**强制引导**：全屏遮罩、唯一可点元素为「思索当前页面」按钮、无「跳过」入口、`Escape` 无效（实测 `dialog open after Escape: true`）。
4. 继续必须先完成一次 AI 页面思索。该操作属于 AI 功能，本轮未代替用户执行，也**未采用任何绕过手段**（未写 localStorage 标志、未隐藏遮罩元素、未修改业务代码）。

因此「导入文件夹」始终不可点击，`showDirectoryPicker()` 从未被用户手势触发。

**注意**：此前的自动化尝试（UIA 操作原生对话框、`Page.setInterceptFileChooserDialog`、CDP 键盘事件等）均未能完成导入，但该结果**不作为 Chrome 平台缺陷的依据**——它们只说明自动化工具无法复现真实用户手势，不能据此定性浏览器缺陷。阻塞的实际原因是引导流程需要人工操作。

### 3.4 证据文件（保留未覆盖）

| 文件 | 内容 |
| :--- | :--- |
| `scratch/chrome-evidence-f4d/f4d-chrome-opfs-manual-blocker.json` | 阻塞快照：URL、遮罩文案、`importButtonHitTestable=false`、`hasTauriInternals=false`、Chrome 版本 |
| `scratch/chrome-evidence-f4d/manual-00-blocked-by-onboarding.png` | 遮罩遮挡导入按钮的截图 |
| `scratch/chrome-evidence-f4d/f4d-chrome-opfs-manual-ready.json` | 引导推进过程与最终状态（含 `localMusicCount=0`） |
| `scratch/chrome-evidence-f4d/f4d-chrome-opfs-manual-init.json` | 初始环境快照 |
| `scratch/chrome-evidence-f4d/manual-01-local-ready.png` | 本地页签就绪截图 |
| `scratch/chrome-evidence-f4d/f4d-chrome-regression.json` | F4-D.1 阶段的浏览器回归证据（未 Tauri IPC、Dexie 完整、原版 UI 完整） |
| `scratch/chrome-evidence-f4d/f4d-chrome-opfs.json` | 自动化尝试的完整记录（保留，用于说明尝试范围与失败位置） |
| `scratch/chrome-evidence-f4d/opfs-*.png` | 自动化尝试截图 |

### 3.5 本轮收尾

- 已停止 Chrome OPFS 测试，不再等待用户操作。
- 已精确清理：按命令行含 `f4d-chrome-opfs` / `serve_dist.mjs` / `f4d_chrome_opfs` 匹配结束测试进程；结束前该匹配为 0（无可残留）；实测端口 `9233`、`4173` 均已释放。用户自己的 Chrome 窗口未被结束。
- 剩余 `node` 进程均为 MCP 插件服务（`office-viewer`、`agy-fast`、`agy-meme`、sidecar），与本轮测试无关，未处理。

---

## 4. 回归检查

| 项 | 结论 | 依据 |
| :--- | :--- | :--- |
| Tauri 模式由 Rust 管理曲库 | 成立 | §2：root / scan / tracks / albums / artists 全部来自 Rust IPC 与 SQLite |
| Chrome 模式由 Dexie / OPFS 管理曲库 | 成立（代码路径） | §3.1：`hasTauriInternals=false`、Dexie 三库存在；导入未执行故仅到路径层 |
| 两种模式无数据污染 | 成立 | Tauri 用隔离数据目录；Chrome 用独立 profile（`scratch/f4d-chrome-opfs`），二者互不共享 |
| 未修改 AudioEngine | 成立 | 本轮 `git status` 为空 |
| 未修改扫描并发控制逻辑 | 成立 | 同上 |
| 未绕过首次运行引导 | 成立 | §3.3 |

---

## 5. 结论与遗留

| 验收项 | 结论 |
| :--- | :--- |
| Tauri 原生目录选择（真实对话框 → root → 扫描 → 曲库 → 播放） | **PASS** |
| Chrome OPFS 真实导入 | **NOT VERIFIED**（阻塞：首次运行引导阻止导入按钮交互，尚未完成人工真实用户路径验证） |

**遗留问题（1 项）**

- Chrome OPFS 真实导入路径待人工完成：需在普通 Chrome 中手动走完首次运行引导（含一次页面思索），再手动点击「导入文件夹」选择测试目录。补齐后可复用 `scratch/f4d_chrome_opfs_manual_verify.mjs` 执行 §3.2 全部检查项。

**不将 NOT VERIFIED 视为 PASS**，也未将其定性为浏览器缺陷。
