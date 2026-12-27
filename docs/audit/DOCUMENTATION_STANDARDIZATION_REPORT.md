# Lyrion — Markdown 文档治理标准化报告

> 日期：2026-12-27
> 仓库：`SorenLorn/Lyrion`（本地 `G:\Github-Warehouse\Lyrion`）
> 任务：Markdown 文档体系审计、规范化、内容校准与质量验收

## 1. 执行摘要

| 项 | 值 |
| :--- | :--- |
| 初始 Git 基线 | `main` @ `79694d8ef66039a07d1df6d3554db6af859fe026`，与 `origin/main` 同步，工作区干净 |
| 扫描 Markdown 总数 | 根目录 7 + `docs/` 42（不含 `docs/audit/`）= 49 个纳入治理；`folia/` 约 40 个为上游迁移资产，仅盘点不治理 |
| 实际修改文件数 | 15 个（全部为 `.md`） |
| 新增文件数 | 4 个（`docs/README.md`、`docs/DOCUMENTATION_STANDARDS.md`、`docs/audit/DOCUMENTATION_BASELINE.md`、本报告） |
| 保留的历史文档数量 | 根目录 6 份 + `docs/` 35 份阶段性报告，全部标注 `HISTORICAL` 保留 |
| 发现的问题总数 | 9 类（详见 §3） |

**约束遵守**：未修改任何产品源码、构建配置、测试代码、依赖与锁文件；未执行 `git reset`/`clean`/`checkout`（仅对自身脚本误改的文件做定向恢复）；未 commit、未 push。

## 2. 文档资产统计

| 类别 | 数量 | 状态分布 |
| :--- | :--- | :--- |
| 项目入口 | 2（`README.md`、`docs/README.md`）+ 规范/审计 3 | CURRENT |
| 架构文档 | 5 | CURRENT |
| 技术决策 | 4 | CURRENT |
| 开发文档 | 1 | CURRENT |
| 测试与质量（当前） | 2（Rust/TS 审计与整改） | CURRENT |
| 阶段性工程记录 | 根目录 6 + F 系列 12 + M2-C 系列 16 | HISTORICAL（2 份 STALE） |

## 3. 重大问题

### 3.1 README 状态严重过时（已修订）

- **问题**：原 `README.md` 声明"M0 engineering skeleton""No player features are implemented yet"，与当前 HEAD 实际实现严重不符。
- **事实依据**：当前已实现 M1（领域 DTO/DB/扫描/IPC）、M2-A/M2-B/M2-B.1（音频引擎与回调安全）、M2-C（PlayerService + 15 个 `player_*` 命令）、F3/F4/F5-1（播放/曲库/队列编辑）、歌词解析核心等（见 `FINAL_ARCHITECTURE.md`、`M2C_REPORT.md`、提交历史）。
- **修改方式**：将状态段改写为"core engine and playback integration implemented"，新增"Implemented"与"Not yet implemented"两节，如实区分已实现与未实现（在线 Provider、完整播放器 UI、队列持久化、Opus 等）。
- **最终状态**：CURRENT，与代码一致。

### 3.2 `file:///` 绝对路径链接失效（已修复）

- **问题**：5 份文档使用 `file:///G:/Github-Warehouse/Lyrion/...` 绝对路径链接，GitHub 上不可移植且失效。
- **涉及文件**：`docs/F1C1_DESKTOP_INTEGRATION_FIX_REPORT.md`、`docs/F3_PLAYBACK_INTEGRATION_REPORT.md`、`docs/F4A_LIBRARY_TRACKS_INTEGRATION_REPORT.md`、`docs/M2C3_POST_IMPLEMENTATION_AUDIT.md`、`docs/M2C3_REPORT.md`。
- **修改方式**：改为相对路径（`docs/` 内文件用文件名，`folia/`、`src-tauri/`、`crates/` 用 `../` 前缀）。
- **最终状态**：已修复，链接全部有效。

### 3.3 代码块未指定语言（已修复）

- **问题**：21 个代码块开启符为裸 ```` ``` ````，未指定语言（MD040）。
- **修改方式**：ASCII 图/输出/伪代码块标注 `text`，git diff 块标注 `diff`。
- **最终状态**：全部代码块已指定语言。

### 3.4 基线文档文件计数错误（已修复）

- **问题**：`docs/audit/DOCUMENTATION_BASELINE.md` 根目录计为 6、`docs/` 计为 35、合计 41，与实际不符。
- **事实依据**：根目录实际 7（README + 6 报告），`docs/` 实际 42（不含 audit）。
- **修改方式**：更正为根目录 7、`docs/` 42/43、合计 50，并注明计数为任务开始时点。

### 3.5 两份报告含已勘误失实 CI 结论（已标记 STALE）

- **问题**：`docs/M2C3_POST_IMPLEMENTATION_AUDIT.md` 与 `docs/M2C3_SECOND_REVIEW.md` 正文保留 CI Run `50868834181` "成功"的失实陈述（实际为 FAILURE），仅原位加勘误注。
- **处理依据**：遵循"保留历史结论"原则，不改写历史原文；在两份报告顶部添加 `STALE` 状态声明，指向文末勘误说明，并在 `docs/README.md` 索引中标注 `STALE`。
- **最终状态**：STALE，读者须结合勘误说明阅读。

### 3.6 `docs/README.md` 索引状态标注不一致（已修订）

- **问题**：F 系列阶段性报告误标 `CURRENT`；状态说明仅列 3 种状态，与规范定义的 6 种不符。
- **修改方式**：全部阶段性报告标注 `HISTORICAL`，两份勘误报告标注 `STALE`；状态说明补齐 6 种状态。

### 3.7 `DOCUMENTATION_STANDARDS.md` H3 笔误（已修复）

- **问题**：L25 "H3（`##`）"应为 "H3（`###`）"。
- **修改方式**：更正为 `###`。

### 3.8 `M2D_DESIGN_AND_TASK_BREAKDOWN.md` 外部文档引用未注明路径（已修复）

- **问题**：引用 `TAURI_API_CONTRACT.md`、`PERFORMANCE_TARGETS.md`、`FRONTEND_ARCHITECTURE.md`，未注明其为仓库外研究文档。
- **修改方式**：在文档头部添加注记，说明这些文档位于 `Folia-Research/architecture/`，不在本仓库内。

### 3.9 `RUST_TS_ARCHITECTURE_REMEDIATION_REPORT.md` vitest 口径不一致（已修复）

- **问题**：§7 记 `npm test` 26 files/163 tests，§10 记 22 文件/144 测试，未说明口径差异。
- **修改方式**：在测试表后添加口径说明（全量 `vitest run` vs 定向子集运行）。

## 4. README 修订说明

| 旧描述 | 当前代码事实 | 修订 |
| :--- | :--- | :--- |
| "M0 engineering skeleton" | 已实现音频引擎、播放控制、队列编辑、本地扫描、歌词解析核心 | 改为"core engine and playback integration implemented" |
| "No player features are implemented yet" | `player_*` 命令、PlayerService、队列模型已实现 | 新增"Implemented"清单 |
| "Not in M0" 列音频引擎/解码/SQLite 等 | 音频引擎、Symphonia 解码、SQLite 已实现 | 移入"Implemented"，保留未实现项（在线 Provider、完整 UI、队列持久化、Opus） |
| 验证命令缺 `npm run test` | `package.json` 已有 `test` 脚本 | 补充 `npm run test` |

## 5. 架构文档核对

依据独立审计子代理只读核验 + 主代理交叉验证，架构文档与实际代码一致性如下：

| 维度 | 核对结果 |
| :--- | :--- |
| Rust Workspace | `lyrion-core`/`lyrion-db`/`lyrion-audio`/`lyrion-lyrics`/`lyrion-providers`/`src-tauri` 六 crate 职责与代码一致 |
| Tauri IPC | `src/lib/ipc.ts` 为唯一 IPC 边界；41 个 command；`player_*`/`library_*`/`scan_*` 命令与代码一致 |
| 数据库 | `lyrion-db` 唯一访问；14 表 schema；前端不直接访问 SQLite |
| 音频 | `AudioEngine` 控制线程、R1 双 ring、回调实时安全；回调不触碰 DB/IPC/网络 |
| Rust/TS 边界 | Rust 为权威状态源，TS 仅展示/适配，无核心旁路（`FINAL_ARCHITECTURE.md`、审计报告一致） |
| 设计文档实施状态 | `M2C_ARCHITECTURE_DESIGN.md` 补充"已实施"标注，指向 `M2C_REPORT.md` |

未发现文档描述不存在的模块或接口；未发现将设计目标误写为已实现约束的情况。

## 6. 文档格式治理

统一执行的规范：

- **标题层级**：每份文档单一 H1，H2/H3 递进，无跳级、无加粗冒充标题。
- **代码块**：全部指定语言（`text`/`diff`/`rust`/`mermaid`/`powershell` 等）。
- **链接**：内部链接统一相对路径，禁止 `file:///` 绝对路径。
- **表格**：表头明确，状态字段统一（`CURRENT`/`HISTORICAL`/`STALE` 等）。
- **状态管理**：按 `DOCUMENTATION_STANDARDS.md` 定义 6 种状态标注。

## 7. 链接检查结果

| 项 | 数量 |
| :--- | :--- |
| 检查链接总数 | 全部 `docs/` + 根目录 Markdown 内部相对链接 |
| 有效数量 | 全部有效（创建本报告后） |
| 无效数量 | 0 |
| 未解决数量 | 0 |

修复前存在 14 个失效链接（13 个 `file:///` 绝对路径 + 1 个指向未创建报告），已全部修复或由本报告补齐。

## 8. 独立复审

由独立只读审计子代理对 `docs/` 下全部 43 个 Markdown 逐份审计（标题结构、内容准确性、链接、格式、事实一致性），主代理交叉验证并落实修复。复审覆盖：

1. README 真实反映当前项目 — 已修订。
2. 文档索引覆盖主要文档 — `docs/README.md` 覆盖全部 49 份。
3. 未误删历史信息 — 全部阶段性报告保留。
4. 文档间事实冲突 — 两份 CI 勘误报告已标 STALE。
5. 架构描述准确 — 与代码一致。
6. 失效链接 — 已全部修复。
7. 未标注过时文档 — 已补状态标注。
8. 未证实的功能完成声明 — README 已区分已实现/未实现。
9. 文档与代码一致 — 架构文档核对通过。
10. 格式统一未致内容质量下降 — 仅做格式与事实校准，未删减技术内容。

复审发现的问题均已修复并复查。

## 9. 最终验收

**CONDITIONAL PASS**。

- 全部关键要求（基线保护、完整盘点、分类体系、格式规范化、内容校准、重复/过时/冲突治理、规范与索引建立、链接与格式检查、独立复审）均已落实。
- 产品源码、构建配置、测试代码零改动，修改范围严格限于 Markdown。
- 唯一已明确记录的遗留：`docs/M2C3_POST_IMPLEMENTATION_AUDIT.md` 与 `docs/M2C3_SECOND_REVIEW.md` 为 `STALE`，正文保留已勘误的失实 CI 陈述（遵循"保留历史结论"原则，以顶部 `STALE` 声明与文末勘误说明为准），不阻碍使用，但读者须结合勘误阅读。

## 10. Git diff 摘要

```text
修改（15 个，全部 .md）：
  README.md
  docs/F1C1_DESKTOP_INTEGRATION_FIX_REPORT.md      （链接修复）
  docs/F3_PLAYBACK_INTEGRATION_REPORT.md            （链接 + 代码块语言）
  docs/F4A_LIBRARY_TRACKS_INTEGRATION_REPORT.md     （链接 + 代码块语言）
  docs/F4B_ALBUM_ARTIST_INTEGRATION_REPORT.md       （代码块语言）
  docs/F4D_SCAN_IMPLEMENTATION_REPORT.md            （代码块语言 + diff）
  docs/F5-1_QUEUE_EDIT_IPC_DESIGN.md                （代码块语言）
  docs/FOLIA_FRONTEND_MIGRATION_AUDIT.md            （代码块语言）
  docs/M2C3_P1_1_TEST_REPORT.md                     （代码块语言）
  docs/M2C3_POST_IMPLEMENTATION_AUDIT.md            （链接 + 代码块语言 + diff + STALE）
  docs/M2C3_REPORT.md                               （链接修复）
  docs/M2C3_SECOND_REVIEW.md                        （代码块语言 + diff + STALE）
  docs/M2C_ARCHITECTURE_DESIGN.md                   （代码块语言 + 实施状态标注）
  docs/M2D_DESIGN_AND_TASK_BREAKDOWN.md             （代码块语言 + 外部文档注记）
  docs/RUST_TS_ARCHITECTURE_REMEDIATION_REPORT.md   （vitest 口径注记）

新增（4 个）：
  docs/README.md
  docs/DOCUMENTATION_STANDARDS.md
  docs/audit/DOCUMENTATION_BASELINE.md
  docs/audit/DOCUMENTATION_STANDARDIZATION_REPORT.md
```
