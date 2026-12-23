# Folia Major upstream record

This directory contains a vendored subset of the Folia Major frontend.

| Field | Value |
| --- | --- |
| Upstream repository | https://github.com/chthollyphile/folia-major |
| Upstream version | `0.8.4` (`folia/package.json`) |
| Upstream commit | `20381e2ad5faa65f5effd6419c918ab10c8d1761` |
| Upstream commit date | 2026-12-20 12:45:03 +0000 |
| Upstream license | GNU Affero General Public License v3.0 (`AGPL-3.0`); see `folia/LICENSE` |
| Upstream author | `chthollyphile` (see `folia/package.json` and source copyright headers) |
| Imported at | Lyrion commit `495ba3b1a2213f89e3fdcc1d4782f49d0103146d` (F1-A) |

## Imported directories

- `src/` — complete upstream frontend source (pages, components, stores, hooks, services, utils, types, workers, visualizers).
- `public/` — upstream public assets and font license texts.
- `assets/` — placeholder cover images used by the frontend.
- `shared/` — shared lyric relay/fallback metadata used by the build.
- `packages/` — `folium-source-kit`, `lyric-fallback`, and other shared packages referenced by source/build aliases.
- `sources/` — built-in web source modules read by `dev/sources/webSourcePlugin.mjs`.
- `dev/{build,i18n,icuFolia,lyricRelay,nebbia,pinyin,sources}` — Vite plugins and build-time data required by the frontend build.
- `mods/folium.d.ts` — type declarations referenced by `tsconfig.json` path aliases.
- `test/manual/stage-client/` — source imported by `stage-client.html` (one of the Vite build inputs).
- `index.html`, `stage-client.html`, `mod-export.html`, `wallpaper-input.html` — upstream HTML entries.
- `LICENSE`, `tsconfig.json`, `package.json`, `tailwind.config.js`, `postcss.config.js`, `vitest.config.ts` — upstream metadata/config (dependencies are consolidated in the Lyrion root `package.json` for this import).

## Not imported in F1-A

| Upstream path | Reason |
| --- | --- |
| `electron/` | Electron main process, preload, native helpers, IPC handlers, packaging helpers. Only `electron/modSystem/builtinSources.cjs` metadata was copied to `dev/sources/builtinSources.cjs` because the web build plugin needs the built-in source table. |
| `api/`, `api-ts/` | Vercel/Node server API routes for online/AI/lyric proxy; not part of the frontend build. |
| `sync-server/`, `worker/` | Standalone Node sync/worker services; not part of the frontend build. |
| `native/`, `packaging/`, `build/` | Native helpers, Electron packaging, model/FFmpeg/Steam Audio build scripts. |
| `img/` | Large preview/screenshot images (~11 MB) not required by the frontend runtime. |
| `mods/` (except `folium.d.ts`) | Sample/source mod packages; not needed for the core frontend build. |
| `dev/` except the seven directories listed above | Development tooling/probes/perf/formal/coven/mcp/etc., not required by the Vite build. |
| `test/` except `test/manual/stage-client/` | Upstream unit/Playwright/formal tests and fixtures (about 1,500 files); deferred to a later phase. |
| `.github/`, docs, release/packaging files, `dev-probe.html`, `qq-diag.html` | Repository/CI/packaging/debug artifacts. |

## Modified upstream files

| File | Reason |
| --- | --- |
| `folia/index.html` | Removed the CDN `<script type="importmap">` block (blocked by Lyrion/Tauri CSP `script-src 'self'`; Vite bundles dependencies). Moved the inline splash bootstrap to external `public/splash-bootstrap.js` for CSP compatibility. |
| `folia/public/splash-bootstrap.js` | New file extracted verbatim from the upstream `index.html` inline splash script. |
| `folia/vite.config.ts` | New Lyrion-adapted copy of upstream `vite.config.ts`: pins `root` to `folia/`, outputs to `../dist-folia`, disables PWA/Service Worker registration, strips CDN importmap via a small plugin, binds dev server to `127.0.0.1`. The upstream `vite.config.ts` itself is not modified. |
| `folia/dev/sources/webSourcePlugin.mjs` | Requires `./builtinSources.cjs` instead of `../../electron/modSystem/builtinSources.cjs`, so no `electron/` tree is needed for the build. |
| `folia/dev/sources/selection.mjs` | Same local `./builtinSources.cjs` require path. |
| `folia/dev/sources/builtinSources.cjs` | Copied from upstream `electron/modSystem/builtinSources.cjs` (build-time built-in source metadata only). |
| `folia/src/index.tsx` | F1-B: imports and calls `installLyrionFoliaBridge()` from Lyrion `src/adapters/lyrion/foliaBoot` at startup; no-op outside a Tauri webview. F3: installs `installLyrionPlaybackRuntime()` when the bridge is active so the Lyrion adapter drives Folia's playback view model and commands. F4-A: also installs `installLyrionLibraryRuntime()` so Folia's local-library UI reads tracks from the Lyrion library adapter. |
| `folia/src/components/modal/SettingsModal.tsx` | F1-B: `electron.getCacheDirectory?.()` optional chaining so the Lyrion facade (which intentionally does not expose a cache-directory API) does not throw when opening Settings. |
| `folia/src/index.css` | F1-C.1: the two `Folia Noto Serif SC` `@font-face` rules now point at the vendored files in `public/fonts/` instead of the upstream `cdn.jsdmirror.cn` URLs (blocked by Tauri CSP `font-src 'self'`). Same files, same family/weights. |
| `folia/public/fonts/*` | F1-C.1: new vendored `noto-serif-sc-chinese-simplified-{400,500}-normal.woff2` (the exact files the upstream CDN URL served, `@fontsource/noto-serif-sc` 5.2.9, SIL OFL-1.1) plus `noto-serif-sc-LICENSE.txt`. |
| `folia/src/components/TitlebarDragZone.tsx` | F1-C.1: adds `data-tauri-drag-region="true"` next to the existing `WebkitAppRegion: 'drag'` style so Tauri's window plugin drives drag and double-click maximize/restore. |
| `folia/src/services/lyrionPlaybackBridge.ts` | F3: new runtime registration/helper boundary between Lyrion adapter and Folia hooks/stores; inert when no Tauri runtime is installed. |
| `folia/src/services/lyrionPlaybackRuntime.ts` | F3: new adapter subscriber that mirrors Rust playback/queue/volume/repeat/shuffle state into Folia's `usePlaybackStore`/`useAudioSettingsStore`, extrapolates position for `motionSignals`, and dispatches `player_*` commands. F4-B: excludes Lyrion tracks whose Rust availability is not playable from `player_set_queue` candidates while keeping them visible in album/artist lists. |
| `folia/src/App.tsx` | F3: in Tauri mode, disables automix decks, unmounts `<audio>` decks, disables local volume preview/stem-mixer audio path, and routes seek through the Lyrion adapter. Browser mode keeps upstream behavior. |
| `folia/src/components/app/presentation/buildPlayerViewFlags.ts` | F3: accepts `lyrionPlaybackActive` so the play/pause toggle stays available when the Lyrion engine owns playback and Folia has no `<audio>` `audioSrc`. |
| `folia/src/components/app/playback/bridges/usePlaybackTransportController.ts` | F3: in Tauri mode routes play/pause to Lyrion `player_play`/`player_pause` instead of `audio.play()/pause()`. |
| `folia/src/components/app/playback/bridges/usePlaybackInteractionBridge.ts` | F3: in Tauri mode decides play/pause from the Lyrion state and routes keyboard seek/space to Lyrion commands. |
| `folia/src/components/app/playback/bridges/usePlaybackVisualizerBridge.ts` | F3: in Tauri mode drives `currentTime`/`lyricCurrentTime`/`currentLineIndex` from the adapter-extrapolated Rust position. |
| `folia/src/components/app/playback/bridges/usePlaybackAudioBridge.ts` | F3: never creates a Web Audio `AudioContext` or autoplays a deck while the Lyrion runtime is active. |
| `folia/src/components/app/playback/bridges/useTransportCommandRefs.ts` | F3: allows taskbar/media transport button actions without a local `<audio>` element in Tauri mode. |
| `folia/src/components/app/playback/start/usePlaybackQueueController.ts` | F3: routes `playSong`/next/previous/shuffle/clear to Lyrion commands in Tauri mode; local queue shuffle/edit body remains for the browser build. |
| `folia/src/components/app/playback/restore/useSessionRestoreController.ts` | F3: skips Folia's IndexedDB session restore in Tauri mode (Rust holds playback state). |
| `folia/src/components/app/player-panel/createQueueMutations.ts` | F3: queue add/remove/move is disabled with a status message in Tauri mode; Rust remains the queue authority (full editing is F5). |
| `folia/src/stores/useAudioSettingsStore.ts` | F3: volume/mute/repeat handlers dispatch Lyrion commands instead of mutating local authority when the runtime is active. |
| `folia/src/hooks/useAudioOutputDevice.ts` | F3: output-device change dispatches `player_set_output_device` in Tauri mode and skips Web Audio `setSinkId` handling. |
| `folia/src/hooks/useAudioOutputDevices.ts` | F3: lists devices from `player_list_output_devices` in Tauri mode. |
| `folia/src/components/modal/settings/pages/AudioOutputDeviceRow.tsx` | F3: skips the browser `selectAudioOutput` prompt in Tauri mode and calls the Lyrion device command directly. |
| `folia/src/hooks/useLocalLibraryAutoScan.ts` | F3: skips Folia's File System Access folder watcher in Tauri mode (library scanning belongs to Rust/F4). |
| `folia/src/utils/colorExtractor.ts` | F3: `img.crossOrigin = "anonymous"` (lowercase) for strict DOM typing in `typecheck:folia`; runtime value unchanged. |
| `folia/src/components/app/playback/start/useLibraryPlaybackController.ts` | F4-A: in Tauri mode `loadLocalSongs` reports adapter library errors as a status message and `onRefreshLocalSongs` re-reads the Rust library with `force` instead of touching Dexie; browser mode unchanged. |
| `folia/src/services/lyrionLibraryBridge.ts` | F4-A: new runtime registration/helper boundary for the Lyrion library adapter (`isLyrionLibraryActive`, snapshot/error hooks, load/get helpers); inert outside Tauri. F4-B: snapshot carries real Rust albums/artists; adds `loadLyrionAlbum` / `loadLyrionArtist` / `findLyrionAlbum` / `findLyrionArtist` / `useLyrionLibrarySnapshot`; tracks non-playable Rust track ids (`missing` etc.) so Folia marks them unavailable. |
| `folia/src/services/lyrionLibraryRuntime.ts` | F4-A: new single-flight library runtime that loads every page of `library_list_tracks` from `libraryAdapter.listAllTracks`, maps Rust tracks through `mapTracksToFoliaLocalSongs` into Folia `LocalSong` records, and records loading/ready/error state. F4-B: also loads real album/artist lists (`listAllAlbums` / `listAllArtists`) and caches album detail+tracks (`getAlbum` + `getAllAlbumTracks`) and artist detail+top songs+albums (`getArtist` + `getAllArtistTracks`, albums grouped from real `albumId` only); notes Rust availability for album/artist tracks. |
| `folia/src/services/onlineMusic/songAvailability.ts` | F4-B: local tracks known to be non-playable from Rust (`missing`/`unavailable`/`unsupported`) resolve as unavailable so Folia's original disabled-row and playable-queue rules skip them; browser and online behavior unchanged. |
| `folia/src/library/core/home/localHomeModel.ts` | F4-B: `buildLocalHomeGroups` accepts optional Lyrion album/artist input and, when present, builds the home album/artist sections from real Rust ids/titles/artistDisplay/trackCount instead of tag-derived legacy groups. |
| `folia/src/library/core/home/useLibraryHomeLocal.ts` | F4-B: subscribes to the Lyrion library snapshot and passes its real albums/artists into `buildLocalHomeGroups`; browser mode unchanged. |
| `folia/src/components/app/search/localSearchCollections.ts` | F4-B: local album search collections use the same real Lyrion album/artist snapshot when active. |
| `folia/src/library/core/collection/resource/staticCollectionResource.service.ts` | F4-B: `createStaticCollectionResource` accepts optional detail/error and an `error` status so a Tauri local album page can render its real detail and explicit failure state. |
| `folia/src/library/core/collection/resource/useCollectionResource.ts` | F4-B: forwards optional local detail/error into the static collection resource (Tauri local album); browser/other local collections unchanged. |
| `folia/src/library/core/artist/artistResource.service.ts` | F4-B: in Tauri mode a local artist loads from `loadLyrionArtist` (`library_get_artist` + `library_get_artist_tracks`) with generation guard and error status instead of deriving from Dexie catalog entities. |
| `folia/src/library/app/GridViewOverlayHost.tsx` | F4-B: local album/artist navigation resolves real Rust ids (no Dexie catalog link); opens albums via `loadLyrionAlbum` (detail+tracks+error feeding the original collection resource), and keeps the original album/artist pages and playback port. |
| `folia/src/services/db.ts` | F4-A: in Tauri mode `getLocalSongs`/`getLocalSong` delegate to the Lyrion library runtime instead of Dexie's `local_music` table; browser mode unchanged. |
| `folia/src/hooks/useLocalLibraryCatalog.ts` | F4-A: in Tauri mode skips Dexie's local-library entity catalog (reads nothing from IndexedDB) and returns a not-ready empty catalog so Folia groups Rust tracks by the album/artist metadata carried on each `LocalSong`. |
| `folia/src/services/localLibraryEntityRepository.ts` | F4-A: entity/assignment/catalog reads return empty/undefined while the Lyrion library runtime is active so Dexie's entity tables are not a library authority. |
| `folia/src/services/localLibraryDirectoryTree.ts` | F4-A: skips Dexie folder-scan snapshots in Tauri mode (folder scan is a later phase; Rust tracks use the virtual all-songs group). |
| `folia/src/library/app/createLibraryHomePort.ts` | F4-A: in Tauri mode folder import is refused with the existing unsupported message (no Dexie writes) and refresh re-reads the Rust library. |
| `folia/src/library/suites/bravais/BravaisHomeSources.tsx` | F4-A: shows the Lyrion library error in the local home wall hint/empty message when the library read fails. |
| `folia/src/library/suites/grid/home/LocalGrid3DView.tsx` | F4-A: shows the Lyrion library error in the grid local empty/error state. |
| `folia/src/library/suites/tui/LibraryTuiHomeLists.tsx` | F4-A: shows the Lyrion library error in the TUI local empty/error state. |

All other imported files are intended to be byte-for-byte copies of the upstream checkout. `folia/LICENSE` and upstream copyright notices are preserved.

## Syncing upstream

1. Fetch the target upstream commit in a separate directory.
2. Re-copy the directories listed above, preserving the local patches in the table (or re-apply them from this document).
3. Re-run `npm run build:folia` and the UI render checks described in `docs/F1A_FOLIA_FRONTEND_IMPORT_REPORT.md`.
4. Update the commit/version table and the Lyrion root `package.json` dependencies if upstream added/removed imports.

## Build commands (from Lyrion repository root)

```powershell
npm run build:folia   # vite build --config folia/vite.config.ts -> dist-folia/
npm run dev:folia     # vite --config folia/vite.config.ts
```

The Folia build uses the dependencies installed in the Lyrion root `node_modules`; there is no separate `folia/node_modules`.
