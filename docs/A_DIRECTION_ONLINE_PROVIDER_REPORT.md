# Lyrion — A-Direction Online Provider (Rust) Implementation Report

**Repository**: `SorenLorn/Lyrion`
**Date**: 2027-01-01
**Direction**: A — Rust 在线 Provider（`lyrion-providers` + Tauri IPC + 前端适配）
**Status**: Milestone 4（新增网易云音乐 NetEase Cloud 与 QQ 音乐 Rust 在线 Provider，修复登录二维码图片渲染，四个扫码平台均可「扫码登录 → 拉取歌单 → 在线播放」）

---

## 1. 目标与范围

按“A方向”将 Folia 的在线音源能力收回 Rust 核心：Rust 唯一持有在线协议、签名、凭证（OS keyring）、网络访问与音频缓存；前端只做展示与 IPC 适配。Folia 自带的扫码平台（波点 / 酷狗 / QQ）以及外部网易云音源，均已由 Rust 原生协议客户端实现。

在线曲目统一使用 `online:<provider>:<mediaId>` 曲目 ID：

| 平台 | provider | 曲目 ID 形式 | 缓存目录 |
| :--- | :--- | :--- | :--- |
| 波点 Bodian | `bodian` | `online:bodian:<musicId>` | `<data_dir>/online_audio/bodian/` |
| 酷狗 KuGou | `kugou` | `online:kugou:<albumAudioId>\|<hash>` | `<data_dir>/online_audio/kugou/` |
| 网易云 NetEase | `netease` | `online:netease:<songId>` | `<data_dir>/online_audio/netease/` |
| QQ 音乐 | `qq` | `online:qq:<songmid>` | `<data_dir>/online_audio/qq/` |

### 1.1 Bodian / 波点（协议参考 `bodian-music-api@0.1.2`）

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key` / `login_qr_url` / `login_qr_check` / `login_qr_cancel` / `login_status` / `logout` | `bodian_login_qr_key` / `_url` / `_check` / `_cancel` / `bodian_login_status` / `bodian_logout` |
| 账号歌单 | `user_playlists`（owned + liked + collected） | `bodian_user_playlists` |
| 歌单曲目 | `playlist_tracks`（按 source 分页） | `bodian_playlist_tracks` |
| 搜索 | `search` | `bodian_search` |
| 歌曲详情 | `song_detail` | `bodian_song_detail` |
| 播放地址 | `audio_source`（checkRight + audioUrl，含试听片段） | `bodian_audio_source` |
| 在线播放 | `BodianOnlineResolver`：元数据 + 下载到缓存 → `AudioEngine::load` | （由播放器内部解析） |

### 1.2 KuGou / 酷狗（协议参考 KuGouMusicApi v1.6.0）

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key` / `login_qr_url` / `login_qr_check` / `login_qr_cancel` / `login_status` / `logout` | `kugou_login_qr_key` / `_url` / `_check` / `_cancel` / `kugou_login_status` / `kugou_logout` |
| 设备注册 | `register_dev`（RSA + AES-128-CBC 信封取 `dfid`，失败降级匿名 `-`） | （内部调用） |
| 账号歌单 | `user_playlists`（`/v7/get_all_list`，owned + collected） | `kugou_user_playlists` |
| 歌单曲目 | `playlist_tracks`（`/pubsongs/v2/get_other_list_file_nofilt`） | `kugou_playlist_tracks` |
| 搜索 | `search`（`/v3/search/song`） | `kugou_search` |
| 歌曲详情 | `song_detail`（按 `album_audio_id` 检索归一化） | `kugou_song_detail` |
| 播放地址 | `audio_source`（`/v5/url`，`standard`→128 / `high`→320 / `lossless`·`hires`→flac） | `kugou_audio_source` |
| 在线播放 | `KugouOnlineResolver`：元数据 + 下载到缓存 → `AudioEngine::load` | （由播放器内部解析） |

### 1.3 NetEase Cloud / 网易云音乐（协议参考 `@neteasecloudmusicapienhanced/api@4.41.1` 的经典 weapi 流程）

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key`（`/api/login/qrcode/unikey`）/ `login_qr_url`（SVG 二维码图片）/ `login_qr_check`（`/api/login/qrcode/client/login` 800/801/802/803）/ `login_qr_cancel` / `login_status`（`/api/w/nuser/account/get`）/ `logout` | `netease_login_qr_key` / `_url` / `_check` / `_cancel` / `netease_login_status` / `netease_logout` |
| 账号歌单 | `user_playlists`（`/api/user/playlist`，标记 `is_owned` / `is_liked`） | `netease_user_playlists` |
| 歌单曲目 | `playlist_tracks`（`/api/v6/playlist/detail` 取 `trackIds` 分页 + `/api/v3/song/detail`） | `netease_playlist_tracks` |
| 搜索 | `search`（`/api/cloudsearch/pc`） | `netease_search` |
| 歌曲详情 | `song_detail`（`/api/v3/song/detail`） | `netease_song_detail` |
| 播放地址 | `audio_source`（`/api/song/enhance/player/url/v1`，`standard` / `exhigh` / `lossless` / `hires`，含试听片段 `freeTrialInfo`） | `netease_audio_source` |
| 在线播放 | `NeteaseOnlineResolver`：元数据 + 下载到缓存 → `AudioEngine::load` | （由播放器内部解析） |

### 1.4 QQ Music / QQ 音乐（协议参考 `@yakult-green-tea/qq-music-api@3.3.9`）

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key`（QQ Connect `ptqrshow` 取 PNG + `qrsig`）/ `login_qr_url`（`data:image/png;base64` 二维码图片）/ `login_qr_check`（`ptqrlogin` 66/67/65/0 → `check_sig` → `login_jump` → `oauth2.0/authorize` → musicu `QQConnectLogin.LoginServer.QQLogin` 换 `musickey`）/ `login_qr_cancel` / `login_status`（`GetLoginUserInfo` 校验）/ `logout` | `qq_login_qr_key` / `_url` / `_check` / `_cancel` / `qq_login_status` / `qq_logout` |
| 账号歌单 | `user_playlists`（`GetPlaylistByUin` 自建 + `CgiGetPlaylistFavInfo` 收藏） | `qq_user_playlists` |
| 歌单曲目 | `playlist_tracks`（`music.srfDissInfo.aiDissInfo/uniform_get_Dissinfo`） | `qq_playlist_tracks` |
| 搜索 | `search`（`music.search.SearchCgiService/DoSearchForQQMusicLite` 精简版匿名搜索） | `qq_search` |
| 歌曲详情 | `song_detail`（`music.pf_song_detail_svr/get_song_detail_yqq`） | `qq_song_detail` |
| 播放地址 | `audio_source`（登录：网页播放器身份 `music.vkey.GetVkey/UrlGetVkey`；匿名回退：`vkey.GetVkeyServer/CgiGetVkey`，按 128/320/flac/ape 映射文件名） | `qq_audio_source` |
| 在线播放 | `QqOnlineResolver`：元数据 + 下载到缓存 → `AudioEngine::load` | （由播放器内部解析） |

**尚未包含**（后续里程碑）：

- 歌词、封面代理、歌单写入、红心/收藏、推荐/探索、电台、听歌排行；
- 在线音频流式播放（当前为下载到本地缓存再播放，首次起播有下载等待）；
- 缓存淘汰策略（当前无上限清理，仅按文件存在判断）；
- QQ 音乐真实登录后的端到端联调（`ptlogin` 匿名流程已实测；带凭证的歌单/播放需用户手机扫码确认，未在自动化环境验证）。

## 2. 实现位置

### 2.1 Rust `lyrion-providers::bodian`（`crates/lyrion-providers/src/bodian/mod.rs`）

- `BodianClient`：设备 ID、`reqwest::blocking::Client`、待处理 QR 会话与内存会话；
- 桌面协议签名 `sign_query`（md5 + 排序参数 + body 摘要）；
- `CallKind` 收拢协议调用形态（`SignedPublic` / `SignedPost` / `SignedAuth` / `Authed` / `Public`）；
- 会话持久化：`keyring` crate（`com.sorenlorn.lyrion.bodian` / `session`），不可用降级内存会话；
- `download_audio`（http(s) 校验、512 MiB 上限、临时文件原子改名）；
- `resolve_online_track`：`song_detail` 取元数据与 `freeSign` → `audio_source` 取 URL → 下载缓存 → 返回 `(BodianSong, 缓存路径)`；
- 6 项单测。

### 2.2 Rust `lyrion-providers::kugou`（`crates/lyrion-providers/src/kugou/mod.rs`）

- `KugouClient::new(guid)`：由持久 GUID（`<data_dir>/kugou_guid.txt`）派生 `mid`（MD5 十六进制转十进制大数）；
- 签名：Web / Android / 注册（AES-128-CBC + RSA PKCS#1 v1.5 信封取 `dfid`）、请求 key（`sign_key`）；
- 会话持久化：`keyring` crate（`com.sorenlorn.lyrion.kugou` / `session`）；
- `resolve_online_track`：`song_detail` → `audio_source` → 下载缓存 → 返回 `(KugouSong, 缓存路径)`，缓存文件 `kugou-<albumAudioId>.<ext>`；
- 14 项单测。

### 2.3 Rust `lyrion-providers::netease`（`crates/lyrion-providers/src/netease/mod.rs`）

- `NeteaseClient`：`weapi` 加密（AES-128-CBC 两次 + 无填充 RSA modpow，公钥由 SPKI DER 解析出 128 字节模数；固定密钥向量单测与参考实现逐字节一致）；cookie jar（登录 Cookie + 客户端默认 Cookie + 响应 `Set-Cookie` 合并）；待处理 QR 会话；
- 会话持久化：`keyring` crate（`com.sorenlorn.lyrion.netease` / `session`），保存账户资料与 Cookie；不可用降级内存会话；
- `resolve_online_track`：`song_detail` → `audio_source` → 下载缓存 → 返回 `(NeteaseSong, 缓存路径)`，缓存文件 `netease-<songId>.<ext>`；
- 9 项单测（weapi 向量、RSA 模数、随机 key、二维码图片、音质映射、歌曲/歌单归一化、ID 校验、Cookie/URL 工具）。

### 2.4 Rust `lyrion-providers::qq`（`crates/lyrion-providers/src/qq/mod.rs`）

- `QqClient`：ptlogin 扫码（`ptqrshow` PNG 校验与 `qrsig` 提取、`hash33` `ptqrtoken`、`ptuiCB` 解析、`check_sig` → `login_jump` → `authorize` → `QQLogin` 换凭证）；musicu 传输（匿名精简版搜索、匿名详情、匿名 `CgiGetVkey`、带凭证网页播放器身份 `comm + g_tk + Cookie` 的 `UrlGetVkey` / 歌单读取）；
- 会话持久化：`keyring` crate（`com.sorenlorn.lyrion.qq` / `session`），保存 `musicid` / `musickey` / 昵称头像等；不可用降级内存会话；
- `resolve_online_track`：`song_detail` 取 `media_mid` → `audio_source`（带凭证尝试，失败回退匿名 128）→ 下载缓存 → 返回 `(QqSong, 缓存路径)`，缓存文件 `qq-<songmid>.<ext>`；
- 11 项单测（`hash33`、`ptuiCB`、可信跳转校验、查询参数、音质/文件名映射、搜索条目归一化、vkey 解析、歌单归一化、凭证校验、songmid 校验、Cookie 域名提取）。

### 2.5 共享二维码图片工具（`crates/lyrion-providers/src/qr.rs`）

- `qr_svg_data_url`：用 `qrcode` crate 生成 SVG QR 并编码为 `data:image/svg+xml;base64,...`；
- Folia 登录窗口把 `createQr(key)` 的返回值作为 `<img src>` 渲染，因此四个平台的 `*_login_qr_url` 现均返回可直接显示的二维码图片 data URL（波点 / 酷狗 / 网易云为 SVG，QQ 为 ptlogin 直出的 PNG）；
- 2 项单测。

### 2.6 播放器在线解析（`src-tauri/src/player/online.rs` + `mod.rs`）

- `OnlineResolver` trait：`handles(track_id)` / `resolve_summary` / `resolve_track`；
- `BodianOnlineResolver`、`KugouOnlineResolver`、`NeteaseOnlineResolver`、`QqOnlineResolver`：各自共享客户端槽位、缓存目录、内存元数据缓存；
- `CompositeOnlineResolver`：按 `online:bodian:` / `online:kugou:` / `online:netease:` / `online:qq:` 前缀路由；
- `resolve_summary` 只取元数据（不下载全部队列）；只有起始曲目 `resolve_track` 才触发下载。

### 2.7 Tauri 宿主（`src-tauri/src/lib.rs`）

- `AppState` 新增 `netease` / `qq` 共享槽位（与 `bodian` / `kugou` 同构），`setup_state` 构造四个 resolver 组成 `CompositeOnlineResolver`；
- 新增 22 个 `#[tauri::command]`（NetEase 11 个 + QQ 11 个），全部 `async` 且经 `run_blocking`；注册进 `generate_handler!`（64 → 86 条）；
- `src-tauri/src/lib.rs` 单测命令计数断言同步为 86。

### 2.8 前端与 Folia

- `src/lib/types.ts`：NetEase / QQ DTO；
- `src/lib/ipc.ts`：`IpcBridge` + `realBridge` + `ipc` wrapper 三处接入 22 个方法；
- `src/test/mockIpc.ts`：22 个 mock 方法；
- `src/adapters/lyrion/neteaseAdapter.ts`、`qqAdapter.ts`（各 5 项单测）；
- `src/adapters/lyrion/capabilities.ts`：`online.providers` 更新为包含四个平台的 44 个在线 IPC 命令；
- `folia/src/services/onlineMusic/web/neteaseLyrion.ts`、`qqLyrion.ts`：Tauri 模式下注册 `netease` / `qq` 音源（`auth@1`、`library@1`、`catalog@1`、`songs@1`、`playback.audio@1`、`search@1`）；`bootstrap.tsx` 内 `isTauriRuntime()` 分支依次注册 `bodian` / `kugou` / `netease` / `qq`；
- `folia/src/services/lyrionPlaybackRuntime.ts`：`trackIdOf` 新增 `netease` → `online:netease:<songId>`、`qq` → `online:qq:<songmid>` 映射。

## 3. 验证结果

| 门禁 | 结果 |
| :--- | :--- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets --offline -- -D warnings` | PASS |
| `cargo test --workspace --offline` | PASS（`lyrion_providers` 57 项：bodian 6、kugou 14、netease 9、qq 11、qr 2、local 15；Tauri 命令规范/计数 86；0 failed） |
| `npm run typecheck` | PASS |
| `npm run typecheck:folia` | PASS |
| `npm test` | PASS（31 文件 / 187 测试） |
| `npm run build:folia` | PASS |

### 3.1 真实网络冒烟（匿名接口，临时探针程序已删除）

在本机可联网环境下，用临时 Rust 探针直接驱动新增的 `NeteaseClient` / `QqClient`：

- **网易云**：`login_qr_key` 返回 unikey、`login_qr_url` 返回 SVG data URL、`login_qr_check` 返回 `waiting`；`search("纯音乐")` 返回 3 条并带 `total`；`song_detail` 返回时长等元数据；`audio_source(standard)` 返回可播放 URL；`download_audio` 实际下载 3,843,178 字节到临时文件。
- **QQ 音乐**：`login_qr_key` 返回 `qrsig` 与 PNG data URL、`login_qr_check` 返回 `waiting`；`search("周杰伦")` 返回 3 条（含 `media_mid`）与 `total=998`；`song_detail` 返回时长等元数据。匿名 `CgiGetVkey` 请求格式与参考实现一致，但上游对匿名请求返回空 `purl`（`result: 104003`），符合 QQ 需登录才能取播放链接的现状。
- 注：真实扫码确认需要用户手机操作，未在自动化环境执行；Web 端 `weapi`、ptlogin、musicu 的协议细节均通过离线单测覆盖。

## 4. 已知限制与后续

- **在线播放采用“下载到缓存再看本地文件”**：首次起播需要等待整首下载完成（无流式/边下边播）；后续可改为分块缓存或引擎流式解码。
- **缓存无上限**：目前按文件存在即复用，未做 LRU/容量清理。
- **QQ 音乐带凭证接口未做真实登录验证**：歌单读取与 `UrlGetVkey` 按参考实现的网页播放器身份（`ct: 24`、`platform: yqq.json`、`g_tk` 由 `musickey` 计算）实现；如上游对网页身份有额外限制，可能需要在后续补充参考包的完整 Android 设备身份/QIMEI 流程。
- **网易云只实现 `weapi` 经典流程**：未实现新版 `xeapi` / `neapi` / 匿名 `MUSIC_A` 注册；若上游未来下线 `weapi` 需跟进（当前实测 `weapi` 的 unikey / 搜索 / 详情 / 播放地址均可用）。
- **其余平台**：Apple Music / Spotify / YouTube Music / 飞牛 / 洛雪未接入；歌词、封面代理、歌单写入、推荐等能力仍不在范围。
- **`keyring` 在无桌面环境不可用**：降级为内存会话（不跨重启）。
