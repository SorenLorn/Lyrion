# Lyrion M2-C 实施报告

> 阶段：M2-C Host 播放集成（已实施）
> 依据：`M2C_ARCHITECTURE_DESIGN.md`、`M2C_IPC_CONTRACT.md`、`M2C_STATE_MACHINE.md`、`M2C_OPEN_DECISIONS.md`
> 仓库：SorenLorn/Lyrion（本地 `G:\Github-Warehouse\Lyrion`）

---

## 1. 实施概述

按 M2-C 设计文档完成 Host 播放集成：新增 **PlayerService 层**（独立事件循环线程）作为 Rust 播放控制层，接入既有 M2-B/M2-B.1 `AudioEngine`，注册 15 个 `player_*` Command，产出 6 类 `player:*` 事件，前端 IPC 桥接同步扩展。未改动 M2-B.1 回调核心（`stream.rs` 实时路径零改动），未新增未经批准的依赖（`crossbeam-channel` 为工作区既有依赖，仅在 `src-tauri` 显式引用）。

## 2. 修改文件清单

| 文件 | 变更 | 说明 |
| --- | --- | --- |
| `crates/lyrion-core/src/types.rs` | 新增 | `PlayerStateView` 纯组合 DTO（`playback` + `queue`） |
| `src-tauri/src/player/mod.rs` | 新建 | PlayerService 模块入口，导出 `PlayerService`/`PlayerServiceHandle` |
| `src-tauri/src/player/queue.rs` | 新建 | 内存队列模型（顺序/乱序/repeat/revision）+ 6 个单元测试 |
| `src-tauri/src/player/service.rs` | 新建 | PlayerService 事件循环、命令编排、引擎事件翻译 |
| `src-tauri/src/lib.rs` | 修改 | `AppState` 持有 `PlayerService`；注册 15 个命令；`app_bootstrap`/`diagnostics_get` 接入真实状态；`Drop` 关闭 PlayerService |
| `src-tauri/Cargo.toml` | 修改 | 显式引用工作区既有 `crossbeam-channel` |
| `src/lib/types.ts` | 修改 | 新增 `PlayerStateView` 类型 |
| `src/lib/ipc.ts` | 修改 | `IpcBridge` 扩展 15 个 player 方法 + `realBridge`/`ipc` 实现 |
| `src/test/mockIpc.ts` | 修改 | mock 扩展 player 命令支持，供前端契约测试 |

## 3. 与设计文档的对应关系

| 设计项 | 实现位置 | 对应文档 |
| --- | --- | --- |
| PlayerService 事件循环线程（`lyrion-player-loop`） | `service.rs::PlayerService::start` | ARCHITECTURE §4.1 |
| 队列模型（顺序/乱序/repeat/revision） | `queue.rs::QueueModel` | ARCHITECTURE §4.4 |
| 命令编排（IPC → 引擎命令 + 队列操作） | `service.rs::handle_command` | ARCHITECTURE §3.2 |
| 曲目解析（track_id → file_path，经 Db） | `service.rs::load_track`（`ProviderRepository::get_track_detail`） | ARCHITECTURE §3.2 |
| 事件翻译（AudioEvent → player:*） | `service.rs::on_engine_event` | ARCHITECTURE §3.2 / IPC §3 |
| request_id 单调递增 | `service.rs::next_request_id` + `with_request_id` | IPC §4 |
| TrackEnded 自动续播 | `service.rs::auto_advance_after_ended` | STATE_MACHINE §4 / O-M2C-03 |
| 加载失败隔离（不破坏既有队列/状态） | `load_track` 失败直接返回错误，队列不变 | O-M2C-08 |
| Next 失败队列保持推进 | `advance`/`load_index` 先推进再加载 | O-M2C-09 |
| Shuffle 固定乱序序列 | `queue.rs::build_order`（Fisher-Yates，std 无新依赖） | O-M2C-06 |
| 输出设备列举 | 复用 `lyrion_audio::output::list_output_devices`（M2-A POC 既有） | O-M2C-04（复用，未新增引擎 API） |
| Command 薄封装（校验→调用→映射） | `lib.rs` 各 `player_*` command | ARCHITECTURE §1.3 |
| 前端单一 IPC 边界 | `ipc.ts` 扩展，组件不直接 invoke | IPC §5 |

## 4. 测试命令与真实执行结果

| 测试 | 命令 | 结果 |
| --- | --- | --- |
| Rust 库测试（PlayerService/队列） | `cargo test -p lyrion --lib` | **7 passed; 0 failed** |
| 前端类型检查 | `npx tsc --noEmit` | **OK（通过）** |
| 前端单元测试 | `npm test -- --run` | **2 files passed; 4 tests passed** |
| 全工作区编译 | `cargo check --workspace` | **EXIT=0（通过）** |
| 全工作区测试 | `cargo test --workspace` | 见 §7（后台执行结果） |

Rust 测试覆盖：队列空/顺序 next-previous/repeat All 循环/repeat One 停留/shuffle 保持当前且为排列/快照反映状态，共 6 个队列测试 + 1 个既有 `data_dir` 测试。

## 5. 未通过项与风险

- **无编译失败、无测试失败**（已修复过程中出现的 3 轮编译错误与 1 个测试断言笔误，均记录在案）。
- **风险 1（已知，设计内）**：队列为内存态，重启丢失；`restore_queue_on_startup` 设置在 M2-C 未生效（O-M2C-05，按设计标注）。
- **风险 2（已知，设计内）**：引擎命令 ack 最长 5 s，PlayerService 等待期间不处理新命令，快速连点时命令在通道排队（O-M2C-01 设计取舍）。
- **风险 3**：`player_list_output_devices` 复用 M2-A POC 的 `list_output_devices`，其 `PocError` 映射为 `AUDIO_DEVICE_UNAVAILABLE`；M2-A POC 的设备枚举已验证，正式引擎未额外封装，符合"复用既有、不新增引擎 API"的决策。
- **未验证项**：真实硬件播放、设备切换、长时间播放、音频回调实时性在 M2-C 集成后的端到端表现，延续 M2-B.1 的 NOT VERIFIED 标记，需在真实设备上验证（不在 M2-C 单元测试范围）。

## 6. 对后续任务的影响

- **不阻塞 M2-D**：PlayerService 已提供稳定的播放控制面，M2-D（前端播放 UI）可直接消费 `player:*` 事件与 `player_*` 命令。
- **不阻塞 Opus POC（O-31）**：M2-C 未触碰解码层，Opus 引入仍按 O-31 独立推进。
- **队列持久化**：`set_items` 已实现但标注 `#[allow(dead_code)]`，供后续"加载队列上下文"命令使用，不影响当前范围。
- **Navidrome/HTTP Range**：未涉及，保持 M2-C 范围边界。

## 7. 全工作区测试结果

`cargo test --workspace` 全量执行，**所有 crate 测试通过，无失败**：

- `lyrion`（src-tauri）：7 passed（含 6 个队列测试 + 1 个既有 data_dir 测试）
- `lyrion-audio`：64 passed（M2-B/M2-B.1 引擎测试，回调安全回归无破坏）
- `lyrion-core` / `lyrion-db` / `lyrion-lyrics` / `lyrion-providers`：全部 passed

无 FAILED 项。全工作区编译 `cargo check --workspace` 通过（EXIT=0）。

## 8. 结论

M2-C Host 播放集成已按设计完成实施：PlayerService 层、15 个命令、6 类事件、前端桥接全部落地，编译与单元测试通过。架构设计、IPC 契约、状态机与开放决策文档与实现一致。**M2-C 实施完成，等待负责人验收。**
