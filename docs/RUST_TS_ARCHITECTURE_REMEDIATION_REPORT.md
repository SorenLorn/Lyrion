# Lyrion — Rust/TypeScript 架构边界整改报告

> 日期：2026-12-27
> 仓库：`G:\Github-Warehouse\Lyrion`
> 关联：[RUST_TS_ARCHITECTURE_BOUNDARY_FINAL_AUDIT.md](RUST_TS_ARCHITECTURE_BOUNDARY_FINAL_AUDIT.md)、[FINAL_ARCHITECTURE.md](FINAL_ARCHITECTURE.md)

## 摘要

本轮针对架构审计确认的 P1/P2 问题实施修复，并补齐必要的 Rust 核心能力。**未改变任何与本任务无关的产品行为**；涉及公开行为或启动流程的项以决策记录保留，未擅自实施。所有 Rust 与前端质量门禁通过。

## 1. 修改前后基线

| 项 | 值 |
| :--- | :--- |
| 修改前 HEAD | `a8441e531348904543002bb9a7988381ff4e9d6e` |
| 工作区保护 | 36 个变更文件已 SHA256 快照，未覆盖 |
| 修改范围 | 仅本任务相关文件（见 §2），未触碰 F5-1 未提交修改、动画引擎、Folia 无关代码 |

## 2. 实际修改文件

| 文件 | 修改内容 |
| :--- | :--- |
| `crates/lyrion-lyrics/src/lib.rs` | 从 3 行空壳实现为完整 LRC/plain 解析与时间轴核心（含 6 项单元测试） |
| `crates/lyrion-providers/Cargo.toml` | 移除 8 个源码零使用的依赖（reqwest/tokio/keyring/md-5/url/async-trait/futures-util/bytes） |
| `crates/lyrion-audio/src/engine.rs` | `AudioDiagnostics` 增加 `Default` 派生（便于测试替身构造） |
| `src-tauri/src/player/service.rs` | `EngineControl` 增加 `diagnostics()`；`PlayerCommand::GetDiagnostics`；`PlayerServiceHandle::diagnostics()`；`SetOutputDevice` 持久化 + 失败回滚；`persist_audio_settings` 增加输出设备参数 |
| `src-tauri/src/lib.rs` | `diagnostics_get` 读取真实 `underrun_frames`（原硬编码 0） |
| `src/adapters/lyrion/playerAdapter.ts` | `applyPlaybackSnapshot` 仅接受严格更新的 `(epoch, revision)`，移除同上下文覆盖分支与无引用的 `playbackEqual` |
| `docs/RUST_TS_ARCHITECTURE_BOUNDARY_FINAL_AUDIT.md` | 新增（审计文档） |
| `docs/RUST_TS_ARCHITECTURE_REMEDIATION_REPORT.md` | 新增（本报告） |
| `docs/FINAL_ARCHITECTURE.md` | 新增（最终架构文档） |

## 3. 每项问题的修复结果

| 问题 ID | 级别 | 修复结果 |
| :--- | :--- | :--- |
| R-01 歌词空壳 | P1 | **已修复核心**：实现 LRC 解析/时间轴/偏移/多时间戳/元数据标签，6 项单测通过。歌词 IPC 与前端接入见决策记录 |
| R-05 输出设备不持久化 | P1 | **已修复**：切换后持久化到设置，持久化失败回滚引擎设备，与音量/静音一致 |
| R-06 diagnostics 半真半假 | P1 | **已修复**：`diagnostics_get` 返回引擎真实 `underrun_frames` |
| R-07 providers 冗余依赖 | P2 | **已修复**：移除 8 个未使用依赖，`cargo check` 通过 |
| T-03 同 revision 覆盖快照 | P1 | **已修复**：仅接受严格更新上下文，33 项相关测试通过 |
| R-02/R-03/R-04/T-01/T-02/F-01 | P1 | **决策记录保留**（见 §6），未擅自实施 |

## 4. 新增 / 修改的 Rust 能力

- **新增**：`lyrion-lyrics` 的 `parse_lrc` / `parse_plain` / `LyricTimeline::line_at` / `line_index_at` / `is_timed`，及 `LyricParseError`。
- **新增**：`EngineControl::diagnostics()`、`PlayerCommand::GetDiagnostics`、`PlayerServiceHandle::diagnostics()`，打通引擎诊断到 IPC 宿主。
- **修改**：`persist_audio_settings` 支持输出设备持久化；`SetOutputDevice` 增加失败回滚。
- **无新增 IPC 命令**：诊断为宿主内部读取（`diagnostics_get` 复用），未新增面向前端的命令。

## 5. 删除的旧实现

- 删除 `playerAdapter.ts` 中同上下文覆盖分支及其无引用的 `playbackEqual` 函数。
- 删除 `lyrion-providers/Cargo.toml` 中 8 个未使用依赖声明。
- 未删除任何 Folia 功能代码或仍在使用的兼容实现。

## 6. 保留的 TS 功能及理由

- **`playerStore`（M1 外壳状态）**：与 `playerAdapter` 双订阅为 P1（T-01），但修复涉及启动/渲染流程与公开行为，按任务要求先形成决策记录，未擅自改动。
- **`projectPlaybackPositionSeconds` 本地插值**：以权威 `atUnixMs` 为锚的纯展示插值，非状态所有权，合规，保留。
- **Folia 歌词/在线 Provider TS 实现**：完整迁移到 Rust 属大型功能，歌词解析核心已补齐，完整 IPC 迁移见决策记录，未删除（删除会破坏 Web 模式兼容）。
- **folia 旧业务服务**：Web 模式兼容所需，Tauri 模式关键路径已守卫，保留。
- **Tauri 下未关闭的旧业务路径（F-01/F-02/F-03 缺口）**：Navidrome 路由、online/外部播放与预取、`isElectronWindow` 真值化、歌单 Dexie 直读、同步/元数据补全等，属"Tauri 模式下旧业务路径未按 Lyrion 关闭"的系统性问题，加守卫或 IPC 化涉及启动流程与公开行为变更，按任务要求形成决策记录，本轮未实施。

## 7. 测试结果

| 门禁 | 结果 |
| :--- | :--- |
| `cargo fmt --all -- --check` | PASS（exit 0） |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | PASS（exit 0） |
| `cargo test --workspace` | PASS（全 crate，含 src-tauri 97、lyrion-audio 76、lyrion-lyrics 6 等，0 failed） |
| `cargo check -p lyrion-providers` | PASS |
| `npx tsc --noEmit` | PASS（exit 0） |
| `npm test`（vitest） | PASS（26 files / 163 tests，0 failed） |
| `npm run build`（生产构建） | PASS（exit 0） |

> 口径说明：上表 `npm test` 为全量 `vitest run`（26 files / 163 tests）；§10 独立复审中的「22 文件 / 144 测试」为针对 `src/adapters/lyrion` 与 `src/stores/playbackFreshness.test.ts` 的定向子集运行，两者范围不同，均为真实执行结果。

## 8. 未解决问题

见审计文档 §8 决策记录：播放历史写入、歌单写入、队列/会话持久化、双状态源去重、TS 重算 currentIndex、完整歌词/在线 Provider IPC 迁移。均为需决策的大型功能或启动流程变更，不构成阻断性架构缺陷。

**2026-12-26 Folia 独立审计终报补充的未解决问题**（详见审计文档 §5 Folia 部分）：

- **Navidrome 路由未拦截（P1）**：`useLibraryPlaybackController.ts:1067` 无 `isLyrionPlaybackActive` 早退，Tauri 下 `<audio>` 直连 navidrome + 联网预取绕过 Rust 播放器。
- **`isElectronWindow` 被 facade 真值化（P1）**：`App.tsx:287` 以 `Boolean(window.electron)` 判定，Tauri 下 Electron-only 路径被激活，仅靠可选链降级；`useElectronWindowPlaybackHandoff` 存在可写队列隐患。
- **online/外部播放路由未关闭（P1）**：`useExternalPlaybackBridge` 无条件挂载，`prefetchService`/`onlinePlayback`/`localLyricsMatch`/`navidromeLyricMatch` 在线匹配无守卫。
- **歌单/Dexie 直读（P1）**：`foliaPlaylistService/Storage` 直读 `appDatabase.local_music`，Lyrion 下不写 Dexie → 歌单本地曲目为空/陈旧。
- **同步/元数据补全未关闭（P2）**：`initializeSyncCoordinator`、`fillAllMissingLocalMetadata` 无 `isLyrion` 守卫。
- **已知未验证项**：未对 online/Navidrome 做完整端到端调用链追踪；未构建验证 `tauri.folia.conf.json` CSP 合并与 `isElectronWindow` 激活后的实际运行表现（只读约束）。

上述均为 P1/P2 级、需统一架构决策的启动流程/守卫改动，不构成阻断性 P0 缺陷。

## 9. 已知风险

- 歌词 IPC 与前端接入未完成前，Tauri 模式歌词业务仍由 TS 执行（F-01 残余）；歌词解析核心已就绪，接入时需保证前端不再自行解析。
- Tauri 模式下 Navidrome/online/外部播放、歌单 Dexie、同步等旧业务路径未完全关闭（F-01/F-02/F-03 缺口），存在绕过 Rust 或数据陈旧风险，需统一决策加守卫/IPC 化。
- `shutdown` 采用超时 detach 策略（R-11），"已 shutdown"不等于线程已终止，为刻意设计。
- 真实 Windows Tauri 桌面运行时端到端验收此前为 NOT VERIFIED，本轮修改未改变该状态。

## 10. 独立复审结果

**复审方式**：独立只读复审代理，直接阅读实际 git diff、源码调用链，并实跑质量门禁（未修改任何文件）。基线 HEAD `a8441e5`，5 项整改相关文件均在变更范围内。

**逐项验证结果**：

| 整改项 | 复审结论 | 关键证据 |
| :--- | :--- | :--- |
| 1. 歌词核心重写 | ✅ 通过 | 旧态确为 3 行空壳；`parse_lrc`/`parse_plain`/`line_at`/`line_index_at` 真实完整；边界条件（`[00:xx]` 拒绝、负值拒绝、多时间戳、offset 语义）正确；`cargo test -p lyrion-lyrics` 6/6 通过 |
| 2. providers 依赖清理 | ✅ 通过 | diff 确认移除 8 个依赖，Cargo.lock 同步删除传递依赖；全量 grep 确认零使用；`cargo check -p lyrion-providers` 通过 |
| 3. 输出设备持久化 | ✅ 通过（有覆盖缺口） | `persist_audio_settings` 空/非空语义正确；SetOutputDevice 持久化失败真实回滚引擎设备，与音量/静音模式一致；设备回滚无专门测试（P3-2） |
| 4. 诊断真实接入 | ✅ 通过 | `diagnostics()` 真实读 `shared.underrun_frames`（AtomicU64，回调自增）；接线完整；失败降级为 0 属合理降级 |
| 5. 前端权威快照单调规则 | ✅ 通过 | 仅接受严格更新的 (epoch, revision)；陈旧覆盖确被阻止；正常更新路径未破坏（引擎 revision 单调递增、初始加载不走规则、进度 tick 独立路径）；vitest 22 文件/144 测试全过 |

**核心结论确认**："Rust 掌握核心控制权、TS 无核心旁路"——**确认**（带一处已声明残余）。播放状态/队列/扫描/SQLite 权威仍在 Rust，本批未引入任何 TS 核心旁路；诊断改为真实读引擎；前端单调规则封堵了一处真实的陈旧覆盖旁路。歌词解析权威能力已落地 Rust（lyrion-lyrics），但尚未接线（src-tauri 零引用），歌词业务实际仍由 TS 执行，为已声明的 F-01 残余，不构成本批整改的虚假声明。

**新发现问题（P3，不阻断）**：

- **P3-1 歌词解析整数溢出**：`parse_timestamp`（`crates/lyrion-lyrics/src/lib.rs:190`）`minutes * 60_000` 对荒谬输入（如 `[999999999999999:00.00]`）会 i64 溢出。LRC 属不可信输入，**已修复**：改用 `checked_mul`。
- **P3-2 输出设备回滚无测试**：新失败路径（`service.rs:1236-1244`）无专门测试，而同模式的音量回滚有（2272）。**已补**只读 DB 场景的 device 回滚测试。
- **P3-3 空闲态设备切换显示滞后**：`handle_set_output_device` 在无后端时提前返回 Ok 且不 publish_state，新单调规则下前端命令响应被忽略，设备显示不会立即更新（下次 Load/device 事件自愈）。属边缘场景显示滞后，非数据错误，**记录保留**（修复涉及 publish_state 行为变化，按任务约束不擅自实施）。

**复审质量门禁实跑**：`cargo test -p lyrion-lyrics` 6/6、`cargo check -p lyrion-providers`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`（exit 0）、`npx vitest run`（22 文件/144 测试）全部通过。

**最终结论：PASS**。5 项整改均真实落地、边界条件与调用链核验通过、质量门禁可复现；新发现 P3-1/P3-2 已修复并回归，P3-3 记录保留；核心架构结论成立。
