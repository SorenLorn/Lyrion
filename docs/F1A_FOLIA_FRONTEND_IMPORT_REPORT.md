# F1-A — Folia 原版前端源码接入与独立构建报告

- 日期：2026-12-22
- Lyrion 基线提交：`495ba3b1a2213f89e3fdcc1d4782f49d0103146d`（`main`）
- Folia 上游：`https://github.com/chthollyphile/folia-major`
- Folia 版本：`0.8.4`
- Folia 上游 commit：`20381e2ad5faa65f5effd6419c918ab10c8d1761`（2026-12-20 12:45:03 +0000）
- Folia 许可证：AGPL-3.0（保留 `folia/LICENSE` 与上游声明）
- 阶段范围：仅 F1-A（源码接入、独立构建、适配层占位、许可证与验证）。未开始 F1-B，未修改 Rust 后端，未提交、未推送。

---

## 1. 实际迁入的文件与目录

Folia 原版前端已迁入仓库根目录下的 `folia/`。按排除 `node_modules/` 与构建缓存后统计：

- 文件数：3,432
- 总大小：37,725,553 bytes（约 36.0 MiB）
- 构建产物 `dist-folia/`（已加入 `.gitignore`）：2,293 个文件，29,784,736 bytes（约 28.4 MiB）

### 1.1 迁入目录

| 目录/文件 | 内容 |
| --- | --- |
| `folia/src/` | 上游完整前端源码：`components/`、`hooks/`、`stores/`、`services/`、`utils/`、`types/`、`workers/`、`library/`、`i18n/`、`mods/`、`wallpaper-input/`、`dev/` 等（约 3,006 个文件；页面、播放器、UnifiedPanel、Lattice、歌词、可视化、设置、命令面板、状态 Store 均保留） |
| `folia/public/` | 公共静态资源、字体许可证文本；新增 `public/splash-bootstrap.js`（见 §3） |
| `folia/assets/` | 前端使用的占位封面等资源 |
| `folia/shared/` | 歌词转发/回退等共享元数据 |
| `folia/packages/` | 源码与构建别名引用的 `packages/`（如 `folium-source-kit`、`lyric-fallback`） |
| `folia/sources/` | 内置 web source 模块，供 `dev/sources/webSourcePlugin.mjs` 读取 |
| `folia/dev/{build,i18n,icuFolia,lyricRelay,nebbia,pinyin,sources}` | Vite 构建插件与构建期数据（jieba 等） |
| `folia/mods/folium.d.ts` | `tsconfig.json` 路径别名引用的类型声明 |
| `folia/test/manual/stage-client/` | `stage-client.html` 入口引用的源码 |
| `folia/index.html`、`stage-client.html`、`mod-export.html`、`wallpaper-input.html` | 上游 HTML 入口 |
| `folia/LICENSE`、`tsconfig.json`、`package.json`、`tailwind.config.js`、`postcss.config.js`、`vitest.config.ts` | 上游许可证与配置元数据 |
| `folia/vite.config.ts` | 基于上游配置新建的 Lyrion 适配配置（见 §3） |
| `folia/UPSTREAM.md` | 上游版本、迁入范围、未迁入项与本地补丁记录 |
| `folia/THIRD_PARTY_NOTICES.md` | 上游第三方依赖与资源许可证记录 |

### 1.2 构建所需的最小补齐（不属于原版 Electron 后端迁移）

| 文件 | 来源与原因 |
| --- | --- |
| `folia/dev/sources/builtinSources.cjs` | 复制自上游 `electron/modSystem/builtinSources.cjs`；仅构建期内置 source 元数据，`dev/sources` 插件需要 |
| `folia/electron/modSystem/foliumShared.json` | 复制自上游同名文件；`folia/src/mods/folium/shared.ts` 直接引用 |
| `folia/build/miao.png` | 复制自上游同名文件；`src/components/modal/SettingsModal.tsx` 直接引用 |

未复制 Electron 主进程、preload、原生二进制、IPC handler 或打包逻辑。

### 1.3 未迁入目录及原因

完整明细见 `folia/UPSTREAM.md`“Not imported in F1-A”：

| 未迁入上游路径 | 原因 |
| --- | --- |
| `electron/` | Electron 主进程/preload/原生能力/打包辅助，与 Tauri 架构不兼容；仅复制上述 1 个元数据文件与 1 个 JSON |
| `api/`、`api-ts/` | Vercel/Node 在线 API、AI/歌词代理，不参与前端构建 |
| `sync-server/`、`worker/` | 独立 Node 服务，不参与前端构建 |
| `native/`、`packaging/`、`build/` | 原生辅助、Electron 打包、模型/FFmpeg/Steam Audio 构建脚本（仅取 `build/miao.png`） |
| `img/` | 大型预览/截图资源（约 11 MB），运行时不需要 |
| `mods/`（除 `folium.d.ts`） | 示例/source mod 包，核心前端构建不需要 |
| `dev/` 其余子目录 | 开发探针、性能/正式/coven/mcp 等工具，不参与 Vite 构建 |
| `test/`（除 `test/manual/stage-client/`） | 上游单元/Playwright/formal 测试与夹具（约 1,500 文件），留待后续阶段评估 |
| `.github/`、docs、release/packaging 文件、`dev-probe.html`、`qq-diag.html` | 仓库 CI、文档、发布与调试产物 |

### 1.4 适配层占位边界

新增 `src/adapters/lyrion/`：

- `types.ts`：能力状态（`supported` / `not-connected` / `unsupported`）、能力与错误结构
- `errors.ts`：`AdapterError`、`isAdapterError`、`toAdapterError`
- `capabilities.ts`：按 Lyrion 现有命令/事件登记能力，当前均保守标记为 `not-connected` 或 `unsupported`
- `index.ts`：`lyrionAdapterBoundary`，仅报告能力与在未连接/不支持时显式抛错

该目录不导入 Tauri API、不访问 DOM、不伪造播放器/资料库状态；F1-A 未接入真实播放、曲库或 `window.electron` 实现。

---

## 2. 上游保留情况

- **保留原版 UI**：页面、布局、组件、CSS、动画、图标、字体、Store、hooks、worker、可视化组件均来自上游 `folia/src/`，未重写页面或用简化版替代。
- **保留目录与 import 关系**：除下表列出的构建适配点外，目录结构与 import 关系保持上游组织。
- **保留许可证与声明**：`folia/LICENSE`（AGPL-3.0）、`public/licenses/tune/*`（OFL 字体）、`livingAscii.LICENSE.txt`、`nebbiaRaindrop.LICENSE.txt`、`dev/icuFolia/jieba/LICENSE` 等保留；新增 `folia/UPSTREAM.md`、`folia/THIRD_PARTY_NOTICES.md`。
- **未更改根许可证字段**：Lyrion 根 `LICENSE` 与 `package.json` 的 `license` 字段未修改，未将 Folia 重新声明为 MIT。

### 2.1 对上游文件的最小修改

| 文件 | 修改 |
| --- | --- |
| `folia/index.html` | 移除指向 CDN 的 `<script type="importmap">`（Tauri CSP `script-src 'self'` 下会被阻止；Vite 打包已解析依赖）；内联 splash 脚本外置为 `public/splash-bootstrap.js` |
| `folia/public/splash-bootstrap.js` | 从上游 `index.html` 内联 splash 脚本提取的新文件 |
| `folia/vite.config.ts` | 新建的 Lyrion 适配配置，上游 `vite.config.ts` 本身未改 |
| `folia/dev/sources/webSourcePlugin.mjs` | 将 `require("../../electron/modSystem/builtinSources.cjs")` 改为 `require("./builtinSources.cjs")` |
| `folia/dev/sources/selection.mjs` | 同上，改为本地 `./builtinSources.cjs` |
| `folia/dev/sources/builtinSources.cjs` | 复制自上游 `electron/modSystem/builtinSources.cjs` |

---

## 3. 构建配置变更

### 3.1 新增 `folia/vite.config.ts`

基于上游 Vite 配置适配，不覆盖 Lyrion 原 `vite.config.ts`：

- `root` 固定为 `folia/`；`build.outDir` 输出到仓库根 `../dist-folia/`
- `base` 适配生产静态资源（Tauri 本地加载）
- 保留上游 plugins、alias、worker 配置、代码分割、define
- 移除 VitePWA 插件/Service Worker 注册（Tauri 打包场景不启用 PWA；`dist-folia/folia-cover-sw.js` 为上游源文件随构建输出/复制的静态文件，未注册为 PWA）
- 新增小型构建插件，兜底移除 HTML 中的 CDN importmap
- 开发服务器绑定 `127.0.0.1:3000`
- 保持 `index.html`、`stage-client.html`、`mod-export.html`、`wallpaper-input.html` 多入口

### 3.2 根 `package.json` 脚本

新增：

```json
"dev:folia": "vite --config folia/vite.config.ts",
"build:folia": "vite build --config folia/vite.config.ts",
"preview:folia": "vite preview --config folia/vite.config.ts",
"typecheck:folia": "tsc -p folia/tsconfig.json --noEmit"
```

Lyrion 原脚本 `dev`、`build`、`typecheck`、`test`、`preview`、`license:check` 保持不变。

### 3.3 产物与构建问题处理

- 首次构建失败于两个未解析引用：
  - `../../../electron/modSystem/foliumShared.json`（`folia/src/mods/folium/shared.ts`）→ 复制 `foliumShared.json` 到 `folia/electron/modSystem/foliumShared.json`
  - `../../../build/miao.png`（`SettingsModal.tsx`）→ 复制到 `folia/build/miao.png`
- `dev/nebbia/nebbiaStrokesPlugin.mjs` 首次构建需要联网获取 AnimCJK 笔画数据（本机通过 `HTTPS_PROXY=http://127.0.0.1:7897` 成功）；缓存位于 `folia/node_modules/.cache/folia-nebbia-strokes/`，后续可离线复用。无网络时会警告并回退字体笔画（代码保留该行为）。
- 构建输出包含 8 个 worker：`metadataParser`、`lyricsParser`、`lyricLibraryScan`、`automixAnalysis`、`beatThisGpu`、`cacheUsage`、`monetBackground`、`webworkerAll`，以及 `nebbia-strokes.json`（约 4.5 MB）、字体/图片/许可证文件。
- 构建输出 `dist-folia/index.html` 中不再包含 CDN importmap。

---

## 4. 依赖变更

依赖合并到 Lyrion 根 `package.json`，由根 `node_modules` 统一安装；`folia/package.json` 仅保留上游元数据，未在 `folia/` 下单独安装依赖。`package-lock.json` 随 `npm install` 更新（原 Lyrion 依赖版本约束未放宽）。

### 4.1 新增运行时依赖（与 Folia 上游声明范围一致）

`@applemusic-like-lyrics/ttml ^1.0.1`、`@chenglou/pretext ^0.0.9`、`@paper-design/shaders-react ^0.0.80`、`@react-three/fiber ^9.8.1`、`@xmldom/xmldom ^0.9.12`、`animejs ^4.5.0`、`blueimp-md5 ^2.19.0`、`budoux ^0.9.3`、`buffer ^6.0.3`、`dexie ^4.4.6`、`fflate ^0.8.3`、`file-type ^21.3.4`、`framer-motion ^13.4.3`、`i18next ^26.4.2`、`lucide-react ^1.48.0`、`music-metadata ^13.3.0`、`opencc-js ^1.4.2`、`pixi.js ^8.21.0`、`react-colorful ^5.8.1`、`react-i18next ^17.0.15`、`react-window ^2.3.3`、`three ^0.185.1`、`twgl.js ^7.0.0`、`wanakana ^5.3.1`、`zustand ^5.0.15`

保留的既有版本：`react` / `react-dom` 19.3.1、`@tauri-apps/api` 2.13.0、`@tauri-apps/plugin-dialog` 2.9.0、`vite` 8.4.4、`typescript` 7.1.2、`vitest` 5.1.2。

### 4.2 新增开发依赖

`@tailwindcss/postcss ^4.3.3`、`autoprefixer ^10.6.1`、`postcss ^8.5.28`、`tailwindcss ^4.3.3`、`pinyin-pro 3.29.3`、`@types/blueimp-md5 ^2.18.2`、`@types/three ^0.185.4`、`@webgpu/types 0.1.74`

> 说明：`dexie` 是 Folia 上游前端自带的本地数据包装库，F1-A 仅随源码接入，未将其视为 Lyrion 权威数据层；F1-A 未接入后端 IPC，也未新增第二个音频播放权威。

---

## 5. 许可证记录

### 5.1 新增文件

- `scripts/agpl-license-registry.mjs`：精确、可审计的 AGPL 包登记表。当前仅 1 条：`@applemusic-like-lyrics/ttml`（`AGPL-3.0-only`，runtime，notice 指向 `folia/THIRD_PARTY_NOTICES.md`）。名称、许可证表达式、dev/runtime 属性全部精确匹配，未登记 AGPL 包仍被拒绝。
- `folia/THIRD_PARTY_NOTICES.md`：记录 Folia 依赖、构建依赖、字体 OFL 文本、可视化/着色器来源及 nebbia 构建期数据说明。
- `folia/UPSTREAM.md`：记录上游 commit、许可证、迁入与修改清单。

### 5.2 `scripts/check-licenses.mjs` 调整

未绕过门禁，仅添加精确/限定范围的例外与报告：

1. 接入 `agpl-license-registry.mjs`；AGPL 默认仍拒绝，登记项单独输出并附 notice。
2. `0BSD`：仅允许 `tslib`（Framer Motion 运行时依赖，许可宽松）。
3. `CC-BY-4.0`：仅 dev-only 允许 `caniuse-lite`（autoprefixer/browserslist 构建期浏览器数据）。
4. `BlueOak-1.0.0`：在既有 O-32 dev-only 例外中增加 `graceful-fs`（Tailwind 构建链）；仍拒绝生产依赖。
5. 修复嵌套安装包名归一化：`node_modules/a/node_modules/b` 无 `name` 字段时取最后一级包名，确保 `@tailwindcss/oxide-wasm32-wasi/node_modules/tslib` 按 `tslib` 审计与报告。

### 5.3 验证结果

`npm run license:check` 通过：

- 共检查 284 个包（115 runtime/other，169 dev-only）
- 登记 AGPL：`@applemusic-like-lyrics/ttml`（AGPL-3.0-only，runtime）
- 已使用例外：`tslib`（0BSD）、`caniuse-lite`（CC-BY-4.0，dev-only）、`graceful-fs`（BlueOak-1.0.0，dev-only）、`lru-cache`（BlueOak-1.0.0，dev-only）
- MPL-2.0：`lightningcss` 各平台包（保留 notice，未修改）

---

## 6. 构建与测试结果

| 检查 | 结果 | 备注 |
| --- | --- | --- |
| `npm run build:folia` | 通过 | 6,963 modules，约 59.54 s；输出 `dist-folia/`（2,293 文件，约 28.4 MB） |
| `npm run build`（Lyrion 原前端） | 通过 | 未破坏原入口；JS 约 230.69 kB / gzip 72.28 kB |
| `npm run typecheck` | 通过 | `tsc --noEmit` |
| `npm test` | 通过 | 4 个测试文件，36/36 测试通过 |
| `npm run license:check` | 通过 | 见 §5.3 |
| `cargo fmt --all -- --check` | 通过 | Rust 未改动 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过 | Rust 未改动 |
| `cargo test --workspace` | 通过 | Rust workspace 测试；本阶段未改 Rust |

未声称执行/通过的项目：

- 未执行上游 Folia 的 vitest/Playwright/formal 测试（`test/` 除 stage-client 外未迁入，F1-A 未要求）。
- 未执行 `npm run typecheck:folia` 作为门禁（仅提供脚本；F1-A 构建由 Vite/esbuild 完成，未将上游全量 TS 类型检查结果作为验收声明）。
- 未在真实 Tauri 窗口或打包后的 `.exe` 内验证；Folia 前端通过静态构建产物 + 无头 Chrome 验证。

---

## 7. UI 渲染验证结果

使用无头 Chrome（CDP，1440×900）验证，证据保存在本地 scratch 目录（截图与日志，未提交入库）。

### 7.1 生产构建 `dist-folia/`（静态服务 `http://127.0.0.1:4173`）

全程 `consoleErrors=0`、`exceptions=0`、`failedRequests=0`。

| 场景 | 结果 |
| --- | --- |
| 初始加载 Home | 通过：页面 title 为 `Folia`，渲染首页书库/歌单墙，存在 `surface-playback-host`、`player-visual-surface`、`scratchpad-handle` 等 |
| `Ctrl+K` 命令面板 | 通过：出现 `command-palette-panel`、`command-palette-body`、`command-palette-pinned-row`，包含队列/搜索/播放/设置等命令 |
| 命令面板“Go player” | 通过：路由到 `#player`，出现 `player-visual-surface`、`panel-toggle` |
| 点击 `panel-toggle` 打开 UnifiedPanel | 通过：出现 `unified-panel-surface`，含 `封面`/`控制`/`播放列表`/`音质` 标签及音量、循环、音频效果器、歌词样式等控件 |
| 命令面板“Open Options”打开设置 | 通过：设置对话框出现（`dialogs=1`），含外观、播放控制、歌词、本地曲库、通用、连接与集成、存储与备份等分类 |
| `Ctrl+B` 打开 Lattice | 通过：路由到 `#lattice`，显示空队列态“队列是空的”，无异常 |
| 命令面板“Go home” | 通过：返回 `#home`，首页重新渲染 |

### 7.2 Floating Player（Mock 歌曲）

Folia 的 Floating Player 组件（`data-ponder="player-bar"`）只在存在 `currentSong` 时渲染（`AppOverlays.tsx` / `buildAppOverlaysModel.ts`）。纯静态 `dist-folia` 未连接后端，无歌曲数据，因此不会出现 Floating Player 属于预期行为。

使用 Folia 上游开发夹具 `?skipStartup&mockSong` 启动 `npm run dev:folia` 验证：

- 页面加载完成（`splash=false`），路由到 `#player`
- `playerBar` 数量 = 1（`[data-ponder="player-bar"]`）
- `player-visual-surface` = 1，`panel-toggle` = 1
- 页面文本显示“正在播放 / Mock Song / Folia Dev / 本地音乐已加载”
- `consoleErrors=0`，`exceptions=0`
- 首次 Vite 依赖优化耗时较长（后台继续优化完成后重试成功）；该开发夹具仅在 DEV 模式启用，不进入生产构建。

---

## 8. 未解决项与已知限制

1. **无真实 Lyrion 后端接入**：F1-A 按约束未实现真实播放 IPC、曲库 IPC、封面协议、设置写入、扫描命令，也未创建伪造的 `window.electron` 完整实现。`src/adapters/lyrion/` 仅提供能力清单与报错边界。
2. **不支持的 Folia 能力**（已在 `capabilities.ts` 记录）：在线平台/在线歌词/AI、本地目录扫描增量命令、队列细粒度增删改、歌单 CRUD、歌词读取、封面读取、设置写入、PCM/FFT 音频可视化输入、Electron 桌面能力（窗口托盘/全局快捷键/远程/OBS/壁纸/更新等）。
3. **Floating Player 仅通过 DEV mock 验证**：生产构建在无歌曲数据时不显示 Floating Player；需在 F1-B/F2 接入真实播放状态后再进行生产态验证。
4. **构建产物体积**：上游代码分割产生较大 chunk（bootstrap 约 2.5 MB、`noLyricLines` 约 3.2 MB、`icu-folia-dict` 约 3.9 MB、three 约 830 KB 等），Vite 输出体积警告；F1-A 未重构 Folia 分包策略，留待性能阶段评估。
5. **nebbia 笔画数据**：构建插件可联网下载 AnimCJK 数据并缓存；无网络时回退字体笔画。仓库未提交下载数据，仅在 `dist-folia/` 输出生成物，后续打包/离线构建需决定缓存或预生成策略。
6. **`folia/package.json` 与根依赖关系**：上游 `package.json` 保留作元数据，实际安装由根 `package.json`/`package-lock.json` 承担；若上游更新依赖范围，需要同步根依赖。
7. **未迁入的上游测试与工具**：上游测试、`dev/` 工具、`api/`、`sync-server/` 等未迁入；后续若需要，需按独立阶段评估。
8. **`typecheck:folia` 未作为门禁**：仅新增脚本，尚未验证上游源码在 Lyrion 严格 TS 配置下的全量错误情况。
9. **F1-A 工作区改动尚未提交**：按要求未 commit/push。

---

## 9. F1-B 建议范围

建议 F1-B 以“Lyrion Tauri IPC 只读适配接入”为边界，不改变 Folia 视觉层：

1. 在 `src/adapters/lyrion/` 实现实际 Tauri invoke/listen 封装，仅接入已有后端命令：
   - 播放状态 `player_get_state` + `player:state` 事件映射到 Folia 播放 Store
   - 曲库只读查询（tracks/albums/artists/playlists/history）映射到 Folia 资料库数据模型
   - 明确错误映射与断线/重连状态，不使用伪造成功结果
2. 决定 Folia 原有 IndexedDB/Dexie 数据在当前阶段的角色：禁止成为第二权威库；优先禁用或改造为仅缓存展示层（需设计评审）。
3. 排查并替换/屏蔽 Folia 中直接依赖 `window.electron`、Node/Electron IPC 的路径，确保未支持能力在 UI 上有明确不可用状态而非静默失败。
4. 为适配层补充确定性单元测试（状态/事件映射、错误码、能力 gating），并在 Tauri 桌面环境中重新验证 Home/Player/UnifiedPanel/Lattice/Floating Player/Settings/Command Palette。
5. 评估封面协议、歌词读取、设置写入、本地目录扫描/导入等缺失后端能力，作为后续阶段拆分，不在 F1-B 中顺手扩展 Rust 契约。

---

## 附：工作区变更统计（F1-A 结束时）

已修改（tracked）：

- `.gitignore`：+1（忽略 `/dist-folia/`）
- `package.json`：+38 / -1（脚本与依赖）
- `package-lock.json`：+1,870 / -162（`npm install` 更新）
- `scripts/check-licenses.mjs`：+51 / -5（AGPL 登记、精确例外、嵌套包名归一化）

新增（untracked）：

- `folia/`（3,432 文件）
- `src/adapters/lyrion/`（4 个文件）
- `scripts/agpl-license-registry.mjs`
- `docs/F1A_FOLIA_FRONTEND_IMPORT_REPORT.md`（本报告）
- `docs/FOLIA_FRONTEND_MIGRATION_AUDIT.md`（F0 既有文件，未修改）
- `dist-folia/`：构建输出（已加入 `.gitignore`，不计划入库）

未修改：`src-tauri/`、`crates/`、`src/`（除新增 `src/adapters/lyrion/`）、根 `LICENSE`、Lyrion 原 Vite 配置与业务前端入口。
