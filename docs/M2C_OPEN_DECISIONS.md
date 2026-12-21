# Lyrion M2-C — 开放决策（OPEN_DECISIONS）

> 阶段：M2-C 架构设计（待负责人决策，不自行解决）
> 依据：`M2C_ARCHITECTURE_DESIGN.md`、`M2C_IPC_CONTRACT.md`、`M2C_STATE_MACHINE.md` 的审查与设计结论
> 状态标记：**P0** = 阻塞 M2-C 编码启动；**P1** = 编码前应解决（不解决可编码但需在报告中标注风险）；**P2** = 可推迟到 M2-C 之后

---

## 1. P0 — 阻塞项（编码启动前必须确认）

### O-M2C-01：PlayerService 事件循环模型确认

- **问题**：架构设计建议 PlayerService 采用独立事件循环线程（`lyrion-player-loop`），队列状态在线程内无锁维护；替代方案是 `Mutex` 保护队列 + Tauri 异步运行时直接调用。
- **影响**：影响并发正确性与可测试性。事件循环方案与引擎"控制线程串行"模式一致，队列操作天然串行；`Mutex` 方案实现简单但需额外设计锁粒度，存在"校验→变更→引擎命令"交错风险。
- **建议**：采用事件循环方案（本设计已按此展开）。
- **需要确认**：是否批准该线程模型。

### O-M2C-02：`player_play` 的"播放/恢复"语义

- **问题**：引擎 `play()` 同时覆盖 `Ready→Playing` 与 `Paused→Playing`（Paused 恢复时若预缓冲不足会进入 `buffering` 静音填充）。前端"播放"按钮在两种状态下行为不同，契约中 `player_play` 统一为一种语义。
- **影响**：前端按钮状态机与错误提示（`Idle/Stopped/Ended/Error` 时 `player_play` 返回 `VALIDATION`）。
- **建议**：保留单一 `player_play`，由前端根据当前 `status` 决定是否可点；不新增 `player_resume` 命令（避免语义重叠）。
- **需要确认**：是否接受"单一 play 命令 + 前端按状态控制可用性"。

### O-M2C-03：`TrackEnded` 的自动续播策略

- **问题**：引擎只发 `TrackEnded`，不负责"下一首"。PlayerService 收到后需决策：自动 `next`（`Repeat::All/One` 或队列有下一首）还是停止暴露 `Ended`。
- **影响**：`Repeat::One` 重播、`Repeat::Off` 到队尾停止、`Repeat::All` 循环的行为边界。
- **建议**：`Repeat::Off` 到队尾 → 暴露 `Ended` 并停止；`Repeat::All` 或队列有下一首 → 自动 `next`（用户无感续播）；`Repeat::One` → 自动重播当前曲。
- **需要确认**：是否接受该自动续播策略（含"无感续播"体验）。

---

## 2. P1 — 编码前应解决

### O-M2C-04：输出设备列举接口缺失

- **问题**：引擎有 `set_output_device` 但**没有** `list_output_devices`；`player_set_output_device` 需要候选设备列表，前端设备选择器在 M2-C 无数据源。
- **影响**：M2-C 中设备切换功能无法完整落地（只能手动输入设备 ID，体验不可用）。
- **建议**：在 M2-C 实施阶段为 `lyrion-audio` 增加设备列举能力（CPAL 枚举，非实时路径，不触碰回调），并新增 `player_list_output_devices` 命令（返回 `Vec<OutputDevice>`）。**此为对引擎的小范围功能补充，不改变既有实时安全边界**。
- **需要确认**：是否批准在 M2-C 中补充设备列举（涉及引擎新增公开 API，但非回调路径改动）。

### O-M2C-05：队列持久化范围

- **问题**：`PlaybackSettings` 已有 `restore_queue_on_startup` 设置，但 DB 无队列表，M2-C 队列为内存态，重启丢失。
- **影响**：设置项预期与实现不符；`restore_queue_on_startup` 在 M2-C 无法生效。
- **建议**：M2-C **明确不实现**队列持久化，将 `restore_queue_on_startup` 标记为"未生效"（设置保留、UI 不承诺）；队列持久化（含队列表 schema）列入后续阶段单独设计。
- **需要确认**：是否接受 M2-C 队列不持久化，并在文档中标注。

### O-M2C-06：Shuffle 算法

- **问题**：`player_set_shuffle` 开启时对队列的重排策略：一次性固定乱序序列 vs 每次 `Next` 重新随机。
- **影响**：听感差异与可预测性。固定序列避免跳变感、可预测；每次重随机更"乱"但可能连续重复。
- **建议**：M2-C 采用**一次性固定乱序序列**（开启时重排，保留当前曲为当前，Next/Previous 在该序列上移动）。
- **需要确认**：是否接受该策略。

### O-M2C-07：暂停/停止时 `player:progress` 事件是否停发

- **问题**：引擎 `periodic_tick` 仅在 `Playing` 状态发 `PositionTick`（暂停/停止时位置冻结、无 tick）。契约文档 §3.2 提到"暂停时停发 progress 事件"作为可选优化。
- **影响**：前端若依赖"progress 事件持续到达"做插值，暂停时事件停止可能导致插值逻辑需适配。
- **建议**：**遵循引擎现状**——暂停/停止/缓冲时不发 `player:progress`（位置已冻结，无需事件）；前端插值自然停止，不做额外事件。契约中明确该行为。
- **需要确认**：是否接受"非 Playing 状态无 progress 事件"。

### O-M2C-08：`player_load` 失败时对既有队列/状态的影响

- **问题**：加载失败（文件缺失/格式不支持）时，若此前有播放，队列与状态如何处置。
- **影响**：避免"加载失败导致整体不可用"。
- **建议**：加载失败**不破坏现有队列与播放状态**：若此前正在播放，保持原状并返回错误快照；`currentIndex` 不因失败而移动。前端提示后可重试或选择其他曲目。
- **需要确认**：是否接受该失败隔离策略。

### O-M2C-09：`player_next/player_previous` 的加载失败处理

- **问题**：队列推进后新曲加载失败（文件被删/损坏）时，已推进的 `currentIndex` 是否回退。
- **影响**：避免"队列已推进但播放失败"的困惑状态。
- **建议**：**队列保持推进**（`currentIndex` 不回退），状态进入 `Error`，前端提示"下一首加载失败"并提供 `previous` 或重试入口；不自动回退避免与用户操作预期冲突。
- **需要确认**：是否接受该策略。

---

## 3. P2 — 可推迟到 M2-C 之后

### O-M2C-10：队列编辑能力

- **问题**：插入/删除/清空队列项（`player_insert_queue`、`player_remove_queue_item`、`player_clear_queue`）在 M2-C 契约中未列入。
- **影响**：M2-C 队列为"加载即定序"，用户无法编辑。
- **建议**：推迟到后续阶段，与队列持久化一并设计（涉及队列编辑与持久化的原子性）。
- **需要确认**：确认推迟。

### O-M2C-11：播放历史

- **问题**：播放历史记录（最近播放曲目）未设计。
- **影响**：无历史功能。
- **建议**：推迟。历史表与统计功能单独设计。
- **需要确认**：确认推迟。

### O-M2C-12：歌词联动

- **问题**：`lyrion-lyrics` crate 存在但未接入播放；歌词随播放进度联动未设计。
- **影响**：M2-C 无歌词功能。
- **建议**：推迟到后续阶段（涉及歌词解析与时间轴同步，独立于播放控制）。
- **需要确认**：确认推迟。

### O-M2C-13：`app_bootstrap` 中 player 状态的初始值

- **问题**：M2-C 后 `app_bootstrap` 返回真实引擎快照；首次启动（引擎未加载任何曲目）为 `Idle`，但若用户重启应用，引擎是否尝试恢复上次播放状态未定义。
- **影响**：重启后是否自动恢复播放/队列。
- **建议**：M2-C 重启后一律从 `Idle` 开始（引擎不自动恢复），恢复播放/队列的"会话恢复"能力列入后续阶段（与队列持久化联动）。
- **需要确认**：是否接受"重启后从 Idle 开始，不做会话恢复"。

### O-M2C-14：`PlayerStateView` DTO 的契约评审

- **问题**：`PlayerStateView = { playback, queue }` 为 M2-C 新增纯组合 DTO，需加入 `lyrion-core`。
- **影响**：契约版本与 DTO 定义。
- **建议**：按既有契约评审流程新增（纯组合、无业务逻辑、字段均为既有类型），不改变既有字段。
- **需要确认**：是否批准新增该 DTO。

---

## 4. 审查中发现、需负责人知悉的事项

1. **M2-B.1 回调核心无阻塞问题**：`stream.rs` 的 `CallbackState` 退休/溢出/暂存路径均满足实时约束（无分配、无释放、无阻塞），M2-C 设计不触碰该路径，**无需修改**。
2. **`get_track_detail` 挂载确认**：M2-C 加载播放需按 `track_id` 取 `file_path`；审查确认 `repo_provider.rs` 存在 `get_track_detail` 实现，实施时需确认其已挂到 `Db` 公开面（若未暴露属小范围补齐，不涉及 schema 变更）。
3. **引擎命令 ack 语义**：`player_load` 的 ack 表示"加载已启动"而非"解码完成"，解码完成经 `player:state` 事件异步到达；此语义已写入契约与状态机，前端需按 `requestId/epoch` 判定事件新鲜度。
4. **无新增依赖**：M2-C 全部使用既有 crate（`tauri`、`lyrion-audio`、`lyrion-core`、`lyrion-db`、`crossbeam-channel`），无新增依赖，符合 M1/M2 批准约束。
5. **无新增错误码**：M2-C 复用既有 `ApiErrorCode`（含完整 `Audio*` 族），不新增错误码。

---

## 5. 决策汇总表

| 编号 | 优先级 | 主题 | 建议 | 状态 |
| --- | --- | --- | --- | --- |
| O-M2C-01 | P0 | PlayerService 事件循环模型 | 独立事件循环线程 | **已执行** |
| O-M2C-02 | P0 | player_play 播放/恢复语义 | 单一 play + 前端按状态控制 | **已执行** |
| O-M2C-03 | P0 | TrackEnded 自动续播策略 | 按 repeat 自动 next/重播/停止 | **已执行** |
| O-M2C-04 | P1 | 输出设备列举 | **已解决：复用 M2-A POC `list_output_devices`，未新增引擎 API** |
| O-M2C-05 | P1 | 队列持久化 | M2-C 不持久化，标注未生效 | **已执行** |
| O-M2C-06 | P1 | Shuffle 算法 | 一次性固定乱序序列 | **已执行** |
| O-M2C-07 | P1 | 暂停时 progress 事件 | 遵循引擎，非 Playing 不发 | **已执行** |
| O-M2C-08 | P1 | 加载失败隔离 | 不破坏既有队列/播放状态 | **已执行（M2-C.1 细化：解析/校验失败不改队列；引擎加载失败时队列指向尝试曲目以与 Error 快照一致）** |
| O-M2C-09 | P1 | Next 加载失败处理 | 队列保持推进，进入 Error | **已执行** |
| O-M2C-10 | P2 | 队列编辑 | 推迟 | 待确认 |
| O-M2C-11 | P2 | 播放历史 | 推迟 | 待确认 |
| O-M2C-12 | P2 | 歌词联动 | 推迟 | 待确认 |
| O-M2C-13 | P2 | 重启会话恢复 | 重启从 Idle 开始，不恢复 | **已执行** |
| O-M2C-14 | P2 | PlayerStateView DTO | 契约评审后新增 | **已执行** |

**结论**：P0 三项确认后，M2-C 具备编码启动条件；P1 项若在编码前未确认，可按"建议方案"实施并在 M2-C 报告中标注风险；P2 项不影响 M2-C 范围。

## 6. M2-C 实施后的决策状态更新

M2-C 已按上述建议方案实施完成（见 `M2C_REPORT.md`）。P0 三项与 P1 各项均已按建议落地，P2 中 O-M2C-13（重启从 Idle 开始）与 O-M2C-14（PlayerStateView DTO）已随实施完成。O-M2C-10/11/12 维持推迟。O-M2C-04 通过复用 M2-A POC 既有 `list_output_devices` 解决，未新增引擎 API。

## 7. M2-C.1 缺陷修复后的决策/实现更新

1. **队列加载入口（新增）**：新增 `player_set_queue` 命令作为多曲目队列的正式入口；`player_next`/`player_previous`/`TrackEnded` 自动续播已接入真实队列。`player_load` 加载队列外单曲时替换为单曲队列（`context.type="single"`），保证队列快照与当前播放曲目一致。
2. **O-M2C-06（Shuffle）**：修复 `set_shuffle` 把播放位置写回 `currentIndex` 的索引错位；`currentIndex` 始终为 `items` 原始索引，切换 Shuffle 保持当前曲目身份，关闭恢复原顺序。
3. **RequestId/事件归因**：改用“同步命令事件归属 + `epoch → requestId` 表”的归因机制，不再用全局最新 `requestId` 标记旧事件。详见 `M2C_IPC_CONTRACT.md` §4。
4. **音量/静音持久化**：确认契约承诺后已补齐 `save_settings` 持久化；持久化失败时回滚引擎状态并返回错误，保证内存与已持久化设置一致。
5. **退出流程**：`PlayerServiceHandle::dispatch` 改为有界发送（500 ms），`shutdown` 使用共享退出标志 + 非阻塞引导 + 6 s 有界等待 + 完成信号后 join，再调用 `AudioEngine::shutdown`；命令通道满载时不再无限等待。
6. **O-M2C-08 细化**：曲目解析/校验失败（`NOT_FOUND`/`CONFLICT`）不修改队列与既有状态；引擎级加载失败（文件缺失/设备错误）时引擎进入 `Error` 并保留尝试曲目的 `trackId`，队列已指向该曲目以保持快照一致。
7. **前端事件订阅**：新增统一 `ipc.subscribePlayerEvents(handlers)`（覆盖 6 类 `player:*` 事件，返回取消订阅函数）与 `isStalePlaybackEvent` 新鲜度辅助函数。

P2 中 O-M2C-10（队列编辑）、O-M2C-11（播放历史）、O-M2C-12（歌词联动）仍未实现，维持推迟；未启动 M2-D。
