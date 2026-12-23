# F1-C — 真实 Tauri WebView 兼容性验收报告

- 日期：2026-12-22
- 基线：Lyrion HEAD `495ba3b1a2213f89e3fdcc1d4782f49d0103146d`（F1-A/F1-B 改动仍在工作区，未提交）
- 验收结论：**CONDITIONAL FAIL**（启动、UI、IPC 只读链路、播放安全门禁通过；窗口控制与外部链接存在硬失败，生产 CSP 存在 2 项资源阻止，Floating Player 未在无歌曲真机状态下验证）
- 范围：真实 Windows Tauri 2 + WebView2；未实现播放控制/曲库业务，未修改 Rust/Cargo/SQLite/能力配置，未 commit/push，未开始 F3。

---

## 1. 真实运行环境

| 项 | 值 |
| --- | --- |
| OS | Microsoft Windows 11 专业版 10.0.26300 64 位 |
| WebView2 Runtime | `159.0.4402.72`（Microsoft Edge WebView2） |
| WebView UA | `Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36 Edg/159.0.0.0` |
| Tauri CLI | `tauri-cli 2.13.1` |
| Rust / Cargo | `rustc 1.100.1 (20ddd0172 2026-11-25)` / `cargo 1.100.1` |
| Node / npm | `v26.13.1` / `11.20.0` |
| Folia 上游 | `0.8.4` @ `20381e2ad5faa65f5effd6419c918ab10c8d1761`（AGPL-3.0） |
| 现有 CSP | `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: lyrion-cover: http://lyrion-cover.localhost; connect-src ipc: http://ipc.localhost; font-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'` |
| 现有 capabilities | `src-tauri/capabilities/default.json`：`core:default`、`dialog:allow-open`（未在 F1-C 修改） |

### 1.1 真实 Tauri 运行方式

为不改动主 `tauri.conf.json` 和 capabilities，使用临时外部配置运行了两种真实 Tauri 场景（配置仅存在于本地 scratch，不在仓库中）：

1. **开发模式**：`npm run dev:folia`（Vite `127.0.0.1:3000`）+ `npx tauri dev --no-dev-server-wait --no-watch --config <temp config>`，`build.devUrl=http://127.0.0.1:3000`、`beforeDevCommand=""`；真实 `lyrion.exe`（PID 28868，窗口标题 `Lyrion`）加载 Folia。
2. **生产嵌入资源模式**：`npm run build:folia` 后执行 `npx tauri build --debug --no-bundle --config <temp config>`，`build.frontendDist=../dist-folia`、`beforeBuildCommand=""`；生成的 `target/debug/lyrion.exe`（PID 34532，窗口标题 `Lyrion`）通过 Tauri 资产协议加载 `http://tauri.localhost/`。

两种运行均通过 WebView2 的 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 --remote-allow-origins=*` 附加真实 WebView2 CDP 进行检查，**未使用 Chrome 替代真实 Tauri**。

证据文件（本地，未提交）：
`C:\Users\18408\.gemini\antigravity\brain\765bbe0f-8698-4fe4-9ac7-4c0c14252292\scratch\tauri-evidence\`
含 `tauri-acceptance.json/.log`（开发模式）、`tauri-prod-acceptance.json/.log`（生产嵌入资源）、`01-tauri-home.png` … `08-tauri-resized.png`、`prod-01-home.png` … `prod-07-home-again.png`。

---

## 2. 启动结果

| 检查 | 开发模式 | 生产嵌入资源 | 结果 |
| --- | --- | --- | --- |
| Tauri 窗口启动 / 标题 | `Lyrion` 窗口，页面 title `Folia` | 同左，`http://tauri.localhost/` | **PASS** |
| React 挂载 | `#root` children=1，`#app-splash` 消失，`readyState=complete` | 同左 | **PASS** |
| 白屏 | 无；Home 书库墙正常渲染 | 无；Home 正常渲染 | **PASS** |
| 静态资源 | 250 个资源条目（dev module）；无 4xx/失败（除 HMR/测试导入） | 148 个资源（121 script、9 link、4 css/fetch 等）；`badResponses=0` | **PASS** |
| CSS | 35 stylesheets / 2357 rules（dev）；body 字体族生效 | 10 stylesheets / 2565 rules；body 字体族生效 | **PASS** |
| 字体 | `document.fonts.status=loaded`，fontFaces=2 | 同左；但见 §3 CDN 字体被 CSP 阻止 | **部分 PASS** |
| SVG / 图标 / 图片 | 28 个 SVG；无破图（无封面图） | 同左 | **PASS** |
| Worker | `cacheUsage.worker.ts` 启动 2 次（dev 模块 + StrictMode/热加载），无 error | 生产 `assets/cacheUsage.worker-D5LfEC5a.js` 启动 1 次，无 error | **PASS** |
| 动态 import | Vite 动态模块正常；Lattice 懒加载、命令面板/设置等动态 chunk 正常 | 生产 121 个异步 chunk 正常加载，Lattice/设置/命令面板正常 | **PASS** |
| console / exception | `consoleErrors=0`、`exceptions=0`、`unhandledRejections=0` | `consoleErrors=0`、`exceptions=0`、`unhandledRejections=0` | **PASS** |
| Electron preload 依赖 | 无 Electron preload；仅 Lyrion 最小 facade；无未处理异常 | 同左 | **PASS** |
| 浏览器 / Tauri 分支 | 静态浏览器构建无 `window.electron`；Tauri 中 `isTauriRuntime()=true`、facade 已注入 | 同左 | **PASS** |

> 开发模式 Network `loadingFailed` 出现若干 `net::ERR_ABORTED`（无 URL/因 Vite dev 热更新与页面 reload 取消的请求），`badResponses=0`、控制台无错误；生产模式失败请求仅 2 条，均为 CSP 阻止（见 §3）。

---

## 3. CSP 和资源加载情况

### 3.1 生产 CSP 响应头

生产 Tauri 文档响应 `http://tauri.localhost/` 实际返回的 CSP（Tauri 在配置 CSP 基础上追加了 `'nonce-…'` 与大量 `'sha256-…'` script hash）：

- `default-src 'self'`
- `script-src 'self'` + Tauri 注入的 script hashes
- `style-src 'self' 'unsafe-inline' 'nonce-<随机值>'`
- `img-src 'self' data: blob: lyrion-cover: http://lyrion-cover.localhost`
- `connect-src ipc: http://ipc.localhost`
- `font-src 'self'`
- `object-src 'none'; base-uri 'none'; frame-ancestors 'none'`

### 3.2 CSP 违规（生产模式实测）

| # | 指令 | 被阻止资源 | 影响与判定 |
| --- | --- | --- | --- |
| 1 | `font-src` | `https://cdn.jsdmirror.cn/npm/@fontsource/noto-serif-sc@5.2.9/files/noto-serif-sc-chinese-simplified-400-normal.woff2` | **FAIL（CSP 阻止）**：来源为 `folia/src/index.css:36` 的 `@font-face`。当前回退到系统字体栈，页面未白屏，但 Folia 的 Noto Serif SC 未加载。 |
| 2 | `font-src` | 同上 `...-500-normal.woff2`（`folia/src/index.css:44`） | **FAIL（CSP 阻止）**：同上。 |
| 3 | `style-src-elem` | `inline`（来源 `assets/playerOverlayLayout-CdvcV_fS.js:154`） | **FAIL（CSP 阻止）**：Paper Shaders 依赖在运行时插入无 nonce 的 `<style>`；Tauri 注入 `nonce` 后 `'unsafe-inline'` 对无 nonce 的内联样式不生效。默认页面渲染未见崩溃，但 Paper Shader 背景/部分视觉效果可能不完整。 |

其他资源：CSS、字体许可证/本地字体文件、SVG、worker、动态 chunk、图片（无封面场景）均正常加载，无 CSP 违规；`connect-src` 未阻止 `ipc:` 调用。

**最小修复建议（未在 F1-C 实施，需审查）**：

1. 将 `noto-serif-sc` 的 400/500 woff2 自托管到 `folia/public/` 并改写 `folia/src/index.css` 的 `@font-face` URL（优先；不需要放宽 `font-src`）。若接受外部依赖，最少授权为在 `font-src` 增加精确来源 `https://cdn.jsdmirror.cn`。
2. Paper Shaders 内联样式：评估在 Folia 侧为该注入样式加 Tauri nonce，或调整 Tauri CSP 对 `style-src` 的 nonce 注入策略（需安全评审）；不建议直接无条件放宽为 `style-src *`。

---

## 4. IPC Adapter 验证（真实 Tauri）

开发模式通过 WebView2 的 Vite 模块图导入实际运行的 `foliaBoot` 模块实例，取得 `getActiveLyrionFoliaBridge()`（`active=true`、`isTauriRuntime()=true`、`window.electron === active.facade`）；生产模式启动时通过真实 IPC 请求确认同一链路。

| 检查 | 实测结果 | 判定 |
| --- | --- | --- |
| `isTauriRuntime()` | `true`；`window.__TAURI_INTERNALS__` 存在，`window.__TAURI__` 不存在 | **PASS** |
| `client.getBootstrap()` | 返回 `apiVersion=1`、`appName=Lyrion`、`trackCount/albumCount/rootCount=0`、`playerStatus=idle`、`queueItems=0` | **PASS** |
| `playerAdapter` 读取 `player_get_state` | `connection=ready`、`state=IDLE`、`trackId=null`、`volume=1`、`muted=false`、`queueTrackIds=[]`、`loadError=null` | **PASS** |
| `playerAdapter.refresh()` | 再次读取后仍 `connection=ready`、`state=IDLE`、`trackId=null` | **PASS** |
| `settingsAdapter.readCore()` | 返回 `appearance`/`audio`/`library`/`lyrics`/`playback` 五个分区；`volume=1`、`muted=false`、`repeat=off`、`shuffle=false`、`theme=system` | **PASS** |
| `settingsAdapter.readFoliaCompat()` | 返回 10 个兼容键（`PLAYBACK_*`/`THEME`/`REDUCED_MOTION`/`LYRICS_*`/`LIBRARY_AUTO_SCAN_ON_STARTUP`） | **PASS** |
| 不支持的设置写入 | `writeSetting('PLAYBACK_VOLUME', 0.5)` 被拒绝：`AdapterError`，`code=ADAPTER_UNSUPPORTED`，消息说明 `settings_update` 不可用 | **PASS** |
| `libraryAdapter` 读取真实曲库接口 | `listTracks/listAlbums/listArtists/listPlaylists/listRoots/listProviders/getHistory/listFoliaSongs` 全部成功；本地库为空（`tracks=0/albums=0/artists=0/playlists=0/roots=0/history=0`）；`providers=[{id:local,kind:local,name:Local Music,status:ready}]`；无报错 | **PASS（空库路径）**；非空曲目数据路径 **NOT VERIFIED**（当前应用数据目录无曲目，且不得主动导入/播放） |
| 真实启动 IPC 请求 | 开发/生产 reload 后 `performance` 记录：6 × `plugin:event|listen`、1 × `player_get_state`、1 × `app_bootstrap`；生产额外 1 × `plugin:event|listen`（窗口 resize 监听）、`plugin:window|is_maximized`、`plugin:window|is_fullscreen`、`settings_get` | **PASS** |
| 是否调用播放命令 | 未观察到 `player_play`/`player_load`/`player_pause`/`player_stop`/`player_seek`/`player_next`/`player_previous`/`player_set_queue`/`player_set_volume`/`player_set_muted` 等命令；后端状态保持 `idle` | **PASS** |

说明：生产模式无源码模块图访问入口，无法像开发模式那样直接调用模块函数；其 `app_bootstrap`/`player_get_state`/6 路 `plugin:event|listen`/`settings_get` 与 facade 读取已通过真实 IPC 请求记录验证。

---

## 5. 事件订阅与取消订阅结果

| 检查 | 结果 | 判定 |
| --- | --- | --- |
| 六类 `player:*` 事件订阅 | 启动时恰好发出 6 次 `plugin:event|listen`（对应 `player:state/progress/track-ended/error/device/underrun`），返回无错误 | **PASS** |
| 重复初始化 | 再次调用 `installLyrionFoliaBridge()` 两次均返回同一实例（`duplicateInstallSameInstance=true`、`duplicateInstallStillSame=true`），未重复 `start()` 或重复订阅 | **PASS** |
| 手动订阅/取消 | `client.subscribePlayer(...)` 成功返回取消函数；调用取消无错误 | **PASS** |
| 显式停止 | `active.stop()` 后：`getActiveLyrionFoliaBridge()` 为 `null`，`playerAdapter` 连接状态从 `ready` 回到 `idle`、状态回 `IDLE`；单元测试确认 mock 桥取消后 subscriberCount=0 | **PASS** |
| 页面 reload 后是否累积订阅 | 开发/生产 reload 后每个新页面仍是 6 次 `plugin:event|listen`，未观察到翻倍/残留；旧页面销毁后计数不增加 | **PASS（行为验证）** |
| 真实 Tauri 监听器数量内省 | Tauri 未提供前端读取监听器注册表的 API；真实“取消函数是否从 Rust 侧移除”无法直接计数，仅通过显式 stop、reload 后计数与单元测试验证 | **部分 NOT VERIFIED** |
| 页面卸载时自动清理 | 当前 `foliaBoot` 未注册 `pagehide`/`beforeunload` 钩子；正常窗口关闭由 WebView2 销毁页面上下文，HMR/reload 也已证实不累积，但没有 adapter 级显式卸载回调 | **NOT VERIFIED（设计上依赖 WebView 销毁）** |
| 初始化竞态 | `playerAdapter` 在快照返回前缓冲事件，快照完成后按序应用（单元测试覆盖）；真实启动未出现命令重复或状态错误 | **PASS** |

---

## 6. 窗口行为

测试直接调用真实 Tauri 中的 `window.electron` facade；**未修改或扩大 capabilities**。

| 能力 | 实测结果 | 判定 |
| --- | --- | --- |
| `isWindowMaximized()` | 成功，返回 `false` | **PASS** |
| `isWindowFullscreen()` | 成功，返回 `false` | **PASS** |
| 窗口 resize 与状态事件 | 通过 Win32 `MoveWindow` 真实缩放：`1200×800 → 1004×681`（dev 亦测 `1184×761 → 944×641`），Folia 重排且 `#root` 保持渲染；`onWindowFullscreenChanged` 注册后收到 `[false]` 回调 | **PASS** |
| `toggleMaximizeWindow()` | 被 Tauri ACL 拒绝：`window.toggle_maximize not allowed. Permissions associated with this command: core:window:allow-toggle-maximize` | **FAIL** |
| `toggleFullscreenWindow()` | `isFullscreen` 成功，但 `set_fullscreen` 被 ACL 拒绝：`... core:window:allow-set-fullscreen` | **FAIL** |
| `minimizeWindow()` | 被 ACL 拒绝：`... core:window:allow-minimize` | **FAIL** |
| `closeWindow()` | 被 ACL 拒绝：`... core:window:allow-close` | **FAIL** |
| `onWindowFullscreenChanged` | 注册成功并随 resize 触发（`false`）；因 `setFullscreen` 被拒，无法真实验证全屏切换事件 | **部分 PASS**；全屏切换 NOT VERIFIED |
| `openExternalUrl('javascript:...')` | 明确拒绝：`External URL protocol "javascript:" is not allowed` | **PASS** |
| `openExternalUrl('https://example.com/...')` | 调用 resolve 成功，但 CDP 目标列表仍只有 Folia 一个 page，未观察到系统浏览器进程或新窗口；实际未打开外部地址 | **FAIL（静默无效）** |
| 自绘标题栏 / 原生窗口 | facade 注入后 Folia 渲染了自绘窗口按钮（`Enable click-through`、`上一首`、`播放`、`下一首`、`进入全屏`、`最大化`、`折叠`）；但窗口控制权限缺失，按钮实际调用会失败；Tauri 配置仍为默认原生装饰（未设置无边框），原生标题栏与 Folia 自绘标题栏并存 | **FAIL / 需产品决策** |
| 最小权限需求 | 仅报告，不修改 capabilities：若保留 Folia 自绘标题栏，最少需要在 `default.json` 增加 `core:window:allow-minimize`、`core:window:allow-toggle-maximize`、`core:window:allow-set-fullscreen`、`core:window:allow-close`（查询/事件权限已在 `core:window:default` 中）。若不批准，应在 F3 前隐藏/禁用自绘窗口按钮并保留原生标题栏。 | 待负责人审批 |
| 外部链接最小修复 | 需要官方 `opener` 插件或等效后端命令 + 精确 URL 权限（如 `opener:allow-open-url`，仅 http/https），或明确暂时隐藏外部链接入口；不能再用 `window.open` 静默无效实现。 | 待审批/后续阶段 |

---

## 7. 播放链路安全检查

在真实 Tauri WebView2 中对启动及全部 UI 操作过程加了运行时探针：

| 检查 | 实测结果 | 判定 |
| --- | --- | --- |
| Folia 原有 HTML Audio 是否自动播放 | 页面存在 2 个 `<audio>` 元素，均 `paused=true`、`currentTime=0`、`readyState=0`、`src`/`currentSrc` 为空、无 `<source>`；`HTMLMediaElement.prototype.play` 调用记录为空 | **PASS** |
| Folia 双 Deck 是否启动 | 无 `play()` 调用；Rust 后端播放状态始终 `idle`；无播放相关资源请求 | **PASS** |
| Web Audio 是否建立第二链路 | `AudioContext` 构造包装计数 = 0 | **PASS** |
| Electron 原播放接口 | facade 未暴露 `systemMediaControls`/`hifi`/`playback*` 等播放接口；无 Electron preload；无相关调用/异常 | **PASS** |
| 是否调用 Lyrion 播放命令 | 未观察到任何播放/队列命令 IPC；仅只读 `player_get_state` 与事件订阅 | **PASS** |
| Rust AudioEngine 是否被修改 | 本阶段未修改 `crates/lyrion-audio/**`、`src-tauri/src/player/**`、SQLite Schema、命令/事件语义；`cargo test`/`clippy` 通过 | **PASS** |
| 当前播放状态权威 | 仍为 Lyrion Rust `PlayerService`（`player_get_state` 返回 `idle`，前端只读投影） | **PASS** |
| 未使用 mockSong 避让 | 真实 Tauri 验证未使用 `?mockSong` 夹具，避免 dev fixture 触发 Folia 本地音频 deck | 说明 |

**播放安全门禁结论：PASS**（无双重播放迹象/风险）。

---

## 8. UI 验收证据

真实 Tauri WebView2（开发与生产模式均测）DOM/截图验证：

| 界面 | 开发模式 | 生产嵌入资源 | 判定 |
| --- | --- | --- | --- |
| Home | `surface-playback-host`、`player-visual-surface`、`scratchpad-handle`、书库墙正常 | 同左 | **PASS** |
| Command Palette | Ctrl+K 打开 `command-palette-panel/body/pinned-row`，包含 Go player/Open Options/Go home 等 | 同左 | **PASS** |
| Player | 命令面板进入 `#player`，`player-visual-surface`、`panel-toggle` 存在 | 同左 | **PASS** |
| UnifiedPanel | 点击 `panel-toggle` 出现 `unified-panel-surface`，含封面/控制/播放列表/音质、音量/循环/音频效果器等 | 同左 | **PASS** |
| Settings | 命令面板 Open Options 打开设置对话框（`dialogs=1`），分类/外观设置渲染；`electron.getSettings` 通过真实 `settings_get` 返回（生产）；`getCacheDirectory` 缺失不再崩溃 | 同左 | **PASS** |
| Lattice | Ctrl+B 进入 `#lattice`，显示空队列态“队列是空的”，无异常 | 同左 | **PASS** |
| 返回 Home | 命令面板 Go home 返回 `#home`，首页恢复 | 同左 | **PASS** |
| 窗口缩放 | 真实 Win32 缩放后 `#root`/页面重排正常，无白屏/异常 | 同左（resize 事件另测） | **PASS** |
| 弹窗/菜单 | 命令面板、设置对话框、Escape 关闭路径正常 | 同左 | **PASS** |
| Floating Player | **NOT VERIFIED（真实 Tauri）**：本地库为空，无 `currentSong`；Folia 仅在存在当前歌曲时渲染 `data-ponder="player-bar"`；按要求未主动开始播放，也未使用 `?mockSong` 夹具；组件源码未删除（F1-A 已通过 Chrome dev fixture 验证其可渲染，但不作为本阶段真实桌面证据） | 同左 | **NOT VERIFIED** |
| 未接入功能 | AI 设置显示不可用提示（“前往 AI 服务设置”等），未导致应用崩溃；缺失 Electron 方法通过可选链降级 | 同左 | **PASS（不崩溃）** |

截图证据：`scratch/tauri-evidence/01-tauri-home.png`、`02-tauri-palette.png`、`03-tauri-player.png`、`04-tauri-panel.png`、`05-tauri-settings.png`、`06-tauri-lattice.png`、`07-tauri-home-again.png`、`08-tauri-resized.png` 及 `prod-01…07`。

---

## 9. 未解决问题

按严重度排列：

1. **窗口控制硬失败（FAIL，阻断“窗口最小化/最大化/关闭/全屏”验收）**：capabilities 仅有 `core:default`（`core:window:default` 只含查询权限）与 `dialog:allow-open`；缺少 `core:window:allow-minimize`、`core:window:allow-toggle-maximize`、`core:window:allow-set-fullscreen`、`core:window:allow-close`。按要求未扩大权限，需负责人批准最小授权；否则 F3 前应移除/隐藏 Folia 自绘窗口控制按钮并使用原生标题栏。
2. **`openExternalUrl` 静默无效（FAIL）**：`window.open` 在 Tauri WebView2 中未打开外部浏览器或新窗口，调用却 resolve。需要 `tauri-plugin-opener`（新增 Cargo/npm 依赖、`lib.rs` 注册、capability 精确 URL 权限）或其它后端打开方式；或暂时在 UI 中隐藏外链入口。
3. **生产 CSP 阻止 2 个 CDN 字体（FAIL）**：`folia/src/index.css:36,44` 引用 `cdn.jsdmirror.cn` 的 Noto Serif SC；当前回退系统字体。建议自托管字体（优先）或最小化放行该字体域名。
4. **生产 CSP 阻止 Paper Shaders 内联 `<style>`（FAIL）**：`style-src-elem` 无 nonce 的内联样式被阻止；默认页面未崩溃，但 shader 背景/视觉效果可能不完整。需给注入样式加 nonce 或调整 Tauri CSP 策略（安全评审）。
5. **Floating Player 真实 Tauri 状态未验证（NOT VERIFIED）**：库为空且禁止主动播放；需在后续阶段用测试曲库/只读种子数据（不自动播放）或允许加载但不播放的测试夹具验证。
6. **真实事件投递/监听器注销内省有限（部分 NOT VERIFIED）**：订阅注册与 reload 计数已验证；Tauri 后端实际收到的事件投递（本阶段无合法事件触发源，不能主动改播放器状态）与注销计数需在 F3 配合命令/事件测试验证。`foliaBoot` 也未注册 `pagehide` 显式清理（目前依赖 WebView 销毁）。
7. **非空曲库路径未验证**：本地库当前为空，`libraryAdapter` 返回空结果与 `providers=local/ready`；非空分页/映射路径依赖 F4 测试库。
8. **自绘标题栏与原生装饰并存**：Tauri 主窗口未配置无边框，Folia 仍渲染自绘标题栏；即使补齐 ACL，也需确认窗口装饰/拖拽区域/DPI 策略。
9. **Folia dev 直接模块 URL 403（仅测试/开发环境）**：Vite `server.fs.allow` 阻止直接访问未在模块图中的 `/@fs` 文件；不影响应用（入口相对 import 正常），本次通过已加载模块与 `foliaBoot` 访问完成实测。
10. **构建产物体积**：生产构建再次确认大 chunk 警告（bootstrap 2.5 MB、noLyricLines 3.2 MB、icu dict 3.9 MB 等），非 F1-C 阻断项，留待性能阶段。

### 本阶段最小代码改动

- `src/adapters/lyrion/foliaBoot.ts`：将已有的只读 `libraryAdapter` 挂到 `FoliaLyrionBridge`（`bridge.libraryAdapter`），用于真实 Tauri 中验证 `libraryAdapter` 读取真实曲库接口，不改变启动行为或播放链路；未改动 Rust/Capabilities/CSP/Folia 页面。

---

## 10. F3 的实施建议

1. **先处理能力与 CSP 阻断项**（需审批）：
   - 审批最小窗口权限（4 项 `core:window:allow-*`）或决定暂时隐藏自绘窗口控制；
   - 选定外链实现（推荐官方 opener 插件 + 精确 http/https 权限，或暂时隐藏入口）；
   - 自托管 Noto Serif SC 字体；解决 Paper Shaders 内联样式 nonce/CSP。
2. **播放器状态接线（F3 核心）**：
   - 以 `playerAdapter` 为唯一输入，将投影接入 Folia `usePlaybackStore` / `motionSignals` 进度外推；保持 Rust `PlayerService` 为唯一权威；
   - 接入 `player_load/play/pause/stop/seek/next/previous/set_volume/set_muted/set_output_device/set_repeat/set_shuffle/set_queue` 命令，同时移除/绕过 Folia `<audio>`、双 Deck、Web Audio 与 `usePlaybackTransportController/usePlaybackQueueController` 的本地权威逻辑；
   - 为真实 Tauri 增加事件注入/回放测试（或受控测试命令）验证 `player:state/progress/device/error/underrun/track-ended` 到达与旧 epoch/revision 丢弃。
3. **Floating Player 与 UI 状态**：
   - 在只读测试曲库下验证 `currentSong` → Floating Player / UnifiedPanel 进度/队列显示（不自动播放），并补充真实 Tauri 桌面自动化测试脚本；
   - 保持未支持能力显式禁用/降级，继续避免未支持 Electron 方法导致的未处理 rejection（可增加全局 rejection 观测）。
4. **安全/回归门禁**：
   - 将“无 `<audio>.play()` 调用 / `AudioContext=0` / 无播放命令”纳入真实 Tauri 桌面验收脚本的硬断言；
   - 保留 `npm run typecheck`、`npm test`、`npm run build`、`npm run build:folia`、`npm run license:check`、`cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`；
   - 真实 Tauri 验收脚本与证据目录保存在本地 scratch（或按团队约定纳入 `scripts/`，另行审查）。

---

## 附：F1-C 执行的回归命令结果

| 命令 | 结果 |
| --- | --- |
| `npm run typecheck` | PASS |
| `npm test` | PASS（9 文件，58/58） |
| `npm run build:folia` | PASS（6,979 modules，13.74s；大 chunk 警告保留） |
| `npm run build` | PASS |
| `npm run license:check` | PASS（284 包：115 runtime/other，169 dev-only） |
| `cargo test --workspace` | PASS |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| 真实 Tauri 开发模式 WebView2 验收 | 启动/UI/Adapter 通过；窗口控制 ACL 失败；CSP 无违规（dev）；事件/播放安全见上 |
| 真实 Tauri 生产嵌入资源 WebView2 验收 | 启动/UI/资源/Worker/动态 import 通过；2 项 CSP 阻止；窗口控制 ACL 失败；播放安全通过 |

未 commit、未 push，未修改 `src-tauri/capabilities/default.json`、`src-tauri/tauri.conf.json`、Rust 源码或数据库；已停止测试进程，等待审查。
