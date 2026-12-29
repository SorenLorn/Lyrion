# Lyrion — A-Direction Online Provider (Rust) Implementation Report

**Repository**: `SorenLorn/Lyrion`
**Date**: 2026-12-29
**Direction**: A — Rust 在线 Provider（`lyrion-providers` + Tauri IPC + 前端适配）
**Status**: Milestone 1（扫码登录 + 歌单 + 搜索 + 歌曲详情 + 音频地址解析）已实现并验证

---

## 1. 目标与范围

按“A方向”将 Folia 的在线音源能力收回 Rust 核心：Rust 唯一持有在线协议、签名、凭证（OS keyring）与网络访问；前端只做展示与 IPC 适配。

**本里程碑范围**（Bodian / 波点，协议参考 `bodian-music-api@0.1.2`）：

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key` / `login_qr_url` / `login_qr_check` / `login_qr_cancel` / `login_status` / `logout` | `bodian_login_qr_key` / `_url` / `_check` / `_cancel` / `bodian_login_status` / `bodian_logout` |
| 账号歌单 | `user_playlists`（owned + liked + collected） | `bodian_user_playlists` |
| 歌单曲目 | `playlist_tracks`（按 source 分页） | `bodian_playlist_tracks` |
| 搜索 | `search` | `bodian_search` |
| 歌曲详情 | `song_detail` | `bodian_song_detail` |
| 播放地址 | `audio_source`（checkRight + audioUrl，含试听片段） | `bodian_audio_source` |

**本里程碑暂不包含**（后续里程碑）：

- 音频流在线播放：Rust `lyrion-audio` 目前只接受本地文件路径，在线 URL 的流式/缓存播放尚未接入；
- 其他平台（酷狗 / QQ / 网易云等）：仅实现 Bodian；
- 歌词、封面代理、歌单写入、推荐/探索、电台。

## 2. 实现位置

### 2.1 Rust `lyrion-providers::bodian`（`crates/lyrion-providers/src/bodian/mod.rs`）

- 独立 `BodianClient`：持有设备 ID、`reqwest::blocking::Client`、待处理 QR 会话与可选内存会话；
- 桌面协议签名 `sign_query`（md5 + 排序参数 + body 摘要，与 `bodian-music-api` 一致）；
- 桌面请求头（`plat/channel/ver/svrver/api-ver/brand/net/devid/qimei36`）；
- 业务码映射：`407` → `ProviderUnsupported`（地区限制），`11012` → `ProviderAuthFailed`，`20018` → `ProviderUnsupported`；
- 会话持久化：`keyring` crate（`com.sorenlorn.lyrion.bodian` / `session`），keyring 不可用时降级为本次运行内存会话；
- 试听片段：`checkRight.status == 3` 返回 `preview: true` + `clip_start_ms`；
- 6 项单测（签名、歌曲归一化、歌单 source 默认值、设备 ID、QR URL、URL 校验）。

### 2.2 Tauri 宿主编排（`src-tauri/src/lib.rs`）

- `AppState` 增加 `bodian: Arc<Mutex<Option<BodianClient>>>`（惰性初始化）；
- 设备 ID 持久化到数据目录 `bodian_device_id.txt`（32 位 hex）；
- 11 个 `#[tauri::command]`，全部 `async` 且经 `run_blocking` 执行阻塞网络调用；
- 注册进 `tauri::generate_handler!`；命令数 42 → 53；`tauri_commands_are_async_and_blocking_work_runs_inside_run_blocking` 通过。

### 2.3 前端 IPC 与适配

- `src/lib/types.ts`：`BodianNamedRef` / `BodianAlbumRef` / `BodianSong` / `BodianCollection` / `BodianPage` / `BodianUser` / `BodianLoginState` / `BodianAudioSource`；
- `src/lib/ipc.ts`：`IpcBridge` 接口、`realBridge` invoke、`ipc` wrapper 三处均加 11 个 Bodian 方法；
- `src/test/mockIpc.ts`：11 个方法的 mock；
- `src/adapters/lyrion/bodianAdapter.ts`：薄适配器（参数校验 + `normalizeApiError`），5 项单测；
- `folia/src/services/onlineMusic/web/bodian.ts`：在 Tauri 模式（`isTauriRuntime()`）用 Folia 的 `registerFoliumWebSource` 注册 `bodian` 音源，复用 Folia 登录窗口 / 音源切换 / 曲库 UI；`bootstrap.tsx` 中仅在 Tauri 运行时装；
- `src/adapters/lyrion/capabilities.ts`：`online.providers` 从 `unsupported` 更新为 `supported`（列出 12 个接口）。

## 3. 验证结果

| 门禁 | 结果 |
| :--- | :--- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets --offline -- -D warnings` | PASS |
| `cargo test --workspace --offline` | PASS（含 `lyrion-providers` bodian 6 项 + Tauri 命令规范/计数 53） |
| `npx tsc --noEmit` | PASS |
| `npx tsc -p folia/tsconfig.json --noEmit` | PASS |
| `npx vitest run` | PASS（28 文件 / 172 测试，含 bodianAdapter 5 项） |

## 4. 已知限制与后续

- **在线播放尚未接入**：`lyrionPlaybackRuntime.playSong` 仍只接受本地曲库曲目（在线歌曲 `sourceRef.kind='online'` 无本地 trackId）。需要下一里程碑给 `lyrion-audio` 增加 URL 流式/缓存播放（或先下载到缓存再本地加载），并在 `player_set_queue`/`resolve_track` 支持在线 track 记录。
- **仅支持 Bodian**：酷狗/QQ/网易云的 Rust 在线 Provider 尚未实现（酷狗协议需 AES/RSA/复杂签名，工作量大；网易云不随 Folia 源码包）。
- **未做真实网络端到端验证**：当前环境 `rsproxy.cn` 不可达、无法访问真实在线接口；登录/歌单流程的协议正确性依据 `bodian-music-api@0.1.2` 源码逐行移植，并用单测覆盖签名与归一化。
- **`keyring` 在 CI/无桌面环境不可用**：降级为内存会话，不会丢本次运行登录，但不跨重启。
