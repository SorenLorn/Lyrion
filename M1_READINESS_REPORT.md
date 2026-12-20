# M1_READINESS_REPORT.md — M0 后续决策记录与 M1 准备报告

- 日期：2026-12-20（Asia/Shanghai）
- 状态：**文档更新与 M1 准备完成；M1 尚未开始实现**。等待项目负责人验收。
- 边界：本阶段未实现音频引擎、播放器、Navidrome、完整 SQLite 业务逻辑或其他功能代码；未把 `symphonia-opus` 加入 Lyrion `Cargo.toml`/`Cargo.lock`；未新增 Lyrion 运行时依赖；未修改已确认的架构边界。
- 相关文档：`Folia-Research/architecture/OPEN_DECISIONS.md`、`ARCHITECTURE_DECISIONS.md`、`DEPENDENCY_LICENSE_AUDIT.md`、`V0.1_SCOPE.md`、`M0_DECISIONS_CHANGELOG.md`、`THIRD_PARTY_NOTICES_PLAN.md`、`audit/opus-poc-isolated-run.txt`、`benchmarks/fixtures/opus-poc/README.md`。

---

## 1. 两项决策的更新结果

### 1.1 M0-D1：保留 Ogg Opus，`symphonia-opus 0.1.3` 登记为候选依赖

**结论**：V0.1 保留 Ogg Opus 支持；`symphonia-opus 0.1.3` 仅登记为**候选依赖**，M2 音频 POC 通过前**不得正式采用**（O-31）。

已完成的检查：

| 检查项 | 结果 |
| --- | --- |
| 真实 crate 源码 | 从 crates.io 取得 `symphonia-opus-0.1.3.crate`（332,383 bytes）并解压审计；副本位于 `Folia-Research/architecture/audit/symphonia-opus-0.1.3/` |
| 元数据 | `license = "MPL-2.0"`；`rust-version = 1.85`；edition 2024；52 个 `.rs` 文件；`src/lib.rs` 含 `#![forbid(unsafe_code)]`；未 yanked |
| 依赖树 | 运行时依赖：`log 0.4.35`、`symphonia-core 0.6.1`、`thiserror 1.0.69`（及其 proc-macro 传递依赖）；dev-dependencies（`symphonia` ogg/mkv）不进入运行时。注意：`thiserror 1.0.69` 会与工作区现有 `thiserror 2.0.21` 并行为两个 major 版本 |
| Symphonia 适配 | `OpusDecoder` 实现 `AudioDecoder`（`reset`/`decode_ref`/`finalize`）；注册方式 `CodecRegistry::register_audio_decoder_at_tier::<OpusDecoder>(Tier::Fallback)`；Ogg Opus demux 由 `symphonia-format-ogg 0.6.1` 处理 |
| 隔离编译兼容性 | 在仓库外临时项目 `%TEMP%\lyrion-opus-audit` 以 Rust 1.94.0 + `symphonia 0.6.1` 同 features + `symphonia-opus 0.1.3` 编译通过（`cargo check` / release 构建）；**未加入 Lyrion 仓库** |
| MPL-2.0 分发义务 | 保留 LICENSE 全文（293 行）与版权声明；提供未修改源码获取方式（crates.io 对应版本）；策略为不修改任何 MPL 源码；若修改，修改文件须以 MPL-2.0 开源；若分发其 README/源码，保留 IETF RFC 6716/7845/8251 摘录的 IETF Trust TLP 归属（不属 MPL 再许可） |

**隔离预检（非 M2 POC，非生产验证）**：使用新生成的夹具在临时项目中对候选做了一次解码/Seek/异常文件/120s 文件预检（原始输出见 `Folia-Research/architecture/audit/opus-poc-isolated-run.txt`）：

- 合法夹具解码成功：stereo（48 kHz/2ch）、mono（48 kHz/1ch）、5.1（48 kHz/6ch）、120s stereo；120s 文件共 6001 包、5,760,960 帧。
- 异常夹具均返回错误且未观察到 panic：`corrupt-truncated.opus` → `IoError(UnexpectedEof)`；`corrupt-header.opus` → `Unsupported("ogg: page is not marked as first")`；`empty.opus` → probe `Unsupported`。
- Seek（`SeekMode::Accurate` + `SeekTo::Time`）：测试目标 `0/1/30/60/90/119 s` 均成功，130 s 返回 `SeekError(OutOfRange)`；**发现**：非零目标的 `actual_ts = required_ts - 960`（48 kHz 下 20 ms），首包 `pts` 等于 `actual_ts`，即落在目标前一包；音频引擎需要把该落点当作 preroll 并按统一时钟丢弃到目标为止，不能假定 `actual_ts == required_ts`。
- 时长/尾帧：2 s 夹具解码得到 101 包 × 960 帧 = 96,960 帧（2020 ms），而容器时长约 2006.5 ms；预检程序未裁剪 pre-skip/尾部 padding，引擎需按容器时长/granule 裁剪，不能直接用总解码帧数当时长。
- 该 120s 文件 release 解码 `wall_ms=223`（单机临时项目解码-only 观察，约 538× 实时）**不是**引擎性能结论，不用于任何性能目标验证。
- 未验证项：真实输出设备/WASAPI、实时回调、长时间（小时级）播放与内存增长、快速连续 Seek/Epoch 竞态、Ogg chained stream、任意畸形 payload 的鲁棒性、非 48 kHz 流、与 Lyrion 集成。

**更新文件**：`OPEN_DECISIONS.md`（新增 O-31；O-19 注明 Symphonia 无 Opus feature）、`ARCHITECTURE_DECISIONS.md`（ADR-002 风险/条件、M0-D1）、`DEPENDENCY_LICENSE_AUDIT.md`（§2.5 候选审计、§5、§9）、`V0.1_SCOPE.md`（Ogg Opus 标注条件性）、`M0_REPORT.md`、`M0_DECISIONS_CHANGELOG.md`；新增夹具与审计源码副本。

### 1.2 M0-D2：`Unicode-3.0` 作为单独批准的许可证例外

**结论**：`Unicode-3.0` 作为**单独批准的许可证例外**，不并入 MIT/Apache-2.0 常规白名单；完整版权与许可声明保留；其他未批准许可证仍阻断发布。

配置与验证：

| 位置 | 变更 | 验证 |
| --- | --- | --- |
| `Folia-Research/architecture/DEPENDENCY_LICENSE_AUDIT.md` | §1 允许清单不含 `Unicode-3.0`，新增单独例外行；§5、§9 更新；`THIRD_PARTY_NOTICES` 规划单列 | 文档同步 |
| `Folia-Research/architecture/ARCHITECTURE_DECISIONS.md` | ADR-011 决策/风险/条件更新；M0-D2 记录 | 文档同步 |
| `Folia-Research/architecture/OPEN_DECISIONS.md` | O-20 更新；顶部说明 M0-D2 已批准 | 文档同步 |
| `Lyrion/deny.toml` | `[licenses].allow` 移除 `Unicode-3.0`；改为 `exceptions` 按 crate 登记 19 个包；新增 `unused-allowed-license = "allow"`（不隐藏依赖，仅允许白名单条目暂未使用） | 本地 `cargo deny check licenses` → `licenses ok`；`cargo deny check bans` → `bans ok`（cargo-deny 0.22.3） |
| `Lyrion/scripts/check-rust-licenses.mjs` | `ALLOWED` 移除 `Unicode-3.0`；新增独立 `APPROVED_EXCEPTIONS` Map；输出单独列出例外使用包 | 本地 PASS（353 个 registry 包；19 个 `Unicode-3.0` 包被单列） |
| `Lyrion/scripts/check-licenses.mjs` | 新增独立 `APPROVED_EXCEPTIONS`（npm 当前未使用）；标准白名单不变 | 本地 PASS（87 个包） |

- 19 个 `Unicode-3.0` 包：`icu_collections`、`icu_locale_core`、`icu_normalizer`、`icu_normalizer_data`、`icu_properties`、`icu_properties_data`、`icu_provider`、`litemap`、`potential_utf`、`tinystr`、`unicode-ident`（`(MIT OR Apache-2.0) AND Unicode-3.0`）、`writeable`、`yoke`、`yoke-derive`、`zerofrom`、`zerofrom-derive`、`zerotrie`、`zerovec`、`zerovec-derive`。
- 新增 `Folia-Research/architecture/THIRD_PARTY_NOTICES_PLAN.md`：定义声明内容（标准依赖、MPL-2.0 全文/源码提供、Unicode-3.0 单独章节、IETF 归属）、当前 M0 清单与发布门禁。**实际 `THIRD_PARTY_NOTICES` 尚未生成（NOT VERIFIED）**。

### 1.3 文档同步与变更记录

- 已更新：`OPEN_DECISIONS.md`、`ARCHITECTURE_DECISIONS.md`、`DEPENDENCY_LICENSE_AUDIT.md`、`V0.1_SCOPE.md`、`M0_REPORT.md`、`deny.toml`、两个许可证脚本。
- 新增：`M0_DECISIONS_CHANGELOG.md`（本任务所有修改的前后对比与依据）、`THIRD_PARTY_NOTICES_PLAN.md`、`M0_DECISIONS_CHANGELOG.md` 中引用的 Opus 夹具与审计目录、本报告。
- **未修改**：`PERFORMANCE_TARGETS.md`（Opus/许可决策不改变测量口径或目标；全部仍为 `TARGET / NOT VERIFIED`）；未修改任何程序源码、`Cargo.toml`、`package.json`、CI workflow。

---

## 2. 依赖许可证变化

- 常规 allowlist（不变）：MIT、Apache-2.0、BSD-2-Clause、BSD-3-Clause、ISC、Zlib、Unlicense、MPL-2.0。
- 新增单独例外：`Unicode-3.0`（仅按 crate 匹配，不合并为通用规则；其他未批准许可仍失败）。
- 候选未加入：`symphonia-opus 0.1.3`（MPL-2.0）只进入文档审计与夹具，不写入 `Cargo.lock`；正式采用后须加入 MPL 声明与 `THIRD_PARTY_NOTICES`。
- M0 扫描结果：Rust Windows 目标 353 个 registry 包；npm 87 个包；无 GPL/AGPL/LGPL/SSPL/BUSL/未知许可阻断。MPL-2.0 包：Rust `cssparser`/`cssparser-macros`/`dtoa-short`/`option-ext`/`selectors`/`symphonia-*`；npm `lightningcss` 及平台包。
- 本地门禁验证：`node scripts/check-rust-licenses.mjs` PASS；`npm run license:check` PASS；`cargo deny check licenses` / `cargo deny check bans` PASS（本机 cargo-deny 0.22.3）。
- **仍 NOT VERIFIED**：`cargo-audit` 未运行；`cargo-deny`/`cargo-audit` 尚未加入 CI；`THIRD_PARTY_NOTICES` 实际未生成；MPL 源码提供方式未定；干净 Win11 运行时依赖未验证；最终法律/合规复核未完成。不得声称“许可证已完全合规”。

---

## 3. 仍未工程验证的事项（全部标记 NOT VERIFIED）

1. **Opus 正式采用**：仅完成源码/依赖树审计、隔离编译与夹具预检；O-31 M2 POC（含设备/实时、长时间/内存、Seek 精度、异常健壮性）未通过；`symphonia-opus` 未加入 Lyrion。
2. **音频引擎**：CPAL/WASAPI 共享模式、R1 双 Ring vs R2、Seek/Epoch 竞态、50 ms drop Stream/500 ms detach 语义、回调无分配/锁/IO/日志/panic、时钟漂移、下混削波、内存 <30 MB 增量（O-10）。
3. **数据库实现**：14 表迁移、复合外键/RESTRICT、歌单双 UNIQUE（`PK(playlist_id, track_id)` + `UNIQUE(playlist_id, position)`）重排事务、Backup API/恢复/降级拒绝、500/5000 首查询与搜索性能（O-17）。
4. **本地扫描**：500 首夹具扫描、增量/同根移动/缺失、Root 级完整性（取消/失败不误标 missing）、元数据解析与可解码性校验、损坏/不支持格式、内存与耗时（O-18/O-21）。
5. **Provider/Navidrome**：真实实例、`stream?format=raw`、Range/206/Seek、TLS/重定向、keyring 运行时失败策略（O-06/O-07/O-27）。
6. **Tauri 运行时**：GUI/WebView2 启动与首帧、`lyrion-cover` 协议/CSP/权限（O-23/O-24/O-25）、零网络/零音频设备启动行为。
7. **打包**：NSIS 安装包、干净 Win11 的 VC++ 运行库/WebView2 验证（O-04/O-05）。
8. **性能**：`PERFORMANCE_TARGETS.md` 全部 Lyrion 指标均为 `TARGET / NOT VERIFIED`；无 Release 实测数据。
9. **许可证/合规产物**：`cargo-audit`、CI `cargo-deny`、实际 `THIRD_PARTY_NOTICES`、MPL 源码提供方式、法律复核。
10. **前端测试工具链**：`vitest`、Testing Library、jsdom 尚未安装（M0 按计划推迟）；无前端测试运行。
11. **应用数据目录**：当前 Tauri identifier 为 `com.sorenlorn.lyrion`（默认 `%APPDATA%\com.sorenlorn.lyrion`），尚未显式对齐架构的 `%APPDATA%\Lyrion`（M1 任务）。
12. **M1 相关 OPEN**：O-17（搜索性能，不阻塞功能但阻塞 M1 搜索性能验收）、O-21（夹具/归档）、O-27（`ProviderRepository` trait 与 tombstone 重连语义，实现前确认）。

---

## 4. M1 推荐任务、验收标准、依赖与风险（仅规划，未实施）

> 目标：仅 M1「核心与曲库」。不实现音频引擎/播放器 UI/Navidrome/歌词/插件；不引入 `symphonia-opus` 或其他未审计依赖。

| 任务 | 内容 | 依赖 | 验收标准 | 主要风险 |
| --- | --- | --- | --- | --- |
| **M1-T1 领域模型与 IPC DTO** | `lyrion-core`：统一错误码/`LyrionError`；`PlaybackStateSnapshot` 等契约类型与 `CONTRACT_MAPPING.md`/`TAURI_API_CONTRACT.md` 对齐；`ScanInfo`/`RootScanResult`/曲库/歌单/历史 DTO；serde/字段命名快照测试 | Rust 1.94.0；现有 `serde`/`serde_json`/`thiserror`/`uuid`；无新依赖 | `cargo test -p lyrion-core` 通过；关键 DTO serde 快照与契约字段一致；无 UI/DB 逻辑；`fmt`/`clippy -D warnings` 通过 | 过度设计；与统一契约字段漂移；提前引入播放器语义 |
| **M1-T2 数据库基础与迁移** | `lyrion-db`：统一 `Db::open_*`（WAL、`foreign_keys=ON`、`synchronous=NORMAL`、`busy_timeout=5000`、`cache_size=-16000`、`temp_store=MEMORY`；只读 `query_only=ON`）；内嵌 `0001_init.sql`（14 表）；`user_version` 迁移/失败回滚/`foreign_key_check`；Backup API 备份 + `integrity_check`（保留 2 份）；降级拒绝；本地 provider 种子；单写者/只读连接结构 | M1-T1；`rusqlite 0.44.0` bundled/backup（已编译） | 空库→v1、迁移失败回滚、备份生成且 integrity_check 通过、降级拒绝；外键 ON/CASCADE/RESTRICT；跨 Provider 复合外键拒绝；`playlist_tracks` 同时验证 `PK(playlist_id, track_id)` 防重复与 `UNIQUE(playlist_id, position)` 防重位；历史删曲目后 SET NULL 保留快照；Provider 不物理删除（RESTRICT） | SQLite 复合外键/触发器行为；歌单重排需两阶段临时 position 避免 UNIQUE 冲突；WAL 备份时机；SQLite bundled 版本差异 |
| **M1-T3 仓储与 Provider 边界** | `lyrion-db` 仓储：曲库根、track/album/artist upsert/查询分页、playlist/playlist_tracks 事务重排、playback_history、app_settings、scan_tasks；定义 `ProviderRepository` trait 与 mock（O-27）；tombstone 重新配置语义；`providers_purge_cache` 保留歌单/历史引用的数据模型测试（不实现 UI/网络） | M1-T1/T2 | 仓储单测覆盖 CRUD/分页稳定排序/幂等 upsert/重排事务/历史快照/Provider 解除连接与 purge 保护（歌单引用曲目保留、历史 SET NULL/快照保留）；`ProviderRepository` trait mock 单测；无 Navidrome 请求 | O-27 语义未确认；业务层提前膨胀；purge 误删歌单引用；分页排序不稳定 |
| **M1-T4 本地扫描骨架** | 遍历（`walkdir`）、元数据（`lofty 0.26`）、可解码性/时长探测（`symphonia 0.6.1`，**不含 Opus 集成**）、扩展名过滤、`fingerprint v1`、增量/全量、同根移动保留 `track.id`、Root 级扫描状态（仅 completed Root 标 missing）、取消失败隔离、批处理 upsert、进度/取消协议 | M1-T1/T2/T3；`walkdir`/`lofty`/`symphonia`/`sha2`（已存在）；500 首夹具（O-21） | 500 首夹具：新增/重扫/增量数量正确、幂等无重复；同根移动保留 track.id 与歌单/历史；删除后完整扫描标 missing；取消失败/单 Root 失败不误标 missing；损坏/不支持格式记录错误不崩溃；SC1 初测记录（不要求达标；全部性能仍 TARGET） | 夹具位置/校验和未确认（O-21）；元数据解析异常/大文件内存；Windows 路径/权限；扫描性能未验证；误把 Opus 加入依赖（禁止） |
| **M1-T5 Host 启动路径、数据目录与 IPC** | 应用数据目录显式对齐 `%APPDATA%\Lyrion`（`lyrion.db`、`logs/`、`backups/`）；结构化日志脱敏骨架；启动只做开库/迁移/读设置/渲染壳（不初始化音频/网络/扫描）；M1 本地曲库/歌单/历史命令最小接入与输入校验（不实现播放器命令） | M1-T1/T2/T3；Tauri 2 现有能力 | 测试隔离数据库路径可覆盖；启动路径无网络/无音频设备；日志不含凭据；命令参数校验返回 `VALIDATION`；`cargo check/build`、`npm run typecheck/build` 通过 | identifier 与 `%APPDATA%\Lyrion` 对齐方式需确认；Tauri 运行时 GUI 仍未验证；命令层过早扩展到 M2/M4 |
| **M1-T6 前端测试工具链与契约测试（待批准）** | 按架构引入 devDependencies：`vitest`、`@testing-library/react`、`@testing-library/jest-dom`、`jsdom`；为 M1 DTO/IPC 契约加快照测试；不引入状态/路由/CSS/图标库 | M1-T1；需要负责人批准新增 devDependencies | `npm run test` 通过；`npm ci`/`npm run build`/`license:check` 通过；许可证扫描仍无未批准项（新增 devDeps 传递许可需复核） | 新增依赖未审计/许可变化；测试环境与 Tauri API mock 复杂度 |

**M1 验收门禁（建议命令）**：
`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`cargo check --workspace`、`node scripts/check-rust-licenses.mjs`、`npm ci`、`npm run typecheck`、`npm run test`（M1-T6 后）、`npm run build`、`npm run license:check`；本地可选 `cargo deny check licenses` / `cargo deny check bans`。

**M1 明确不做**：音频引擎/解码播放/CPAL/R1/Seek；播放器 UI/状态机；Navidrome 客户端或任何网络请求；歌词解析/歌词 UI；插件系统；`symphonia-opus` 集成（属 M2 POC）；完整 SQLite 之外的业务扩展。

---

## 5. 需要项目负责人再次确认的事项

1. **Opus 决策与隔离预检结果**：确认接受 `symphonia-opus 0.1.3` 继续作为候选，以及隔离预检发现的 Seek 落点（目标前 960 帧/20 ms）和尾帧裁剪要求纳入 M2 POC；确认夹具集合（当前 7 个 ffmpeg 合成文件）是否足够，或补充真实/边界文件；确认候选正式加入 `Cargo.toml` 只能在 M2 POC 通过后执行，并接受届时 `thiserror 1.0.69` 与 `thiserror 2.0.21` 并存。
2. **许可证合规门禁**：是否批准将 `cargo-deny`（licenses/bans）与 `cargo-audit` 加入 CI（O-20）；确认 `THIRD_PARTY_NOTICES` 的呈现位置/格式与 MPL-2.0 源码提供方式（在线指向 vs 随包归档）；确认 `Unicode-3.0` 单独章节声明文本后续由谁复核。
3. **M1-T6 前端测试 devDependencies**：是否批准在 M1 加入 `vitest`、`@testing-library/react`、`@testing-library/jest-dom`、`jsdom`（M0 按计划未安装；新增依赖需许可审计）。
4. **应用数据目录**：确认保留 Tauri identifier `com.sorenlorn.lyrion` 的同时，将数据目录显式设为 `%APPDATA%\Lyrion`，还是调整 identifier（影响 O-24/关于页/升级路径）。
5. **M1 范围与 OPEN**：是否接受 §4 的 M1-T1…T6 为 M1 全部范围；确认 O-21（500 首夹具复用/归档位置）与 O-17（M1 是否执行 5000 首搜索延迟 POC）；确认 O-27 `ProviderRepository` trait 与 tombstone 重连语义（复用同一 `providers` 行清除 `removed_at` vs 新建）。
6. **M1 启动条件**：确认本报告后批准 M1 开工；在批准前不开始 M1 实现、不新增依赖、不修改 `Cargo.toml`/`package.json`。

> 当前仅完成文档与配置更新；`symphonia-opus` 仍是候选、未进入 Lyrion 依赖；所有性能数字仍为 `TARGET / NOT VERIFIED`。等待负责人验收。
