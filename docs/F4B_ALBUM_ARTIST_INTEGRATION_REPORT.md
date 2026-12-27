# F4-B — Folia 原版专辑与歌手浏览接入报告

- 日期：2026-12-23
- 基线：Lyrion HEAD `61654ce48b9e628ea414f90751a4d583d6ee70d8`（`feat(folia): wire F4-A local library tracks from Lyrion IPC`），工作区起始干净
- 上游：Folia Major `0.8.4`，commit `20381e2ad5faa65f5effd6419c918ab10c8d1761`
- 阶段依据：F4-A 之后的 F4-B（Folia 原版专辑与歌手浏览接入）
- 范围：Rust 专辑/歌手只读 IPC → `libraryAdapter` → Folia 原版首页本地专辑/歌手分组 → Folia 原版专辑/歌手详情页 → F3 播放链路。
- **未修改任何 Rust 源码、`src-tauri`、IPC 命令/事件签名、SQLite Schema/Migration；未修改 AudioEngine / PlayerService / 播放状态机；未新增封面/歌词/在线协议；未重写或替换 Folia 原版页面。** 工作区改动未 commit / 未 push。

---

## 0. 结论速览（PASS / FAIL / NOT VERIFIED）

| # | 验收项 | 状态 | 关键证据 |
| --- | --- | --- | --- |
| 1 | 专辑列表使用 Rust 真实数据（名称、艺人、曲目数、年份等可用元数据） | **PASS** | 真实 Tauri：本地「02 专辑」显示 `F4 Album Alpha · F4 Artist One · 2 首` / `F4 Album Beta · F4 Artist Two · 2 首`，与 `library_list_albums` 返回完全一致 |
| 2 | 点击专辑进入 Folia 原版专辑详情页（`library_get_album` + `library_get_album_tracks` 分页） | **PASS** | `F4 Album Alpha` 页面显示 `专辑 · 2026`、`2 首`、`0:11`、`Test`、曲目 `F4 Track 01/02`，与 Rust `library_get_album`（`releaseYear:2026`、`trackCount:2`、`genres:["Test"]`、`durationMs:11000`）及曲目接口一致 |
| 3 | 专辑曲目点击调用 F3 播放接口 | **PASS** | 点击 Album Alpha `Track 02`「立即播放」→ Rust `player_set_queue`：`["f4-track-1","f4-track-2"]`、`currentIndex=1`、`status=playing` → `f4-track-2`；空格暂停后 `status=paused`、UI 同步，`audioEls=0`、`AudioContext=0` |
| 4 | 歌手列表使用 Rust 真实数据（名称、统计） | **PASS** | 本地「03 艺术家」显示 `F4 Artist One · 2 首 · 艺术家` / `F4 Artist Two · 2 首 · 艺术家`，与 `library_list_artists`（`albumCount=1`、`trackCount=2`）一致 |
| 5 | 点击歌手进入 Folia 原版歌手页（`library_get_artist` + `library_get_artist_tracks`） | **PASS** | `F4 Artist Two` 页面显示 `本地歌手: F4 Artist Two`、`2 首歌 · 1 张专辑`、热门歌曲 `01 F4 Track 03` / `02 F4 Missing Track`、专辑 `F4 Album Beta · 2026 · 2 首` |
| 6 | 歌手热门歌曲点击调用 F3 播放接口 | **PASS** | 点击 `Track 03`「立即播放」→ `player_set_queue`：`["f4-track-3"]`、`currentIndex=0`、`playing` → `f4-track-3`；暂停后 `paused`、UI 同步，`audioEls=0`、`AudioContext=0` |
| 7 | 从歌手页打开真实专辑页并播放 | **PASS** | `F4 Artist Two` → 点击专辑卡 `F4 Album Beta · 2026 · 2 首` → 专辑页 `F4 Album Beta`（`2 首`、`0:07`、`Test`，曲目 `Track 03` + `Missing Track`）；播放 `Track 03` → `player_set_queue:["f4-track-3"]`、`playing` |
| 8 | 真实实体 ID 保留；禁止 `album-title:` / `artist-name:` 等临时实体 ID | **PASS** | `mapTrackToFoliaSong` 不再生成 `artist-name:` / `album-title:`；歌手无真实 ID 时 `id=""`（不按名称猜关系）；专辑/歌手/曲目 ID 全部来自 Rust DTO；单测断言保留真实 ID |
| 9 | 不新增第二套曲库模型 / 不以 Dexie 为权威 | **PASS** | Runtime 仅通过 `libraryAdapter` 调 Rust IPC；Tauri 运行后 IndexedDB：`KineticPlayerDB.local_music=0`、`local_library_entities=0`、`local_library_assignments=0` |
| 10 | 不可播放曲目（`availability: missing`）处理 | **PASS** | Rust 专辑/歌手曲目接口返回 missing 曲目时，页面仍显示该曲目（内容/数量匹配 Rust）；通过 Folia 既有可用性规则置灰/禁用并排除出播放队列（`f4-track-missing` 不在 `player_set_queue` 中），避免 Rust 拒绝整个队列 |
| 11 | 空曲库不白屏、显示原版空状态 | **PASS** | `f4-empty`：Rust tracks/albums/artists 均为空；本地页显示原版空墙文案 `还没有导入本地音乐...` + `暂无本地音乐`，无卡片、无白屏 |
| 12 | 加载失败显示明确错误状态 | **PASS** | 真实 Tauri 删除表后：① 首页刷新显示 `本地曲库加载失败: Database operation failed`；② 进入 Album Alpha 显示 `加载失败：Database operation failed`；③ 进入 Artist Two 显示 `加载失败：F4 Artist Two` + `重试`；三者均非白屏 |
| 13 | 无 HTML `<audio>` / Web Audio 第二播放链路 | **PASS** | 全部会话快照 `document.querySelectorAll('audio').length === 0`、`AudioContext` 构造计数 0 |
| 14 | Adapter 单测覆盖专辑/歌手映射、分页、空数据、错误、边界、ID 保留 | **PASS** | `libraryAlbumArtistAdapter.test.ts` 12 用例 + `libraryAdapter.test.ts` 18 用例 + `libraryRuntimeChain.test.tsx` 4 用例全部通过；全仓 `npm test` 14 文件 102 用例通过 |
| 15 | 真实 Tauri/WebView2 全流程验收 | **PASS** | 6 个独立会话验证专辑列表/详情/播放、歌手列表/详情/播放、歌手→专辑、空库、首页/专辑/歌手错误态；截图与 JSON 证据见 §7 |
| 16 | 真实多页分页（>200 条） | **NOT VERIFIED（仅单测）** | 真实种子库每类 2 条（单页）；多页 offset 推进/去重/页上限/空页/畸形页由 mock IPC 单测覆盖 |
| 17 | 浏览器（非 Tauri）回归全量手测 | **NOT VERIFIED（代码守卫 + 构建通过）** | 所有 F4-B 分支均由 `isLyrionLibraryActive()` 守卫；`npm run build` / `build:folia` / 单测通过；未在普通 Chrome 重新执行浏览器导入流程 |
| 18 | 专辑页歌手名从首页进入时可直接点击 | **NOT VERIFIED / 接口限制** | `AlbumSummary` 不含歌手 ID；首页进入专辑页时仅以 `artistDisplay` 文本显示（不按名称猜 ID）；从歌手页进入专辑时携带该歌手的真实 Rust ID 链接 |

---

## 1. 只读检查（基于真实源码）

- 基线 `git rev-parse HEAD` = `61654ce48b9e628ea414f90751a4d583d6ee70d8`；起始 `git status --short` 干净。
- 已注册曲库 IPC（`src-tauri/src/lib.rs`，本阶段未改动）：
  - `library_list_albums(query: AlbumQuery)` → `Page<AlbumSummary>`
  - `library_get_album(id)` → `AlbumDetail`
  - `library_list_artists(query: ArtistQuery)` → `Page<ArtistSummary>`
  - `library_get_artist(id)` → `ArtistDetail`
  - `library_get_album_tracks(albumId, offset?, limit?)` → `Page<TrackSummary>`
  - `library_get_artist_tracks(artistId, offset?, limit?)` → `Page<TrackSummary>`
- Rust DTO（`crates/lyrion-core/src/types.rs`，TS 镜像 `src/lib/types.ts`）：
  - `AlbumSummary { id, providerId, title, artistDisplay, releaseYear, trackCount, coverKey, isLocal }`
  - `AlbumDetail = AlbumSummary + { genres: string[], durationMs }`
  - `ArtistSummary { id, providerId, name, albumCount, trackCount, isLocal }`
  - `ArtistDetail = ArtistSummary`
  - `TrackSummary { id, providerId, title, artistDisplay, artists: string[], albumId, albumTitle, trackNo, discNo, durationMs, year, format, coverKey, availability, availabilityReason, isLocal }`
- `crates/lyrion-db/src/repo_library.rs` 行为：`list_albums` 的 `trackCount` 统计专辑下全部曲目；`get_album` 返回 `NOT_FOUND "Album not found"`，`genres` 来自曲目去重、`durationMs` 为曲目时长求和；`get_artist` 返回 `NOT_FOUND "Artist not found"`；`list_album_tracks` / `list_artist_tracks` 先校验实体存在，分页返回 `Page<TrackSummary>`（含 missing 曲目），排序为 disc/track/id 或专辑顺序。`library_get_artist` 不返回专辑列表，因此歌手页专辑由该歌手真实曲目的 `track.albumId` 分组得到。
- Folia 原版路径：
  - 首页本地分组：`folia/src/library/core/home/useLibraryHomeLocal.ts` → `buildLocalHomeGroups`（F4-A 时 Tauri 仅按歌曲标签 legacy 分组）。
  - 集合页/歌手页宿主：`folia/src/library/app/GridViewOverlayHost.tsx`；本地专辑/歌手点击原走 `resolveLocalCatalogLink`（依赖 Dexie catalog 实体），Tauri 下 catalog 为空 → 点击无响应。
  - 专辑详情：`useCollectionResource` → `createStaticCollectionResource`；Bravais/Grid/TUI 渲染集合与详情（`projectBravaisSeamAlbum` 合并 `detail`）。
  - 歌手页：`useArtistResource` → `artistResource.service.ts`；本地歌手原仅从 Dexie catalog `deriveLocalArtist` 派生（Tauri 下一直 loading）。
  - 播放：`BravaisCollection` / `BravaisArtist` → `LibraryPlaybackPort` → `usePlaybackQueueController.playSong` → `lyrionPlaySong` → `lyrionPlaybackRuntime.playSong` → `playerAdapter.setQueue` → Rust `player_set_queue`。

---

## 2. 实际修改文件

### 2.1 Adapter 与测试（`src/adapters/lyrion/`）

| 文件 | 改动 |
| --- | --- |
| `libraryAdapter.ts` | 新增 `FoliaAlbum` / `FoliaArtist` / `AlbumCollectionResult` / `ArtistCollectionResult`；`LYRION_LOCAL_ALBUM_QUERY`、`LYRION_LOCAL_ARTIST_QUERY`；`mapAlbumToFoliaAlbum`、`mapArtistToFoliaArtist`；泛化分页 `collectPages` / `sanitizeEntityPage`，新增 `listAllAlbums`、`listAllArtists`、`getAllAlbumTracks`、`getAllArtistTracks`；`listAlbums`/`listArtists`/`getAlbumTracks`/`getArtistTracks` 全部经 `normalizeClientError` 归一化错误并校验畸形页；`mapTrackToFoliaSong` 移除 `artist-name:` / `album-title:` 伪造实体 ID（无真实 ID 时留空） |
| `libraryAdapter.test.ts` | 更新 `mapTrackToFoliaSong` 断言：真实 albumId 保留、artist id 为空、不生成名称/标题占位 ID |
| `libraryAlbumArtistAdapter.test.ts`（新增） | 12 个用例：AlbumSummary/AlbumDetail、ArtistSummary/ArtistDetail 映射；`listAllAlbums` 分页/去重/空数据/页上限/畸形页/错误；`getAlbum`/`getAllAlbumTracks`、`getArtist`/`getAllArtistTracks` 真实 ID 保留与 `NOT_FOUND` 错误传播；`availability: missing` 原样保留 |
| `libraryRuntimeChain.test.tsx` | 新增 2 个用例：专辑详情+曲目分页 → Folia 曲目形状 → F3 `player_set_queue`（真实 track ID）；歌手详情+曲目分页 → Folia 曲目形状 → F3 `player_set_queue` |
| `capabilities.ts` | 仅更新 `library.read` notes 说明 F4-B 专辑/歌手只读接入 |

### 2.2 Folia 侧（全部登记到 `folia/UPSTREAM.md`）

| 文件 | 改动 |
| --- | --- |
| `folia/src/services/lyrionLibraryBridge.ts` | Snapshot 增加真实 Rust `albums`/`artists`；新增 `loadLyrionAlbum`、`loadLyrionArtist`、`findLyrionAlbum`、`findLyrionArtist`、`useLyrionLibrarySnapshot`；新增不可播放 track id 集合（`markLyrionTrackUnavailable` / `isLyrionTrackUnavailable` / `clearLyrionUnavailableTracks`）；非 Tauri 全部惰性 |
| `folia/src/services/lyrionLibraryRuntime.ts` | `loadSongs` 并行读取 tracks/albums/artists；`loadAlbum` 并行 `getAlbum` + `getAllAlbumTracks` 并缓存 Promise，失败清缓存；`loadArtist` 并行 `getArtist` + `getAllArtistTracks`，`topSongs` 取前 10 首，专辑仅按真实 `track.albumId` 分组；记录 Rust 非 playable 曲目 |
| `folia/src/services/lyrionPlaybackRuntime.ts` | Tauri 播放队列构造时剔除不可播放的 Rust 曲目；若请求曲目本身不可播放则显式报错（防止 `player_set_queue` 因 missing 曲目整体失败） |
| `folia/src/services/onlineMusic/songAvailability.ts` | 本地曲目若被 Lyrion 标记为非 playable，返回 `{state:'unavailable'}`，复用 Folia 原版置灰/禁用/可播放队列过滤规则；浏览器与在线逻辑不变 |
| `folia/src/library/core/home/localHomeModel.ts` | `buildLocalHomeGroups` 增加可选 Lyrion 输入；提供时专辑/歌手 section 直接由真实 Rust `id/title/artistDisplay/trackCount` 或 `id/name/trackCount` 生成，不再用标签 legacy 分组 |
| `folia/src/library/core/home/useLibraryHomeLocal.ts` | 订阅 `useLyrionLibrarySnapshot()` 并传入 `buildLocalHomeGroups` |
| `folia/src/components/app/search/localSearchCollections.ts` | 本地搜索的专辑集合在 Tauri 下复用同一份真实 Lyrion albums/artists snapshot |
| `folia/src/library/core/collection/resource/staticCollectionResource.service.ts` | `createStaticCollectionResource` 支持可选 `detail` / `error` 与 `error` 状态，用于 Tauri 本地专辑页 |
| `folia/src/library/core/collection/resource/useCollectionResource.ts` | 将本地专辑 `localDetail` / `localError` 传入静态集合资源 |
| `folia/src/library/core/artist/artistResource.service.ts` | Tauri 模式本地歌手改为 `loadLyrionLocal`：经 `loadLyrionArtist` 异步加载详情/热门歌曲/专辑，generation 防竞态、失败 `status='error'`；浏览器路径保持原 `deriveLocal` |
| `folia/src/library/app/GridViewOverlayHost.tsx` | 本地专辑/歌手导航不再走 Dexie `resolveLocalCatalogLink`：校验真实非空实体 ID，专辑详情经 `loadLyrionAlbum` 加载（loading/ready/error + detail/tracks 喂给原集合资源）；歌手导航用真实 Rust artist id；从歌手页打开专辑时携带该歌手真实 ID 作为可点击专辑歌手 |
| `folia/UPSTREAM.md` | 登记全部 F4-B 修改文件与原因 |

### 2.3 未修改（明确声明）

- 未修改任何 `crates/**`、`src-tauri/**`、SQLite migration/schema、IPC 命令/事件、AudioEngine / PlayerService / 播放状态机；
- 未修改 Folia 页面结构/CSS/视觉/动画；未删除版权头；
- 未新增封面协议、歌词协议、在线 Provider、文件夹扫描/导入、歌单/收藏/历史写入。

---

## 3. Rust DTO ↔ Folia 映射表

| Rust DTO / 字段 | Adapter 映射 | Folia 目标 | 规则 |
| --- | --- | --- | --- |
| `AlbumSummary.id` | `mapAlbumToFoliaAlbum.id` | `LocalGridViewCollectionDescriptor.id` | 原样真实字符串 ID |
| `title` | `.title` | 卡片名 / 专辑页 `name` / `CollectionDetail.name` | 原样；空时仅用现有「未知专辑」文案 |
| `artistDisplay` | `.artistDisplay` | 卡片副标题、`description`、`albumArtist`、`CollectionDetail.albumArtist` | 仅文本；不按名称猜歌手实体 ID |
| `releaseYear` | `.releaseYear` | `albumYear` | 非空才设置；Bravais 显示 `专辑 · 2026` |
| `trackCount` | `.trackCount` | 卡片/集合 `trackCount`、详情 `trackCount` | 原样（Rust 统计全部曲目，含 missing） |
| `coverKey` / `providerId` / `isLocal` | 保留在 `FoliaAlbum` | — | 无封面协议，不伪造 `coverUrl` |
| `AlbumDetail.genres[]` | `.genres` | `CollectionDetail.albumGenre`（`join(' / ')`） | 空数组不设置 |
| `AlbumDetail.durationMs` | `.durationMs` | `CollectionDetail.albumDuration`（毫秒 → 秒） | `null` 不设置 |
| `ArtistSummary.id` / `name` | `mapArtistToFoliaArtist` | 歌手卡与歌手页 `id` / `name` | 原样真实 ID；`entityId` 不伪造 |
| `ArtistSummary.albumCount` / `trackCount` | `.albumCount` / `.trackCount` | 歌手详情统计 | 原样；Bravais 显示 `N 首歌 · M 张专辑` |
| `Artist tracks: track.albumId / albumTitle / year` | Runtime 按真实 `albumId` 分组 | `LibraryArtistAlbum { id, name, trackCount, publishedAt }` | 无 `albumId` 的曲目不伪造专辑；`year>0` 才生成 `publishedAt=Jan 1` |
| `TrackSummary.id` | `mapTrackToFoliaLocalSong.id`、`mapTrackToFoliaSong.id`、`sourceRef.mediaId` | 集合/歌手曲目行与 F3 播放 track ID | 原样真实 ID；无 ID 行丢弃 |
| `title` / `artists[]` / `artistDisplay` | `title`、`importedMetadata.artistNames`；`FoliaSong.artists[].name` | 曲目标题/副标题 | artist id 留空，不生成 `artist-name:` |
| `albumId` / `albumTitle` | `importedMetadata.albumName`；`FoliaSong.album.id` | 曲目专辑名/专辑链接 | `album.id = albumId ?? ""`；不生成 `album-title:` |
| `durationMs` / `trackNo` / `discNo` | `duration` / `trackNumber` / `discNumber` | 曲目时长/序号 | `null` 省略或 0 |
| `availability` | Runtime 记录非 `playable` 的 track id | Folia 可用性规则（置灰/禁用/排除队列） | `missing` 曲目仍显示，但不进入 `player_set_queue` |
| 文件专属字段（`fileName/filePath/fileSize/mimeType/addedAt`） | 空默认值 | `LocalSong` 结构兼容 | 不伪造文件路径/大小 |

---

## 4. 实际调用链

### 4.1 首页本地专辑 / 歌手列表

```text
useLibraryHomeLocal
  → useLyrionLibrarySnapshot()   (runtime loadSongs: listAllTracks + listAllAlbums + listAllArtists)
  → buildLocalHomeGroups(localSongs, t, catalog?, coverAssetUrl, { albums, artists })
  → BravaisHomeLocal / LocalGrid3DView / LibraryTuiHomeLists (原版卡片/墙)
  → openLocalGroup → createLocalGridViewCollection(group)
  → descriptor { source:'local', id: <真实 album/artist id>, type, name, trackCount, songIds: [] }
  → GridViewOverlayHost
```

### 4.2 专辑详情

```text
首页专辑卡（或歌手页专辑卡 / 曲目专辑链接）
  → GridViewOverlayHost.handlePushAlbumCollection（Tauri 分支）
      toEntityId(albumId) → 拒绝空/undefined；findLyrionAlbum(id) 取真实摘要；不访问 Dexie catalog
  → 导航栈 descriptor { source:'local', id:<真实 album id>, type:'album', name, albumArtist, albumYear, trackCount }
  → GridViewOverlayHost effect：loadLyrionAlbum(id)
      → libraryAdapter.getAlbum(id)            → IPC library_get_album
      → libraryAdapter.getAllAlbumTracks(id)   → IPC library_get_album_tracks 分页（offset 按后端原始行数推进）
      → mapAlbumToFoliaAlbum + mapTracksToFoliaLocalSongs → buildLocalQueue（真实 track id/sourceRef）
      → 记录非 playable track id
  → useCollectionResource(localTracks, localDetail, localError)
      → createStaticCollectionResource(key, tracks, status, { detail, error })
  → BravaisCollection / GridView（原版页面、原版海报/信息面板/曲目行）
  → 点击曲目 → LibraryPlaybackPort.playTrack → F3 lyrionPlaySong
      → lyrionPlaybackRuntime.playSong（过滤不可播放曲目）
      → playerAdapter.setQueue(ids, null, startIndex, true) → Rust player_set_queue
```

### 4.3 歌手详情

```text
首页歌手卡 → descriptor { source:'local', id:<真实 artist id>, type:'artist', name, trackCount, albumCount, songIds: [] }
  → useArtistResource(key=collectionKey)
  → artistResource.service: source==='local' && isLyrionLibraryActive()
      → loadLyrionArtist(artistId)
          → libraryAdapter.getArtist(id)           → IPC library_get_artist
          → libraryAdapter.getAllArtistTracks(id)  → IPC library_get_artist_tracks 分页
          → detail/topSongs(前 10)/albums(按真实 albumId 分组)
      → generation 校验 → commit ready / error
  → BravaisArtist / GridArtistSurface / LibraryTuiArtist（原版歌手页）
  → 点击热门歌曲 → useArtistView.playSong → playback.playTrack(song, playableTopSongs) → F3
  → 点击专辑卡 → useArtistView.openAlbum → onOpenAlbum(真实 albumId, link)
      → handlePushAlbumCollection（携带当前歌手真实 id 作为专辑歌手链接）
  → 点击专辑页歌手链接 → handlePushArtistCollection（真实 artist id）→ 歌手页
```

### 4.4 缺失曲目（availability != playable）

- `library_get_album_tracks` / `library_get_artist_tracks` 返回的 `missing` 曲目仍保留在页面列表（数量/内容与 Rust 一致）。
- Runtime 在加载专辑/歌手曲目时把非 `playable` 的 track id 记入 bridge（`markLyrionTrackUnavailable`）。
- Folia 原版 `songAvailability.getSongAvailability` 对本地 Lyrion 曲目检查该集合 → `unavailable`；既有 `isSongUnavailable` / `isTrackShownUnplayable` 让 Bravais 曲目卡置灰禁用、`useCollectionView.playableTracks` 与 `useArtistView.playableTopSongs` 排除该曲目。
- F3 `lyrionPlaybackRuntime.playSong` 兜底过滤队列中的不可播放曲目并校验请求曲目，避免 Rust `player_set_queue` 因 missing 曲目拒绝整个队列（复现过：未过滤时 `track is not playable: f4-track-missing`）。

---

## 5. ID 与数据真实性

- 专辑 ID、歌手 ID、曲目 ID 全部原样使用 Rust 返回值；没有引入第二套曲库模型或本地映射表。
- `mapTrackToFoliaSong` 已移除 `artist-name:` 与 `album-title:` 占位 ID；`TrackSummary` 无歌手 ID 时 `artists[].id = ""`，`track.album.id = track.albumId ?? ""`；`resolveTrackArtistLinks` / `resolveTrackAlbumLink` 对空 ID 不可打开，避免按名称猜测。
- 专辑页的歌手可点击链接只来自已知真实 ID 的上下文（从歌手页进入专辑时使用该歌手真实 Rust ID）；首页专辑入口仅显示 Rust `artistDisplay` 文本。
- 不伪造封面：`coverKey` 保留但无封面 URL，页面使用原版无封面呈现；不伪造文件路径/大小；不伪造专辑/歌手关系。
- Dexie：Tauri 模式不读取任何曲库/实体表（F4-A 已旁路，F4-B 未新增读取）；真实 Tauri 运行后 `local_music` / `local_library_entities` / `local_library_assignments` 均为 0。

---

## 6. 真实 Tauri / WebView2 验证

- 构建命令：`npx tauri build --debug --no-bundle --config src-tauri/tauri.folia.conf.json` → `target/debug/lyrion.exe`（含 `beforeBuildCommand: npm run build:folia`）。
- 启动方式：`LYRION_DATA_DIR=<独立临时 DB 目录>`、`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 --remote-allow-origins=*`，通过 CDP 操作真实 WebView2 并读取 Rust `player_get_state` / `player_get_queue` 与 IPC。
- 测试数据（`scratch/f4-data`，独立临时库，seeded by `f4_seed.mjs`）：
  - Albums：`f4-album-1` `F4 Album Alpha` / `F4 Artist One` / 2026 / 2 首；`f4-album-2` `F4 Album Beta` / `F4 Artist Two` / 2026 / 2 首
  - Artists：`f4-artist-1` `F4 Artist One`（1 专辑 / 2 曲）；`f4-artist-2` `F4 Artist Two`（1 专辑 / 2 曲）
  - Tracks：`f4-track-1`（6s）、`f4-track-2`（5s）属 Album Alpha；`f4-track-3`（4s）与 `f4-track-missing`（3s，`availability=missing`）属 Album Beta
- 真实 IPC 返回（会话 1 抓取，与 UI 对照）：
  - `library_list_albums` → `[f4-album-1 Alpha artistDisplay F4 Artist One trackCount 2, f4-album-2 Beta ... 2]`
  - `library_list_artists` → `[f4-artist-1 albumCount 1 trackCount 2, f4-artist-2 albumCount 1 trackCount 2]`
  - `library_get_album(f4-album-1)` → `releaseYear:2026, trackCount:2, genres:["Test"], durationMs:11000`
  - `library_get_album_tracks(f4-album-1)` → `[f4-track-1, f4-track-2]`
  - `library_get_artist(f4-artist-2)` → `albumCount:1, trackCount:2`；`library_get_artist_tracks` → `[f4-track-3, f4-track-missing]`

### 6.1 会话 1：专辑列表 → 详情 → 播放（f4-data）

- 首页「本地」→「02 专辑」：可见卡片 `aria: "F4 Album Beta · F4 Artist Two · 2 首"`、`"F4 Album Alpha · F4 Artist One · 2 首"`；可见文本 `专辑 · 2 F4 Album Alpha F4 Artist One` 等。
- 点击 `F4 Album Alpha` → 原版专辑页：
  - 面包屑/标题：`F4 Album Alpha`；`F4 Album Alpha · 专辑 · 2026`；`2 首 / 0:11 / Test`；`F4 Artist One`；`播放全部`。
  - 曲目卡片：`F4 Track 01 · F4 Artist One`、`F4 Track 02 · F4 Artist One`（数量与内容同 `library_get_album_tracks`）。
- 聚焦 `F4 Track 02` → 点击 `立即播放`：
  - Rust：`status=playing`、`trackId=f4-track-2`、`queue=[f4-track-1,f4-track-2]`、`currentIndex=1`；UI：`正在播放 F4 Track 02 / F4 Artist One`、进度 `00:01 / 00:05`、`range 1/5`。
  - 空格暂停：Rust `status=paused`、UI `range 2.7/5`、主按钮图标 `play`。
  - `audioEls=0`、`audioCtxCount=0`；控制台错误 `[]`；IndexedDB 关键表计数 `0`。

### 6.2 会话 2：歌手列表 → 详情 → 播放（f4-data）

- 本地 →「03 艺术家」：卡片 `aria: "F4 Artist Two · 2 首 · 艺术家"`、`"F4 Artist One · 2 首 · 艺术家"`；文本 `歌手 F4 Artist Two` 等。
- 点击 `F4 Artist Two` → 原版歌手页：
  - `书库 › F4 Artist Two`；`本地歌手: F4 Artist Two`；`2 首歌 · 1 张专辑`。
  - 曲目/专辑卡：`F4 Track 03 · F4 Artist Two`、`F4 Missing Track · F4 Artist Two`、`F4 Album Beta · 2026 · 2 首`；底部 `播放热门`、`热门歌曲加入队列`。
- 聚焦 `F4 Track 03` → 点击 `立即播放`：
  - Rust：`status=playing`、`trackId=f4-track-3`、`queue=[f4-track-3]`、`currentIndex=0`；UI `正在播放 F4 Track 03 / F4 Artist Two`、`00:01 / 00:04`。
  - 空格暂停：Rust `status=paused`、UI `range 2.8/4`、图标 `play`。
  - `f4-track-missing` 仍在歌手页展示但未进入队列；`audioEls=0`、`audioCtxCount=0`；控制台错误 `[]`。

### 6.3 会话 3：歌手页 → 专辑页 → 播放（f4-data）

- `F4 Artist Two` 歌手页 → 点击专辑卡 `F4 Album Beta · 2026 · 2 首`：
  - 页面面包屑 `F4 Artist Two › F4 Album Beta`；标题 `F4 Album Beta · 专辑 · 2026`；`F4 Album Beta / F4 Artist Two / 2 首 / 0:07 / Test`。
  - 曲目卡：`F4 Track 03 · F4 Artist Two`、`F4 Missing Track · F4 Artist Two`（与 Rust album Beta detail `durationMs=7000, trackCount=2` 和曲目接口一致）。
- 聚焦 `F4 Track 03` → 「立即播放」：Rust `status=playing`、`trackId=f4-track-3`、`queue=[f4-track-3]`、`currentIndex=0`；空格后 `paused`；`audioEls=0`、`audioCtxCount=0`；控制台错误 `[]`。

### 6.4 会话 4：空库与首页错误态（f4-empty）

- 空库（Rust tracks/albums/artists 均 `total:0`）：本地页显示原版空态文案 `还没有导入本地音乐` / `在信息条的「⋯」里选「导入文件夹」...` / `暂无本地音乐`；无卡片、无白屏、`audioEls=0`。
- 删除 `tracks/albums/artists` 等表后点击「刷新」：`library_list_albums` 返回 `DB_ERROR / Database operation failed`；UI 显示 `本地曲库加载失败` + `Database operation failed`（墙面 + `本地曲库加载失败: Database operation failed`）；无白屏。

### 6.5 会话 5/6：专辑页与歌手页加载失败态（f4-data）

- 会话 5：应用加载完首页后删除 `tracks/track_artists` 表，点击 `F4 Album Alpha`：
  - `library_get_album` / `library_get_album_tracks` 均返回 `DB_ERROR / Database operation failed`；
  - 专辑页保留标题/id，显示 `加载失败：Database operation failed`；无曲目、无白屏；控制台错误 `[]`。
- 会话 6：应用加载完首页后删除 `tracks/track_artists` 表，点击 `F4 Artist Two`：
  - `library_get_artist_tracks` 返回 `DB_ERROR`；
  - 歌手页显示 `加载失败：F4 Artist Two` + `重试` 按钮（原版错误状态）；无白屏；`[ArtistResource] Failed to load Lyrion artist` 为预期错误日志。

### 6.6 证据文件

所有 F4-B 会话截图与 JSON 位于（工作区外 scratch，未提交）：
`C:\Users\18408\.gemini\antigravity\brain\765bbe0f-8698-4fe4-9ac7-4c0c14252292\scratch\tauri-evidence-f4b\`
- 会话 1：`s1-album-evidence.json`、`s1-01-album-list.png`、`s1-02-album-alpha-page.png`、`s1-03-album-playing.png`、`s1-04-album-paused.png`
- 会话 2：`s2-artist-evidence.json`、`s2-01-artist-list.png`、`s2-02-artist-two-page.png`、`s2-03-artist-playing.png`、`s2-04-artist-paused.png`
- 会话 3：`s3-artist-album-evidence.json`、`s3-01-artist-page.png`、`s3-02-album-from-artist.png`、`s3-03-album-beta-playing.png`
- 会话 4：`s4-empty-error-evidence.json`、`s4-01-empty-home.png`、`s4-02-error-home.png`
- 会话 5/6：`s5-album-error-evidence.json`、`s5-01-album-error.png`、`s6-artist-error-evidence.json`、`s6-01-artist-error.png`

---

## 7. 测试与回归检查

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 根类型检查 | `npm run typecheck` | **PASS** |
| Folia 类型检查 | `npm run typecheck:folia` | **PASS** |
| 前端单测（含 F4-A/F4-B） | `npm test` | **PASS** — 14 文件 / 102 用例（含 `libraryAdapter.test.ts` 18、`libraryAlbumArtistAdapter.test.ts` 12、`libraryRuntimeChain.test.tsx` 4） |
| 根构建 | `npm run build` | **PASS** |
| Folia 独立构建 | `npm run build:folia` | **PASS**（Tauri beforeBuildCommand 实际执行通过） |
| 前端许可证门禁 | `npm run license:check` | **PASS** — 285 包（116 runtime/other，169 dev-only） |
| Rust 许可证门禁 | `node scripts/check-rust-licenses.mjs` | **PASS** — 357 registry packages |
| Rust 格式 | `cargo fmt --all -- --check` | **PASS** |
| Rust 测试 | `cargo test --workspace` | **PASS** — 188 tests passed（`lyrion_lib` 53、`lyrion` bin 2、`lyrion_audio` 76、m2a/m2b 8、`lyrion_core` 13、`lyrion_db` 23、`lyrion_providers` 13；0 failed） |
| Rust Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | **PASS**（exit 0，无告警） |
| Tauri debug 构建 | `npx tauri build --debug --no-bundle --config src-tauri/tauri.folia.conf.json` | **PASS** — `target/debug/lyrion.exe` |

---

## 8. 剩余限制与后续建议

1. **专辑页歌手链接**：`AlbumSummary` / `AlbumDetail` 只提供 `artistDisplay` 字符串，没有歌手 ID。为保证“不按名称猜关系”，从首页进入专辑页时歌手仅以文本展示；从歌手页进入专辑页时可按真实歌手 ID 返回歌手页。若后续需要任何入口都可点击，应扩展 Rust `AlbumSummary`/`AlbumDetail`（或新增关系查询接口）返回真实歌手 ID，而不是在前端按名字匹配。
2. **歌手页专辑列表**：`library_get_artist` 只返回统计，未返回专辑列表；当前按 `library_get_artist_tracks` 中真实 `track.albumId` 分组（无 `albumId` 不伪造）。若 Rust 后续提供 `library_get_artist_albums`，可减少拉全量曲目并保留专辑 `trackCount`/发行信息。
3. **缺失曲目**：Rust `trackCount` 与专辑/歌手曲目接口包含 `missing` 曲目；F4-B 保持页面数量/内容与 Rust 一致，同时按可用性置灰/禁用并排除出播放队列。若产品希望隐藏缺失曲目，应在 Rust 查询层统一过滤或明确 DTO 约定。
4. **封面/封面协议**：本阶段无封面 IPC，`coverKey` 仅保留不生成 URL；原版页面在无封面状态下使用默认视觉。
5. **真实多页分页 (>200 条)**：Adapters 已支持任意页数分页与页上限保护，但真实 Tauri 种子库每组仅 2 条；建议后续用大规模种子库做一次真实多页回归。
6. **浏览器模式**：所有 F4-B 行为均由 `isLyrionLibraryActive()` 守卫，浏览器导入/Dexie 路径保持不变；未在普通 Chrome 重新执行 F4-A 浏览器导入流程。
7. **编辑/删除等写操作**：F4-B 仍为只读；Tauri 下无 Dexie 实体可编辑，`edit-entity` 不提供；写操作留待后续阶段。

---

## 9. 证据与结论

- 结论：F4-B 目标链路 **Rust 专辑/歌手 IPC → `libraryAdapter` → Folia 原版首页/专辑页/歌手页 → F3 播放** 已在真实 Windows WebView2/Tauri 2 中端到端验证通过（PASS）。
- 关键约束均满足：无 Rust/IPC/Schema 修改；真实实体 ID 保留；无 `album-title:`/`artist-name:` 伪造实体 ID；无第二套本地曲库模型；Dexie 非权威；无 `<audio>`/Web Audio 第二播放链路；保留 Folia 原版 UI/组件/布局/交互。
- 本轮工作区未 commit、未 push，等待评审。
