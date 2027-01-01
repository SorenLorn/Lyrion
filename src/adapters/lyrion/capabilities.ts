import type { AdapterCapability } from "./types";

/**
 * Capability registry for the Lyrion ↔ Folia adapter.
 *
 * Status meanings:
 * - "supported": Lyrion backend + adapter entry exist in F1-B (read-only subset);
 * - "not-connected": backend exists, adapter wiring is deferred to a later phase;
 * - "unsupported": backend capability does not exist yet (documented gap).
 *
 * No entry creates fake data or pretends a missing backend feature works.
 */
export const LYrionCapabilities: readonly AdapterCapability[] = [
  {
    id: "player.state",
    status: "supported",
    lyrionInterfaces: ["player_get_state", "player:state", "player:progress", "player:device", "player:error", "player:underrun", "player:track-ended"],
    foliaArea: "Playback store / Player UI",
    notes: "F1-B: read-only playerAdapter consumes snapshot + six events with freshness rules; F3 drives Folia's playback store/runtime from it.",
  },
  {
    id: "player.transport",
    status: "supported",
    lyrionInterfaces: ["player_play", "player_pause", "player_stop", "player_seek"],
    foliaArea: "Playback transport / Floating Player",
    notes: "F3: transport commands are dispatched through playerAdapter; Folia's local <audio>/Web Audio transport is bypassed in Tauri.",
  },
  {
    id: "player.queue",
    status: "supported",
    lyrionInterfaces: [
      "player_get_queue",
      "player_set_queue",
      "player_next",
      "player_previous",
      "player_set_repeat",
      "player_set_shuffle",
      "player:track-ended",
    ],
    foliaArea: "Queue / UnifiedPanel",
    notes: "F3: queue snapshot is projected from the Rust queue; next/previous/repeat/shuffle/whole-queue replacement dispatch existing commands. Per-item remove/move editing is available via library.queue_edit (F5-1).",
  },
  {
    id: "player.volume_device",
    status: "supported",
    lyrionInterfaces: [
      "player_set_volume",
      "player_set_muted",
      "player_set_output_device",
      "player_list_output_devices",
      "player:device",
    ],
    foliaArea: "Audio settings / output device",
    notes: "F3: volume/mute/output-device writes dispatch through playerAdapter and device snapshots/events update Folia's audio settings store.",
  },
  {
    id: "player.errors",
    status: "supported",
    lyrionInterfaces: ["player:error"],
    foliaArea: "Status messages / error UX",
    notes: "F3: playerAdapter records errors and the Folia runtime surfaces command/event errors as status messages.",
  },
  {
    id: "library.read",
    status: "supported",
    lyrionInterfaces: [
      "library_list_tracks",
      "library_get_track",
      "library_list_albums",
      "library_get_album",
      "library_list_artists",
      "library_get_artist",
      "library_get_album_tracks",
      "library_get_artist_tracks",
      "library_list_playlists",
      "library_get_playlist",
      "library_get_playlist_tracks",
      "library_get_history",
      "library_list_roots",
      "providers_list",
    ],
    foliaArea: "Library suites / collection pages / search",
    notes: "F1-B: read-only libraryAdapter + TrackSummary→FoliaSong mapping; Folia UI wiring is F4. F4-A: library_list_tracks pagination (listAllTracks) feeds Folia's original local-library UI via lyrionLibraryRuntime. F4-B: real local albums/artists (listAllAlbums/listAllArtists), album detail+tracks (getAlbum/getAllAlbumTracks) and artist detail+tracks (getArtist/getAllArtistTracks) feed Folia's original album/artist pages; mapping never fabricates entity ids from names. Scan, playlists and writes remain later phases.",
  },
  {
    id: "settings.read",
    status: "supported",
    lyrionInterfaces: ["settings_get"],
    foliaArea: "Settings read / Electron getSettings compat",
    notes: "F1-B: settingsAdapter maps core settings to a Folia-compatible read-only object.",
  },
  {
    id: "window.controls",
    status: "supported",
    lyrionInterfaces: [
      "@tauri-apps/api/window",
      "core:window:allow-minimize",
      "core:window:allow-toggle-maximize",
      "core:window:allow-set-fullscreen",
      "core:window:allow-close",
      "core:window:allow-start-dragging",
    ],
    foliaArea: "WindowControls / custom titlebar",
    notes:
      "F1-C.1: facade maps minimize/maximize/fullscreen/close/isMaximized/isFullscreen/onWindowFullscreenChanged; the titlebar drag zone uses data-tauri-drag-region (drag + double-click maximize).",
  },
  {
    id: "external.open",
    status: "supported",
    lyrionInterfaces: ["opener:allow-open-url (http/https scope)", "@tauri-apps/plugin-opener"],
    foliaArea: "outsideLink / external URLs",
    notes:
      "F1-C.1: official opener plugin hands the URL to the system default browser; facade rejects non-http(s) and credential URLs and surfaces opener failures.",
  },
  {
    id: "library.scan",
    status: "supported",
    lyrionInterfaces: [
      "library_list_roots",
      "library_add_root",
      "library_remove_root",
      "scan_start",
      "scan_cancel",
      "scan_get",
      "scan_latest",
    ],
    foliaArea: "Local folder import / scan management",
    notes: "Scan management is implemented in Rust: add/remove root and start/cancel/get/latest scan IPC commands, with ScanManager and interrupted-scan recovery. F4-A blocks Folia's browser folder import in Tauri mode instead of writing Dexie.",
  },
  {
    id: "library.queue_edit",
    status: "supported",
    lyrionInterfaces: [
      "player_set_queue",
      "player_remove_queue_item",
      "player_move_queue_item",
    ],
    foliaArea: "Queue editing / reorder",
    notes: "F5-1: queue item remove/move IPC commands are implemented and registered; whole-queue replacement plus per-item edits are both available.",
  },
  {
    id: "library.playlist_write",
    status: "unsupported",
    lyrionInterfaces: [],
    foliaArea: "Folia playlists / favorites",
    notes: "Playlist read-only queries exist; CRUD/collection writes do not.",
  },
  {
    id: "lyrics.read",
    status: "supported",
    lyrionInterfaces: ["lyrics_parse"],
    foliaArea: "Lyrics rendering / lyric match",
    notes: "lyrion-lyrics core parses LRC/plain into a timeline; the lyrics_parse IPC command and the lyrics adapter expose it to the frontend (F-01 wired).",
  },
  {
    id: "cover.read",
    status: "unsupported",
    lyrionInterfaces: [],
    foliaArea: "Cover art / album images",
    notes: "cover_assets table exists; no cover protocol/command is registered.",
  },
  {
    id: "settings.write",
    status: "unsupported",
    lyrionInterfaces: ["settings_get"],
    foliaArea: "Settings modal",
    notes: "settings_get exists; settings_update is not implemented. Facade intentionally omits saveSettings.",
  },
  {
    id: "audio.analysis",
    status: "unsupported",
    lyrionInterfaces: [],
    foliaArea: "Visualizers (spectrum / beat)",
    notes: "Lyrion exposes no PCM/FFT audio tap; audio-reactive visuals cannot be wired.",
  },
  {
    id: "desktop.electron",
    status: "unsupported",
    lyrionInterfaces: [],
    foliaArea: "Tray/global shortcuts/remote/stage/OBS/wallpaper/updates/AI/mods/HiFi/cache",
    notes: "F1-B exposes only the window/settings-read/external-link facade subset; other Electron APIs are intentionally absent.",
  },
  {
    id: "online.providers",
    status: "supported",
    lyrionInterfaces: [
      "providers_list",
      "bodian_login_qr_key",
      "bodian_login_qr_url",
      "bodian_login_qr_check",
      "bodian_login_qr_cancel",
      "bodian_login_status",
      "bodian_logout",
      "bodian_user_playlists",
      "bodian_playlist_tracks",
      "bodian_song_detail",
      "bodian_search",
      "bodian_audio_source",
      "kugou_login_qr_key",
      "kugou_login_qr_url",
      "kugou_login_qr_check",
      "kugou_login_qr_cancel",
      "kugou_login_status",
      "kugou_logout",
      "kugou_user_playlists",
      "kugou_playlist_tracks",
      "kugou_song_detail",
      "kugou_search",
      "kugou_audio_source",
    ],
    foliaArea: "Online music / QR login / playlists",
    notes:
      "A-direction online providers: Bodian (波点) and KuGou (酷狗) QR login, account playlists, playlist tracks, search, song detail, audio source lookup and online playback (`online:bodian:<mediaId>`, `online:kugou:<albumAudioId>|<hash>`) are implemented in Rust (`lyrion-providers::bodian`, `lyrion-providers::kugou`) with session persistence via OS keyring. Folia's `bodian` and `kugou` sources are registered in Tauri mode via `registerBodianSource` and `registerKugouSource` and call the Rust IPC commands. Other platforms (QQ/NetEase etc.) remain deferred by product scope.",
  },
];

export const CAPABILITY_BY_ID: ReadonlyMap<string, AdapterCapability> = new Map(
  LYrionCapabilities.map((capability) => [capability.id, capability]),
);
