# F1-C.1 — 桌面集成问题修复报告

- 日期：2026-12-23
- 基线：Lyrion HEAD `495ba3b1a2213f89e3fdcc1d4782f49d0103146d`；F1-A / F1-B / F1-C 改动仍在工作区（未提交）
- 输入问题来源：[F1C_TAURI_WEBVIEW_ACCEPTANCE.md](file:///G:/Github-Warehouse/Lyrion/docs/F1C_TAURI_WEBVIEW_ACCEPTANCE.md) §9 第 1–4 项
- 范围：仅修复 F1-C 发现的四项桌面集成问题；未实现播放控制/曲库业务，未修改 Rust AudioEngine / SQLite Schema / 播放状态机，未删除或重写 Folia UI，未开始 F3，未 commit / push。

---

## 0. 结论速览

| # | 问题 | 状态 | 关键证据 |
| --- | --- | --- | --- |
| 1 | Tauri 窗口控制 ACL 权限缺失 | **PASS** | 真实 Tauri 窗口：最小化/最大化/还原/全屏/退出全屏/关闭全部生效（facade 调用 + 真实点击自绘按钮 + Win32 状态读取） |
| 2 | `openExternalUrl` 静默无效 | **PASS** | 官方 opener 插件；本机探针 HTTP 服务器收到系统浏览器（Edge）请求；非法协议/凭据/`with` 程序全部被拒 |
| 3 | Noto Serif SC 字体被 CSP 阻止 | **PASS** | 字体本地化到 `folia/public/fonts/`；生产 Tauri 中 400/500 均 `loaded`，`document.fonts.check=true`，0 CSP 违规 |
| 4 | Paper Shaders 内联 `<style>` 被 CSP 阻止 | **PASS** | 以携带文档 nonce 的 `style[data-paper-shader]` 预置标记；真实 shader 宿主计算样式生效，0 CSP 违规；未放宽 CSP、未改依赖包 |

回归：`npm run typecheck`、`npm test`（67/67）、`npm run build:folia`、`npm run build`、`npm run license:check`（285 包）、`node scripts/check-rust-licenses.mjs`（357 包）、`cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check` 全部通过。

---

## 1. 真实运行环境

| 项 | 值 |
| --- | --- |
| OS | Microsoft Windows 11 专业版 10.0.26300 64 位（屏幕 1920×1080） |
| WebView2 Runtime | `159.0.4402.72`（Edge WebView2，UA `Chrome/159.0.0.0 … Edg/159.0.0.0`） |
| Tauri / CLI | `tauri 2.13.1` / `tauri-cli 2.13.1` |
| Rust / Cargo | `rustc 1.100.1 (20ddd0171 2026-11-25)` / `cargo 1.100.1` |
| Node / npm | `v26.13.1` / `11.20.0` |
| 运行方式 | `npx tauri build --debug --no-bundle --config src-tauri/tauri.folia.conf.json` → `target\debug\lyrion.exe`，通过 Tauri 资产协议加载 `http://tauri.localhost/`（`dist-folia` 嵌入资源） |
| 观测方式 | 真实 WebView2 CDP（`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 --remote-allow-origins=*`）+ Win32 窗口状态/矩形读取 + 屏幕截图 + 本机 HTTP 探针服务器 |

证据目录（本地，未提交）：`C:\Users\18408\.gemini\antigravity\brain\765bbe0f-8698-4fe4-9ac7-4c0c14252292\scratch\tauri-evidence-f1c1\`
含 `f1c1-acceptance.json/.log`、`external-verify.json`、`external-http-log.jsonl`、`01-home.png` … `07-fullscreen.png`、`10/11/12/14/15-*`（原生窗口截图与标题栏裁剪）。

---

## 2. 问题一：Tauri 窗口控制 ACL 权限

### 2.1 原始问题

F1-C 中 `window.electron` facade 的窗口控制全部被 Tauri ACL 拒绝：

- `window.toggle_maximize not allowed … core:window:allow-toggle-maximize`
- `window.set_fullscreen not allowed … core:window:allow-set-fullscreen`
- `window.minimize not allowed … core:window:allow-minimize`
- `window.close not allowed … core:window:allow-close`

### 2.2 根因

`src-tauri/capabilities/default.json` 仅包含 `core:default` 与 `dialog:allow-open`。`core:default` 展开为 `core:window:default`，其权限集**只有查询类**（`allow-is-maximized`、`allow-is-fullscreen`、`allow-is-minimized`、`allow-inner-size` … 以及 `allow-internal-toggle-maximize`），不含任何窗口状态修改命令。因此查询成功、修改被拒。

### 2.3 修改文件与方案

`src-tauri/capabilities/default.json`（仅新增必要项，未扩大范围）：

```json
"core:window:allow-minimize",
"core:window:allow-toggle-maximize",
"core:window:allow-set-fullscreen",
"core:window:allow-close",
"core:window:allow-start-dragging"
```

- 前四项对应 facade 实际调用的 `minimize()` / `toggleMaximize()` / `setFullscreen()` / `close()`。
- 第五项 `allow-start-dragging` 是标题栏拖拽区必需的：Tauri 窗口插件注入的 `drag.js` 在 `mousedown` 时调用 `plugin:window|start_dragging`（单击）或 `plugin:window|internal_toggle_maximize`（双击）。后者已在 `core:window:default` 中，前者不在。
- 未授予 `allow-set-*`、`allow-hide`、`allow-create`、`allow-destroy`、`allow-set-decorations` 等无关权限；`opener` 也只授予 `open_url`（见 §3）。
- 权限名称均按本机 `src-tauri/gen/schemas/acl-manifests.json` 中 `core:window` 的真实标识符核对（`allow-minimize` / `allow-toggle-maximize` / `allow-set-fullscreen` / `allow-close` / `allow-start-dragging`）。

`src-tauri/tauri.folia.conf.json`（新增，Folia 专用 Tauri 配置）+ `package.json` 脚本 `tauri:folia:dev` / `tauri:folia:build`：

- `build.frontendDist = "../dist-folia"`、`beforeDevCommand = "npm run dev:folia"`、`devUrl = "http://127.0.0.1:3000"`、`beforeBuildCommand = "npm run build:folia"`。
- `app.windows[0].decorations = false`：**保留 Folia 自绘标题栏**、去掉 Windows 原生标题栏。
- 主配置 `src-tauri/tauri.conf.json` **未修改**（Lyrion 自有窗口仍为原生装饰），避免影响现有 Lyrion 行为。

`folia/src/components/TitlebarDragZone.tsx`（最小补丁，已记录到 `folia/UPSTREAM.md`）：

```tsx
<div
  className="absolute inset-0 pointer-events-auto"
  style={{ WebkitAppRegion: 'drag' } as React.CSSProperties}
  data-tauri-drag-region="true"
/>
```

保留上游 `WebkitAppRegion`（Electron/WebView2 行为不变），新增 Tauri 识别的 `data-tauri-drag-region`（bare/`"true"` = 仅直接点击该元素触发拖拽，正好对应这个空拖拽区）。

### 2.4 测试证据（真实 Tauri + Win32 状态）

**A. facade 直接调用**（`f1c1-acceptance.json → windowControls`）

| 操作 | 结果 |
| --- | --- |
| `isWindowMaximized()` | `false` → 最大化后 `true` → 还原后 `false` |
| `toggleMaximizeWindow()` | 成功；Win32 `IsZoomed` `false → true → false`，矩形 `1216×809` ↔ `1936×1048` |
| `toggleFullscreenWindow()` | 成功；`isWindowFullscreen()` `true`，矩形 `1920×1080`、`hasCaption=false`；再次调用退出全屏并恢复 `1216×809` |
| `onWindowFullscreenChanged` | 进入全屏收到 `[true, true]`，退出后累计 `[true, true, false, false]`（每次状态变化触发两次回调，见 §6 已知行为） |
| `minimizeWindow()` | 成功；Win32 `IsIconic=true`；随后用 OS `ShowWindow(SW_RESTORE)` 复原 |
| `closeWindow()`（facade） | 窗口与进程消失（`processCount=0`、`windowCount=0`，CDP 目标不可达） |

**B. 真实点击 Folia 自绘标题栏按钮**（每次点击前重新读取按钮坐标）

| 点击 | 按钮 aria-label | Win32 结果 |
| --- | --- | --- |
| 最大化 | `最大化` → 点击后变为 `还原窗口` | `zoomed=true`，`1936×1048` |
| 还原 | `还原窗口` | `zoomed=false`，`1216×809` |
| 进入全屏 | `进入全屏` | `1920×1080`，`hasCaption=false` |
| 退出全屏 | `退出全屏` | 恢复 `1936×1048`（此前为最大化态） |
| 最小化 | 无标签按钮（组内第 3 个） | `iconic=true` |
| 关闭 | 无标签按钮（组内第 5 个） | 进程退出，`processCount=0` |

**C. 标题栏拖拽与双击**

- 单击拖拽区（真实鼠标事件，`mouse_event`）：窗口位置 `(234,234) → (354,294)`，尺寸不变（`leftDelta=120`、`topDelta=60`、`sizeChanged=false`），并观测到 IPC `plugin:window|start_dragging`。
- 双击拖拽区：最大化（`zoomed=true`）；再次双击还原（`zoomed=false`），观测到 IPC `plugin:window|internal_toggle_maximize`。
- 边框缩放（真实鼠标拖右边缘）：宽度 `1216 → 1356`（`+140`），Folia 重排正常。

**D. 原生标题栏与自绘标题栏是否同时显示**

- Tauri API：`plugin:window|is_decorated = false`、`is_resizable/is_maximizable/is_minimizable/is_closable = true`，`inner_size = 1200×800`、`outer_size = 1216×809`。
- 原生屏幕截图（`14-final-window.png`、`15-titlebar-zoom.png`）：窗口顶部**没有** Windows 原生标题栏/系统按钮，只有 Folia 自绘控件；外框比内框多出的 16×9 像素是无边框窗口的不可见调整边框（tao `WM_NCHITTEST` 命中区），不是标题栏。
- 说明：Win32 样式位仍报告 `WS_CAPTION`（tao 的 `to_window_styles()` 始终置位，仅在 `AdjustWindowRectEx` 用的 `to_adjusted_window_styles()` 中移除），因此**以截图 + `is_decorated=false` + 尺寸差**作为判定依据，而非样式位。

### 2.5 判定

**PASS**（最小化 / 最大化 / 还原 / 全屏 / 退出全屏 / 关闭 / 拖拽移动 / 双击最大化还原 / 边框缩放 / 窗口状态事件均已在真实 Tauri 窗口验证）。

---

## 3. 问题二：`openExternalUrl` 未真正打开外部浏览器

### 3.1 原始问题

F1-C 中 `openExternalUrl('https://example.com/…')` 返回成功，但既没有系统浏览器进程/窗口，也没有新的 WebView 目标——**静默无效**。

### 3.2 根因

F1-B 的实现用 `window.open(url, '_blank', 'noopener,noreferrer')` 降级。Tauri WebView2 不会为 `window.open` 创建系统浏览器窗口，且调用未抛错，因此 Promise resolve 无法代表“已打开”。

### 3.3 依赖评估与引入

项目此前**没有**任何 opener/shell 能力（`Cargo.toml` 仅有 `tauri-plugin-dialog`、`tauri-plugin-single-instance`）。因此引入官方插件：

| 依赖 | 版本 | 许可证 | 兼容性 |
| --- | --- | --- | --- |
| `tauri-plugin-opener`（Cargo） | `2.7.3` | MIT OR Apache-2.0 | 声明 `tauri ^2.12`，本项目 `2.13.1`；`rust_version = 1.90`，本机 `1.100.1` |
| `@tauri-apps/plugin-opener`（npm，精确锁定） | `2.7.3` | MIT OR Apache-2.0 | 依赖 `@tauri-apps/api ^2.12.0`，本项目 `2.13.0` |

新增传递依赖（`Cargo.lock`）：`open 5.4.5`、`is-docker 0.2.0`、`is-wsl 0.4.0`。`node scripts/check-rust-licenses.mjs` 通过（357 个 registry 包），`npm run license:check` 通过（285 包）。

引入原因：需要由 Rust 侧把 URL 交给系统默认程序（Windows 上 `open::that_detached` → ShellExecute），并且插件自带**命令级 scope 校验**（`open_url` / `open_path` / `reveal_item_in_dir`），可在后端强制限制可打开的 URL，避免前端绕过。

### 3.4 修改文件与方案

- `Cargo.toml` / `src-tauri/Cargo.toml`：新增 workspace 依赖 `tauri-plugin-opener = "2.7.3"`。
- `src-tauri/src/lib.rs`：`Builder` 注册 `.plugin(tauri_plugin_opener::init())`（仅新增一行插件注册，未改任何命令/状态机）。
- `src-tauri/capabilities/default.json`：授予 **仅** `opener:allow-open-url`，并附加 scope：

  ```json
  { "identifier": "opener:allow-open-url", "allow": [{ "url": "http://*" }, { "url": "https://*" }] }
  ```

  未授予 `opener:default`（含 `reveal_item_in_dir`）、`allow-open-path`、`allow-reveal-item-in-dir`。
- `src/adapters/lyrion/electronFacade.ts`：
  - 校验：必须是可解析 URL；协议仅 `http:` / `https:`；拒绝带 `username`/`password` 的 URL；否则抛 `AdapterError('ADAPTER_INVALID_ARGUMENT')`。
  - Tauri 运行时：`const { openUrl } = await import('@tauri-apps/plugin-opener'); await openUrl(url)`（默认程序，不传 `with`，杜绝任意程序/命令执行）。
  - 非 Tauri（纯浏览器构建）：保留 `window.open(..., '_blank', 'noopener,noreferrer')`。
  - 失败不再静默：`openExternal` 抛错时包装为 `AdapterError('ADAPTER_UNSUPPORTED', 'Failed to open external URL in the system browser: …')`。
- `src/adapters/lyrion/electronFacade.test.ts`：新增 `file:` / `data:` / 凭据 URL 拒绝用例与“opener 失败必须抛出”用例。
- `src/adapters/lyrion/capabilities.ts`：`external.open` 的 `lyrionInterfaces`/说明更新为 opener 插件。

### 3.5 测试证据

**A. 真实 Windows 外部打开（不凭 Promise resolve 判断）**

本机启动探针服务器 `http://127.0.0.1:4199`，调用 `window.electron.openExternalUrl('http://127.0.0.1:4199/lyrion-f1c1-external-check')` 后：

- 服务器收到 `GET /lyrion-f1c1-external-check`（`sec-fetch-site: none`、`sec-fetch-mode: navigate`、UA 为 `Edg/159.0.0.0`），随后收到浏览器自身的 `/favicon.ico`（`referer` 指向探针页）→ 证明是**系统默认浏览器**真实导航，而非 WebView 内跳转。
- 系统窗口列表出现 `LYRION F1C1 EXTERNAL OK 和另外 3 个页面 - 个人 - Microsoft Edge`（pid 8792）。
- WebView2 CDP 目标列表仍只有 Folia 一个 page（未在应用内打开）。
- 观测到 IPC `plugin:opener|open_url`；`window.open` 调用记录为空。
- 另一次对 `https://example.com/?lyrion-f1c1-check` 的调用同样在 Edge 中打开了新标签页。

**B. 危险/不支持输入（facade 层）**

`javascript:alert(1)`、`file:///C:/Windows/System32/cmd.exe`、`data:text/html,<script>1</script>`、`https://user:pass@example.com/`、`not a url` 全部被拒（`ADAPTER_INVALID_ARGUMENT`，错误信息分别指明协议/凭据/格式问题）。

**C. 后端 scope 纵深防御（绕过 facade 直接 invoke）**

| 直接调用 | 结果 |
| --- | --- |
| `plugin:opener|open_url` + `file://…cmd.exe` | `Not allowed to open url file:///…` |
| `… javascript:alert(1)` | `Not allowed to open url javascript:alert(1)` |
| `… data:text/html,…` | `Not allowed to open url data:…` |
| `… mailto:test@example.com` | `Not allowed to open url mailto:…` |
| `… tel:+10000000000` | `Not allowed to open url tel:…` |
| `… https://example.com/` + `with: "cmd.exe"` | `Not allowed to open url https://example.com/ with cmd.exe` |
| `… http://example.com/` + `with: "powershell.exe"` | `Not allowed to open url … with powershell.exe` |
| `plugin:opener|open_path` | `opener.open_path not allowed … opener:allow-open-path` |
| `plugin:opener|reveal_item_in_dir` | `opener.reveal_item_in_dir not allowed …` |

### 3.6 判定

**PASS**（真实打开系统浏览器已验证；协议白名单、凭据拒绝、无任意程序执行均有前后端双重证据）。

---

## 4. 问题三：Noto Serif SC 字体 CSP 加载失败

### 4.1 原始问题

生产 CSP `font-src 'self'` 阻止 `https://cdn.jsdmirror.cn/npm/@fontsource/noto-serif-sc@5.2.9/files/noto-serif-sc-chinese-simplified-{400,500}-normal.woff2`，`Folia Noto Serif SC` 回退到系统字体。

### 4.2 根因

`folia/src/index.css` 的两个 `@font-face` 直接引用第三方 CDN 绝对 URL，违反 Tauri CSP 的 `font-src 'self'`，且带来运行时第三方依赖。

### 4.3 修改文件与方案（本地化，不放宽 CSP）

- 新增 `folia/public/fonts/noto-serif-sc-chinese-simplified-400-normal.woff2`（1,507,260 B，SHA-256 `7dd5aea2df4644e916c2eb558bc8ed6ad6d8925c2c8e251fe68f7206da211696`）
- 新增 `folia/public/fonts/noto-serif-sc-chinese-simplified-500-normal.woff2`（1,526,308 B，SHA-256 `9d33cebe088055160f26452f32e80c7dfce67c160310fdbd8a1b16e547e0811e`）
- 新增 `folia/public/fonts/noto-serif-sc-LICENSE.txt`（SIL Open Font License 1.1，Google Inc.）
- `folia/src/index.css`：两个 `@font-face` 的 `src` 改为 `/fonts/noto-serif-sc-chinese-simplified-{400,500}-normal.woff2`；family / weight / `font-display: swap` 完全不变。
- `folia/THIRD_PARTY_NOTICES.md`、`folia/UPSTREAM.md`：记录字体来源、许可证、SHA-256 与补丁原因。

来源与许可：文件下载自**上游 `index.css` 原先引用的同一 CDN URL**（`@fontsource/noto-serif-sc@5.2.9`，`chinese-simplified` 子集），字节数与远端 `Content-Length` 一致，文件头为 `wOF2`；许可证为 SIL OFL-1.1（允许随软件分发/嵌入，保留许可文本）。仅本地化 Folia 实际声明的 400/500 两个字重，未引入其它字重或子集（总计约 2.9 MB）。**未修改** `font-src` CSP。

### 4.4 测试证据（生产 Tauri，`http://tauri.localhost/`）

- 构建产物：`dist-folia/fonts/*` 存在；`dist-folia/assets/src-*.css` 中 `@font-face{font-family:Folia Noto Serif SC;…src:url(/fonts/noto-serif-sc-chinese-simplified-400-normal.woff2)format("woff2")}`，且全量产物中已无 `cdn.jsdmirror.cn`。
- 运行时：`document.fonts.load('400 24px "Folia Noto Serif SC"')` 与 `500` 均返回 1 个 face、`status: "loaded"`、`family: "Folia Noto Serif SC"`；`document.fonts.check('400 24px "Folia Noto Serif SC"') === true`；canvas 文本测量与 `monospace` 不同（`265.96` vs `280`），说明字体真实参与排版。
- 资源：`performance` 记录 `http://tauri.localhost/fonts/noto-serif-sc-chinese-simplified-{400,500}-normal.woff2`。
- CSP 违规事件：0；失败请求：0。

### 4.5 判定

**PASS**（字体本地化、无第三方 CDN、无 CSP 放宽、生产环境加载验证通过）。

---

## 5. 问题四：Paper Shaders 内联样式 CSP 加载失败

### 5.1 原始问题

生产 CSP 报 `style-src-elem` 违规：`blockedURI: inline`，来源 `assets/playerOverlayLayout-*.js:154`；Paper Shaders 的画布定位样式未生效。

### 5.2 根因（实际注入代码）

`node_modules/@paper-design/shaders/dist/shader-mount.js`（v0.0.80，第 49–54 行）：

```js
if (!this.ownerDocument.querySelector("style[data-paper-shader]")) {
  const styleElement = this.ownerDocument.createElement("style");
  styleElement.innerHTML = defaultStyle;
  styleElement.setAttribute("data-paper-shader", "");
  this.ownerDocument.head.prepend(styleElement);
}
```

Tauri 生产 CSP 为 `style-src 'self' 'unsafe-inline' 'nonce-…'`。**一旦存在 nonce 源，浏览器即忽略 `'unsafe-inline'`**，因此这个运行时创建、**不带 nonce** 的 `<style>` 被拒绝。依赖包不读取也不支持 nonce（全包搜索 `nonce` 无命中）。

### 5.3 修改文件与方案（安全适配，不放宽 CSP、不改依赖包）

新增 `src/adapters/lyrion/paperShaderStyle.ts`：

- 在任何 `ShaderMount` 构造之前，预先创建库所查找的标记元素 `style[data-paper-shader]`：读取文档 CSP nonce（优先 `element.nonce` IDL，其次 `nonce` 属性，跳过未替换的 `__TAURI_*` 令牌），把 nonce 同时写入属性与 IDL 属性，再写入**与上游 `defaultStyle` 逐字一致**的规则，并 `head.prepend`（与上游插入点相同，保持 `@layer paper-shaders` 层序）。
- 库随后 `querySelector("style[data-paper-shader]")` 命中，**跳过自身注入**，从而不再产生被 CSP 拒绝的内联样式。
- 仅在 Tauri 运行时安装；纯浏览器构建保持上游注入路径不变。
- **安全边界**：若读不到文档 nonce，则**不创建**标记（`skipped: "no-csp-nonce"`），保持上游行为，避免用一个同样会被拒绝的元素替换上游元素；调用点用 `try/catch` 包裹，异常只告警，不影响适配器启动。
- 未修改 `style-src`；未把 CSP 放宽为 `'unsafe-inline'`；未 patch `node_modules`。

`src/adapters/lyrion/foliaBoot.ts`：在安装 facade 之后、启动适配器之前调用 `installPaperShaderStyleMarker()`。

`src/adapters/lyrion/index.ts`：导出该模块；新增 `src/adapters/lyrion/paperShaderStyle.test.ts`（8 条用例：nonce 读取、未替换令牌忽略、非 Tauri 不安装、创建带 nonce 标记、幂等、无 nonce 时不创建、上游规则逐字校验）。

`folia/UPSTREAM.md`：无需修改 Folia 源码（适配完全位于 Lyrion 适配层）。

### 5.4 测试证据（生产 Tauri）

- 文档响应头 CSP 含 `style-src 'self' 'unsafe-inline' 'nonce-<值>'`；页面 `securitypolicyviolation` 事件 **0 条**；`failedRequests` 中 `blocked: csp` **0 条**。
- 标记元素：`style[data-paper-shader]` 数量 **1**，`nonce` 与响应头 nonce 一致，`hasAttribute('nonce')=true`，文本长度 334，且为 `<head>` 第一个子元素（与上游插入点一致）。
- **真实 Folia shader 宿主**（页面内 2 个 `[data-paper-shader]` 宿主，均含 `<canvas>`）：`isolation: isolate`、canvas `contain: strict`、`position: absolute`、`z-index: -1` → `rulesApplied: true`。
- 合成探针（仅设置尺寸、不设 position）：`hostPosition: relative`、`canvasInset: 0px` → `probeRulesApplied: true`；探针后标记数量仍为 1（库未再注入）。
- 控制台错误 0、异常 0。

### 5.5 判定

**PASS**（内联样式 CSP 违规消除，规则真实生效，未放宽 CSP）。

---

## 6. 播放链路安全检查（回归）

真实 Tauri 窗口、全流程（启动 + 导航 + 窗口控制 + 外链）后：

| 检查 | 结果 |
| --- | --- |
| HTML Audio 自动播放 | 2 个 `<audio>` 均 `paused=true`、`currentTime=0`、`readyState=0`、无 `src`；`HTMLMediaElement.prototype.play` 调用记录为空 |
| Web Audio 第二链路 | `AudioContext` 构造计数 = 0 |
| 播放控制命令 | IPC 记录中无 `player_play/load/pause/stop/seek/next/previous/set_queue/set_volume/set_muted/set_repeat/set_shuffle`；仅有只读 `player_get_state` 与 6 路 `plugin:event|listen` |
| Rust AudioEngine / 状态机 | 本阶段未修改 `crates/lyrion-audio/**`、`src-tauri/src/player/**`、SQLite Schema、既有命令语义；`cargo test --workspace`、`clippy`、`fmt` 通过 |
| 未支持能力 | 未新增任何播放/曲库写能力；facade 仍不暴露 `saveSettings` 等未支持 API |

**PASS**。

---

## 7. 回归测试结果

| 命令 | 结果 |
| --- | --- |
| `npm run typecheck` | PASS |
| `npm test` | PASS（10 文件 / 67 测试；新增 `paperShaderStyle.test.ts` 8 条、facade 外链用例扩充） |
| `npm run build:folia` | PASS（产物含 `dist-folia/fonts/*`；无 `cdn.jsdmirror.cn`） |
| `npm run build`（Lyrion 原前端） | PASS |
| `npm run license:check` | PASS（285 包，含新增 `@tauri-apps/plugin-opener` MIT OR Apache-2.0） |
| `node scripts/check-rust-licenses.mjs` | PASS（357 registry 包，含 `tauri-plugin-opener` / `open` / `is-docker` / `is-wsl`） |
| `cargo test --workspace` | PASS |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| `cargo fmt --all -- --check` | PASS |
| 真实 Tauri 桌面验收（窗口 / 外链 / 字体 / Paper Shaders / 缩放 / 导航 / 播放安全） | PASS（见 §2–§6） |

对现有 Lyrion 与 Folia 构建的影响：Lyrion 主配置 `src-tauri/tauri.conf.json` 与主前端入口未改动；`npm run build`、`cargo test/clippy/fmt` 均通过。Folia 侧仅 3 处最小补丁（`index.css` 字体 URL、`TitlebarDragZone.tsx` 拖拽属性、既有 F1-B 的 `index.tsx`/`SettingsModal.tsx`），均记录在 `folia/UPSTREAM.md`。

---

## 8. 修改文件清单

**Rust / Tauri**

- `Cargo.toml`（+3：workspace 依赖 `tauri-plugin-opener`）
- `Cargo.lock`（+53：`tauri-plugin-opener`、`open`、`is-docker`、`is-wsl`）
- `src-tauri/Cargo.toml`（+1）
- `src-tauri/src/lib.rs`（+4：注册 opener 插件）
- `src-tauri/capabilities/default.json`（+5 窗口权限 + 1 个带 scope 的 opener 权限）
- `src-tauri/tauri.folia.conf.json`（新增：Folia 专用 Tauri 配置，`decorations: false`）

**前端（根）**

- `package.json`（+`@tauri-apps/plugin-opener` 2.7.3，+`tauri:folia:dev` / `tauri:folia:build`）
- `package-lock.json`
- `src/adapters/lyrion/electronFacade.ts`（opener 调用、URL 校验加强、失败不再静默）
- `src/adapters/lyrion/electronFacade.test.ts`（新增用例）
- `src/adapters/lyrion/paperShaderStyle.ts`（新增）
- `src/adapters/lyrion/paperShaderStyle.test.ts`（新增）
- `src/adapters/lyrion/foliaBoot.ts`（安装 Paper Shaders 标记）
- `src/adapters/lyrion/index.ts`（导出）
- `src/adapters/lyrion/capabilities.ts`（能力说明更新）

**Folia（最小补丁 + 资源）**

- `folia/src/index.css`（字体 URL 本地化）
- `folia/public/fonts/*`（2 个 woff2 + OFL 许可文本）
- `folia/src/components/TitlebarDragZone.tsx`（`data-tauri-drag-region`）
- `folia/UPSTREAM.md`、`folia/THIRD_PARTY_NOTICES.md`（记录）

**文档**

- `docs/F1C1_DESKTOP_INTEGRATION_FIX_REPORT.md`（本报告）

---

## 9. 已知行为 / 限制 / NOT VERIFIED

1. **全屏状态事件每次变化触发两次回调**（`[true, true]` / `[false, false]`）：facade 基于 Tauri `onResized` + `isFullscreen()` 轮询，进入/退出全屏会产生两次 resize。状态值正确，Folia 侧消费为幂等；如需严格单次事件，可在后续阶段改用 `onResized` 去抖或监听专用全屏事件。
2. **Paper Shaders 适配与上游版本耦合**：标记元素的选择器（`style[data-paper-shader]`）与规则文本来自 `@paper-design/shaders@0.0.80`。升级该依赖时需重新核对 `defaultStyle` 与注入条件；若库改为读取 nonce 或改变选择器，本适配可移除。
3. **nonce 不可读时回退为上游行为**（仍会被 CSP 拒绝）：当前 Tauri 生产环境可读，未触发；仅作为安全兜底，不视为已修复路径。
4. **未做像素级视觉比对**：Paper Shaders 与字体修复以计算样式、`document.fonts` 状态、资源加载与截图为准，未做修复前后逐像素对比。
5. **仅 Windows + WebView2 验证**：macOS / Linux 下的窗口控制、opener 行为与字体渲染未验证。
6. **未执行 `tauri build` 发布打包**（NSIS bundle）；仅执行 `--debug --no-bundle`。
7. **Lyrion 主窗口仍为原生装饰**：主配置未改；Folia 窗口通过独立配置 `tauri.folia.conf.json` 使用自绘标题栏。若未来要让主窗口也使用 Folia，需要产品决策与配置合并评审。
8. **标题栏触摸拖拽 / `WebkitAppRegion` 在 WebView2 触摸场景**未验证（`data-tauri-drag-region` 已覆盖鼠标拖拽与双击）。
9. **F1-C 报告中的其它 NOT VERIFIED 项**（Floating Player 真实桌面状态、非空曲库路径、Tauri 后端事件投递与监听器注销计数）不在本阶段范围，状态不变。

---

## 10. 回滚方式

- 窗口权限：还原 `src-tauri/capabilities/default.json` 至 F1-C 状态（仅 `core:default` + `dialog:allow-open`）。
- opener：删除 `Cargo.toml` / `src-tauri/Cargo.toml` 依赖与 `lib.rs` 注册、`package.json` 依赖与 capability 条目；facade 回退到 F1-B 的 `window.open` 实现（会恢复“静默无效”缺陷）。
- 字体：删除 `folia/public/fonts/*` 并还原 `folia/src/index.css` 的 CDN URL（会恢复 CSP 阻止）。
- Paper Shaders：删除 `paperShaderStyle.ts` 及其测试、`foliaBoot.ts` 调用与 `index.ts` 导出（会恢复 CSP 违规）。
- 标题栏：还原 `TitlebarDragZone.tsx`、删除 `src-tauri/tauri.folia.conf.json` 与 `tauri:folia:*` 脚本。
- 不涉及 Rust 播放链路、数据库迁移或既有命令语义，回滚风险低。

---

## 11. 后续建议（非本阶段范围）

1. 在 F3 之前决定是否将 `decorations: false` 与窗口权限并入主 `tauri.conf.json`（需产品确认主窗口形态）。
2. 评估全屏事件去抖，避免重复回调。
3. 将本次真实 Tauri 验收脚本与探针（窗口状态、截图、外链探针服务器）整理进 `scripts/`，纳入后续阶段的桌面验收门禁。
4. Paper Shaders 升级时复核 `paperShaderStyle.ts` 的规则文本与选择器。

---

未 commit、未 push；已停止所有测试进程与探针服务器；未开始 F3，等待审查。
