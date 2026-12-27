# Lyrion — FINAL CLOSURE 基线记录

> 日期：2026-12-27
> 任务：最终集成、遗留问题关闭、独立验收与项目正式完成

## 1. Git 基线

| 项 | 值 |
| :--- | :--- |
| 分支 | `main` |
| HEAD | `94d9d8a195bccad33606bf4de506b44bd7884a1b` |
| 最近提交 | `94d9d8a docs: upgrade README to mature open-source presentation` |
| 与 `origin/main` 同步 | 一致（0 ahead / 0 behind） |
| 工作区 | 干净（无未提交修改、无未跟踪文件） |
| 外部写入者 | 未发现 |

## 2. 上一轮已完成（历史基线，需回归验证）

- Rust 歌词 LRC/plain 解析核心（`crates/lyrion-lyrics`，6 项单测）。
- providers 8 个零使用依赖清理。
- 输出设备持久化及失败回滚（含回滚测试）。
- 引擎 underrun 诊断真实接入。
- 前端权威快照单调规则（T-03 已修复）。
- 歌词解析整数溢出修复（P3-1）。
- 质量门禁历史基线：`cargo fmt/clippy/test`、`tsc`、`vitest`（163 tests）、`npm run build`。

## 3. 未关闭问题清单（本轮处理范围）

### T 类：状态权威边界
- **T-01**：双状态源去重（`playerStore.ts` + `playerAdapter.ts` 各自订阅 `player:*` 事件）。
- **T-02**：TypeScript 重算 `currentIndex`（`lyrionPlaybackRuntime.ts` `pickCurrentTrack` 用 `findIndex`）。

### F 类：Tauri 功能链与运行时隔离
- **F-01**：Tauri 模式歌词 IPC 未完整接线（`lyrion-lyrics` 核心已实现，无 Tauri 命令、无前端 adapter）。
- **F-02**：在线 Provider IPC 未完整接线（`lyrion-providers` 仅 `local`，无在线 Provider Rust 实现）。
- **F-03**：Web/Tauri 运行时隔离（`isElectronWindow` 真值化、Navidrome/online 路由、歌单 Dexie 直读）。

### R 类：产品功能补齐
- **R-02**：播放历史写入（`playback_history` 有表有读无写）。
- **R-03**：歌单写入（`playlists`/`playlist_tracks` 有表只读）。
- **R-04**：队列/会话持久化（无 queue 表，重启空队列）。

## 4. 能力清单现状（`src/adapters/lyrion/capabilities.ts`）

- `lyrics.read`：**unsupported**（核心已实现，IPC 未接线）→ 本轮 F-01 实施。
- `online.providers`：**unsupported**（仅本地 Provider）→ 本轮 F-02 决策。
- `library.scan`：标记 **unsupported** 但 scan 命令已实现（**过时**，需更正）。
- `library.queue_edit`：标记 **unsupported** 但 F5-1 队列编辑已实现（**过时**，需更正）。
- `library.playlist_write`：**unsupported**（只读）→ 本轮 R-03 决策。
- `library_get_history`：已注册但无写入方 → 本轮 R-02 决策。

## 5. 本轮实施范围

1. **Phase A**：T-01/T-02 状态权威收尾（评估 + 可行修复 + 测试）。
2. **Phase B**：F-01 歌词 IPC 完整接线（Rust 命令 + DTO + 前端 adapter + 测试）。
3. **Phase C**：F-02 在线 Provider 评估与决策（不扩大为新平台开发）。
4. **Phase D**：F-03 Web/Tauri 运行时隔离（目标守卫）。
5. **Phase E**：R-02/R-03/R-04 决策处理。
6. **Phase F**：跨层集成回归。
7. **Phase G**：独立最终复审。
8. **Phase H**：文档更新与正式冻结。

## 6. 保护措施

- 不覆盖已有工作；不重置工作区；不执行 `git clean`。
- 不为了 Rust 占比重写 UI；不破坏 Folia Web 兼容性。
- 不引入没有必要的新依赖；不降低测试标准。
- 发现基线与上一轮交付不一致时先查明原因，不直接继续。
