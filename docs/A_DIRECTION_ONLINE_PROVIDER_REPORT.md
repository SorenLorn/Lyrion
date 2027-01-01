# Lyrion — A-Direction Online Provider (Rust) Implementation Report

**Repository**: `SorenLorn/Lyrion`
**Date**: 2027-01-01
**Direction**: A — Rust 在线 Provider（`lyrion-providers` + Tauri IPC + 前端适配）
**Status**: Milestone 3（新增酷狗 KuGou Rust 在线 Provider 与在线播放：`online:kugou:<albumAudioId>|<hash>` → Rust 解析 → 下载缓存 → 本地引擎播放）

---

## 1. 目标与范围

按“A方向”将 Folia 的在线音源能力收回 Rust 核心：Rust 唯一持有在线协议、签名、凭证（OS keyring）、网络访问与音频缓存；前端只做展示与 IPC 适配。

### 1.1 已实现能力（Bodian / 波点，协议参考 `bodian-music-api@0.1.2`）

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key` / `login_qr_url` / `login_qr_check` / `login_qr_cancel` / `login_status` / `logout` | `bodian_login_qr_key` / `_url` / `_check` / `_cancel` / `bodian_login_status` / `bodian_logout` |
| 账号歌单 | `user_playlists`（owned + liked + collected） | `bodian_user_playlists` |
| 歌单曲目 | `playlist_tracks`（按 source 分页） | `bodian_playlist_tracks` |
| 搜索 | `search` | `bodian_search` |
| 歌曲详情 | `song_detail` | `bodian_song_detail` |
| 播放地址 | `audio_source`（checkRight + audioUrl，含试听片段） | `bodian_audio_source` |
| 在线播放 | `OnlineResolver` + `BodianOnlineResolver`：`online:bodian:<musicId>` → 元数据 + 下载到 `<data_dir>/online_audio/bodian/` → 交给 `AudioEngine::load` | （由播放器内部解析，管理器走既有 `player_set_queue` / `player_load`） |

### 1.2 已实现能力（KuGou / 酷狗，协议参考 KuGouMusicApi v1.6.0）

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key` / `login_qr_url` / `login_qr_check` / `login_qr_cancel` / `login_status` / `logout` | `kugou_login_qr_key` / `_url` / `_check` / `_cancel` / `kugou_login_status` / `kugou_logout` |
| 设备注册 | `register_dev`（RSA + AES-128-CBC 信封取 `dfid`，失败降级匿名 `-`） | （内部调用） |
| 账号歌单 | `user_playlists`（`/v7/get_all_list`，owned + collected） | `kugou_user_playlists` |
| 歌单曲目 | `playlist_tracks`（`/pubsongs/v2/get_other_list_file_nofilt`） | `kugou_playlist_tracks` |
| 搜索 | `search`（`/v3/search/song`） | `kugou_search` |
| 歌曲详情 | `song_detail`（按 `album_audio_id` 检索归一化） | `kugou_song_detail` |
| 播放地址 | `audio_source`（`/v5/url`，`standard`→128 / `high`→320 / `lossless`·`hires`→flac） | `kugou_audio_source` |
| 在线播放 | `KugouOnlineResolver` + `CompositeOnlineResolver`：`online:kugou:<albumAudioId>\|<hash>` → 元数据 + 下载到 `<data_dir>/online_audio/kugou/` → 交给 `AudioEngine::load` | （由播放器内部解析，管理器走既有 `player_set_queue` / `player_load`） |

**尚未包含**（后续里程碑）：

- 其他平台（QQ / 网易云等）的 Rust 在线 Provider；
- 酷狗歌词、封面代理、歌单写入、推荐/探索、电台；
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

### 2.2 Rust `lyrion-providers::kugou`（`crates/lyrion-providers/src/kugou/mod.rs`）

- `KugouClient::new(guid)`：由持久 GUID（`<data_dir>/kugou_guid.txt`）派生 `mid`（MD5 十六进制转十进制大数）；`reqwest::blocking::Client`；待处理 QR 会话与内存会话；
- 签名：Web（`signature_web_params`，salt `NVPh5oo715z5DIWAeQlhMDsWXXQV4hwt`）、Android（`signature_android_params`，salt `OIlwieks28dk2k092lksi2UIkp`，含 JSON body）、请求 key（`sign_key`，salt `57ae12eb6890223e355ccfcb74edf70d`）、设备注册（`register_dev`：AES-128-CBC 加密设备信息 + RSA PKCS#1 v1.5 加密信封，获取 `dfid`）；
- 会话持久化：`keyring` crate（`com.sorenlorn.lyrion.kugou` / `session`），不可用降级内存会话；
- `download_audio`（http(s) 校验、512 MiB 上限、临时文件原子改名）；
- `resolve_online_track`：`song_detail` → `audio_source` → 下载缓存 → 返回 `(KugouSong, 缓存路径)`，缓存文件 `kugou-<albumAudioId>.<ext>`；
- 14 项单测（Web/Android/注册签名、`calculate_mid`、`sign_key`、媒体 ID 往返与校验、歌曲归一化、时长秒/毫秒启发式、歌单归一化、AES 往返、QR URL、GUID 校验、URL 校验）。

### 2.3 播放器在线解析（`src-tauri/src/player/online.rs` + `service.rs`）

- `OnlineResolver` trait：`handles(track_id)` / `resolve_summary` / `resolve_track`；
- `BodianOnlineResolver` / `KugouOnlineResolver`：各自共享客户端槽位、设备身份、缓存目录（`<data_dir>/online_audio/<provider>`）、内存元数据缓存；
- `CompositeOnlineResolver`：按 `online:bodian:` / `online:kugou:` 前缀路由；
- `PlayerLoopState` 的 `online` 字段由 `setup_state` 传入 `CompositeOnlineResolver`；
- `resolve_track`：`online:` 前缀交 `OnlineResolver`，其余保持原 SQLite 路径；
- `resolve_summary`：`set_queue` 只取元数据（不下载全部队列）；只有起始曲目 `resolve_track` 才触发下载；
- 测试 `online_track_ids_resolve_through_online_resolver`（混合本地 + 在线队列、按索引起播、单曲 `load`）。

### 2.4 Tauri 宿主（`src-tauri/src/lib.rs`）

- `AppState.bodian` / `AppState.kugou` 共享槽位，与对应 `OnlineResolver` 复用同一 `Arc<Mutex<...>>`；
- `setup_state` 构造 `CompositeOnlineResolver(vec![bodian_resolver, kugou_resolver])` 传入 `PlayerService::start`；
- Bodian 11 个 + KuGou 11 个 `#[tauri::command]`，全部 `async` 且经 `run_blocking`；注册进 `generate_handler!`（42 → 53 → 64 条）。

### 2.5 前端

- `src/lib/types.ts`：Bodian / KuGou DTO；
- `src/lib/ipc.ts`：`IpcBridge` + `realBridge` + `ipc` wrapper 三处接入；
- `src/test/mockIpc.ts`：mock 方法；
- `src/adapters/lyrion/bodianAdapter.ts`（5 项单测）、`kugouAdapter.ts`（5 项单测）；
- `folia/src/services/onlineMusic/web/bodian.ts`、`kugouLyrion.ts`：Tauri 模式下注册 `bodian` / `kugou` 音源（复用 Folia 登录窗口 / 音源切换 / 曲库 UI），`bootstrap.tsx` 加条件注册；
- `folia/src/services/lyrionPlaybackRuntime.ts`：`trackIdOf` 对在线歌曲按 provider 映射 `online:<provider>:<mediaId>`（Bodian 为 `<musicId>`；KuGou 为 `<albumAudioId>|<hash>`，无 hash 时退回 `<albumAudioId>`），其它在线平台仍返回 `null`（暂不可播）；
- `src/adapters/lyrion/capabilities.ts`：`online.providers` 更新为 `supported`，含全部 22 个在线 IPC 命令。

## 3. 验证结果

| 门禁 | 结果 |
| :--- | :--- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets --offline -- -D warnings` | PASS |
| `cargo test --workspace --offline` | PASS（`lyrion_providers` 35 项，其中 `kugou` 14 项；Tauri 命令规范/计数 64；online resolver 1 项；0 failed） |
| `npm run typecheck` | PASS |
| `npm run typecheck:folia` | PASS |
| `npm test` | PASS（29 文件 / 177 测试） |
| `npm run build:folia` | PASS |

## 4. 已知限制与后续

- **在线播放采用“下载到缓存再看本地文件”**：首次起播需要等待整首下载完成（无流式/边下边播）；后续可改为分块缓存或引擎流式解码。
- **缓存无上限**：目前按文件存在即复用，未做 LRU/容量清理。
- **仅 Bodian 与 KuGou**：QQ / 网易云等平台尚未实现。
- **KuGou `song_detail` 依赖搜索**：按 `album_audio_id:` 关键词调用 `/v3/search/song` 并取首条匹配，若上游检索行为变化需改用专门接口。
- **未做真实网络端到端验证**：当前环境 `rsproxy.cn` 不可达、无法访问真实在线接口；协议依据参考源码逐行移植，并用单测覆盖签名与归一化。
- **`keyring` 在无桌面环境不可用**：降级为内存会话（不跨重启）。
