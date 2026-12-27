# Lyrion 文档治理 — Git 基线与工作区保护记录

> 日期：2026-12-27
> 任务：Markdown 文档体系审计、规范化、内容校准与质量验收

## 1. Git 基线

| 项 | 值 |
| :--- | :--- |
| 分支 | `main` |
| HEAD | `79694d8ef66039a07d1df6d3554db6af859fe026` |
| 最近提交 | `79694d8 feat: add Genie logo and app icon` |
| 提交历史（最近 5 条） | `79694d8` → `67f740c` → `a8441e5` → `03791bb` → `cd5840f` |
| 与 `origin/main` 同步状态 | 一致（0 ahead / 0 behind） |
| 工作区状态 | 干净（无未提交修改、无未跟踪文件、无暂存变更） |
| 外部写入者 | 未发现（工作区干净，无并发修改迹象） |

## 2. 保护措施

- 未重置工作区、未执行 `git clean`、未执行 `git checkout`/`stash`。
- 本任务仅修改 `.md` / `.markdown` 文件，不触碰产品源码、构建配置、测试代码、Cargo/npm 依赖与锁文件。
- 发现非 Markdown 文件问题时只记录，不修改。

## 3. 项目结构（文档相关）

| 目录/文件 | 说明 |
| :--- | :--- |
| `README.md` | 项目入口文档 |
| `M0_REPORT.md`、`M1_READINESS_REPORT.md`、`M1_REPORT.md`、`M2A_POC_REPORT.md`、`M2B_REPORT.md`、`M2B1_CALLBACK_SAFETY_REPORT.md` | 根目录阶段性工程报告 |
| `docs/` | 架构设计、IPC 契约、状态机、各阶段工程记录、审计报告（35 个 Markdown） |
| `folia/` | 原始 Folia/Electron 前端迁移资产，含约 40 个 Markdown（上游兼容代码，本轮不治理） |
| `.github/workflows/ci.yml` | CI 工作流（无 Markdown） |
| `scripts/` | 许可证检查脚本（无 Markdown） |
| `assets/logo/` | 品牌资源（无 Markdown，仅 `README.txt` 非 Markdown 格式） |

## 4. 文档资产总览

- 根目录 Markdown：**7 个**（`README.md` + 6 个阶段性报告：`M0_REPORT.md`、`M1_READINESS_REPORT.md`、`M1_REPORT.md`、`M2A_POC_REPORT.md`、`M2B_REPORT.md`、`M2B1_CALLBACK_SAFETY_REPORT.md`）
- `docs/` 下 Markdown：**42 个**（不含 `docs/audit/`）/ **43 个**（含 `docs/audit/` 基线记录）
- 合计纳入治理的 Lyrion 自有文档：**50 个**（根目录 7 + `docs/` 42 + `docs/audit/` 1）

> 注：以上计数为任务开始时（Git 基线 `79694d8`，工作区干净）的盘点结果。后续治理过程中新增了 `docs/README.md`、`docs/DOCUMENTATION_STANDARDS.md`、`docs/audit/DOCUMENTATION_STANDARDIZATION_REPORT.md`，计数随之增加。

## 5. 基线确认

基线已记录，工作区干净，无外部并发修改。后续所有文档修改均基于此基线，不覆盖任何已有修改。
