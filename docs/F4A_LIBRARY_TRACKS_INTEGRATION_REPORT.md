# F4-A — Folia 原版曲库只读接入报告

- 日期：2026-12-23
- 基线：Lyrion HEAD `98b77f37562ce1e10ae1ee152f1b4b5e9c1e30ea`（`feat(folia): import Folia frontend and wire F1/F3 Tauri playback`），工作区起始干净
- 上游：Folia Major `0.8.4`，commit `20381e2ad5faa65f5effd6419c918ab10c8d1761`
- 阶段依据：[FOLIA_FRONTEND_MIGRATION_AUDIT.md](file:///G:/Github-Warehouse/Lyrion/docs/FOLIA_FRONTEND_MIGRATION_AUDIT.md) §11 F4（本阶段为 F4-A 曲目列表只读接入）
- 范围：Rust Library IPC → `libraryAdapter` → Folia 原版曲库 UI → 点击曲目 → 现有 F3 播放链路。**未新增/修改任何 Rust IPC 命令、SQLite Schema/Migration、扫描/导入、队列编辑、歌单/收藏/历史写入、在线 Provider、封面/歌词/设置写入、AudioEngine/PlayerService/状态机**；未删除或重写 Folia 原版 UI；未删除/改写 Folia 版权头；未 commit / push。

---

## 0. 结论速览（PASS / FAIL / NOT VERIFIED）

| # | 验收项 | 状态 | 关键证据 |
| --- | --- | --- | --- |
| 1 | Adapter 使用现有只读 IPC 获取本地曲目，分页/排序/空数据/错误处理 | **PASS** | `libraryAdapter.listAllTracks` 逐页调用 `library_list_tracks`；单测覆盖分页、去重、页上限、空页、畸形页、IPC 错误 |
| 2 | Rust DTO → Folia 所需歌曲结构，保留原始 track ID | **PASS** | `mapTrackToFoliaSong` / `mapTrackToFoliaLocalSong` / `mapTracksToFoliaLocalSongs`；单测断言 ID 保留、缺失字段安全默认、无 ID 不伪造 |
| 3 | Folia 原版首页/本地曲库展示 Rust 真实曲目 | **PASS** | 真实 Tauri：本地页签显示“全部歌曲 · 本地 · 3 首”（`aria` + 卡片 + 集合页 3 首曲目与艺人/时长来自 Rust） |
| 4 | 曲目名称、艺人、时长与 Rust 查询一致 | **PASS** | Rust `library_list_tracks` 返回 3 首：`F4 Track 01/02/03`、`F4 Artist One/One/Two`、`6000/5000/4000ms`；集合页与播放页显示一致 |
| 5 | 点击曲目调用现有 F3 播放接口 | **PASS** | 真实点击 Track 01、Track 03 的“立即播放”均触发 `player_set_queue` → Rust `playing`，队列 `[f4-track-1, f4-track-2, f4-track-3]`，`currentIndex` 0 / 2 |
| 6 | UI 与 `player_get_state` 一致 | **PASS** | 播放/暂停后 Rust 状态与 UI 标题、时长、进度条、播放图标一致；空格暂停后 `requestId` 递增且 UI 同步 |
| 7 | 空曲库不白屏、显示原版空状态 | **PASS** | 真实 Tauri（`f4-empty`）：Rust 返回 0 首；本地页显示原版“暂无本地音乐”+空墙提示，无白屏 |
| 8 | 加载失败显示明确错误状态 | **PASS** | 真实 Tauri：删除 `tracks` 表后点击“刷新”，IPC 返回 `DB_ERROR / Database operation failed`；UI 显示“本地曲库加载失败: Database operation failed”（墙面 + 状态条 + toast） |
| 9 | 不存在 HTML Audio / Web Audio 第二播放链路 | **PASS** | 全部快照 `<audio>` 数量 0、`AudioContext` 构造计数 0 |
| 10 | Dexie/IndexedDB 不再作为权威曲库数据源 | **PASS** | Tauri 运行后检查 IndexedDB：`KineticPlayerDB.local_music = 0`、`local_library_entities = 0`、`local_library_assignments = 0`，而 UI 显示 3 首 Rust 曲目 |
| 11 | 根目录导入/扫描不在本阶段执行 | **PASS（禁用）** | Tauri 模式下“导入文件夹”被 `createLibraryHomePort` 拒绝，弹出现有 Folia 不支持提示；未写入 Dexie；无 Rust 扫描命令调用 |
| 12 | 专辑/歌手详情页面接入 | **NOT VERIFIED / 不在范围** | F4-A 仅列表与点击播放；专辑/歌手分组按 Rust metadata 展示（legacy 分组），详情页、封面、分页滚动加载未接入 |
| 13 | 真实多页分页（>200 首） | **NOT VERIFIED（仅单测）** | 真实 Tauri 种子库 3 首（单页）；多页通过 mock IPC 单测覆盖（offset 0/3/6、去重、页上限、空页） |
| 14 | 浏览器（非 Tauri）本地曲库回归 | **NOT VERIFIED（代码守卫 + 构建通过）** | 所有 F4-A 分支由 `isLyrionLibraryActive()` 守卫；`npm run build` / `build:folia` 通过；未在普通 Chrome 重新执行浏览器导入流程 |

---

## 1. 只读检查现状（基于真实源码）

### 1.1 HEAD 与已注册的曲库 IPC 命令

- `git rev-parse HEAD` = `98b77f37562ce1e10ae1ee152f1b4b5e9c1e30ea`；`git status --short` 为空。
- `src-tauri/src/lib.rs` 已注册（本阶段未改动）：
  - `library_list_roots` → `Vec<LibraryRoot>`
  - `library_list_tracks(query: TrackQuery)` → `Page<TrackSummary>`
  - `library_get_track(id)` → `TrackDetail`
  - `library_list_albums(query)` / `library_get_album(id)`
  - `library_list_artists(query)` / `library_get_artist(id)`
  - `library_get_album_tracks(album_id, offset?, limit?)`
  - `library_get_artist_tracks(artist_id, offset?, limit?)`
  - `library_list_playlists` / `library_get_playlist(id)` / `library_get_playlist_tracks(playlist_id, offset?, limit?)`
  - `library_get_history(query?)`
  - `providers_list`
- 现有 TS 桥 `src/lib/ipc.ts` 中 `libraryListTracks(query)` 调用 `invoke("library_list_tracks", { query })`；`query: TrackQuery` 字段为 `q? / albumId? / artistId? / playlistId? / providerId? / availability?("playable"|"unsupported"|"missing"|"unavailable"|"all") / sort?("title"|"artist"|"album"|"added"|"year"|"duration") / offset? / limit?`。

### 1.2 Rust / SQLite 查询能力（`crates/lyrion-db/src/repo_library.rs`）

- `Db::list_tracks(&TrackQuery) -> ApiResult<Page<TrackSummary>>`：
  - 默认 `availability = playable`（除非显式传其他值）；
  - 支持 `provider_id / album_id / artist_id / playlist_id` 过滤、`q` 搜索（`search_text LIKE`）、排序（`title/artist/album/added/year/duration`）；
  - 分页参数由 `PageQuery::resolve()` 校验并将 `limit` 钳制到 200；
  - 先查 `count(*)` 作为 `total`，SQL 多取 1 行判断 `hasMore`；
  - 每行再 `load_artists` 填充 `artists: string[]`；
  - 返回 `Page<TrackSummary> { items, offset, limit, hasMore, total? }`。
- `TrackSummary` DTO 字段：`id, providerId, title, artistDisplay, artists[], albumId, albumTitle, trackNo, discNo, durationMs, year, format, coverKey, availability, availabilityReason, isLocal`。

### 1.3 Folia 侧现状（F4-A 修改前）

- `folia/src/hooks/useLocalLibraryCatalog.ts`：通过 `ensureLocalLibraryInitialized()` + `getLocalLibraryEntities()` / `getLocalLibraryAssignments()` 从 Dexie 读取本地曲库实体目录。
- `folia/src/components/app/playback/start/useLibraryPlaybackController.ts`：`loadLocalSongs()` 调用 `getLocalSongs()`（Dexie `local_music`）；`onRefreshLocalSongs()` 调用 `getLocalSongs()` + `getLocalLibraryCatalogSnapshot()` + `loadFoliaPlaylists()`；由 `useSessionRestoreController` 启动 effect 首次触发。
- `folia/src/services/db.ts`：`getLocalSongs()` 读 `readLocalSongs()`（`local_music` 表）；`getLocalSong(id)` 读 `readLocalSong(id)`。
- `folia/src/components/app/home/gridViewCollectionAdapters.ts`：`createLocalGridViewCollection(group)` 用 `group.songs.map(song => song.id)` 生成集合 `songIds`；`resolveLocalGridViewTracks` 通过 `buildLocalQueue`（`buildUnifiedLocalSong`）生成 `SongResult`，其中 `id = getLocalSongId(localSong)`、`localRef.songId = localSong.id`、`sourceRef = { kind:'local', mediaId: localSong.id }`。
- 首页本地套件：Bravais（默认，`BravaisHomeSources.tsx`）、Grid（`LocalGrid3DView.tsx`）、TUI（`LibraryTuiHomeLists.tsx`）都消费 `HomeSurfaceProps.localSongs` / `localLibraryCatalog`，通过 `useLibraryHomeLocal` / `buildLocalHomeGroups` 分组。
- F3 播放链路：点击曲目 → Folia `playSong` → `lyrionPlaySong(song, queue)`（`Folio` 侧 `lyrionPlaybackRuntime.ts`）→ `trackIdOf(song)` 读取 `sourceRef.mediaId` / `localRef.songId` → `playerAdapter.setQueue(ids, null, startIndex, autoplay)` → Rust `player_set_queue`。

### 1.4 字段映射现状

- `mapTrackToFoliaSong`（F1-B）：`TrackSummary → FoliaSong`（`id/name/artists/album/durationMs/sourceRef.mediaId = track.id`）。
- F3 runtime 的 `toFoliaSong` 已用 `mapTrackToFoliaSong` + `getLocalSongId({ id })` 构造播放队列与当前曲目。
- F4-A 新增 `mapTrackToFoliaLocalSong` / `mapTracksToFoliaLocalSongs`：`TrackSummary → FoliaLocalSong`（结构兼容 Folia `LocalSong`），`id = track.id`、`importedMetadata.artistNames` 来自 `artists`（回退 `artistDisplay`）、`albumName` 来自 `albumTitle`、`duration = durationMs ?? 0`、`trackNumber/discNumber` 来自 `trackNo/discNo`；文件专属字段（`fileName/filePath/fileSize/mimeType/addedAt`）留空默认值，不伪造。

---

## 2. 实际修改文件

### 2.1 Adapter（`src/adapters/lyrion/`）

| 文件 | 改动 |
| --- | --- |
| `libraryAdapter.ts` | F4-A 扩展：新增 `LYRION_LOCAL_TRACK_QUERY`（`{ providerId:'local', availability:'playable', sort:'title', limit:200 }`）、`FoliaLocalSong`、`TrackCollectionResult`、`ListAllTracksOptions`；`FoliaSong`/`FoliaLocalSong` 映射对缺失字段容错；`mapTracksToFoliaLocalSongs` 去重并拒绝无 ID 行；`createLibraryAdapter` 增加 `listAllTracks(query, { maxPages })` 分页循环（按后端返回行数推进 offset、去重、空页停止、页上限 `truncated`、默认 100 页）；`listTracks`/`listFoliaSongs` 校验页响应（畸形响应抛 `INTERNAL`，不伪造空库）；所有 adapter 方法通过 `normalizeClientError` 归一化错误 |
| `libraryAdapter.test.ts` | 扩充至 18 个用例：原映射/分页元数据断言保持不变；新增 F4-A local-song 映射、文件字段留空、无 ID 拒绝、空 track/disc 省略、`listAllTracks` 多页/去重/页上限/空页/默认页上限、错误归一化、畸形页报错、无效行过滤、缺省 offset/limit 回退 |
| `libraryRuntimeChain.test.tsx`（新增） | 2 个用例：① IPC → adapter 分页 → Folia local-song 形状与 ID 保留；② RTL 点击映射后的本地曲目 → 触发 F3 `playerAdapter.setQueue` → 断言 `player_set_queue` 参数为 `( ["lyr-track-1","lyr-track-2"], null, 1, true )`，并验证 F3 快照同步到 `lyr-track-2` |
| `capabilities.ts` | 仅更新 notes：`library.read` 说明 F4-A 接入；`library.scan` 说明 F4-A 在 Tauri 阻止浏览器文件夹导入 |
| `client.test.ts` | 无新增（上一阶段已更新 F3 能力断言） |

### 2.2 Folia 侧（均登记到 `folia/UPSTREAM.md`）

| 文件 | 改动 |
| --- | --- |
| `folia/src/services/lyrionLibraryBridge.ts`（新增） | 运行时注册边界：`LyrionLibrarySnapshot { status, songs, error }`、`registerLyrionLibraryRuntime`、`isLyrionLibraryActive`、`loadLyrionLibrarySongs`、`getLyrionLocalSong`、`getLyrionLibrarySnapshot`、`useLyrionLibraryError`（`useSyncExternalStore`）；非 Tauri 全部惰性 |
| `folia/src/services/lyrionLibraryRuntime.ts`（新增） | 订阅/加载 `libraryAdapter.listAllTracks(LYRION_LOCAL_TRACK_QUERY)`；单飞（single-flight）与缓存：`ready`/`error` 状态下重复调用不再发请求，`force` 才重读；错误归一化为 `LyrionLibraryError`，保留上一份歌曲并记录 `status='error'`；映射为 Folia `LocalSong[]` |
| `folia/src/index.tsx` | 在 F3 `installLyrionPlaybackRuntime` 之后安装 `installLyrionLibraryRuntime` |
| `folia/src/services/db.ts` | `getLocalSongs` / `getLocalSong` 在 `isLyrionLibraryActive()` 时委托 Lyrion library runtime（`getLocalSong` 未命中且未加载时触发单飞加载），不读 Dexie `local_music`；浏览器分支不变 |
| `folia/src/hooks/useLocalLibraryCatalog.ts` | Tauri 模式跳过 Dexie `ensureLocalLibraryInitialized` / entity 读取，`reload` 为空操作，返回 `{ entities: [], assignments: [], ready: false, failed: false }`；使 `buildLocalHomeGroups` 走 legacy 分组（按每首 `LocalSong` 上真实 album/artist 元数据分组） |
| `folia/src/services/localLibraryEntityRepository.ts` | `getLocalLibraryEntities` / `getLocalLibraryAssignments` / `getLocalLibraryAssignment` / `getLocalLibraryCatalogSnapshot` / `resolveEntityRedirect` 在 Tauri 模式返回空/`undefined`，不给 Dexie 实体表作为权威的机会 |
| `folia/src/services/localLibraryDirectoryTree.ts` | `loadLocalLibraryDirectoryTrees` 在 Tauri 模式直接返回 `[]`，不读 Dexie 文件夹扫描快照（F4-A 不做导入/扫描） |
| `folia/src/components/app/playback/start/useLibraryPlaybackController.ts` | `loadLocalSongs` 在 Tauri 模式读取适配器库并检测 `snapshot.status==='error'`，按错误签名去重地通过 `sayStatusResult`（channel `playback-load`）显示“本地曲库加载失败”+ note；`onRefreshLocalSongs` 在 Tauri 模式调用 `loadLyrionLibrarySongs({ force: true })` 并更新 `localSongs`，不访问 Dexie/catalog/歌单库；依赖数组加入 `t` |
| `folia/src/library/app/createLibraryHomePort.ts` | Tauri 模式下 `importFolder` 抛错（由现有 `libraryHomeActions` 显示不支持提示，不写 Dexie）；`resyncAllFolders` 改为调用 `onRefreshLocalSongs()` 后返回 0（不执行 Dexie 重扫） |
| `folia/src/library/suites/bravais/BravaisHomeSources.tsx` | 读取 `useLyrionLibraryError()`；错误时墙面 `wallHint` 显示“本地曲库加载失败”+ message，空曲库 `emptyMessage` 显示错误文本（优先于“暂无本地音乐”） |
| `folia/src/library/suites/grid/home/LocalGrid3DView.tsx` | 同上错误文本接入 Grid 本地空/错误状态 |
| `folia/src/library/suites/tui/LibraryTuiHomeLists.tsx` | 同上错误文本接入 TUI 本地空/错误状态 |

### 2.3 未修改（明确声明）

- 未修改任何 `crates/**`、`src-tauri/**`、SQLite migration/schema、既有 IPC 命令/事件语义；
- 未修改 F3 播放运行时（`lyrionPlaybackRuntime.ts` / `lyrionPlaybackBridge.ts`）与 `playerAdapter.ts`；
- 未修改 Folia 页面组件结构/CSS/视觉。

---

## 3. Adapter 与 Rust IPC 的真实映射

| Adapter 方法 | 实际 IPC 命令 / 参数 | 返回 / 处理 |
| --- | --- | --- |
| `listTracks(query)` | `library_list_tracks { query }` | 校验 `Page<TrackSummary>`（非法响应抛 `INTERNAL`），过滤无有效 `id` 的行，保留后端 `offset/limit/hasMore/total`（缺省回退请求值） |
| `listAllTracks(query?, { maxPages? })` | 循环 `library_list_tracks { query: { ...query, offset, limit } }`，`limit` 钳制 1..200（默认 100），`offset` 从 `query.offset ?? 0` 开始，按**后端原始返回行数**推进（即使过滤了无效行也不会卡死） | 返回 `{ items, total?, hasMore, pagesLoaded, truncated }`；停止条件：`hasMore === false`、原始返回 0 行（`truncated=true`）、达到 `maxPages`（默认 100，最大 1000，`truncated=true`）；按 `id` 去重保序；每次请求/响应错误均经 `normalizeClientError` 归一化 |
| `listFoliaSongs(query)` | 同上单页 | `mapTrackPageToFoliaSongs` → `Page<FoliaSong>`（保留分页 metadata，过滤空 id） |
| `getTrack(id)` / `getAlbum(id)` / `getArtist(id)` / `getPlaylist(id)` | `library_get_track { id }` 等 | 原样错误归一化，供后续阶段使用 |
| `listRoots/listProviders/listAlbums/listArtists/getAlbumTracks/getArtistTracks/listPlaylists/getPlaylistTracks/getHistory` | 对应既有只读命令 | 本阶段仅保留能力并统一错误归一化 |

Folia 侧实际调用：

- `lyrionLibraryRuntime.ts` 固定查询 `LYRION_LOCAL_TRACK_QUERY = { providerId: 'local', availability: 'playable', sort: 'title', limit: 200 }`；Rust 只返回 `provider_id='local'` 且 `availability='playable'` 的曲目，`missing/unsupported` 不进入 UI（真实测试中 `f4-track-missing`（`missing`）未出现在展示列表）。

---

## 4. Folia 原版组件接入路径

```
Folia 启动 (index.tsx)
  → installLyrionFoliaBridge()  [Tauri only]
  → installLyrionPlaybackRuntime(bridge)   [F3]
  → installLyrionLibraryRuntime(bridge)    [F4-A]
        │
useSessionRestoreController 首次 effect → loadLocalSongs() → getLocalSongs() (db.ts)
  → (Tauri) loadLyrionLibrarySongs() → adapter.listAllTracks(LYRION_LOCAL_TRACK_QUERY)
  → library_list_tracks (Rust) 分页 → mapTracksToFoliaLocalSongs → LocalSong[]
  → setLocalSongs(Rust songs)
        │
useLocalLibraryCatalog(localSongs) [Tauri: 不读 Dexie，ready=false]
  → useLibraryHomeLocal / buildLocalHomeGroups
  → Bravais/Grid/TUI 原版首页本地页签
        • 文件夹: 虚拟“全部歌曲”分组（无 folderName，folder 树为空）
        • 专辑: 按 Rust albumTitle 分组（legacy 分支）
        • 歌手: 按 Rust artistNames 分组（legacy 分支）
        │
点击“全部歌曲”卡 → GridViewOverlayHost / BravaisCollection 原版集合页
  → createLocalGridViewCollection → resolveLocalGridViewTracks → buildLocalQueue
  → buildUnifiedLocalSong（id = getLocalSongId(Rust id)，localRef.songId = Rust id，sourceRef.mediaId = Rust id）
        │
点击曲目 / 聚焦卡“立即播放” → Folia playSong → lyrionPlaySong(song, queue)  [F3]
  → playerAdapter.setQueue(ids, null, startIndex, autoplay)
  → Rust player_set_queue → 解码/播放与 UI 状态回写全部由 F3 链路负责
```

- “全部歌曲”分组没有 `folderName`：Folia 原版 `folders` 区域由 `folderName` 生成，Rust `TrackSummary` 不携带文件夹信息（只有 `TrackDetail.filePath`，本阶段不逐首拉取），因此不伪造文件夹名，原版 UI 仍展示虚拟“全部歌曲”卡（aria `全部歌曲 · 本地 · 3 首`）。
- 每首曲目在 Folia 内的 `LocalSong.fileName/filePath/fileSize/mimeType` 为空字符串/0，`addedAt` 为 0；UI 的行标题/艺人/专辑/时长来自真实 Rust 字段；`LocalTab` 的文件名/大小事实行会显示空值/0 B（已知限制，见 §8）。

---

## 5. Dexie / IndexedDB 权威路径处理

| 路径 | F4-A Tauri 行为 | 说明 |
| --- | --- | --- |
| `services/db.ts` `getLocalSongs` / `getLocalSong` | 委托 `lyrionLibraryRuntime`（Rust adapter 缓存） | 不再读 `local_music` 作为曲目列表/详情权威 |
| `hooks/useLocalLibraryCatalog.ts` | 跳过 Dexie entity/assignment 读取，返回 not-ready 空目录 | `buildLocalHomeGroups` 使用 Rust 曲目自带 metadata 做 legacy 分组 |
| `services/localLibraryEntityRepository.ts` | 读取返回 `[]` / `undefined` / 空快照 | 阻止 `useLocalAlbumCoverSync`、播放元数据重建、`LocalTab` assignment 等读取 Dexie 实体权威 |
| `services/localLibraryDirectoryTree.ts` | 返回 `[]` | 不读取 Dexie 文件夹扫描快照 |
| `createLibraryHomePort.importFolder` | 直接拒绝并提示（现有不支持文案） | 不触发 Folia 浏览器目录导入，不写 Dexie `local_music` |
| `FoliaPlaylistsDB`（`FoliaPlaylistsDB`） | 未改动 | Folia 聚合歌单的用户数据/UI 缓存，不是曲库权威；歌单接入留待 F5/F6 |
| `FoliaSongNotesDB`、`folia-font-strokes`、`KineticPlayerDB` 的 `media_cache`/`theme_registry` 等 | 未改动 | UI 缓存/用户笔记，不属于曲库权威 |

真实 Tauri 运行后的 IndexedDB 实测（页面上下文 `indexedDB.databases()` + 逐库 open/count）：

```json
[
  { "name": "KineticPlayerDB", "version": 10, "interestingCounts": { "local_library_assignments": 0, "local_library_entities": 0, "local_music": 0 } },
  { "name": "FoliaPlaylistsDB", "version": 10, "stores": ["entries", "meta", "playlists"], "interestingCounts": {} },
  { "name": "FoliaSongNotesDB", "version": 10, "stores": ["comments", "songs", "tags"], "interestingCounts": {} },
  { "name": "folia-font-strokes", "version": 10, "stores": ["fonts", "glyphs"], "interestingCounts": {} }
]
```

→ 页面显示 3 首 Rust 曲目，但 `local_music` / `local_library_entities` / `local_library_assignments` 均为 0 行，证明曲库数据不是来自 Dexie。

---

## 6. 测试命令与真实结果

### 6.1 回归命令（本地实际执行）

| 命令 | 结果 |
| --- | --- |
| `npm run typecheck` | PASS |
| `npm run typecheck:folia` | PASS |
| `npm test` | PASS：13 个测试文件 / **88** 用例（F3 结束时 12 文件 / 73 用例；新增 `libraryAdapter.test.ts` +13、`libraryRuntimeChain.test.tsx` +2） |
| `npm run build` | PASS |
| `npm run build:folia` | PASS（`dist-folia/`） |
| `npm run license:check` | PASS：285 包（116 runtime/other，169 dev-only） |
| `node scripts/check-rust-licenses.mjs` | PASS：357 registry 包 |
| `cargo fmt --all -- --check` | PASS |
| `cargo test --workspace` | PASS（含 `lyrion_lib` 53、`lyrion_core` 13、`lyrion_db` 23、`lyrion_providers` 13 等全部 crate；未修改任何 Rust 测试与源码） |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| `npx tauri build --debug --no-bundle --config src-tauri/tauri.folia.conf.json` | PASS → `target\debug\lyrion.exe`（2026-12-23 22:57:53，随后真实桌面验证使用该构建） |

> 说明：真实桌面验证之后仅改动了 `capabilities.ts` 的 notes 文本与 `folia/UPSTREAM.md` 文档；运行时逻辑未再改动。

### 6.2 新增/更新的 Adapter 单测覆盖

`src/adapters/lyrion/libraryAdapter.test.ts`（18 用例）覆盖：

- 正常曲目列表映射：`mapTrackToFoliaSong` 完整输出；
- 空曲库：`listTracks` / `listAllTracks` 空 items、`hasMore=false`、页数 1；
- 分页边界：3 页 → offsets `[0,3,6]`、id 顺序、`pagesLoaded=3`、`total=7`；跨页重复 id 去重；达到 `maxPages` 停止且 `truncated=true`；后端声称 `hasMore` 但返回空页时停止（`truncated=true`）；默认 `maxPages=100` 上限；
- DTO 缺失字段：缺失 `artists/artistDisplay/albumId/albumTitle/durationMs/trackNo/discNo` 时映射不抛异常，安全回退；缺失 `offset/limit` 时回退请求值；无效 id 行被过滤；
- IPC 错误：普通字符串 rejection → `{ code:'INTERNAL', message:'plain library failure', retryable:false }`；既有 `NOT_FOUND` 透传；畸形页响应 → `{ code:'INTERNAL', message:'Invalid library_list_tracks response' }`；
- Track ID 保留：`TrackSummary.id` 原样出现在 `FoliaSong.id` / `FoliaSong.sourceRef.mediaId` / `FoliaLocalSong.id`；
- 曲目点击 → F3 播放接口：`libraryRuntimeChain.test.tsx` 使用真实 `createLibraryAdapter` + `createPlayerAdapter`，点击映射的本地曲目后断言 `playerSetQueue` 收到 `(["lyr-track-1","lyr-track-2"], null, 1, true)` 且适配器快照 `trackId==='lyr-track-2'`。

---

## 7. 真实 Tauri / WebView2 验收

### 7.1 环境与种子数据（scratch，未提交）

- 应用：`target\debug\lyrion.exe`（Folia Tauri 配置，WebView2 159.0.4402.72，CDP 9333）。
- 种子脚本：`scratch\f4_seed.mjs`（不污染真实用户曲库）：
  - `scratch\f4-data`：2 个专辑 / 2 个艺人 / 4 首曲目（3 首 `playable` + 1 首 `missing`）：
    - `f4-track-1`「F4 Track 01」— F4 Artist One — F4 Album Alpha — 6s 440Hz — `playable`
    - `f4-track-2`「F4 Track 02」— F4 Artist One — F4 Album Alpha — 5s 523Hz — `playable`
    - `f4-track-3`「F4 Track 03」— F4 Artist Two — F4 Album Beta — 4s 659Hz — `playable`
    - `f4-track-missing`「F4 Missing Track」— F4 Artist Two — F4 Album Beta — 3s 330Hz — `missing`
  - `scratch\f4-empty`：同一 schema，0 首曲目。
- 证据目录：`C:\Users\18408\.gemini\antigravity\brain\765bbe0f-8698-4fe4-9ac7-4c0c14252292\scratch\tauri-evidence-f4\`（JSON 记录 + PNG 截图）。

### 7.2 主流程（`f4-data`：展示 + 点击播放）

| 步骤 | 观察结果 |
| --- | --- |
| 启动并读取 Rust 权威列表（`library_list_tracks { query: { providerId:'local', availability:'playable', sort:'title', limit:200, offset:0 } }`） | 返回 3 项：`f4-track-1/2/3`，`total=3`，`hasMore=false`，`offset=0`，`limit=200`；`f4-track-missing` 未返回 |
| 首页点击左侧“本地”页签 | 原版 Bravais 本地页显示卡片 `全部歌曲 · 本地 · 3 首`（`aria-label` 与墙面文本一致）；文本中无 `F4 Missing Track` |
| 点击“全部歌曲”入口 | 原版集合页打开：标题 `全部歌曲`，`3 首`，`本地`，按钮 `播放全部`/`加入队列`；网格卡 `aria-label`：`F4 Track 01 · F4 Artist One`、`F4 Track 02 · F4 Artist One`、`F4 Track 03 · F4 Artist Two`；顺序 01/02/03 与 Rust 查询一致；无 `F4 Missing Track` |
| 聚焦 `F4 Track 01` 卡并点击原版“立即播放”按钮 `(105,639)` | Rust：`status=playing`，`trackId=f4-track-1`，`positionMs=1438`，`requestId=1`，`queue.revision=2`，`currentIndex=0`，`items=[f4-track-1,f4-track-2,f4-track-3]`；UI 切到播放页：`00:01 / 00:06`，进度 range `1 / 6`，`接下来播放 F4 Track 02 / F4 Artist One`，`<audio>` 0，`AudioContext` 计数 0 |
| 按 `Space` 暂停 | Rust：`status=paused`，`trackId=f4-track-1`，`positionMs=1988`，`requestId=2`；UI：`F4 Track 01`，`00:01 / 00:06`，range `2 / 6`，播放图标 `play`；`<audio>` 0，`AudioContext` 计数 0 |
| 重新打开集合并聚焦 `F4 Track 03` 卡（`aria` 匹配、点击坐标 `(1052,272)`）→ 点击“立即播放”`(602,639)` | Rust：`status=playing`，`trackId=f4-track-3`，`positionMs=978`，`requestId=1`，`queue.revision=2`，`currentIndex=2`，`items=[f4-track-1,f4-track-2,f4-track-3]`；UI：`00:00 / 00:04`，range `1 / 4`，`正在播放 F4 Track 03 / F4 Artist Two`，`<audio>` 0，`AudioContext` 计数 0 |
| 按 `Space` 暂停 | Rust：`status=paused`，`trackId=f4-track-3`，`positionMs=1708`，`requestId=2`；UI：`F4 Track 03`，`00:01 / 00:04`，range `1.7 / 4`，播放图标 `play`；`<audio>` 0，`AudioContext` 计数 0；控制台无 error/exception |
| 检查 IndexedDB | `KineticPlayerDB.local_music=0`、`local_library_entities=0`、`local_library_assignments=0` |

证据文件：`01-local-tab.json` / `01-local-tab.png`、`03-collection-dom.json` / `02-collection-tracks.png`、`06-play-evidence.json` / `07-after-play-now.png` / `08-paused.png`、`08-track03-evidence.json` / `10-track03-focused.png` / `11-playing-track03.png`、`04-play-evidence.json`、`05-playback-evidence.json`（早期聚焦/双击探测记录）。

> 说明：原版 Bravais 墙面单击曲目卡是“聚焦”，聚焦后出现原版“立即播放”按钮（或双击歌曲磁贴直接播放，见 Folia `useBravaisInteractions`）。验证点击 `立即播放` 即触发焦点曲目的 `playSong → player_set_queue`，两次不同卡（Track 01 → index 0，Track 03 → index 2）验证了曲目到 Rust ID / 队列下标的正确映射。

### 7.3 空曲库（`f4-empty`）

| 步骤 | 观察结果 |
| --- | --- |
| 启动并点击“本地”页签 | Rust `library_list_tracks` 返回 `{ items: [], total: 0, hasMore: false }`；页面不白屏：墙面显示“还没有导入本地音乐 / 在信息条的「⋯」里选「导入文件夹」，文件夹、专辑和歌手会铺满这面墙。”，信息条显示“暂无本地音乐”；无任何 `F4 Track`；`<audio>` 0；无对话框、无报错 |

证据：`02-empty-evidence.json`、`01-empty-library.png`。

### 7.4 加载失败状态与导入禁用（`f4-empty` 运行中）

| 步骤 | 观察结果 |
| --- | --- |
| 在外部用 `node:sqlite` 对 `f4-empty/lyrion.db` 执行 `DROP TABLE tracks`（及关联表）后，点击 UI 的“刷新”按钮 `(634,747)` | 直接调用 `library_list_tracks` 返回拒绝：`{ code: "DB_ERROR", message: "Database operation failed", retryable: false }`；UI 墙面摘要变为“本地曲库加载失败 / Database operation failed”，信息条状态为“本地曲库加载失败: Database operation failed”，底部 toast 显示“本地曲库加载失败”；页面存活、无白屏、`<audio>` 0 |
| 点击“导入文件夹” `(634,715)` | 弹出原版不支持提示“当前浏览器不支持文件夹导入”；控制台一条已处理的 `console.error [LibraryHome] Failed to import local folder: Error: Local folder import is not available while Lyrion owns the library`；未触发浏览器目录选择器/未写入 Dexie |

证据：`07-error-state-evidence.json`、`09-library-error-state.png`。

---

## 8. 已知问题与后续建议

1. **文件夹分组**：`TrackSummary` 不含文件夹路径/名称，F4-A 不伪造 `folderName`，本地页签“文件夹”分组只有原版虚拟“全部歌曲”卡；文件夹树/批量操作留待导入扫描阶段（需要 Rust 根目录/文件夹字段或新命令，属于后续审批范围）。
2. **LocalTab 文件事实**：`LocalSong.fileName/filePath/fileSize/mimeType` 在 Tauri 中为空/0（`TrackSummary` 未暴露，逐首 `library_get_track` 不在 F4-A 范围内），`LocalTab` 的“文件名/大小”事实行为空值；可在后续 F4-B/曲目详情阶段按需补 `TrackDetail` 映射。
3. **专辑/歌手详情**：F4-A 未接入专辑/歌手详情页面；本地首页 albums/artists 分组使用 Folia legacy 分组（按 Rust `albumTitle/artistDisplay`），不产生 Dexie 实体；点击专辑/歌手进入详情的能力属于后续阶段。
4. **歌单/收藏/历史**：Folia 聚合歌单（`FoliaPlaylistsDB`）仍为 UI 用户数据缓存，其本地条目在 Tauri 中不会自动镜像 `local_music`（该表为 0 行）；歌单读写/收藏/历史接入留待 F5/F6。
5. **封面/歌词/ReplayGain**：曲目封面在 Folia 中为占位图（本地无 `localCoverAssetId`）；封面协议、歌词读取仍为未支持能力（F6）。
6. **分页真实验证**：真实 Tauri 种子库 3 首仅走单页；多页逻辑由 mock IPC 单测覆盖。如真实库超过 200 首，当前 `listAllTracks` 会拉取全部页（最多 100 页 = 20,000 行）供 Folia 本地分组；若未来曲库更大，需要分页/虚拟化策略。
7. **导入/扫描**：`导入文件夹` 在 Tauri 被拒绝（不写 Dexie）；后端新增根目录/扫描命令需后续阶段审批。`刷新` 会强制重新读取 Rust 曲库（单飞/缓存仍避免非显式刷新时的重复请求）。
8. **普通浏览器模式**：所有改动均由 `isLyrionLibraryActive()` 守卫，构建通过；未重新跑普通浏览器本地导入流程。

---

## 9. 回滚说明

- 本阶段全部为前端适配层 + Folia 条件旁路；无 Rust/DB/Schema/IPC 变更。
- 回滚步骤：
  1. 还原 `src/adapters/lyrion/libraryAdapter.ts`、`capabilities.ts`、`libraryAdapter.test.ts`，删除 `libraryRuntimeChain.test.tsx`；
  2. 还原 `folia/src` 中 F4-A 改动文件（`lyrionLibraryBridge.ts`、`lyrionLibraryRuntime.ts`、`index.tsx`、`db.ts`、`useLocalLibraryCatalog.ts`、`localLibraryEntityRepository.ts`、`localLibraryDirectoryTree.ts`、`useLibraryPlaybackController.ts`、`createLibraryHomePort.ts`、`BravaisHomeSources.tsx`、`LocalGrid3DView.tsx`、`LibraryTuiHomeLists.tsx`）并同步 `folia/UPSTREAM.md`；
  3. 重新 `npm run build:folia` 与 Tauri 构建。
- 移除 `installLyrionLibraryRuntime` 调用即可退回 F1-B/C 的 Dexie 浏览器本地库（不推荐在 Tauri 中作为权威）。

---

## 10. 证据索引（scratch，未提交）

`C:\Users\18408\.gemini\antigravity\brain\765bbe0f-8698-4fe4-9ac7-4c0c14252292\scratch\tauri-evidence-f4\`

- JSON：`01-local-tab.json`、`02-empty-evidence.json`、`03-collection-dom.json`、`04-play-evidence.json`、`05-playback-evidence.json`、`06-play-evidence.json`、`07-error-state-evidence.json`、`08-track03-evidence.json`、`08-track02-evidence.json`
- 截图：`01-local-tab.png`、`01-empty-library.png`、`02-collection-tracks.png`、`03-after-track-click.png`、`04-paused.png`、`05-after-double-click.png`、`06-paused.png`、`07-after-play-now.png`、`08-paused.png`、`09-library-error-state.png`、`10-track03-focused.png`、`11-playing-track03.png`
- 辅助脚本：`f4_seed.mjs`、`f4_recon.mjs`、`f4_local_tab.mjs`、`f4_probe_card.mjs`、`f4_open_collection.mjs`、`f4_play_track.mjs`、`f4_doubleclick_play.mjs`、`f4_probe_buttons.mjs`、`f4_play_now.mjs`、`f4_idb_check.mjs`、`f4_empty_test.mjs`、`f4_error_state.mjs`、`f4_visible_cards.mjs`、`f4_play_track2.mjs`、`f4_play_track3.mjs`
