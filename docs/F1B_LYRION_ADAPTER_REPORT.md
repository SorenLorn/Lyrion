# F1-B — Lyrion Tauri IPC Adapter 与基础 Electron 接口替换报告

- 日期：2026-12-22
- 基线：F1-A 工作区（HEAD `495ba3b1a2213f89e3fdcc1d4782f49d0103146d`，F1-A 改动尚未提交）
- 对应审计阶段：`docs/FOLIA_FRONTEND_MIGRATION_AUDIT.md` §9/F2“建立 Tauri IPC Adapter，替换最基础的 Electron 接口”
- 范围：只接入只读后端能力与桌面壳最小子集；不实现真实播放控制/队列写入，不接入曲库页面，不改 Rust 后端，不开始 F1-C/F3。

---

## 1. 本阶段目标与实际边界

F1-B 完成了 Folia 原版前端与 Lyrion Tauri 后端之间的第一层真实适配：

1. 在既有单一 IPC 边界 `src/lib/ipc.ts` 之上建立可注入、可测试的适配器模块；
2. 接入只读 Lyrion 命令与事件：
   - `app_bootstrap`
   - `settings_get`
   - `player_get_state`
   - 六类 `player:*` 事件（`state` / `progress` / `track-ended` / `error` / `device` / `underrun`）
3. 建立只读 `libraryAdapter`，覆盖已有曲库只读查询并把 `TrackSummary` 映射为 Folia 兼容的歌曲投影；
4. 建立最小 `window.electron` 兼容 facade（仅 Tauri 运行时注入），替换窗口控制、外部链接、设置读取等基础接口；
5. 对未支持 Electron/桌面能力保持“不暴露、不伪造”，并用 `featureFlags.ts` 集中记录阶段边界；
6. 补充确定性单元测试并回归 Folia 构建/Lyrion 构建与测试。

本阶段**没有**：

- 派发任何 `player_play` / `pause` / `stop` / `seek` / `next` / `previous` / `set_volume` / `set_queue` 等播放/队列命令；
- 修改 Folia `usePlaybackStore` 的播放权威，也没有把 Lyrion 状态写入 Folia 的 `<audio>` 播放链路（属于 F3）；
- 把曲库数据接入 Folia 首页/资料库页面（属于 F4）；
- 修改 Rust 命令、事件、SQLite Schema、AudioEngine 或 Cargo 依赖；
- 删除 Folia 上游可视化组件、页面或 IndexedDB 代码。

---

## 2. 新增/修改文件

### 2.1 新增适配器模块（`src/adapters/lyrion/`）

| 文件 | 职责 |
| --- | --- |
| `runtime.ts` | `isTauriRuntime()`：检测 `__TAURI_INTERNALS__` / `__TAURI__`；静态浏览器构建不注入 facade |
| `client.ts` | `createLyrionClient(bridge)`：包装 `appBootstrap` / `settingsGet` / `playerGetState` / `subscribePlayerEvents`；`normalizeClientError` 归一化 `ApiError` |
| `playerAdapter.ts` | 只读 `createPlayerAdapter(bridge)`：读取 `player_get_state`、订阅并应用全部六类 `player:*` 事件（复用 `src/stores/playbackFreshness.ts` 的 epoch/revision/时间戳规则），暴露 Folia 三态投影 `IDLE/PLAYING/PAUSED` + `isLoadingToPlay`、队列 ID、音量/静音/输出设备、错误等 |
| `libraryAdapter.ts` | 只读 `createLibraryAdapter(bridge)`：包装全部现有只读曲库查询；`mapTrackToFoliaSong` 将 `TrackSummary` 映射为 Folia `SongResult` 结构子集（`id/name/artists/album/durationMs/sourceRef`） |
| `settingsAdapter.ts` | `settings_get` 读取与 Folia 兼容子集映射；`writeSetting` 明确抛出 `ADAPTER_UNSUPPORTED`（后端暂无 `settings_update`） |
| `electronFacade.ts` | 最小 `window.electron` facade；实现窗口控制、全屏变化通知、`platform`、`hasNativeTrafficLights`、`getSettings`、`openExternalUrl`；**不暴露** `saveSettings`、`mods`、`systemMediaControls` 等未支持 API |
| `featureFlags.ts` | 集中声明 F1-B 已支持与未支持能力开关（只读/窗口控制开启；播放传输、队列写、歌词、封面、设置写、在线、AI、HiFi、Mods、Remote/Stage/OBS 等关闭） |
| `foliaBoot.ts` | `installLyrionFoliaBridge()`：仅在 Tauri 运行时安装 facade、启动只读 playerAdapter 并读取 `app_bootstrap`；静态浏览器构建为 no-op |

### 2.2 修改的既有适配器文件

| 文件 | 修改 |
| --- | --- |
| `src/adapters/lyrion/types.ts` | 保持边界类型不变 |
| `src/adapters/lyrion/errors.ts` | `AdapterErrorCode` 增加 `ADAPTER_INVALID_ARGUMENT`（用于外部链接协议校验） |
| `src/adapters/lyrion/capabilities.ts` | F1-B 状态更新：`player.state`、`player.errors`、`library.read`、`settings.read`、`window.controls`、`external.open` 为 `supported`；播放传输/队列写仍为 `not-connected`；扫描写/队列编辑/歌单写/歌词/封面/设置写/音频分析/在线/其它 Electron 能力仍为 `unsupported` |
| `src/adapters/lyrion/index.ts` | 导出 F1-B 新增模块，保留 `lyrionAdapterBoundary` 的显式报错语义 |

### 2.3 Folia 侧最小补丁（均记录在 `folia/UPSTREAM.md`）

| 文件 | 修改 |
| --- | --- |
| `folia/src/index.tsx` | 入口最早调用 `installLyrionFoliaBridge()`；仅在 Tauri 运行时生效，静态浏览器构建保持 F1-A 行为 |
| `folia/src/components/modal/SettingsModal.tsx` | `electron.getCacheDirectory?.()` 改为可选链，避免 Lyrion facade 未暴露缓存目录 API 时打开设置页抛错 |
| `folia/UPSTREAM.md` | 记录上述两处 F1-B 补丁 |

### 2.4 新增测试

| 文件 | 覆盖 |
| --- | --- |
| `src/adapters/lyrion/playerAdapter.test.ts` | 9→3 状态映射、只读投影、初始快照加载、六类事件路由、旧 epoch/旧时间戳丢弃、设备/错误事件、加载失败映射、停止清理 |
| `src/adapters/lyrion/libraryAdapter.test.ts` | `TrackSummary` → Folia 歌曲映射、缺失字段回退、分页元数据保留、只读查询委托、错误透传 |
| `src/adapters/lyrion/settingsAdapter.test.ts` | 核心设置映射、`settings_get` 调用、写入显式拒绝 |
| `src/adapters/lyrion/electronFacade.test.ts` | 仅暴露支持子集、窗口控制路由、全屏变化监听与清理、设置读取、外链协议校验、仅在 Tauri 运行时/显式 force 时安装 |
| `src/adapters/lyrion/client.test.ts` | IPC 客户端委托、错误归一化、能力状态断言、libraryAdapter 不暴露写方法 |

---

## 3. 关键实现说明

### 3.1 单一权威与只读边界

- 所有后端访问最终都经过 `src/lib/ipc.ts` 的 `IpcBridge`，测试通过 `makeMockIpc` 注入；Folia 适配器不直接调用 Tauri API，也不访问文件系统/SQLite/音频设备。
- `playerAdapter` 只保存“后端状态投影”，不写入 Folia `usePlaybackStore`；它复用现有 `playbackFreshness` 纯函数保证与 Lyrion 播放状态机一致的新鲜度语义（`player:state` 严格新 `(epoch, revision)`；`player:progress` 拒绝旧上下文与倒序 `atUnixMs`；错误/设备/underrun 不受 revision 丢弃规则影响）。
- `libraryAdapter` 不缓存、不落 IndexedDB、不扫描本地目录；只做查询转发和 `TrackSummary` 投影。
- `settingsAdapter` 读取 `settings_get`；写操作明确失败，不存在静默吞错的空实现。

### 3.2 `window.electron` facade 支持子集

仅在 Tauri 运行时注入（`isTauriRuntime()`）；静态浏览器构建中不存在，因此 F1-A 的纯静态渲染路径保持不变。

暴露方法：

- `platform`（`win32` / `darwin` / `linux`）
- `minimizeWindow()`、`toggleMaximizeWindow()`、`toggleFullscreenWindow()`、`closeWindow()`
- `isWindowMaximized()`、`isWindowFullscreen()`
- `onWindowFullscreenChanged(listener)`（基于 Tauri `onResized` + `isFullscreen`，返回同步取消函数以匹配 Folia 调用方式）
- `hasNativeTrafficLights()`（返回 `false`，Lyrion 当前窗口无 macOS 原生红绿灯）
- `getSettings()`（由 `settings_get` 映射到 `FoliaCompatSettings`）
- `openExternalUrl(url)`（仅允许 `http:` / `https:`，其他协议抛 `ADAPTER_INVALID_ARGUMENT`；当前通过 `window.open(..., '_blank', 'noopener,noreferrer')` 降级实现）

有意不暴露（Folia 通过可选链降级为 Web/本地 UI 偏好或隐藏按钮）：

- `saveSettings`（无 `settings_update`）
- `mods`、`systemMediaControls`、`hifi`、`remote`、`stage`、`obs`、`wallpaper`、AI、更新、缓存目录、托盘、全局快捷键等全部 Electron 扩展

窗口控制直接使用 Tauri `@tauri-apps/api/window`，未新增 Rust/Cargo 插件依赖；现有 `core:default` 权限已覆盖最小化/最大化/关闭/全屏/查询/窗口事件。

### 3.3 前端能力边界

`capabilities.ts` 中当前状态：

- **supported**：`player.state`、`player.errors`、`library.read`、`settings.read`、`window.controls`、`external.open`
- **not-connected**：`player.transport`、`player.queue`、`player.volume_device`
- **unsupported**：`library.scan`、`library.queue_edit`、`library.playlist_write`、`lyrics.read`、`cover.read`、`settings.write`、`audio.analysis`、`desktop.electron`、`online.providers`

---

## 4. 验证结果

| 检查 | 结果 | 说明 |
| --- | --- | --- |
| `npm run typecheck` | 通过 | `tsc --noEmit` |
| `npm test` | 通过 | 9 个测试文件、58/58 测试通过（新增适配器测试 22 条） |
| `npm run build`（Lyrion 原前端） | 通过 | 原入口无回归 |
| `npm run build:folia` | 通过 | 新适配器被打包进 `dist-folia`（`main-*.js` 含 `app_bootstrap` 等标识）；静态浏览器构建无新增错误 |
| `npm run license:check` | 通过 | 284 个包检查通过，边界未变化 |
| `cargo test --workspace` | 通过 | Rust 未改动 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过 | Rust 未改动 |
| 静态 Folia UI 回归（无头 Chrome + `dist-folia` 静态服务） | 通过 | Home、命令面板、Player、UnifiedPanel、Settings、Lattice 渲染正常；`consoleErrors=0`、`exceptions=0`、`failedRequests=0` |

---

## 5. 未验证与已知限制（NOT VERIFIED）

1. **真实 Tauri 桌面窗口端到端未验证**：本环境未启动 Tauri 桌面窗口，窗口最小化/最大化/全屏/关闭、`onWindowFullscreenChanged` 以及 facade 在真实 WebView 中的启动路径只有单元测试与构建验证，尚未做桌面 CDP 实测。
2. **`openExternalUrl` 系统浏览器打开未添加 opener 插件**：当前实现通过 `window.open(..., '_blank', 'noopener,noreferrer')` 降级；在 Tauri WebView 中是否能按预期交给系统浏览器尚未桌面验证，后续可评估引入官方 opener 插件（需单独审批依赖与权限）。
3. **Folia UI 尚未消费 Lyrion 状态**：`playerAdapter` 已能读取 `player_get_state` 并订阅事件，但尚未写入 Folia `usePlaybackStore`、Floating Player 或进度/歌词时钟；属于 F3。
4. **曲库页面尚未接入**：`libraryAdapter` 已提供只读查询与歌曲投影，但 Folia 首页/资料库/搜索仍使用上游本地数据路径；属于 F4。
5. **未支持 UI 入口仍可能存在**：F1-B 通过 facade 缺失方法让 Folia 的可选链路径降级，但没有全面改写/隐藏所有 Electron 功能入口；部分按钮可能仍显示但点击不会生效或返回本地降级状态。`featureFlags.ts` 已集中记录边界，UI 隐藏/禁用将在对应阶段按需接入。
6. **Folia 上游 Dexie/IndexedDB 与本地导入代码仍保留**：F1-B 未删除或修改它们，也未将其作为权威数据源，但尚未完成“禁用/降级为展示缓存”的决策与改造，需在 F3/F4 前明确方案。
7. **播放传输/队列写/设置写入/歌词/封面/扫描/歌单写/音频分析/在线能力**仍未接入，均保持显式 `not-connected` / `unsupported`。
8. **未运行完整 Tauri 打包**（`tauri build`）；如需发布级验证应在后续阶段统一执行。

---

## 6. 回滚方式

- 删除 `src/adapters/lyrion/` 中 F1-B 新增模块与测试，恢复原 `capabilities.ts`/`index.ts`/`errors.ts` 即可回到 F1-A 边界；
- 回退 `folia/src/index.tsx` 与 `SettingsModal.tsx` 两处补丁并同步 `folia/UPSTREAM.md`；
- 不涉及 Rust、数据库迁移或依赖变更，回滚风险低。

---

## 7. 建议的下一步（F1-C / F3）

1. 将 `playerAdapter` 投影接入 Folia `usePlaybackStore`（或最小适配注入），由 Lyrion `player_get_state` + 事件驱动播放器 UI/进度/队列展示；
2. 停用/绕过 Folia `<audio>` 本地解码与播放权威，接入 `player_load` / `play` / `pause` / `seek` / `next` / `previous` / 音量/队列命令（Rust 语义不变）；
3. 在真实 Tauri 窗口验证 facade 窗口控制与 `openExternalUrl`，并决定是否引入 opener 插件；
4. 明确 Dexie/IndexedDB 在 Folia 中的降级或清理方案，再进入 F4 曲库数据源替换。

---

## 附：Git 工作区状态（F1-B 结束时）

- 未提交、未推送。
- 已有 F1-A 改动保持不变（`.gitignore`、`package.json`、`package-lock.json`、`scripts/check-licenses.mjs`、`scripts/agpl-license-registry.mjs`、`folia/`、`docs/F1A_FOLIA_FRONTEND_IMPORT_REPORT.md`、`docs/FOLIA_FRONTEND_MIGRATION_AUDIT.md`）。
- F1-B 新增：`src/adapters/lyrion/{runtime,client,playerAdapter,libraryAdapter,settingsAdapter,electronFacade,featureFlags,foliaBoot}.ts` 及 5 个 `*.test.ts`；修改：`src/adapters/lyrion/{capabilities,errors,index}.ts`、`folia/src/index.tsx`、`folia/src/components/modal/SettingsModal.tsx`、`folia/UPSTREAM.md`、本报告。
