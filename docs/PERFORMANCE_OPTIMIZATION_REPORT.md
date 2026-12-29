# Lyrion — Performance & Size Optimization Report

**Repository**: `SorenLorn/Lyrion`
**Date**: 2026-12-29
**Scope**: 发布构建体积与首屏加载性能优化（在 FINAL CLOSURE 之后、架构冻结边界内的构建/打包层优化，不改变业务架构与 IPC 契约）

---

## 1. 优化前基线（v0.1.0 初始打包，FINAL CLOSURE 轮）

| 指标 | 数值 |
| :--- | :--- |
| `target/release/lyrion.exe` | 34,258,944 bytes（34.26 MB） |
| `Lyrion_0.1.0_x64-setup.exe`（NSIS） | 20,071,519 bytes（19.14 MiB） |
| `dist-folia/` 产物 | 31.4 MB / 2296 文件 |
| Cargo release profile | 默认（无 LTO / 无 strip / opt-level 3） |
| Folia 首屏 modulepreload | 含 `bootstrap` 整块（2413.6 KB）与全部非主窗口模块 |

## 2. 已实施的优化

### 2.1 Rust release profile（`Cargo.toml`）

```toml
[profile.release]
lto = "thin"
codegen-units = 1
opt-level = "s"
strip = true

[profile.release.package.lyrion-audio]
opt-level = 3
```

- **`lto = "thin"` + `codegen-units = 1`**：跨 crate 内联优化，减小二进制并改善热路径。
- **`opt-level = "s"`**：非热路径按体积优化，减少启动时的分页开销。
- **`lyrion-audio` 保持 `opt-level = 3`**：音频解码/重采样/输出是实时热路径，不降级性能。
- **`strip = true`**：移除发布 exe 的调试符号表。
- **panic 策略保持默认 `unwind`**：`PlayerService` 在 player loop 线程中用 `catch_unwind` 捕获 panic，不能改为 `abort`。

### 2.2 Folia 非主窗口组件懒加载（`folia/src/bootstrap.tsx`）

将仅在其自身窗口使用的四个根组件从静态导入改为 `React.lazy` + `React.Suspense`：

- `RemoteControlApp` → 独立分块 `RemoteControlApp-DYy3QVQJ.js`（51.7 KB）
- `ObsBrowserSourceApp` → `ObsBrowserSourceApp-B4ObsNGc.js`（4.6 KB）
- `ObsNowPlayingSourceApp` → `ObsNowPlayingSourceApp-B4E34Qth.js`（2.2 KB）
- `ObsPlayerCapSourceApp` → `ObsPlayerCapSourceApp-CjZQsr6B.js`（1.4 KB）

主窗口首屏 `bootstrap` 分块从 2479.5 KB 降至 2413.6 KB（-65.9 KB），非主窗口组件不再进入主窗口首屏静态依赖图。

### 2.3 确认已生效但无需改动的项

- Tauri `compression` 特性（默认开启）：构建产物中前端资源已压缩嵌入（`dist-folia` 31.38 MB → 嵌入资源约 14.6 MB）。
- `folia/vite.config.ts` 既有 `codeSplitting`（three、lucide-icons 分组）与资源哈希命名保留。
- 图标资源已在前轮完善（`assets/logo/` + `src-tauri/icons/`，`bundle.icon` 已引用，exe 图标经像素抽样验证一致）。

## 3. 优化后结果

| 指标 | 优化前 | 优化后 | 变化 |
| :--- | :--- | :--- | :--- |
| `target/release/lyrion.exe` | 34.26 MB（34,258,944 B） | **27.71 MB（29,057,024 B）** | **-5.20 MB（-15.2%）** |
| `Lyrion_0.1.0_x64-setup.exe` | 20,071,519 B（19.14 MiB） | **19,131,943 B（18.25 MiB）** | **-0.94 MB（-4.7%）** |
| Folia 首屏 `bootstrap` 分块 | 2479.5 KB | **2413.6 KB** | **-65.9 KB** |
| 非主窗口组件进首屏静态图 | 是 | 否（独立懒加载分块） | 已分离 |
| 前端资源嵌入体积 | 约 14.67 MB（压缩） | 约 14.61 MB（压缩） | 略降 |

> 说明：`lyrion.exe` 体积中约 14.6 MB 为压缩嵌入的 Folia 前端资源，其余为 Rust/Tauri/WebView2 绑定代码；`opt-level = "s"` 主要作用于后者，因此 exe 降幅明显（-15.2%），NSIS 安装包受 LZMA 压缩影响降幅较小（-4.7%）。

## 4. 未改动 / 暂缓项（架构冻结边界）

| 项 | 状态 | 理由 |
| :--- | :--- | :--- |
| `nebbia-strokes.json` 4.28 MB | 保留 | 按需加载的笔顺数据，非首屏依赖；切分需改上游数据格式并同步许可证说明 |
| `_virtual_icu-folia-dict` 3.72 MB | 保留 | 按需加载的 jieba 词典，非首屏依赖；压缩/拆分会改变运行时词典解析 |
| Noto Serif CJK 字体 2×1.45 MB | 保留 | 中文字体子集化会改变字形覆盖，属产品显示决策 |
| Folia 可视化注册表（25 个样式 eager glob） | 保留 | 6057 KB 源码级注册表，改懒注册影响 store/校验/多模块调用，超出构建优化范围 |
| 首次启动后运行时性能（音频/UI/Long Task） | 未做真实桌面端到端测量 | 无桌面运行时验收环境，历史记录为 NOT VERIFIED |

## 5. 验证

| 门禁 | 结果 |
| :--- | :--- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| `cargo test --workspace` | PASS |
| `npx tsc -p folia/tsconfig.json --noEmit` | PASS |
| `npx vitest run` | PASS（27 文件 / 167 测试） |
| `npm run build` | PASS |
| `npm run build:folia` | PASS |
| `npm run tauri:folia:build` | PASS → `Lyrion_0.1.0_x64-setup.exe`（18.25 MiB） |

## 6. 结论

在架构冻结边界内完成可安全落地的构建与加载优化：exe 体积降低 15.2%，NSIS 安装包降低 4.7%，Folia 主窗口首屏不再静态携带非主窗口组件。全部质量门禁通过，无业务代码行为变更（仅 `Cargo.toml` release profile 与 `folia/src/bootstrap.tsx` 懒加载）。
