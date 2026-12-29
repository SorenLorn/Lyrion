# Lyrion — A-Direction Online Provider (Rust) Implementation Report

**Repository**: `SorenLorn/Lyrion`
**Date**: 2026-12-29
**Direction**: A — Rust 在线 Provider（`lyrion-providers` + Tauri IPC + 前端适配）
**Status**: Milestone 2（在线播放打通：`online:bodian:<musicId>` → Rust 解析 → 下载缓存 → 本地引擎播放）

---

## 1. 目标与范围

按“A方向”将 Folia 的在线音源能力收回 Rust 核心：Rust 唯一持有在线协议、签名、凭证（OS keyring）、网络访问与音频缓存；前端只做展示与 IPC 适配。

**已实现能力（Bodian / 波点，协议参考 `bodian-music-api@0.1.2`）**：

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key` / `login_qr_url` / `login_qr_check` / `login_qr_cancel` / `login_status` / `logout` | `bodian_login_qr_key` / `_url` / `_check` / `_cancel` / `bodian_login_status` / `bodian_logout` |
| 账号歌单 | `user_playlists`（owned + liked + collected） | `bodian_user_playlists` |
| 歌单曲目 | `playlist_tracks`（按 source 分页） | `bodian_playlist_tracks` |
| 搜索 | `search` | `bodian_search` |
| 歌曲详情 | `song_detail` | `bodian_song_detail` |
| 播放地址 | `audio_source`（checkRight + audioUrl，含试听片段） | `bodian_audio_source` |
| 在线播放 | `OnlineResolver` + `BodianOnlineResolver`：`online:bodian:<musicId>` → 元数据 + 下载到 `<data_dir>/online_audio/bodian/` → 交给 `AudioEngine::load` | （由播放器内部解析，管理器走既有 `player_set_queue` / `player_load`） |

**尚未包含**（后续里程碑）：

- 其他平台（酷狗 / QQ / 网易云等）的 Rust 在线 Provider；
- 歌词、封面代理、歌单写入、推荐/探索、电台；
- 在线音频流式播放（当前为下载到本地缓存再播放，首次起播有下载等待）；
- 缓存淘汰策略（当前无上限清理，仅按文件存在判断）。

## 2. 实现位置

### 2.1 Rust `lyrion-providers::bodian`（`crates/lyrion-providers/src/bodian/mod.rs`）

- `BodianClient`：设备 ID、`reqwest::blocking::Client`、待处理 QR 会话与内存会话；
- 桌面协议签名 `sign_query`（md5 + 排序参数 + body 摘要）；
- `CallKind` 收拢协议调用形态（`SignedPublic` / `SignedPost` / `SignedAuth` / `Authed` / `Public`）；
- 会话持久化：`keyring` crate（`com.sorenlorn.lyrion.bodian` / `session`），不可用降级内存会话；
- `download_audio`（http(s) 校验、512 MiB 上限、临时文件原子改名）；
- `resolve_online_track`：`song_detail` 取元数据与 `freeSign` → `audio_source` 取 URL → 下载缓存 → 返回 `(BodianSong, 缓存路径)`；
- 6 项单测（签名、歌曲归一化、歌单 source 默认值、设备 ID、QR URL、URL 校验）。

### 2.2 播放器在线解析（`src-tauri/src/player/online.rs` + `service.rs`）

- `OnlineResolver` trait：`handles(track_id)` / `resolve_summary` / `resolve_track`；
- `BodianOnlineResolver`：共享 `BodianClient` 槽位、设备 ID、缓存目录（`<data_dir>/online_audio`）、内存元数据缓存；
- `PlayerLoopState` 增加 `online: Option<Arc<dyn OnlineResolver>>`；
- `resolve_track`：`online:` 前缀交 `OnlineResolver`，其余保持原 SQLite 路径；
- `resolve_summary`：`set_queue` 只取元数据（不下载全部队列）；只有起始曲目 `resolve_track` 才触发下载；
- 新增测试 `online_track_ids_resolve_through_online_resolver`（混合本地 + 在线队列、按索引起播、单曲 `load`）。

### 2.3 Tauri 宿主（`src-tauri/src/lib.rs`）

- `AppState.bodian` 共享槽位与 `BodianOnlineResolver` 复用同一 `Arc<Mutex<...>>`；
- `setup_state` 构造解析器传入 `PlayerService::start(..., Some(online_resolver))`；
- 11 个 `#[tauri::command]`，全部 `async` 且经 `run_blocking`；注册进 `generate_handler!`（42 → 53 条）。

### 2.4 前端

- `src/lib/types.ts`：Bodian DTO；
- `src/lib/ipc.ts`：`IpcBridge` + `realBridge` + `ipc` wrapper 三处接入；
- `src/test/mockIpc.ts`：mock 方法；
- `src/adapters/lyrion/bodianAdapter.ts`（5 项单测）；
- `folia/src/services/onlineMusic/web/bodian.ts`：Tauri 模式下注册 `bodian` 音源（复用 Folia 登录窗口 / 音源切换 / 曲库 UI），`bootstrap.tsx` 加条件注册；
- `folia/src/services/lyrionPlaybackRuntime.ts`：`trackIdOf` 对 `sourceRef.kind === 'online' && providerId === 'bodian'` 返回 `online:bodian:<mediaId>`，使在线歌曲进入排队与播放；其它在线平台仍返回 `null`（暂不可播）；
- `src/adapters/lyrion/capabilities.ts`：`online.providers` 更新为 `supported`。

## 3. 验证结果

| 门禁 | 结果 |
| :--- | :--- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets --offline -- -D warnings` | PASS |
| `cargo test --workspace --offline` | PASS（含 bodian 6 项、Tauri 命令规范/计数 53、online resolver 1 项） |
| `npx tsc --noEmit` | PASS |
| `npx tsc -p folia/tsconfig.json --noEmit` | PASS |
| `npx vitest run` | PASS（28 文件 / 172 测试） |
| `npm run build:folia` | PASS |

## 4. 已知限制与后续

- **在线播放采用“下载到缓存再看本地文件”**：首次起播需要等待整首下载完成（无流式/边下边播）；后续可改为分块缓存或引擎流式解码。
- **缓存无上限**：目前按文件存在即复用，未做 LRU/容量清理。
- **仅 Bodian**：酷狗/QQ/网易云尚未实现。
- **未做真实网络端到端验证**：当前环境 `rsproxy.cn` 不可达、无法访问真实在线接口；协议依据 `bodian-music-api@0.1.2` 源码逐行移植，并用单测覆盖签名与归一化。
- **`keyring` 在无桌面环境不可用**：降级为内存会话（不跨重启）。
