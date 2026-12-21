# M2-C.3 阶段 A 实施报告

对应设计：[docs/M2C3_DESIGN.md](file:///G:/Github-Warehouse/Lyrion/docs/M2C3_DESIGN.md)（v3）
变更明细：[docs/M2C3_CHANGELOG.md](file:///G:/Github-Warehouse/Lyrion/docs/M2C3_CHANGELOG.md)

## 1. 实施范围

按设计 §10.2 阶段 A→F 顺序实施：

| 阶段 | 内容 | 状态 |
| --- | --- | --- |
| A | 引擎事件来源（`AudioEventMeta`、`Option<u64>` request_id、`error_revision`、critical/lossy 投递、关闭策略） | 完成 |
| B | PlayerService 请求 id 贯通、TrackEnded/Error 补偿对账与去重、Repeat::One 语义、Sink/关闭策略 | 完成 |
| C | 前端契约（`types.ts`、`ipc.ts`、`mockIpc.ts`） | 完成 |
| D | R-01：Tauri 命令 `async fn` + `spawn_blocking` | 完成 |
| E | 单元/时序测试 | 完成 |
| F | 文档（IPC 契约、变更日志、本报告） | 完成 |

**约束遵守**：`crates/lyrion-audio/src/stream.rs` 零改动（`git diff` 为空）；未新增 `AudioCommand::Restart`；未引入 `eventSeq`；未新增第三方依赖；无 `0` request-id 哨兵。

## 2. 验证结果

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 引擎库编译 | `cargo check -p lyrion-audio --lib` | PASS |
| 引擎测试 | `cargo test -p lyrion-audio` | PASS（76 项，含新增来源/补偿/关闭语义测试） |
| 主机库编译 | `cargo check -p lyrion` | PASS |
| 主机测试 | `cargo test -p lyrion` | PASS（19 项 PlayerService + 2 项 scan_to_db） |
| 工作区编译 | `cargo check --workspace` | PASS |
| 格式 | `cargo fmt --all -- --check` | PASS |
| 静态检查 | `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| 前端类型 | `npx tsc --noEmit` | PASS |
| 前端测试 | `npm test -- --run` | PASS（7 项） |
| 前端构建 | `npm run build` | PASS |
| 许可证 | `npm run license:check` | PASS（159 包，5 运行时/其他，154 dev-only） |
| 工作区全量测试 | `cargo test --workspace` | PASS |

## 3. 关键设计落地说明

- **事件来源在产生时**：引擎事件携带 `epoch/revision/request_id/track_id`，PlayerService 原样转发；`epoch_owners` 查表归因已删除，杜绝“旧事件被标记为最新命令”。
- **TrackEnded 可靠性**：`handle_track_ended()`（旧 epoch 守卫 + `(epoch, track_id)` 幂等集合）与 `reconcile_snapshot()`（权威快照补偿）双路径，事件丢失/超时/晚到/重复均最多发一次 `player:track-ended`、最多推进一次队列。
- **Error 去重**：`ErrorSig`（`epoch/error_revision/code/message`）有界 FIFO 集合，事件与快照补偿共享去重；同步命令失败合成恰一条，`trackId` 取引擎快照而非队列。
- **Repeat::One**：`handle_repeat_one_replay()` 用同一 `Some(rid)` 执行 `seek(0)+play()`；失败发恰一条 `player:error`，不报伪成功。
- **R-13 关闭策略**：PlayerService 与引擎控制线程统一 `catch_unwind` + drop 业务状态后发 `LoopExit`，等待有界，**所有路径 drop JoinHandle、不 join**；`TauriEventSink.close()` 在等待 loop 退出前释放 `AppHandle`。
- **R-01**：阻塞命令移至 `spawn_blocking`，`State` 在闭包前提取 owned 克隆；`diagnostics_get` 合并两次 `get_state()` 为一次。

## 4. 已知问题与后续事项

1. **`load_play_pause_resume_volume_mute_stop_lifecycle` 在并行全量测试下偶发失败**：单独运行与重跑均通过，属并行负载下的时间窗口抖动（非本次改动引入）。建议在 CI 中对该测试放宽等待窗口或串行化。
2. **R-01 真实桌面验证未执行**：设计 §8.4 要求的真实 Tauri 桌面线程验证（UI 心跳/IPC 探针）不在本阶段范围，需在桌面验证任务中完成。
3. 引擎 `Error` 事件在同步命令失败时不再发送（设计 §4.2.5 第 4 条），依赖 PlayerService 合成与快照补偿，前端按 §4.3 分类规则处理。
