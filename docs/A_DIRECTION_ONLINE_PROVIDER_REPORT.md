# Lyrion — A-Direction Online Provider (Rust) Implementation Report

**Repository**: `SorenLorn/Lyrion`
**Date**: 2027-01-01
**Direction**: A — Rust 在线 Provider（`lyrion-providers` + Tauri IPC + 前端适配）
**Status**: Milestone 5（在四平台扫码/歌单/播放基础上补齐：在线歌词 `lyrics@1`、在线封面/头像代理 `lyrion-cover`、在线音频缓存清理）

---

## 1. 目标与范围

按“A方向”将 Folia 的在线音源能力收回 Rust 核心：Rust 唯一持有在线协议、签名、凭证（OS keyring）、网络访问、封面代理与音频缓存；前端只做展示与 IPC 适配。Folia 自带的扫码平台（波点 / 酷狗 / QQ）以及外部网易云音源，均已由 Rust 原生协议客户端实现。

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
| 扫码登录 | `login_qr_key` / `login_qr_url`（SVG 二维码图片）/ `login_qr_check` / `login_qr_cancel` / `login_status` / `logout` | `bodian_login_qr_key` / `_url` / `_check` / `_cancel` / `bodian_login_status` / `bodian_logout` |
| 账号歌单 | `user_playlists`（owned + liked + collected） | `bodian_user_playlists` |
| 歌单曲目 | `playlist_tracks`（按 source 分页） | `bodian_playlist_tracks` |
| 搜索 | `search` | `bodian_search` |
| 歌曲详情 | `song_detail` | `bodian_song_detail` |
| 播放地址 | `audio_source`（checkRight + audioUrl，含试听片段） | `bodian_audio_source` |
| 歌词 | `lyric`（`mlyric.kuwo.cn/mobi.s`；解码 `<kuwo>` 逐字时间与 `[kuwo:factors]` 八进制系数，返回 LRC + AWLRC） | `bodian_lyric` |
| 在线播放 | `BodianOnlineResolver`：元数据 + 下载到缓存 → `AudioEngine::load` | （由播放器内部解析） |

### 1.2 KuGou / 酷狗（协议参考 KuGouMusicApi v1.6.0）

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key` / `login_qr_url`（SVG 二维码图片）/ `login_qr_check` / `login_qr_cancel` / `login_status` / `logout` | `kugou_login_qr_key` / `_url` / `_check` / `_cancel` / `kugou_login_status` / `kugou_logout` |
| 设备注册 | `register_dev`（RSA + AES-128-CBC 信封取 `dfid`，失败降级匿名 `-`） | （内部调用） |
| 账号歌单 | `user_playlists`（`/v7/get_all_list`，owned + collected） | `kugou_user_playlists` |
| 歌单曲目 | `playlist_tracks`（`/pubsongs/v2/get_other_list_file_nofilt`） | `kugou_playlist_tracks` |
| 搜索 | `search`（`/v3/search/song`） | `kugou_search` |
| 歌曲详情 | `song_detail`（按 `album_audio_id` 检索归一化） | `kugou_song_detail` |
| 播放地址 | `audio_source`（`/v5/url`，`standard`→128 / `high`→320 / `lossless`·`hires`→flac） | `kugou_audio_source` |
| 歌词 | `lyric`（`lyrics.kugou.com/v1/search` + `/download`，Android 签名；KRC 解密：跳 4 字节 `krc1` → XOR → zlib 解压；`contenttype != 0` 时为 LRC） | `kugou_lyric` |
| 在线播放 | `KugouOnlineResolver`：元数据 + 下载到缓存 → `AudioEngine::load` | （由播放器内部解析） |

### 1.3 NetEase Cloud / 网易云音乐（协议参考 `@neteasecloudmusicapienhanced/api@4.41.1` 的经典 weapi 流程）

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key`（`/api/login/qrcode/unikey`）/ `login_qr_url`（SVG 二维码图片）/ `login_qr_check`（800/801/802/803）/ `login_qr_cancel` / `login_status`（`/api/w/nuser/account/get`）/ `logout` | `netease_login_qr_key` / `_url` / `_check` / `_cancel` / `netease_login_status` / `netease_logout` |
| 账号歌单 | `user_playlists`（`/api/user/playlist`，标记 `is_owned` / `is_liked`） | `netease_user_playlists` |
| 歌单曲目 | `playlist_tracks`（`/api/v6/playlist/detail` 取 `trackIds` 分页 + `/api/v3/song/detail`） | `netease_playlist_tracks` |
| 搜索 | `search`（`/api/cloudsearch/pc`） | `netease_search` |
| 歌曲详情 | `song_detail`（`/api/v3/song/detail`） | `netease_song_detail` |
| 播放地址 | `audio_source`（`/api/song/enhance/player/url/v1`，`standard` / `exhigh` / `lossless` / `hires`，含试听片段） | `netease_audio_source` |
| 歌词 | `lyric`（`/api/song/lyric?id=..&lv=1&kv=1&tv=-1&rv=1`：主歌词 LRC + 翻译 `tlyric` + 罗马音 `romalrc` + 纯音乐标记 `pureMusic`） | `netease_lyric` |
| 在线播放 | `NeteaseOnlineResolver`：元数据 + 下载到缓存 → `AudioEngine::load` | （由播放器内部解析） |

### 1.4 QQ Music / QQ 音乐（协议参考 `@yakult-green-tea/qq-music-api@3.3.9`）

| 能力 | Rust 实现 | IPC 命令 |
| :--- | :--- | :--- |
| 扫码登录 | `login_qr_key`（`ptqrshow` 取 PNG + `qrsig`）/ `login_qr_url`（PNG data URL）/ `login_qr_check`（`ptqrlogin` 66/67/65/0 → `check_sig` → `login_jump` → `oauth2.0/authorize` → `QQConnectLogin.LoginServer.QQLogin`）/ `login_qr_cancel` / `login_status` / `logout` | `qq_login_qr_key` / `_url` / `_check` / `_cancel` / `qq_login_status` / `qq_logout` |
| 账号歌单 | `user_playlists`（`GetPlaylistByUin` 自建 + `CgiGetPlaylistFavInfo` 收藏） | `qq_user_playlists` |
| 歌单曲目 | `playlist_tracks`（`music.srfDissInfo.aiDissInfo/uniform_get_Dissinfo`） | `qq_playlist_tracks` |
| 搜索 | `search`（`music.search.SearchCgiService/DoSearchForQQMusicLite` 精简版匿名搜索） | `qq_search` |
| 歌曲详情 | `song_detail`（`music.pf_song_detail_svr/get_song_detail_yqq`） | `qq_song_detail` |
| 播放地址 | `audio_source`（登录：网页播放器身份 `music.vkey.GetVkey/UrlGetVkey`；匿名回退：`vkey.GetVkeyServer/CgiGetVkey`，128/320/flac/ape 文件名映射） | `qq_audio_source` |
| 歌词 | `lyric`（精简版 musicu `music.musichallSong.PlayLyricInfo/GetPlayLyricInfo`；按参考 `qrcDecrypt` 移植的 3DES + zlib 解密，输出 QRC XML 或 LRC，含翻译/罗马音） | `qq_lyric` |
| 在线播放 | `QqOnlineResolver`：元数据 + 下载到缓存 → `AudioEngine::load` | （由播放器内部解析） |

### 1.5 横切能力

- **在线歌词 `lyrics@1`**：四个 Folia 音源均声明 `lyrics@1`（`access: 'anonymous'`），按契约返回 `main` / `wordByWord`：Bodian 为 LRC + `awlrc`；KuGou 为 `krc`（同时作为 `main` 与 `wordByWord`）或 `lrc`；NetEase 为 LRC + 翻译/罗马音 + `isPureMusic`；QQ 为 `qrc`（`wordByWord`）或 `lrc`（`main`），翻译/罗马音随附。
- **在线封面/头像代理**：新增 `lyrion-cover` 自定义协议（`http://lyrion-cover.localhost/online?url=<encoded>`）。Rust 只允许抓取各平台 CDN 白名单域名（`.music.126.net`、`.gtimg.cn`、`.qlogo.cn`、`.qq.com`、`.kugou.com`、`.kugoucdn.com`、`.kuwo.cn`、`.kwcdn.com`），仅接受 `image/*`、上限 8 MiB，返回 `Cache-Control: max-age=3600`；Folia 四个音源在 `toSourceSong` / `toSourceCollection` / `getLoginStatus` 中统一将远程封面与头像改写为该代理地址，绕过 WebView CSP 对远程图片的拦截。
- **在线音频缓存清理**：每个平台缓存目录上限 512 MiB（`cache::DEFAULT_CACHE_LIMIT_BYTES`）。每次下载后按修改时间从旧到新删除，直到总大小不超上限；当前正在播放/刚下载的文件永不删除，残留 `.part` 临时文件一律清理。

### 1.6 尚未包含（后续里程碑）

- 歌单写入/收藏/红心（`mutations@1`）、推荐/探索（`recommendations@1` / `explore@1`）、电台、听歌排行、听歌上报（`reports@1`）；
- 在线音频流式播放（当前为下载到本地缓存再播放，首次起播有下载等待）；
- QQ 音乐真实登录后的端到端联调（`ptlogin` 匿名流程与歌词已实测；带凭证的歌单/播放需用户手机扫码确认，未在自动化环境验证）；
- 其他平台（Apple Music / Spotify / YouTube Music / 飞牛 / 洛雪）。

## 2. 实现位置

### 2.1 Rust `lyrion-providers` 共享模块

- `bodian/mod.rs`：`BodianClient`（签名、QR、会话 keyring、歌单、搜索、详情、播放地址、歌词解码、`download_audio`、`resolve_online_track`、缓存清理）；
- `kugou/mod.rs`：`KugouClient`（Web/Android/注册签名、`register_dev`、QR、会话 keyring、歌单、搜索、详情、播放地址、歌词与 KRC 解码、下载与缓存清理）；
- `netease/mod.rs`：`NeteaseClient`（`weapi` 加密、cookie jar、QR、会话 keyring、歌单、曲目、搜索、详情、播放地址、歌词、下载与缓存清理）；
- `qq/mod.rs` + `qq/qrc.rs`：`QqClient`（ptlogin QR 与凭证交换、musicu 网页播放器/匿名传输、歌单、搜索、详情、播放地址、歌词与 QRC 解密、下载与缓存清理）；
- `qr.rs`：`qr_svg_data_url`（`qrcode` crate → SVG data URL）；
- `cover.rs`：`cover_proxy_target` / `validate_cover_url` / `fetch_cover`（封面代理与域名白名单）；
- `cache.rs`：`prune_cache_dir`（按 mtime 清理，保留当前文件，清理 `.part`）。

### 2.2 播放器在线解析（`src-tauri/src/player/online.rs` + `mod.rs`）

- `OnlineResolver` trait + `BodianOnlineResolver` / `KugouOnlineResolver` / `NeteaseOnlineResolver` / `QqOnlineResolver`；
- `CompositeOnlineResolver` 按 `online:bodian:` / `online:kugou:` / `online:netease:` / `online:qq:` 前缀路由；`resolve_summary` 不下载，`resolve_track` 才下载。

### 2.3 Tauri 宿主（`src-tauri/src/lib.rs`）

- `AppState` 持有 `bodian` / `kugou` / `netease` / `qq` 客户端槽位；`setup_state` 注册四个 resolver；
- 注册 `lyrion-cover` 自定义协议处理器（`cover_protocol_response`）；
- 四平台共 48 个 `#[tauri::command]`（每个平台 11 个主命令 + 1 个 `*_lyric` 命令）；生成 handler 共 90 条；单测命令计数断言 90。

### 2.4 前端与 Folia

- `src/lib/types.ts` / `src/lib/ipc.ts` / `src/test/mockIpc.ts`：四平台 DTO、48 个 IPC 方法与 mock；
- `src/adapters/lyrion/{bodian,kugou,netease,qq}Adapter.ts` 及各自单测（每个适配器含歌词调用与校验测试）；
- `src/adapters/lyrion/coverProxy.ts`（+ 单测）：`onlineCoverProxyUrl` 远程封面/头像 → `lyrion-cover` 代理 URL；
- `folia/src/services/onlineMusic/web/{bodian.ts,kugouLyrion.ts,neteaseLyrion.ts,qqLyrion.ts}`：注册四平台音源，能力包括 `search@1`、`songs@1`、`auth@1`、`library@1`、`catalog@1`、`lyrics@1`、`playback.audio@1`；封面/头像经 `onlineCoverProxyUrl` 代理；
- `folia/src/bootstrap.tsx`：Tauri 模式下注册四个音源；`lyrionPlaybackRuntime.ts`：`trackIdOf` 映射四个平台的在线曲目 ID；
- `src/adapters/lyrion/capabilities.ts`：`online.providers` 列出 48 个在线 IPC 命令，说明歌词、封面代理与缓存清理。

## 3. 验证结果

| 门禁 | 结果 |
| :--- | :--- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets --offline -- -D warnings` | PASS |
| `cargo test --workspace --offline` | PASS（`lyrion_providers` 71 项：含 cache 3、cover 2、bodian 8、kugou 15、netease 10、qq 14+、qr 2、local 15；Tauri 命令规范/计数 90；0 failed） |
| `npm run typecheck` | PASS |
| `npm run typecheck:folia` | PASS |
| `npm test` | PASS（32 文件 / 194 测试） |
| `npm run build:folia` | PASS |

### 3.1 真实网络冒烟（临时探针程序已删除）

- **网易云**：`login_qr_key`/`login_qr_url`/`login_qr_check(waiting)`；`search("纯音乐")`、`song_detail`、`audio_source(standard)` 与 `download_audio`（实际下载 3,843,178 字节）；`lyric(186016)` 返回主歌词 2,486 字符 + 翻译 719 字符。
- **QQ 音乐**：`login_qr_key`（PNG data URL）/`login_qr_check(waiting)`；`search("周杰伦")`（`total=998`）、`song_detail`；`lyric("0039MnYb0qxYhV")` 返回 `qrc` 格式 9,821 字符（`<?xml ...><QrcInfos>...`）。匿名 `CgiGetVkey` 返回空 `purl`（`result: 104003`），符合需登录取播放链接的现状。
- **波点**：`lyric("228908")` 返回主歌词 2,623 字符 + 逐字 `awlrc` 8,287 字符。
- **酷狗**：`lyric(hash, album_audio_id, 269000ms, "晴天")` 返回 `krc` 格式 7,221 字符（已解出 `[234,3050]<0,330,0>故...` 逐字时间）。
- **QQ 歌词解密**：将参考 `qrcDecrypt.ts` 的 3DES（含其自定义 S-box）与 zlib 流程原样移植到 `qq/qrc.rs`，离线单测向量与真实接口解出 XML 均通过。

## 4. 已知限制与后续

- **在线播放仍是“下载到缓存再播”**：首次起播需要等待整首下载完成（无流式/边下边播）。
- **缓存上限为每平台 512 MiB**：按修改时间清理最旧文件；正在播放的文件受保护，单文件超过上限时可能超出配额。
- **QQ 音乐带凭证接口未做真实登录验证**：歌单读取与 `UrlGetVkey` 按参考实现的网页播放器身份实现，如上游限制网页身份，后续需补 Android 设备身份/QIMEI 流程。
- **网易云仅 weapi 经典流程**：未实现 `xeapi` / `neapi` / 匿名 `MUSIC_A` 注册。
- **封面代理仅白名单 CDN**：未列入白名单的新域名会被拒绝（返回 400/502）。
- **其余平台与业务**：Apple Music / Spotify / YouTube Music / 飞牛 / 洛雪未接入；歌单写入、红心收藏、推荐/探索、听歌上报、电台等仍不在范围。
- **`keyring` 在无桌面环境不可用**：降级为内存会话（不跨重启）。
