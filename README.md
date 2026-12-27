<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/lyrion-logo-white.svg">
    <img src="assets/logo/lyrion-lockup.png" alt="Lyrion" width="320">
  </picture>
</p>

# Lyrion

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows-lightgrey.svg)]
[![Language](https://img.shields.io/badge/language-Rust-orange.svg)]
[![Status](https://img.shields.io/badge/status-core%20engine%20implemented-brightgreen.svg)]

**Lyrion** 是一个轻量、本地优先的桌面音乐播放器：**Rust 核心**掌握权威状态与系统能力，**Tauri 2 + React/TypeScript** 前端负责展示与交互。音频基于 CPAL/Symphonia，数据存储于 SQLite，默认完全离线。

> **当前状态：核心引擎与播放集成已实现。** Rust 工作区提供音频引擎、播放控制层、本地曲库扫描、歌词解析与 SQLite 存储；前端经单一 IPC 边界驱动播放与曲库。在线 Provider、完整播放器 UI、队列持久化等能力仍在推进中（见 [状态](#status)）。

## ✨ 特性

- **Rust 权威状态**：播放状态、队列、扫描、SQLite 访问的唯一权威来源，前端仅做展示与适配。
- **单一 IPC 边界**：前端通过 `src/lib/ipc.ts` 与 Rust 通信，不直接访问文件系统、数据库、网络或凭据。
- **音频引擎**：CPAL/WASAPI 输出、Symphonia 本地解码、rubato 重采样、Seek/Epoch 隔离、音量/静音与设备切换。
- **播放控制**：`PlayerService` 事件循环、队列模型（repeat/shuffle/revision）、`player_*` IPC 命令与 `player:*` 事件。
- **队列编辑**：`player_remove_queue_item` / `player_move_queue_item`，带 expected-revision 并发控制。
- **本地曲库**：文件夹扫描、元数据解析、指纹识别、根级完整性校验与 SQLite 持久化。
- **歌词解析**：LRC / plain 文本解析与时间轴核心。
- **离线优先**：默认无网络、无遥测、无自动更新。
- **完整测试**：Rust 单元/集成测试 + Vitest / Testing Library 前端测试，CI 门禁齐全。

## 🧱 技术栈

| 层 | 技术 |
| :--- | :--- |
| 核心语言 | Rust（workspace，edition 2021） |
| 桌面框架 | Tauri 2 |
| 前端 | React 19、TypeScript、Vite |
| 音频 | CPAL（WASAPI）、Symphonia、rubato、ringbuf |
| 存储 | SQLite（rusqlite，bundled） |
| 测试 | cargo test、Vitest、React Testing Library、jsdom |

## 📂 项目结构

```text
Lyrion/
├── crates/                      # Rust workspace 核心 crate
│   ├── lyrion-core/             # 领域 DTO、错误、路径（无 I/O）
│   ├── lyrion-db/               # SQLite 访问、迁移、仓储
│   ├── lyrion-audio/            # 音频引擎、解码、输出、诊断
│   ├── lyrion-lyrics/           # LRC/plain 歌词解析与时间轴
│   └── lyrion-providers/        # 本地扫描、元数据、指纹
├── src-tauri/                   # Tauri 宿主：命令薄封装 + PlayerService + ScanManager
├── src/                         # Tauri 模式前端入口
│   ├── lib/ipc.ts               # 唯一 IPC 边界
│   ├── adapters/lyrion/         # player/library/settings 适配器 + foliaBoot
│   ├── stores/                  # 前端状态投影
│   └── app/                     # React 外壳
├── folia/                       # 复用的 Folia/Electron 前端 UI（Tauri 模式经适配层路由到 Rust）
├── docs/                       # 架构设计、IPC 契约、验收报告（见 docs/README.md）
└── assets/logo/                 # 品牌资源
```

## 🚀 快速开始

### 前置条件

- Windows 11 x64
- Rust 1.94.0（`rust-toolchain.toml` 固定，含 rustfmt + clippy + MSVC target）
- Visual Studio 2022 Build Tools（MSVC C/C++ 工具链）
- Node.js / npm
- WebView2 Runtime（Windows 11 自带）

### 安装与构建

```powershell
npm ci
npm run build
cargo build --workspace
```

### 运行

```powershell
# 开发模式（前端热更新 + Tauri 窗口）
npm run tauri dev

# 或仅启动前端
npm run dev
```

### 验证

```powershell
npm run typecheck
npm run test
npm run license:check
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node scripts/check-rust-licenses.mjs
```

## 📖 文档

完整文档索引见 **[docs/README.md](docs/README.md)**，涵盖架构、IPC 契约、状态机、技术决策与各阶段工程记录。

- [最终架构](docs/FINAL_ARCHITECTURE.md) — Rust/TS 边界、IPC 流程、数据流、资源生命周期
- [IPC 契约](docs/M2C_IPC_CONTRACT.md) — 命令、事件、DTO、错误码
- [状态机](docs/M2C_STATE_MACHINE.md) — RequestId / Epoch / Revision 契约
- [文档规范](docs/DOCUMENTATION_STANDARDS.md) — 编写与维护标准

## 🏗️ 架构约束

以下边界为项目不变量，必须始终成立：

- Rust 是单一权威状态来源。
- 前端仅通过 Tauri IPC（`src/lib/ipc.ts`）与 Rust 通信。
- 前端不直接访问 SQLite、文件系统、网络或凭据。
- 默认完全离线；无遥测；无自动更新。
- 启动时不打开音频设备，不连接在线 Provider。
- 音频回调不执行解码、文件/网络 I/O，不触碰数据库。
- 不引入未经批准的 Folia AGPL 代码、资产或实现。

## ⚖️ 许可证

[MIT](LICENSE) © 2026 SorenLorn。第三方许可证义务（含 Symphonia MPL-2.0 的声明/源码提供义务）由许可证门禁跟踪，完整传递合规为发布门禁。
