# F4-C — 曲库分页、数据一致性与浏览器兼容性验收报告

- 日期：2026-12-23
- 基线：Lyrion HEAD `b9b0e2ef4e0b7da275b6d6acdcf5a106ca819e8c`（`feat(folia): wire F4-B album and artist browsing from Lyrion IPC`），起始工作区干净
- 阶段依据：F4-B 之后的 F4-C（大规模分页、数据一致性、普通 Chrome 浏览器兼容性专项验收）
- 范围：只读审查 + 独立临时 SQLite 大规模种子库的真实 Tauri/WebView2 验收 + 普通 Chrome 生产构建/本地导入回归 + 既有回归门禁复跑
- **本阶段未修改任何源代码、Rust 源码、`src-tauri`、IPC 命令/事件签名、SQLite Schema/Migration、播放引擎或 Folia 页面/样式。** 工作区仅本报告为新增未跟踪文件；未 commit、未 push、未进入 F4-D。

---

## 0. 结论速览（PASS / FAIL / NOT VERIFIED）

| # | 验收项 | 状态 | 关键证据 |
| --- | --- | --- | --- |
| 1 | 只读审查：分页、runtime、bridge、浏览器原始链路 | **PASS** | `collectPages` 以原始返回行数推进 offset；`lyrionLibraryRuntime` 单飞/缓存/错误态；`installLyrionFoliaBridge` 非 Tauri 返回 `null`，浏览器 Dexie 路径未被替换（§1） |
| 2 | 大规模种子数据（≥450 曲目、220 专辑、220 歌手，含 missing / 无 albumId / 多位艺人） | **PASS** | 独立临时库：总 470 首（450 playable + 20 missing）、220 专辑、220 歌手、30 首多艺人、10 首 `album_id=NULL`、Album 001 含 210 首（205 playable + 5 missing）（§2） |
| 3 | 真实 Tauri 曲目 >200 跨页 | **PASS** | `library_list_tracks` 3 页：`[200, 200, 50]`，offset `0/200/400`，total `450`；首/中/末页起止 ID 连续且无重复（§3.1） |
| 4 | 真实 Tauri 专辑 >200 跨页 | **PASS** | `library_list_albums` 2 页：`[200, 20]`，offset `0/200`，total `220`；全部 220 ID 唯一（§3.1） |
| 5 | 真实 Tauri 歌手 >200 跨页 | **PASS** | `library_list_artists` 2 页：`[200, 20]`，offset `0/200`，total `220`；全部 220 ID 唯一（§3.1） |
| 6 | 第一页 / 第二页 / 最后一页正确，offset 与返回数量一致，不丢不重 | **PASS** | 曲目页尾/页首 `f4c-track-0200 → 0201`、`0400 → 0401`；专辑 `album-200 → 201`；歌手 `artist-200 → 201`；UI 列表/目录 450/220/220 连续无缺号（§3.2、§3.3） |
| 7 | 总数量与 Rust 查询一致 | **PASS** | Rust `total` 与各页累计、UI 卡片、目录标题、专辑详情 `trackCount` 全部一致（450 / 220 / 220 / 210）（§3.1–§3.3） |
| 8 | missing 曲目仍展示但不可播放 | **PASS** | Album 001 列表 210 首中包含 451–455；`F4C Track 0451` 卡片 `is-unavailable`，聚焦「立即播放」`disabled=true`，Rust 保持 `status=idle, trackId=null`；播放队列 205 首不含 missing（§3.4） |
| 9 | 无 `albumId` 曲目不生成虚假专辑关系 | **PASS** | Rust `f4c-track-0441`：`albumId=null, albumTitle=null`；歌手 181 页仅 1 张真实专辑 `F4C Album 181`（来自 `track 0385`），汇集 2 首歌且 `2 首歌 · 1 张专辑`；单测同样禁止按名称造实体 ID（§3.5） |
| 10 | 重复请求 / 并发加载 / 连续刷新 / 旧数据覆盖 | **PASS** | 单次刷新 7 次库 IPC；快速双击刷新仍 7 次（单飞）；顺序两次刷新 14 次（两轮完整分页）；运行中插入数据后刷新，UI 从 450/220 更新到 451/221，无重复卡片（§3.6） |
| 11 | 空曲库、空页、畸形页、重复 ID、最大分页保护 | **PASS（真实空库/坏表 + mock 单测边界）** | 真实 Tauri 空库 3 次 IPC 显示原版空态；删表后 3 次 IPC 返回 `DB_ERROR` 并显示明确错误态；空页/畸形页/重复 ID/页上限由 `libraryAdapter.test.ts`、`libraryAlbumArtistAdapter.test.ts` 覆盖（§4） |
| 12 | 普通 Chrome：页面启动 | **PASS** | 生产 `dist-folia` 在 Chrome 159 启动正常；无 `__TAURI_INTERNALS__` / `__TAURI__`；`ipc.localhost` 网络/fetch 请求 0；控制台错误 0（§5.1） |
| 13 | 普通 Chrome：本地音乐导入与 Dexie/IndexedDB 原始存储 | **PASS（系统目录选择器未自动化）** | 使用真实 OPFS `FileSystemDirectoryHandle` 走原 `importDirectoryHandle`：导入 24 首；`KineticPlayerDB.local_music=24`、`local_library_entities=9`（6 专辑+3 歌手）、`local_library_assignments=24`；重载后仍从 IndexedDB 显示 24 首（§5.2） |
| 14 | 普通 Chrome：原版曲库展示、专辑/歌手分组 | **PASS** | 本地首页 7 张卡（6 专辑文件夹 + `全部歌曲 · 本地 · 24 首`）；专辑页 6 张（各 4 首）；目录 `已选 0/6 张专辑`；歌手页 3 张（各 8 首）；目录 `已选 0/3 位艺术家`（§5.2） |
| 15 | 普通 Chrome：点击歌曲播放 | **PASS** | 打开 `First Light` 专辑 → 聚焦 `First Light Three` → 「立即播放」→ 浏览器 `<audio>` 播放（currentTime 2.589→4.146，range 2→4/20），`mediaSession.title=First Light Three`，无 Tauri IPC（§5.2） |
| 16 | 普通 Chrome：无 `Lyrion Runtime not installed`、不破坏原播放链路 | **PASS** | 页面内实际调用 `isLyrionLibraryActive()` 返回 `false`；控制台错误 0（仅 9 条既有颜色提取 warning）；生产/开发模式 Tauri IPC 均为 0（§5） |
| 17 | 性能与稳定性观察 | **PASS（记录实测值）** | 首屏 1206ms；7 次库 IPC；直接分页样本 JSON 约 210 KiB（首轮库页）/359,460 B（含详情页）；内存/节点采样、长任务与刷新耗时见 §6；未做长时间泄漏浸泡 |

---

## 1. 只读审查（基于真实源码）

### 1.1 HEAD 与工作区

- `git rev-parse HEAD` = `b9b0e2ef4e0b7da275b6d6acdcf5a106ca819e8c`。
- 起始 `git status --short` 为空；阶段结束仅新增本报告（未跟踪），未改源码。
- F4-A / F4-B 报告：`docs/F4A_LIBRARY_TRACKS_INTEGRATION_REPORT.md`、`docs/F4B_ALBUM_ARTIST_INTEGRATION_REPORT.md`；相关单测与构建均通过。

### 1.2 分页实现审查（`src/adapters/lyrion/libraryAdapter.ts`）

- 统一分页循环 `collectPages`（L480–L522）：
  - `listAllTracks` / `listAllAlbums` / `listAllArtists` / `getAllAlbumTracks` / `getAllArtistTracks` 共用。
  - 页码大小 `clampInteger(..., 1, 200, 200)`；`maxPages` 默认 `100`、上限 `1000`。
  - **offset 按后端原始返回行数推进**：`sanitizeEntityPage` 返回 `rawCount = rawItems.length`（过滤无效 ID 之前），`offset += rawCount`（L508），不会因前端过滤行而跳页或卡死。
  - 按 `id` 去重保持首次出现顺序（L489、L496–L500）。
  - 退出条件：`hasMore === false`；或 `hasMore === true && rawCount === 0`（`truncated=true`，防死循环）；或 `pagesLoaded >= maxPages`（`truncated=true`）。
  - 返回值保留 `total`、`hasMore`、`pagesLoaded`、`truncated`。
- `sanitizeEntityPage`（L240–L270）：
  - `null` / 非对象 / `items` 非数组 → 抛 `INTERNAL`，不把畸形响应伪装成空库。
  - 过滤无有效非空字符串 `id` 的行，但 `rawCount` 仍保留后端原始行数。
  - `offset` / `limit` / `total` 取后端返回值（缺省回退请求值）；`hasMore` 缺失时回退 `items.length >= requestedLimit`。
- 所有 adapter 调用经 `normalizeCall` → `normalizeClientError` 统一错误形状；IPC 错误与畸形页均向上传播，不伪造曲库数据。
- 详细单测覆盖：`src/adapters/lyrion/libraryAdapter.test.ts`（18 用例：多页、跨页去重、页上限、空页停止、默认页上限、畸形页、无效行过滤、缺省 offset/limit、错误传播）与 `libraryAlbumArtistAdapter.test.ts`（12 用例：专辑/歌手分页、空列表、页上限、畸形页、详情/曲目错误、真实 ID 保留、availability 保留）。

### 1.3 Folia 侧 runtime / bridge 审查

- `folia/src/services/lyrionLibraryRuntime.ts`：
  - `loadSongs`（L78–L139）：`ready`/`error` 且非 `force` 时直接复用缓存；`inFlight` 单飞，并发调用共享同一轮分页；`force` 时清空 album/artist 详情缓存与不可播放集合。
  - 首轮加载并行 `listAllTracks` + `listAllAlbums` + `listAllArtists`（L100–L104），更新 `songs` / `albums` / `artists`；`error` 时保留上一份 songs 并记录 `status='error'`，由 UI 展示明确错误态。
  - `loadAlbum`（L141–L163）：并行 `getAlbum` + `getAllAlbumTracks`，缓存 Promise，失败删除缓存。
  - `loadArtist`（L165–L213）：并行 `getArtist` + `getAllArtistTracks`；歌手页专辑仅按真实非空 `track.albumId` 分组（L184–L189），无 `albumId` 直接跳过，不按名称伪造。
  - `disposed` 守卫避免卸载后提交状态。
- `folia/src/services/lyrionLibraryBridge.ts`：
  - `isLyrionLibraryActive()`（L93–L95）依赖已注册 runtime；浏览器模式不注册。
- `src/adapters/lyrion/foliaBoot.ts`（L41–L43）：`isTauriRuntime(window)` 为假时 `installLyrionFoliaBridge` 返回 `null`，因此 F3/F4 runtime 均不安装。
- Folia 浏览器隔离点：`db.ts`（`getLocalSongs`/`getLocalSong` 仅在 `isLyrionLibraryActive()` 走 Lyrion）、`useLocalLibraryCatalog.ts`、`localLibraryEntityRepository.ts`、`localLibraryDirectoryTree.ts`、`createLibraryHomePort.ts`、`localHomeModel.ts`、`localSearchCollections.ts`、`songAvailability.ts` 均保留 Tauri 守卫；浏览器分支仍走 Dexie / OPFS / 原 `importDirectoryHandle`。

### 1.4 Folia 浏览器原始导入链路审查

- 原导入：`showDirectoryPicker` / `importFolder` → `importDirectoryHandle`（`localMusicService.ts`）→ 遍历文件、解析元数据、`collectImportDiffPlan` → Dexie `local_music`、`local_library_entities`、`local_library_assignments`、`local_cover_assets`；`saveDirHandles` 保存目录句柄。
- 播放：浏览器原播放服务持有 `<audio>` / Web Audio 图，不经过 `lyrionPlaybackRuntime`；Tauri 模式下才安装 Lyrion 播放/曲库 runtime。
- `folia/src/index.tsx` 仅在 `import.meta.env.DEV` 挂载 `window.__foliaDev`（`playMockSong` / `loadMockLibrary`）；生产构建 `window.__foliaDev === undefined`（Chrome 生产验证已确认）。

---

## 2. 大规模测试数据与临时数据库

### 2.1 隔离方式

- 所有真实 Tauri 测试通过 `LYRION_DATA_DIR` 指向工作区外独立临时目录，不读取/污染真实用户曲库：
  - 主种子库：`C:\Users\18408\.gemini\antigravity\brain\765bbe0f-8698-4fe4-9ac7-4c0c14252292\scratch\f4c-data\lyrion.db`（及 `audio\*.wav`）
  - 刷新变更库：`...\scratch\f4c-mutate\lyrion.db`（主库副本，运行中追加 1 专辑/1 歌手/1 曲目）
  - 空库/坏表库：`...\scratch\f4c-empty\lyrion.db`（空库验证后删除 `track_artists, album_artists, tracks, albums, artists`）
- 种子脚本：`...\scratch\f4c_seed.mjs`。

### 2.2 实际种子数据

种子脚本输出：

```json
{
  "total": 470,
  "playable": 450,
  "missing": 20,
  "multiArtist": 30,
  "orphan": 10,
  "album001Tracks": 210,
  "dbAlbumCount": 220,
  "dbArtistCount": 220,
  "dbTrackCount": 470,
  "dbPlayableCount": 450,
  "dbMissingCount": 20,
  "dbOrphanCount": 10,
  "dbMultiArtistCount": 30,
  "dbAlbum001Count": 210
}
```

数据结构：
- 220 张专辑 `f4c-album-001..220`（`F4C Album 001..220`），220 位歌手 `f4c-artist-001..220`。
- 450 首可播放曲目 `f4c-track-0001..0450`；20 首 missing 曲目 `f4c-track-0451..0470`（无 WAV 文件）。
- Album 001：205 首 playable + 5 首 missing（451–455）= 210 首，用于验证专辑详情/曲目 >200 跨页与 missing 展示。
- 30 首多艺人曲目（例如 `f4c-track-0005`：`F4C Artist 001, F4C Artist 006`；`f4c-track-0440` 亦含两位艺人）。
- 10 首 orphan 曲目 `f4c-track-0441..0450`：`album_id = NULL`（映射到歌手 181..190；其中歌手 181 同时拥有真实专辑 181 的 `f4c-track-0385`，用于核对“无 albumId 不新增专辑”）。
- 音频：track 0001 6s / 44.1kHz 立体声 WAV；track 0002 5s；其余小体积 WAV，DB duration 3000ms。仅用于真实播放与时长核对。

---

## 3. 真实 Tauri / WebView2 大规模验收证据

测试环境：Windows 上以 `npx tauri build --debug --no-bundle --config src-tauri/tauri.folia.conf.json` 构建的 `G:\Github-Warehouse\Lyrion\target\debug\lyrion.exe`（WebView2），启动时注入 `--remote-debugging-port=9333 --remote-allow-origins=*`，通过 CDP 操作真实窗口。

IPC 计数说明：Tauri v2 的 `__TAURI_INTERNALS__` 为冻结/不可写，且 IPC 走 `fetch("http://ipc.localhost/<cmd>")`；测试在 `Page.addScriptToEvaluateOnNewDocument` 中包装 `window.fetch`，记录真实 `ipc.localhost` 请求 URL/参数/耗时/状态，并在首个探测嵌入 `window.__f4cT0` 与 `PerformanceObserver(longtask)`。

### 3.1 首屏加载与 Rust 分页/Rust 直接调用

首屏（主种子库 `f4c-data`）：
- 卡片就绪：墙面 `wallElapsedMs = 1206 ms`；页面内 `t0 = 82.8 ms`，`pageNow = 1202 ms`，`readyPageElapsedMs = 1119.2 ms`。
- 曲库 IPC：**7 次**（`library_list_tracks: 3`、`library_list_albums: 2`、`library_list_artists: 2`）。
  - tracks offsets：`0, 200, 400`（limit 200）
  - albums offsets：`0, 200`
  - artists offsets：`0, 200`
- UI：`全部歌曲 · 本地 · 450 首`；文件夹卡 `文件夹 · 450`。
- 控制台错误：`[]`。

同一窗口内直接 `window.__TAURI_INTERNALS__.invoke` 核对分页（参数为 `providerId:'local'`；tracks 额外 `availability:'playable', sort:'title'`；albums `sort:'title'`；artists `sort:'name'`）：

| 实体 | 页（offset） | 数量 | hasMore | total | 首页 ID | 末页 ID | 耗时 / JSON 大小 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| tracks | 0 | 200 | true | 450 | `f4c-track-0001` | `f4c-track-0200` | 24ms / 68,415 B |
| tracks | 200 | 200 | true | 450 | `f4c-track-0201` | `f4c-track-0400` | 25ms / 68,102 B |
| tracks | 400 | 50 | false | 450 | `f4c-track-0401` | `f4c-track-0450` | 13ms / 16,844 B |
| albums | 0 | 200 | true | 220 | `f4c-album-001` | `f4c-album-200` | 10ms / 33,263 B |
| albums | 200 | 20 | false | 220 | `f4c-album-201` | `f4c-album-220` | 6ms / 3,384 B |
| artists | 0 | 200 | true | 220 | `f4c-artist-001` | `f4c-artist-200` | 10ms / 22,863 B |
| artists | 200 | 20 | false | 220 | `f4c-artist-201` | `f4c-artist-220` | 7ms / 2,344 B |

- tracks 累计 450，唯一 450；albums 累计 220，唯一 220；artists 累计 220，唯一 220；每页 offset 与累计原始行数一致，`hasMore` 仅最后一页为 false。
- 首轮三类库列表直接 JSON 合计：`153,361 + 36,647 + 25,207 = 215,215 B`（约 210 KiB）。
- 含 Album 001 / Artist 001 详情曲目分页的直接采样合计 `totalDataBytes = 359,460 B`。

### 3.2 UI 目录 / 列表完整性

真实 Tauri 中逐屏滚动采集（非只看首屏 DOM）：

| 界面 | 目录/列表标题 | 唯一数量 | 范围 | 缺失编号 | 备注 |
| --- | --- | --- | --- | --- | --- |
| 本地「02 专辑」目录 | `已选 0/220 张专辑 · 0 首歌曲` | 220 | 1..220 | `[]` | 29 次滚动扫描，scrollHeight 10560；`F4C Album 001` 子树 210 首，`F4C Album 220` 子树 2 首 |
| 本地「03 艺术家」目录 | `已选 0/220 位艺术家 · 0 首歌曲` | 220 | 1..220 | `[]` | 29 次滚动扫描，scrollHeight 10560 |
| 本地「全部歌曲」列表 | `450 首 · 本地 · 播放全部` | 450 | 1..450 | `[]` | 49 次滚动扫描，scrollHeight 19800；missing 曲目不在 playable 列表 |
| Album 001 详情列表 | `F4C Album 001 · 专辑 · 2011` / `210 首` / `10:35` / `Test` | 210 | 1..205, 451..455 | `[]` | 包含 5 首 missing 行；scrollHeight 9240 |

列表样本（与 Rust 一致）：
- `t0001`：`F4C Track 0001` / `F4C Artist 001` / `0:06`
- `t0002`：`F4C Track 0002` / `F4C Artist 001` / `0:05`
- `t0005`：`F4C Track 0005` / `F4C Artist 001, F4C Artist 006` / `0:03`（多艺人）
- `t0200` / `t0201`：分页边界两侧，歌手分别为 `F4C Artist 001, F4C Artist 201`、`F4C Artist 001`
- `t0400` / `t0401`：分页边界两侧，歌手 `F4C Artist 196` / `F4C Artist 197`
- `t0441`：`F4C Track 0441` / `F4C Artist 181` / `0:03`（orphan，无专辑信息）
- `t0450`：`F4C Track 0450` / `F4C Artist 190` / `0:03`

注：Folia Bravais 墙面会按设计重复渲染磁贴（DOM 中同一实体出现多次），因此完整性核对以「目录面板 / 列表面板 / 数据计数」去重结果为准，不将墙面重复 tile 视为数据重复。

### 3.3 专辑 / 歌手详情分页

- Album 001（点击首页筛选后的 `F4C Album 001 · F4C Artist 001 · 210 首` 卡）：
  - 点击到详情可用：`388 ms`（首次脚本）/ `453 ms`（复测脚本）。
  - IPC：`library_get_album` 1 次（17ms）；`library_get_album_tracks` 3 次，offset `0/100/200`、limit 100，耗时 24ms、18ms、9ms（另一次运行 25/19/7ms）。
  - 直接 Rust 分页：`[100, 100, 10]`，total `210`；第 3 页含 `playable:5, missing:5`；详情 `releaseYear:2011, trackCount:210, genres:["Test"], durationMs:635000`。
  - UI 显示 `F4C Album 001 · 专辑 · 2011`、`210 首`、`10:35`、`Test`、`F4C Artist 001`、`播放全部`，与 Rust 一致。
- Artist 001（直接核对）：`library_get_artist` detail 115 B；`library_get_artist_tracks` 3 页 `[100, 100, 11]`，total `211`（Album 001 210 首 + 多艺人曲目 `f4c-track-0440` 归入 Artist 001 的真实关联），无丢失。
- Artist 006 / 多艺人样本：`f4c-track-0005` 同时在 Artist 001 与 Artist 006 的 `artists` 数组内，Rust 返回 `artistDisplay` 为 `F4C Artist 001, F4C Artist 006`，UI 一致。

### 3.4 missing 曲目与 F3 播放链路

- 在 Album 001 详情过滤 `F4C Track 0451`：
  - 卡片存在，class 含 `is-focused is-unavailable`，aria `F4C Track 0451 · F4C Artist 001`。
  - 聚焦信息条：`F4C Track 0451 F4C Artist 001 · F4C Album 001 · 0:03`。
  - 焦点「立即播放」按钮：`disabled: true`，未触发点击；Rust 前后均为 `status=idle, trackId=null, error=null`。控制台错误 `[]`。
- 清除过滤后聚焦可播放 `F4C Track 0002` 并点击「立即播放」：
  - Rust `player_set_queue` 队列长度 **205**（Album 001 的 205 首 playable；5 首 missing 全部排除）。
  - 队列首 `["f4c-track-0001","f4c-track-0002","f4c-track-0003"]`，队列尾 `["f4c-track-0203","f4c-track-0204","f4c-track-0205"]`；`currentIndex=1`，`trackId=f4c-track-0002`；`status=playing`，`positionMs=2018`，`durationMs=5000`，`requestId=1`。
  - `missingInQueue = []`；`document.querySelectorAll('audio').length = 0`，`AudioContext` 构造计数 0（Tauri 仍走 Rust 播放引擎）。
  - 控制台错误 `[]`。

### 3.5 orphan（无 albumId）与多艺人

- 直接 Rust DTO：
  - `f4c-track-0441`：`albumId=null, albumTitle=null, artists=["F4C Artist 181"], availability="playable"`。
  - `f4c-track-0385`：`albumId="f4c-album-181", albumTitle="F4C Album 181", artists=["F4C Artist 181"]`。
  - `f4c-track-0005`：`albumId="f4c-album-001", artists=["F4C Artist 001","F4C Artist 006"], artistDisplay="F4C Artist 001, F4C Artist 006"`。
  - `library_get_artist_tracks("f4c-artist-181")` 返回 2 首：`0441`（albumId null）、`0385`（albumId `f4c-album-181`）。
- 真实 Tauri 歌手 181 页（筛选 `F4C Artist 181` 进入 `F4C Artist 181 · 2 首 · 艺术家`）：
  - 页面文本：`本地歌手: F4C Artist 181` / `2 首歌 · 1 张专辑`；热门歌曲 `01 F4C Track 0441`、`02 F4C Track 0385`。
  - 专辑卡仅 1 张：`F4C Album 181 · 2011 · 1 首`（来自 `track 0385`）；**没有为 `track 0441` 生成第二张虚假专辑**。
- 控制台错误 `[]`；截图 `14-artist-181-no-fake-album.png`。

### 3.6 刷新、并发与运行中数据变更

在 `f4c-data` / `f4c-mutate` 上实测：

| 场景 | 墙钟耗时 | 曲库 IPC | 关键结果 |
| --- | --- | --- | --- |
| 单次刷新 | 664 ms | 7 次（tracks3/albums2/artists2；offset 0/200/400、0/200、0/200） | 仍为 `全部歌曲 · 本地 · 450 首`，无重复卡 |
| 快速双击刷新（不等待） | 903 ms | **7 次**（单飞合并；tracks3/albums2/artists2） | 仍 450，无重复请求/无重复卡 |
| 顺序两次刷新（等第一次结束再点） | 1049 ms | 14 次（tracks6/albums4/artists4，两轮完整分页） | 仍 450，无重复卡/状态错乱 |
| 运行中插入 `f4c-album-221`、`f4c-artist-221`、`f4c-track-0471` 后刷新（`f4c-mutate`） | 721 ms | 7 次 | UI 更新为 `全部歌曲 · 本地 · 451 首`；专辑目录 `已选 0/221 张专辑 · 0 首歌曲`；无旧数据覆盖 |
| 重载后再刷新（`f4c-mutate`） | — | 7 次 | 稳定 451 首 / 221 专辑，无重复/回退 |

控制台错误 `[]`。截图：`11-refresh-after-mutation.png`。

---

## 4. 空曲库、异常数据与边界测试

### 4.1 真实 Tauri 空库（`f4c-empty`）

- 曲库 IPC：3 次（`library_list_tracks:1`、`library_list_albums:1`、`library_list_artists:1`）。
- 卡片就绪 `1201 ms`（页面 elapsed `1119.5 ms`）。
- UI 显示原版空态：`还没有导入本地音乐`、`在信息条的「⋯」里选「导入文件夹」...`、`暂无本地音乐`；无卡片、无 `audio`、无错误态、无白屏。截图 `12-empty-library.png`。

### 4.2 真实 Tauri 数据库错误（`f4c-empty` 删除曲库表）

- 删除 `track_artists, album_artists, tracks, albums, artists` 后点击刷新：
  - 142 ms 内进入错误态；3 次库 IPC 返回错误（原始 IPC 错误：`{"ok":false,"error":{"code":"DB_ERROR","message":"Database operation failed","retryable":false}}`）。
  - UI 显示 `本地曲库加载失败` + `Database operation failed`（墙面 + 状态条 `本地曲库加载失败: Database operation failed`）；无白屏。
  - 控制台错误 `[]`（错误由 UI 状态处理，未产生未捕获 exception）。截图 `13-library-error.png`。

### 4.3 重复 ID / 空页 / 畸形页 / 最大分页（mock IPC 单测）

真实 SQLite/Rust DTO 无法在不修改后端的前提下伪造畸形响应，因此这些边界由注入 mock IPC 的 adapter 单测验证（全部通过）：

- 跨页重复 ID：`libraryAdapter.test.ts`「deduplicates rows that repeat across page boundaries」（专辑/歌手同样在 `libraryAlbumArtistAdapter.test.ts`「paginates albums, preserves real ids and deduplicates」）。
- 空页保护：`libraryAdapter.test.ts`「stops instead of looping when the backend promises more but returns 0 rows」（`rawCount=0 && hasMore=true` → 停止且 `truncated=true`）。
- 最大分页保护：`libraryAdapter.test.ts`「stops at the page cap and marks the result truncated」「uses a default maxPages guard when none is given」；`libraryAlbumArtistAdapter.test.ts`「paginates artists and stops at page cap with truncated flag」。
- 畸形页：`libraryAdapter.test.ts`「treats a malformed page payload as an error instead of an empty page」；`libraryAlbumArtistAdapter.test.ts`「surfaces malformed album/artist pages and backend errors instead of returning empty lists」。
- 无效行过滤与 offset 保持：`libraryAdapter.test.ts`「drops rows with an unusable id and keeps pagination intact」「keeps the backend offset/limit when the page omits them」；`readPage` 在存在无效行时仍按 `rawCount` 推进。
- 后端错误传播：`libraryAdapter.test.ts`「normalizes unknown rejections into the ApiError contract」「propagates backend errors instead of returning empty results」；`libraryAlbumArtistAdapter.test.ts`「propagates missing album/artist and track-list errors from Rust」「keeps the real Rust availability on album/artist tracks instead of…」。

结论：无重复展示、偏移不跳页、空页/页上限安全退出、畸形响应不被伪装成空库。

---

## 5. 普通 Chrome 浏览器回归验收

测试环境：本机 `C:\Program Files\Google\Chrome\Application\chrome.exe`（Chrome 159.0.8154.113，headless=new，CDP 驱动），非 Tauri 环境；`window.__TAURI_INTERNALS__` / `window.__TAURI__` 均为 `undefined`。

### 5.1 生产构建（`dist-folia`，`http://127.0.0.1:4173/`）

- 启动加载：`document.title=Folia`、书库壳就绪；`loadMs = 9656 ms`（含首次静态资源加载与启动页）；`window.__foliaDev = undefined`（生产不挂调试工具）。
- 关闭版本更新弹层 → 点击「本地」：
  - 显示原版空态 `还没有导入本地音乐` / `在信息条的「⋯」里选「导入文件夹」...` / `暂无本地音乐`，存在 `导入文件夹` 按钮；首次运行显示原版 `资料库用哪种界面？`（Grid / Bravais）选择弹层（Folia 原版行为，非 Tauri 适配）。
  - 网络请求 133 个静态资源，**`ipc.localhost` / `tauri.localhost` 请求 0**；包装 `fetch` 日志中 Tauri IPC 0；未加载 `@tauri-apps` 运行时模块（`tauriApiModuleOnly=[]`）。
  - 控制台错误 `[]`；无 `Lyrion Runtime not installed`。
- 截图：`prod-01-startup.png`、`prod-02-local-empty.png`。

### 5.2 本地导入、Dexie/IndexedDB、原版展示与播放（Vite dev + Chrome，`http://127.0.0.1:3000/?skipStartup&mockLibrary`）

说明：headless Chrome 无法完成原生系统文件夹选择弹窗，因此测试用 Folia 自带 `mockLibrary` 在 OPFS 写入真实目录/音频文件，再调用原 `importDirectoryHandle` 执行完整导入链路（文件遍历 → 元数据解析 → `local_music`/实体/关联写入 → UI 展示）；除系统选择器弹窗外，与原「导入文件夹」使用同一导入与存储代码。生产启动回归已在 §5.1 单独覆盖。

1. **导入与原始存储**
   - 通过 OPFS 目录句柄 `Folia Dev Mock Library` 导入 6 个专辑目录、24 首 WAV（含 24 个 `.lrc`、6 个封面）。
   - `KineticPlayerDB`（IndexedDB，版本 10）计数：`local_music=24`、`local_library_entities=9`（`album:6, artist:3`）、`local_library_assignments=24`、`local_cover_assets=6`、`api_cache=4`。
   - 样本歌曲：`fileName="02 暮之二.wav"`、`title="暮之二"`、`folderName="Folia Dev Mock Library/测试乐团 - 暮"`；assignment 含真实 `artistEntityIds` 与 `albumEntityId`。
2. **原版本地展示**
   - 首页本地卡 7 个：6 个文件夹卡（各 4 首）+ `全部歌曲 · 本地 · 24 首`。
   - `02 专辑`：6 张专辑卡（`First Light`、`Night Shift`、`Fixtures`、`Edge Cases`、`晨`、`暮`，各 4 首）；目录面板显示 `已选 0/6 张专辑 · 0 首歌曲`，每张子树 4 首。
   - `03 艺术家`：3 张歌手卡（`Mock Ensemble`、`Dev Quartet`、`测试乐团`，各 `8 首`）；目录面板显示 `已选 0/3 位艺术家 · 0 首歌曲`，各子树 8 首。
3. **原播放链路与点击歌曲**
   - 导入后自动播放首曲：`<audio>` 正常播放，`currentTime` 0.604 → 2.194（duration 20），进度条 `0→2/20`，`mediaSession.title=First Light One`。
   - 点击 `First Light · 专辑 · 4 首` 进入专辑页；聚焦曲目卡 `First Light Three · Mock Ensemble`（focus copy：`First Light Three Mock Ensemble · First Light · 0:20 已在队列`）→ 点击「立即播放」：
     - `<audio>` `currentTime` 2.589 → 4.146，`paused=false`，进度条 `2→4/20`；
     - 页面 `正在播放 First Light Three`、`mediaSession.title=First Light Three`、`artist=Mock Ensemble`、`album=First Light`；
     - 未调用任何 Tauri IPC。
   - 重载 `/?skipStartup`（不再使用 mock helper）后：本地仍显示 `全部歌曲 · 本地 · 24 首` 与 6 个文件夹卡（`persistedCard=true`），证明浏览器数据来自 `KineticPlayerDB` 而非 Tauri 缓存；播放器历史 `mediaSession` 恢复 `First Light Three`。
4. **隔离与日志**
   - 页面内 `import('/src/services/lyrionLibraryBridge.ts')` 调用 `isLyrionLibraryActive()` → **`false`**。
   - `window.__TAURI_INTERNALS__ = undefined`、`window.__TAURI__ = undefined`；网络/fetch 中 `ipc.localhost` 0。
   - 控制台错误 `[]`；仅有 9 条既有 `[console.warning] Failed to load image for color extraction Event`（浏览器封面取色 warning，不影响功能）。
   - `mockLoadMs = 36700 ms` 包含 dev 首次编译、24 首 20s 合成音源生成与 OPFS/索引写入，不代表正常导入性能。
- 截图：`dev-01-playing-mock.png`、`dev-02-local-home.png`、`dev-03-albums.png`、`dev-04-album-directory.png`、`dev-05-artists.png`、`dev-06-artist-directory.png`、`dev-07-first-light-album.png`、`dev-08-track-focus.png`、`dev-09-playing-track3.png`、`dev-10-persisted-local-home.png`。

---

## 6. 性能与稳定性观察（仅记录实测）

| 指标 | 实测值 | 说明 |
| --- | --- | --- |
| 450 playable / 220 album / 220 artist 首屏加载 | 卡片就绪 1206 ms（页面 elapsed 1119.2 ms） | 真实 Windows Tauri/WebView2，本地临时 SQLite |
| 首屏曲库 IPC | 7 次（3+2+2） | 三页 tracks、两页 albums、两页 artists |
| 首屏库页数据量（直接 IPC JSON） | 215,215 B（约 210 KiB） | tracks 153,361 + albums 36,647 + artists 25,207；含详情页样本合计 359,460 B |
| Album 001 详情（210 首） | 388–453 ms；1 次 detail + 3 次分页 | 分页 100/100/10，单页 9–25 ms |
| 单次刷新 | 664 ms / 7 次 IPC | 无重复卡 |
| 快速双击刷新 | 903 ms / 7 次 IPC | single-flight 合并 |
| 顺序两次刷新 | 1049 ms / 14 次 IPC | 两轮完整分页 |
| 插入后刷新 | 721 ms / 7 次 IPC | UI 450→451、专辑 220→221 |
| 空库 | 1201 ms / 3 次 IPC | 原版空态 |
| 数据库错误刷新 | 142 ms / 3 次 IPC | 明确错误态，无白屏 |
| 首屏内存/节点（CDP） | documents 5、nodes 1500、jsEventListeners 1656、JSHeapUsedSize 59,856,496 B（约 57.1 MiB）、JSHeapTotalSize 83,247,104 B | 初始 home |
| Album 列表后（CDP） | documents 3、nodes 3889、listeners 2435、JSHeapUsedSize 47,437,348 B（约 45.2 MiB）、JSHeapTotalSize 100,311,040 B | 单会话采样，受 GC/DOM 变化影响，不作长期泄漏结论 |
| 首屏长任务（`longtask`） | 3 条：56ms / 54ms / 118ms | 来自首屏解析/渲染 |
| Tauri 控制台错误 | 所有真实会话 `[]` | 包括空库、坏表、刷新、专辑/歌手、missing、orphan |
| 普通 Chrome 控制台错误 | 生产 `[]`；开发 `[]`（9 条既有颜色提取 warning） | 无 `Lyrion Runtime not installed` |

交互观察：在 450 首 / 220 专辑 / 220 歌手数据下，目录面板滚动、列表面板滚动、筛选、进入专辑页、刷新均未出现卡死、白屏或状态错乱；Bravais 墙面按原设计重复 tile 与虚拟化，DOM 节点数随视图变化明显，未观察到持续增长趋势（仅单次会话观测，未做长时间浸泡）。WebView2 进程稳定，无崩溃或 OOM。

---

## 7. 发现的问题 / 限制与建议

1. **`force` 刷新与在途请求合并**：`lyrionLibraryRuntime.loadSongs` 在已有 `inFlight` 时直接返回在途 Promise，因此快速双击刷新只发一轮请求（7 次，符合单飞防重复），但若用户在“刷新进行中”修改了 DB 并再次点刷新，第二次 `force` 不会排队，需要再点一次才能读取更新。若后续需要严格“每次显式刷新都执行”，可记录 pending force 后再触发一轮；当前 450 规模下行为稳定，无阻塞。
2. **`truncated` 未在 runtime 层显式呈现**：`collectPages` 有默认 100 页 × 200 = 20,000 条上限并返回 `truncated`，但 `lyrionLibraryRuntime` 当前只消费 `items`。超过 20,000 首时前端会静默展示截断结果。建议后续若支持超大曲库，将 `truncated` 映射为 UI 提示或分页加载；本阶段 450/220 远低于上限。
3. **畸形页只能在单测覆盖**：未修改 Rust DTO 的前提下，真实 SQLite 无法产生畸形 `Page` 响应；本阶段真实 Tauri 覆盖空库、坏表错误、运行中变更、缺页/缺曲目边界，畸形页/重复 ID/最大页数由 mock IPC 单测覆盖（全部通过）。
4. **Chrome 原生目录选择器未自动化**：headless Chrome 无法操作系统文件夹选择弹窗；本阶段用 OPFS 目录句柄走真实 `importDirectoryHandle` 验证完整导入/Dexie/展示/播放链路，生产构建另做启动与空态回归。建议发版前人工点一次原生「导入文件夹」确认浏览器授权弹窗体验。
5. **浏览器封面取色 warning**：Chrome dev 会话出现 9 条 `Failed to load image for color extraction Event`，为既有 Folia 浏览器行为，不影响导入/展示/播放，控制台错误为 0。
6. **F4-B 已知边界仍存在（非本阶段问题）**：`AlbumSummary`/`AlbumDetail` 无歌手 ID，首页进入专辑页时歌手仅为文本；本阶段未改 Rust IPC/DTO，未扩大范围。

---

## 8. 验收证据与产物位置（工作区外 scratch，未提交）

定义 `%SCRATCH% = C:\Users\18408\.gemini\antigravity\brain\765bbe0f-8698-4fe4-9ac7-4c0c14252292\scratch`。

### 8.1 种子与脚本

- 种子脚本：`%SCRATCH%\f4c_seed.mjs`
- 临时 SQLite / WAV：
  - `%SCRATCH%\f4c-data\lyrion.db` + `%SCRATCH%\f4c-data\audio\`
  - `%SCRATCH%\f4c-mutate\lyrion.db`（运行中变更测试库）
  - `%SCRATCH%\f4c-empty\lyrion.db`（空库 → 删表错误测试库）
- Tauri 脚本：`%SCRATCH%\f4c_tauri_large.mjs`、`f4c_tauri_album_play.mjs`、`f4c_tauri_refresh.mjs`、`f4c_tauri_empty_error.mjs`、`f4c_tauri_orphan.mjs`
- Chrome 脚本：`%SCRATCH%\f4c_chrome_helpers.mjs`、`f4c_chrome_regression.mjs`、`serve_dist.mjs`
- 构建产物：`G:\Github-Warehouse\Lyrion\target\debug\lyrion.exe`、`dist-folia\`

### 8.2 真实 Tauri 证据

目录：`%SCRATCH%\tauri-evidence-f4c\`

- `f4c-large-tauri-evidence.json`：首屏 7 次 IPC、分页、原始 DTO、目录/列表扫描 450/220/220、Album 001 210 首、性能采样、控制台错误
- `f4c-album001-missing-play-evidence.json`：missing 曲目禁用、真实播放队列 205、Album 001 3 页分页
- `f4c-refresh-concurrency-evidence.json`：单次/双击/顺序刷新、运行中插入后刷新
- `f4c-empty-error-evidence.json`：空库与删除表错误态
- `f4c-orphan-multi-evidence.json`：Artist 181 专辑页、orphan 0441 / 0385 / 多艺人 0005 DTO 与曲目分页
- 截图：`01-initial-home.png`、`02-album-directory.png`、`03-artist-directory.png`、`04-all-songs-list.png`、`05-album-001-page.png`、`06-album-001-list.png`、`07-album-001-filtered.png`、`08-album-001-page.png`、`09-album-001-missing-track.png`、`10-album-001-playing.png`、`11-refresh-after-mutation.png`、`12-empty-library.png`、`13-library-error.png`、`14a-artist-181-filtered.png`、`14-artist-181-no-fake-album.png`

### 8.3 普通 Chrome 证据

目录：`%SCRATCH%\chrome-evidence-f4c\`

- `chrome-regression-evidence.json`：生产启动检查、Chrome 本地导入/IndexedDB/展示/播放/隔离、全部网络与日志摘要
- 生产截图：`prod-01-startup.png`、`prod-02-local-empty.png`
- 浏览器本地库截图：`dev-01-playing-mock.png`、`dev-02-local-home.png`、`dev-03-albums.png`、`dev-04-album-directory.png`、`dev-05-artists.png`、`dev-06-artist-directory.png`、`dev-07-first-light-album.png`、`dev-08-track-focus.png`、`dev-09-playing-track3.png`、`dev-10-persisted-local-home.png`

---

## 9. 回归命令结果

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 根类型检查 | `npm run typecheck` | **PASS**（3.1s） |
| Folia 类型检查 | `npm run typecheck:folia` | **PASS**（20.3s） |
| 前端单测 | `npm test` | **PASS** — 14 文件 / 102 用例（12.6s） |
| 根构建 | `npm run build` | **PASS**（`tsc --noEmit && vite build`；输出 `dist/`） |
| Folia 独立构建 | `npm run build:folia` | **PASS** — 6985 modules，17.82s（有既有 chunk 大小 / `INEFFECTIVE_DYNAMIC_IMPORT` 警告，exit 0） |
| 前端许可证门禁 | `npm run license:check` | **PASS** — 285 packages（116 runtime/other，169 dev-only） |
| Rust 许可证门禁 | `node scripts/check-rust-licenses.mjs` | **PASS** — 357 registry packages |
| Rust 格式化 | `cargo fmt --all -- --check` | **PASS** |
| Rust 测试 | `cargo test --workspace` | **PASS** — 188 tests passed（`lyrion_lib` 53、`scan_to_db` 2、`lyrion_audio` 76、`callback_realtime` 1、`engine_callback_alloc` 4、`engine_callback_stress` 3、`lyrion_core` 13、`lyrion_db` 23、`lyrion_providers` 13；0 failed） |
| Rust Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | **PASS**（exit 0，无告警） |
| Tauri debug 构建 | `npx tauri build --debug --no-bundle --config src-tauri/tauri.folia.conf.json` | **PASS** — `target/debug/lyrion.exe`（beforeBuildCommand `npm run build:folia` 通过） |

---

## 10. 边界声明与结论

- F4-C 结论：450+ 规模的 **Rust IPC → `libraryAdapter` → Folia 原版曲库 UI → F3 播放** 在真实 Windows Tauri/WebView2 + 临时 SQLite 上通过分页、完整性、一致性、重复请求、空/错误态、missing/orphan/多艺人验收；普通 Chrome 下原版启动、本地导入、Dexie/IndexedDB 存储、专辑/歌手分组、点击播放全部正常，且未触发 Tauri IPC 或 `Lyrion Runtime not installed`。
- 本阶段 **未修改** Rust 源码、`crates/**`、`src-tauri/**`、SQLite Schema/Migration、IPC 命令/事件、AudioEngine/PlayerService、扫描/导入逻辑、封面/歌词/歌单/收藏/历史写入、在线 Provider、`libraryAdapter` 架构或 Folia 页面设计；未创建新的曲库数据模型。
- 本轮工作区未 commit、未 push，未进入 F4-D，等待评审。
