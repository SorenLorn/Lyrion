/**
 * Single IPC boundary for Lyrion.
 *
 * Components and stores must call these functions rather than importing Tauri
 * APIs directly. Tests inject an in-memory bridge with `setIpcBridge`; the real
 * bridge wraps Tauri `invoke` and `listen`. The frontend never accesses the
 * file system, SQLite, the network or credentials directly.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AlbumDetail,
  AlbumQuery,
  AlbumSummary,
  ApiError,
  ArtistDetail,
  ArtistQuery,
  ArtistSummary,
  BodianAudioSource,
  BodianCollection,
  BodianLoginState,
  BodianLyric,
  BodianPage,
  BodianSong,
  BodianUser,
  BootstrapData,
  DiagnosticsData,
  HistoryEntry,
  Id,
  KugouAudioSource,
  KugouCollection,
  KugouLoginState,
  KugouLyric,
  KugouPage,
  KugouSong,
  KugouUser,
  LibraryRoot,
  LyricsFormat,
  LyricsTimeline,
  NeteaseAudioSource,
  NeteaseCollection,
  NeteaseLoginState,
  NeteaseLyric,
  NeteasePage,
  NeteaseSong,
  NeteaseUser,
  Page,
  PageQuery,
  PlaybackStateSnapshot,
  PlayerDeviceEvent,
  PlayerErrorEvent,
  PlayerProgress,
  PlayerStateView,
  PlayerTrackEnded,
  PlayerUnderrunEvent,
  PlaylistDetail,
  PlaylistSummary,
  PlaylistTrackItem,
  ProviderInfo,
  QqAudioSource,
  QqCollection,
  QqLoginState,
  QqLyric,
  QqPage,
  QqSong,
  QqUser,
  QueueContext,
  QueueItemId,
  QueueSnapshot,
  RepeatMode,
  ScanInfo,
  ScanMode,
  ScanProgressEvent,
  SettingValues,
  TrackDetail,
  TrackQuery,
  TrackSummary,
} from "./types";

export const IPC_CONTRACT_VERSION = 1;

/** Canonical Tauri event names emitted by PlayerService. */
export const PLAYER_EVENT_NAMES = {
  state: "player:state",
  progress: "player:progress",
  trackEnded: "player:track-ended",
  error: "player:error",
  device: "player:device",
  underrun: "player:underrun",
} as const;

export interface PlayerEventHandlers {
  state?: (payload: PlaybackStateSnapshot) => void;
  progress?: (payload: PlayerProgress) => void;
  trackEnded?: (payload: PlayerTrackEnded) => void;
  error?: (payload: PlayerErrorEvent) => void;
  device?: (payload: PlayerDeviceEvent) => void;
  underrun?: (payload: PlayerUnderrunEvent) => void;
}

export type PlayerUnsubscribe = () => void;

/** Canonical Tauri event names emitted by the Rust scan job manager (F4-D). */
export const SCAN_EVENT_NAMES = {
  progress: "scan:progress",
  state: "scan:state",
} as const;

export interface ScanEventHandlers {
  state?: (payload: ScanInfo) => void;
  progress?: (payload: ScanProgressEvent) => void;
}

export type ScanUnsubscribe = () => void;

export interface IpcBridge {
  appBootstrap(): Promise<BootstrapData>;
  diagnosticsGet(): Promise<DiagnosticsData>;
  settingsGet(): Promise<SettingValues>;
  libraryListRoots(): Promise<LibraryRoot[]>;
  libraryAddRoot(path: string): Promise<LibraryRoot>;
  libraryRemoveRoot(rootId: Id): Promise<void>;
  libraryListTracks(query: TrackQuery): Promise<Page<TrackSummary>>;
  libraryGetTrack(id: Id): Promise<TrackDetail>;
  libraryListAlbums(query: AlbumQuery): Promise<Page<AlbumSummary>>;
  libraryGetAlbum(id: Id): Promise<AlbumDetail>;
  libraryListArtists(query: ArtistQuery): Promise<Page<ArtistSummary>>;
  libraryGetArtist(id: Id): Promise<ArtistDetail>;
  libraryGetAlbumTracks(
    albumId: Id,
    offset?: number,
    limit?: number,
  ): Promise<Page<TrackSummary>>;
  libraryGetArtistTracks(
    artistId: Id,
    offset?: number,
    limit?: number,
  ): Promise<Page<TrackSummary>>;
  libraryListPlaylists(): Promise<PlaylistSummary[]>;
  libraryGetPlaylist(id: Id): Promise<PlaylistDetail>;
  libraryGetPlaylistTracks(
    playlistId: Id,
    offset?: number,
    limit?: number,
  ): Promise<Page<PlaylistTrackItem>>;
  libraryGetHistory(query?: PageQuery): Promise<Page<HistoryEntry>>;
  lyricsParse(content: string, format: LyricsFormat): Promise<LyricsTimeline>;
  providersList(): Promise<ProviderInfo[]>;
  bodianLoginQrKey(): Promise<string>;
  bodianLoginQrUrl(key: string): Promise<string>;
  bodianLoginQrCheck(key: string): Promise<BodianLoginState>;
  bodianLoginQrCancel(key: string): Promise<void>;
  bodianLoginStatus(): Promise<BodianUser | null>;
  bodianLogout(): Promise<void>;
  bodianUserPlaylists(limit?: number, offset?: number): Promise<BodianPage<BodianCollection>>;
  bodianPlaylistTracks(
    id: string,
    source?: number,
    limit?: number,
    offset?: number,
  ): Promise<BodianPage<BodianSong>>;
  bodianSongDetail(id: string): Promise<BodianSong>;
  bodianSearch(query: string, limit?: number, offset?: number): Promise<BodianPage<BodianSong>>;
  bodianAudioSource(
    musicId: string,
    freeSign?: string,
    quality?: string,
  ): Promise<BodianAudioSource>;
  bodianLyric(id: string): Promise<BodianLyric>;
  kugouLoginQrKey(): Promise<string>;
  kugouLoginQrUrl(key: string): Promise<string>;
  kugouLoginQrCheck(key: string): Promise<KugouLoginState>;
  kugouLoginQrCancel(key: string): Promise<void>;
  kugouLoginStatus(): Promise<KugouUser | null>;
  kugouLogout(): Promise<void>;
  kugouUserPlaylists(limit?: number, offset?: number): Promise<KugouPage<KugouCollection>>;
  kugouPlaylistTracks(
    id: string,
    limit?: number,
    offset?: number,
  ): Promise<KugouPage<KugouSong>>;
  kugouSongDetail(id: string): Promise<KugouSong>;
  kugouSearch(query: string, limit?: number, offset?: number): Promise<KugouPage<KugouSong>>;
  kugouAudioSource(
    hash: string,
    albumAudioId?: string,
    quality?: string,
  ): Promise<KugouAudioSource>;
  kugouLyric(
    hash: string,
    albumAudioId?: string,
    durationMs?: number,
    keyword?: string,
  ): Promise<KugouLyric>;
  neteaseLoginQrKey(): Promise<string>;
  neteaseLoginQrUrl(key: string): Promise<string>;
  neteaseLoginQrCheck(key: string): Promise<NeteaseLoginState>;
  neteaseLoginQrCancel(key: string): Promise<void>;
  neteaseLoginStatus(): Promise<NeteaseUser | null>;
  neteaseLogout(): Promise<void>;
  neteaseUserPlaylists(
    limit?: number,
    offset?: number,
  ): Promise<NeteasePage<NeteaseCollection>>;
  neteasePlaylistTracks(
    id: string,
    limit?: number,
    offset?: number,
  ): Promise<NeteasePage<NeteaseSong>>;
  neteaseSongDetail(id: string): Promise<NeteaseSong>;
  neteaseSearch(
    query: string,
    limit?: number,
    offset?: number,
  ): Promise<NeteasePage<NeteaseSong>>;
  neteaseAudioSource(id: string, quality?: string): Promise<NeteaseAudioSource>;
  neteaseLyric(id: string): Promise<NeteaseLyric>;
  qqLoginQrKey(): Promise<string>;
  qqLoginQrUrl(key: string): Promise<string>;
  qqLoginQrCheck(key: string): Promise<QqLoginState>;
  qqLoginQrCancel(key: string): Promise<void>;
  qqLoginStatus(): Promise<QqUser | null>;
  qqLogout(): Promise<void>;
  qqUserPlaylists(limit?: number, offset?: number): Promise<QqPage<QqCollection>>;
  qqPlaylistTracks(
    id: string,
    limit?: number,
    offset?: number,
  ): Promise<QqPage<QqSong>>;
  qqSongDetail(id: string): Promise<QqSong>;
  qqSearch(query: string, limit?: number, offset?: number): Promise<QqPage<QqSong>>;
  qqAudioSource(
    songmid: string,
    mediaId?: string,
    quality?: string,
  ): Promise<QqAudioSource>;
  qqLyric(songmid: string): Promise<QqLyric>;
  playerGetState(): Promise<PlayerStateView>;
  playerGetQueue(): Promise<QueueSnapshot>;
  playerLoad(
    trackId: string,
    startMs?: number,
    autoplay?: boolean,
  ): Promise<PlaybackStateSnapshot>;
  playerPlay(): Promise<PlaybackStateSnapshot>;
  playerPause(): Promise<PlaybackStateSnapshot>;
  playerStop(): Promise<PlaybackStateSnapshot>;
  playerSeek(positionMs: number): Promise<PlaybackStateSnapshot>;
  playerSetVolume(volume: number): Promise<PlaybackStateSnapshot>;
  playerSetMuted(muted: boolean): Promise<PlaybackStateSnapshot>;
  playerSetOutputDevice(deviceId: string | null): Promise<PlaybackStateSnapshot>;
  playerNext(): Promise<PlayerStateView>;
  playerPrevious(): Promise<PlayerStateView>;
  playerSetRepeat(mode: RepeatMode): Promise<QueueSnapshot>;
  playerSetShuffle(shuffle: boolean): Promise<QueueSnapshot>;
  playerSetQueue(
    trackIds: string[],
    context?: QueueContext | null,
    startIndex?: number,
    autoplay?: boolean,
  ): Promise<PlayerStateView>;
  playerRemoveQueueItem(
    queueItemId: QueueItemId,
    expectedRevision: number,
  ): Promise<QueueSnapshot>;
  playerMoveQueueItem(
    queueItemId: QueueItemId,
    toIndex: number,
    expectedRevision: number,
  ): Promise<QueueSnapshot>;
  playerListOutputDevices(): Promise<Array<{ id: string | null; name: string }>>;
  /**
   * Unified subscription entry for all `player:*` events. Returns one
   * unsubscribe function that detaches every registered listener.
   */
  subscribePlayerEvents(handlers: PlayerEventHandlers): Promise<PlayerUnsubscribe>;
  scanStart(rootIds?: Id[] | null, mode?: ScanMode | null): Promise<ScanInfo>;
  scanCancel(scanId: Id): Promise<void>;
  scanGet(scanId: Id): Promise<ScanInfo | null>;
  scanLatest(): Promise<ScanInfo | null>;
  /**
   * Unified subscription entry for `scan:*` events. Returns one unsubscribe
   * function that detaches every registered listener.
   */
  subscribeScanEvents(handlers: ScanEventHandlers): Promise<ScanUnsubscribe>;
}

function realBridge(): IpcBridge {
  return {
    appBootstrap: () => invoke<BootstrapData>("app_bootstrap"),
    diagnosticsGet: () => invoke<DiagnosticsData>("diagnostics_get"),
    settingsGet: () => invoke<SettingValues>("settings_get"),
    libraryListRoots: () => invoke<LibraryRoot[]>("library_list_roots"),
    libraryAddRoot: (path) => invoke<LibraryRoot>("library_add_root", { path }),
    libraryRemoveRoot: (rootId) => invoke<void>("library_remove_root", { rootId }),
    libraryListTracks: (query) => invoke<Page<TrackSummary>>("library_list_tracks", { query }),
    libraryGetTrack: (id) => invoke<TrackDetail>("library_get_track", { id }),
    libraryListAlbums: (query) => invoke<Page<AlbumSummary>>("library_list_albums", { query }),
    libraryGetAlbum: (id) => invoke<AlbumDetail>("library_get_album", { id }),
    libraryListArtists: (query) => invoke<Page<ArtistSummary>>("library_list_artists", { query }),
    libraryGetArtist: (id) => invoke<ArtistDetail>("library_get_artist", { id }),
    libraryGetAlbumTracks: (albumId, offset, limit) =>
      invoke<Page<TrackSummary>>("library_get_album_tracks", {
        albumId,
        offset: offset ?? null,
        limit: limit ?? null,
      }),
    libraryGetArtistTracks: (artistId, offset, limit) =>
      invoke<Page<TrackSummary>>("library_get_artist_tracks", {
        artistId,
        offset: offset ?? null,
        limit: limit ?? null,
      }),
    libraryListPlaylists: () => invoke<PlaylistSummary[]>("library_list_playlists"),
    libraryGetPlaylist: (id) => invoke<PlaylistDetail>("library_get_playlist", { id }),
    libraryGetPlaylistTracks: (playlistId, offset, limit) =>
      invoke<Page<PlaylistTrackItem>>("library_get_playlist_tracks", {
        playlistId,
        offset: offset ?? null,
        limit: limit ?? null,
      }),
    libraryGetHistory: (query) =>
      invoke<Page<HistoryEntry>>("library_get_history", { query: query ?? null }),
    lyricsParse: (content, format) =>
      invoke<LyricsTimeline>("lyrics_parse", { content, format }),
    providersList: () => invoke<ProviderInfo[]>("providers_list"),
    bodianLoginQrKey: () => invoke<string>("bodian_login_qr_key"),
    bodianLoginQrUrl: (key) => invoke<string>("bodian_login_qr_url", { key }),
    bodianLoginQrCheck: (key) => invoke<BodianLoginState>("bodian_login_qr_check", { key }),
    bodianLoginQrCancel: (key) => invoke<void>("bodian_login_qr_cancel", { key }),
    bodianLoginStatus: () => invoke<BodianUser | null>("bodian_login_status"),
    bodianLogout: () => invoke<void>("bodian_logout"),
    bodianUserPlaylists: (limit, offset) =>
      invoke<BodianPage<BodianCollection>>("bodian_user_playlists", {
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    bodianPlaylistTracks: (id, source, limit, offset) =>
      invoke<BodianPage<BodianSong>>("bodian_playlist_tracks", {
        id,
        source: source ?? null,
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    bodianSongDetail: (id) => invoke<BodianSong>("bodian_song_detail", { id }),
    bodianSearch: (query, limit, offset) =>
      invoke<BodianPage<BodianSong>>("bodian_search", {
        query,
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    bodianAudioSource: (musicId, freeSign, quality) =>
      invoke<BodianAudioSource>("bodian_audio_source", {
        musicId,
        freeSign: freeSign ?? null,
        quality: quality ?? null,
      }),
    bodianLyric: (id) => invoke<BodianLyric>("bodian_lyric", { id }),
    kugouLoginQrKey: () => invoke<string>("kugou_login_qr_key"),
    kugouLoginQrUrl: (key) => invoke<string>("kugou_login_qr_url", { key }),
    kugouLoginQrCheck: (key) => invoke<KugouLoginState>("kugou_login_qr_check", { key }),
    kugouLoginQrCancel: (key) => invoke<void>("kugou_login_qr_cancel", { key }),
    kugouLoginStatus: () => invoke<KugouUser | null>("kugou_login_status"),
    kugouLogout: () => invoke<void>("kugou_logout"),
    kugouUserPlaylists: (limit, offset) =>
      invoke<KugouPage<KugouCollection>>("kugou_user_playlists", {
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    kugouPlaylistTracks: (id, limit, offset) =>
      invoke<KugouPage<KugouSong>>("kugou_playlist_tracks", {
        id,
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    kugouSongDetail: (id) => invoke<KugouSong>("kugou_song_detail", { id }),
    kugouSearch: (query, limit, offset) =>
      invoke<KugouPage<KugouSong>>("kugou_search", {
        query,
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    kugouAudioSource: (hash, albumAudioId, quality) =>
      invoke<KugouAudioSource>("kugou_audio_source", {
        hash,
        albumAudioId: albumAudioId ?? null,
        quality: quality ?? null,
      }),
    kugouLyric: (hash, albumAudioId, durationMs, keyword) =>
      invoke<KugouLyric>("kugou_lyric", {
        hash,
        albumAudioId: albumAudioId ?? null,
        durationMs: durationMs ?? null,
        keyword: keyword ?? null,
      }),
    neteaseLoginQrKey: () => invoke<string>("netease_login_qr_key"),
    neteaseLoginQrUrl: (key) => invoke<string>("netease_login_qr_url", { key }),
    neteaseLoginQrCheck: (key) =>
      invoke<NeteaseLoginState>("netease_login_qr_check", { key }),
    neteaseLoginQrCancel: (key) => invoke<void>("netease_login_qr_cancel", { key }),
    neteaseLoginStatus: () => invoke<NeteaseUser | null>("netease_login_status"),
    neteaseLogout: () => invoke<void>("netease_logout"),
    neteaseUserPlaylists: (limit, offset) =>
      invoke<NeteasePage<NeteaseCollection>>("netease_user_playlists", {
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    neteasePlaylistTracks: (id, limit, offset) =>
      invoke<NeteasePage<NeteaseSong>>("netease_playlist_tracks", {
        id,
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    neteaseSongDetail: (id) => invoke<NeteaseSong>("netease_song_detail", { id }),
    neteaseSearch: (query, limit, offset) =>
      invoke<NeteasePage<NeteaseSong>>("netease_search", {
        query,
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    neteaseAudioSource: (id, quality) =>
      invoke<NeteaseAudioSource>("netease_audio_source", {
        id,
        quality: quality ?? null,
      }),
    neteaseLyric: (id) => invoke<NeteaseLyric>("netease_lyric", { id }),
    qqLoginQrKey: () => invoke<string>("qq_login_qr_key"),
    qqLoginQrUrl: (key) => invoke<string>("qq_login_qr_url", { key }),
    qqLoginQrCheck: (key) => invoke<QqLoginState>("qq_login_qr_check", { key }),
    qqLoginQrCancel: (key) => invoke<void>("qq_login_qr_cancel", { key }),
    qqLoginStatus: () => invoke<QqUser | null>("qq_login_status"),
    qqLogout: () => invoke<void>("qq_logout"),
    qqUserPlaylists: (limit, offset) =>
      invoke<QqPage<QqCollection>>("qq_user_playlists", {
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    qqPlaylistTracks: (id, limit, offset) =>
      invoke<QqPage<QqSong>>("qq_playlist_tracks", {
        id,
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    qqSongDetail: (id) => invoke<QqSong>("qq_song_detail", { id }),
    qqSearch: (query, limit, offset) =>
      invoke<QqPage<QqSong>>("qq_search", {
        query,
        limit: limit ?? null,
        offset: offset ?? null,
      }),
    qqAudioSource: (songmid, mediaId, quality) =>
      invoke<QqAudioSource>("qq_audio_source", {
        songmid,
        mediaId: mediaId ?? null,
        quality: quality ?? null,
      }),
    qqLyric: (songmid) => invoke<QqLyric>("qq_lyric", { songmid }),
    playerGetState: () => invoke<PlayerStateView>("player_get_state"),
    playerGetQueue: () => invoke<QueueSnapshot>("player_get_queue"),
    playerLoad: (trackId, startMs, autoplay) =>
      invoke<PlaybackStateSnapshot>("player_load", {
        trackId,
        startMs: startMs ?? 0,
        autoplay: autoplay ?? true,
      }),
    playerPlay: () => invoke<PlaybackStateSnapshot>("player_play"),
    playerPause: () => invoke<PlaybackStateSnapshot>("player_pause"),
    playerStop: () => invoke<PlaybackStateSnapshot>("player_stop"),
    playerSeek: (positionMs) =>
      invoke<PlaybackStateSnapshot>("player_seek", { positionMs }),
    playerSetVolume: (volume) =>
      invoke<PlaybackStateSnapshot>("player_set_volume", { volume }),
    playerSetMuted: (muted) =>
      invoke<PlaybackStateSnapshot>("player_set_muted", { muted }),
    playerSetOutputDevice: (deviceId) =>
      invoke<PlaybackStateSnapshot>("player_set_output_device", { deviceId }),
    playerNext: () => invoke<PlayerStateView>("player_next"),
    playerPrevious: () => invoke<PlayerStateView>("player_previous"),
    playerSetRepeat: (mode) =>
      invoke<QueueSnapshot>("player_set_repeat", { mode }),
    playerSetShuffle: (shuffle) =>
      invoke<QueueSnapshot>("player_set_shuffle", { shuffle }),
    playerSetQueue: (trackIds, context, startIndex, autoplay) =>
      invoke<PlayerStateView>("player_set_queue", {
        trackIds,
        context: context ?? null,
        startIndex: startIndex ?? 0,
        autoplay: autoplay ?? true,
      }),
    playerRemoveQueueItem: (queueItemId, expectedRevision) =>
      invoke<QueueSnapshot>("player_remove_queue_item", {
        queueItemId,
        expectedRevision,
      }),
    playerMoveQueueItem: (queueItemId, toIndex, expectedRevision) =>
      invoke<QueueSnapshot>("player_move_queue_item", {
        queueItemId,
        toIndex,
        expectedRevision,
      }),
    playerListOutputDevices: () =>
      invoke<Array<{ id: string | null; name: string }>>("player_list_output_devices"),
    scanStart: (rootIds, mode) =>
      invoke<ScanInfo>("scan_start", {
        rootIds: rootIds ?? null,
        mode: mode ?? null,
      }),
    scanCancel: (scanId) => invoke<void>("scan_cancel", { scanId }),
    scanGet: (scanId) => invoke<ScanInfo | null>("scan_get", { scanId }),
    scanLatest: () => invoke<ScanInfo | null>("scan_latest"),
    subscribeScanEvents: async (handlers) => {
      const entries: Array<[string, (payload: unknown) => void]> = [];
      const add = <K extends keyof ScanEventHandlers>(key: K, name: string) => {
        const handler = handlers[key];
        if (!handler) return;
        entries.push([
          name,
          (payload) => {
            try {
              (handler as (value: unknown) => void)(payload);
            } catch (error: unknown) {
              console.warn(`[IPC] ${name} handler failed`, error);
            }
          },
        ]);
      };
      add("state", SCAN_EVENT_NAMES.state);
      add("progress", SCAN_EVENT_NAMES.progress);

      let cancelled = false;
      const unlistens: UnlistenFn[] = [];
      await Promise.all(
        entries.map(async ([name, handler]) => {
          const unlisten = await listen<unknown>(name, (event) => handler(event.payload));
          if (cancelled) {
            unlisten();
          } else {
            unlistens.push(unlisten);
          }
        }),
      );
      return () => {
        if (cancelled) return;
        cancelled = true;
        for (const unlisten of unlistens.splice(0)) {
          unlisten();
        }
      };
    },
    subscribePlayerEvents: async (handlers) => {
      const entries: Array<[string, (payload: unknown) => void]> = [];
      const add = <K extends keyof PlayerEventHandlers>(key: K, name: string) => {
        const handler = handlers[key];
        if (!handler) return;
        entries.push([name, (payload) => (handler as (value: unknown) => void)(payload)]);
      };
      add("state", PLAYER_EVENT_NAMES.state);
      add("progress", PLAYER_EVENT_NAMES.progress);
      add("trackEnded", PLAYER_EVENT_NAMES.trackEnded);
      add("error", PLAYER_EVENT_NAMES.error);
      add("device", PLAYER_EVENT_NAMES.device);
      add("underrun", PLAYER_EVENT_NAMES.underrun);

      let cancelled = false;
      const unlistens: UnlistenFn[] = [];
      await Promise.all(
        entries.map(async ([name, handler]) => {
          const unlisten = await listen<unknown>(name, (event) => handler(event.payload));
          if (cancelled) {
            unlisten();
          } else {
            unlistens.push(unlisten);
          }
        }),
      );
      return () => {
        if (cancelled) return;
        cancelled = true;
        for (const unlisten of unlistens.splice(0)) {
          unlisten();
        }
      };
    },
  };
}

let bridgeOverride: IpcBridge | null = null;

/** Inject a test/mock bridge; pass `null` to restore the real Tauri bridge. */
export function setIpcBridge(bridge: IpcBridge | null): void {
  bridgeOverride = bridge;
}

export function resetIpcBridge(): void {
  bridgeOverride = null;
}

function currentBridge(): IpcBridge {
  return bridgeOverride ?? realBridge();
}

export const ipc: IpcBridge = {
  appBootstrap: () => currentBridge().appBootstrap(),
  diagnosticsGet: () => currentBridge().diagnosticsGet(),
  settingsGet: () => currentBridge().settingsGet(),
  libraryListRoots: () => currentBridge().libraryListRoots(),
  libraryAddRoot: (path) => currentBridge().libraryAddRoot(path),
  libraryRemoveRoot: (rootId) => currentBridge().libraryRemoveRoot(rootId),
  libraryListTracks: (query) => currentBridge().libraryListTracks(query),
  libraryGetTrack: (id) => currentBridge().libraryGetTrack(id),
  libraryListAlbums: (query) => currentBridge().libraryListAlbums(query),
  libraryGetAlbum: (id) => currentBridge().libraryGetAlbum(id),
  libraryListArtists: (query) => currentBridge().libraryListArtists(query),
  libraryGetArtist: (id) => currentBridge().libraryGetArtist(id),
  libraryGetAlbumTracks: (albumId, offset, limit) =>
    currentBridge().libraryGetAlbumTracks(albumId, offset, limit),
  libraryGetArtistTracks: (artistId, offset, limit) =>
    currentBridge().libraryGetArtistTracks(artistId, offset, limit),
  libraryListPlaylists: () => currentBridge().libraryListPlaylists(),
  libraryGetPlaylist: (id) => currentBridge().libraryGetPlaylist(id),
  libraryGetPlaylistTracks: (playlistId, offset, limit) =>
    currentBridge().libraryGetPlaylistTracks(playlistId, offset, limit),
  libraryGetHistory: (query) => currentBridge().libraryGetHistory(query),
  lyricsParse: (content, format) => currentBridge().lyricsParse(content, format),
  providersList: () => currentBridge().providersList(),
  bodianLoginQrKey: () => currentBridge().bodianLoginQrKey(),
  bodianLoginQrUrl: (key) => currentBridge().bodianLoginQrUrl(key),
  bodianLoginQrCheck: (key) => currentBridge().bodianLoginQrCheck(key),
  bodianLoginQrCancel: (key) => currentBridge().bodianLoginQrCancel(key),
  bodianLoginStatus: () => currentBridge().bodianLoginStatus(),
  bodianLogout: () => currentBridge().bodianLogout(),
  bodianUserPlaylists: (limit, offset) => currentBridge().bodianUserPlaylists(limit, offset),
  bodianPlaylistTracks: (id, source, limit, offset) =>
    currentBridge().bodianPlaylistTracks(id, source, limit, offset),
  bodianSongDetail: (id) => currentBridge().bodianSongDetail(id),
  bodianSearch: (query, limit, offset) => currentBridge().bodianSearch(query, limit, offset),
  bodianAudioSource: (musicId, freeSign, quality) =>
    currentBridge().bodianAudioSource(musicId, freeSign, quality),
  bodianLyric: (id) => currentBridge().bodianLyric(id),
  kugouLoginQrKey: () => currentBridge().kugouLoginQrKey(),
  kugouLoginQrUrl: (key) => currentBridge().kugouLoginQrUrl(key),
  kugouLoginQrCheck: (key) => currentBridge().kugouLoginQrCheck(key),
  kugouLoginQrCancel: (key) => currentBridge().kugouLoginQrCancel(key),
  kugouLoginStatus: () => currentBridge().kugouLoginStatus(),
  kugouLogout: () => currentBridge().kugouLogout(),
  kugouUserPlaylists: (limit, offset) => currentBridge().kugouUserPlaylists(limit, offset),
  kugouPlaylistTracks: (id, limit, offset) =>
    currentBridge().kugouPlaylistTracks(id, limit, offset),
  kugouSongDetail: (id) => currentBridge().kugouSongDetail(id),
  kugouSearch: (query, limit, offset) => currentBridge().kugouSearch(query, limit, offset),
  kugouAudioSource: (hash, albumAudioId, quality) =>
    currentBridge().kugouAudioSource(hash, albumAudioId, quality),
  kugouLyric: (hash, albumAudioId, durationMs, keyword) =>
    currentBridge().kugouLyric(hash, albumAudioId, durationMs, keyword),
  neteaseLoginQrKey: () => currentBridge().neteaseLoginQrKey(),
  neteaseLoginQrUrl: (key) => currentBridge().neteaseLoginQrUrl(key),
  neteaseLoginQrCheck: (key) => currentBridge().neteaseLoginQrCheck(key),
  neteaseLoginQrCancel: (key) => currentBridge().neteaseLoginQrCancel(key),
  neteaseLoginStatus: () => currentBridge().neteaseLoginStatus(),
  neteaseLogout: () => currentBridge().neteaseLogout(),
  neteaseUserPlaylists: (limit, offset) =>
    currentBridge().neteaseUserPlaylists(limit, offset),
  neteasePlaylistTracks: (id, limit, offset) =>
    currentBridge().neteasePlaylistTracks(id, limit, offset),
  neteaseSongDetail: (id) => currentBridge().neteaseSongDetail(id),
  neteaseSearch: (query, limit, offset) =>
    currentBridge().neteaseSearch(query, limit, offset),
  neteaseAudioSource: (id, quality) => currentBridge().neteaseAudioSource(id, quality),
  neteaseLyric: (id) => currentBridge().neteaseLyric(id),
  qqLoginQrKey: () => currentBridge().qqLoginQrKey(),
  qqLoginQrUrl: (key) => currentBridge().qqLoginQrUrl(key),
  qqLoginQrCheck: (key) => currentBridge().qqLoginQrCheck(key),
  qqLoginQrCancel: (key) => currentBridge().qqLoginQrCancel(key),
  qqLoginStatus: () => currentBridge().qqLoginStatus(),
  qqLogout: () => currentBridge().qqLogout(),
  qqUserPlaylists: (limit, offset) => currentBridge().qqUserPlaylists(limit, offset),
  qqPlaylistTracks: (id, limit, offset) => currentBridge().qqPlaylistTracks(id, limit, offset),
  qqSongDetail: (id) => currentBridge().qqSongDetail(id),
  qqSearch: (query, limit, offset) => currentBridge().qqSearch(query, limit, offset),
  qqAudioSource: (songmid, mediaId, quality) =>
    currentBridge().qqAudioSource(songmid, mediaId, quality),
  qqLyric: (songmid) => currentBridge().qqLyric(songmid),
  playerGetState: () => currentBridge().playerGetState(),
  playerGetQueue: () => currentBridge().playerGetQueue(),
  playerLoad: (trackId, startMs, autoplay) =>
    currentBridge().playerLoad(trackId, startMs, autoplay),
  playerPlay: () => currentBridge().playerPlay(),
  playerPause: () => currentBridge().playerPause(),
  playerStop: () => currentBridge().playerStop(),
  playerSeek: (positionMs) => currentBridge().playerSeek(positionMs),
  playerSetVolume: (volume) => currentBridge().playerSetVolume(volume),
  playerSetMuted: (muted) => currentBridge().playerSetMuted(muted),
  playerSetOutputDevice: (deviceId) =>
    currentBridge().playerSetOutputDevice(deviceId),
  playerNext: () => currentBridge().playerNext(),
  playerPrevious: () => currentBridge().playerPrevious(),
  playerSetRepeat: (mode) => currentBridge().playerSetRepeat(mode),
  playerSetShuffle: (shuffle) => currentBridge().playerSetShuffle(shuffle),
  playerSetQueue: (trackIds, context, startIndex, autoplay) =>
    currentBridge().playerSetQueue(trackIds, context, startIndex, autoplay),
  playerRemoveQueueItem: (queueItemId, expectedRevision) =>
    currentBridge().playerRemoveQueueItem(queueItemId, expectedRevision),
  playerMoveQueueItem: (queueItemId, toIndex, expectedRevision) =>
    currentBridge().playerMoveQueueItem(queueItemId, toIndex, expectedRevision),
  playerListOutputDevices: () => currentBridge().playerListOutputDevices(),
  subscribePlayerEvents: (handlers) => currentBridge().subscribePlayerEvents(handlers),
  scanStart: (rootIds, mode) => currentBridge().scanStart(rootIds, mode),
  scanCancel: (scanId) => currentBridge().scanCancel(scanId),
  scanGet: (scanId) => currentBridge().scanGet(scanId),
  scanLatest: () => currentBridge().scanLatest(),
  subscribeScanEvents: (handlers) => currentBridge().subscribeScanEvents(handlers),
};

/**
 * Freshness helper for `player:state` / `player:progress` payloads: an event
 * from an older epoch, or the same epoch with a smaller revision, must be
 * discarded by the UI state layer.
 *
 * This is strictly a *state context* freshness rule (per the M2-C.3 IPC
 * contract §5.2): `player:state` accepts only strictly newer `(epoch,
 * revision)`; `player:progress` rejects only older contexts and never
 * drops ticks that share the current `(epoch, revision)`. Error/device/
 * underrun events are not discarded by revision — see the category rules in
 * the same contract. `requestId` is never used to order or discard events.
 */
export function isStalePlaybackEvent(
  known: { epoch: number; revision?: number },
  incoming: { epoch: number; revision?: number },
): boolean {
  if (incoming.epoch < known.epoch) return true;
  if (
    incoming.epoch === known.epoch &&
    known.revision !== undefined &&
    incoming.revision !== undefined &&
    incoming.revision < known.revision
  ) {
    return true;
  }
  return false;
}

/** Normalize unknown rejected values into the contract `ApiError` shape. */
export function normalizeApiError(error: unknown): ApiError {
  if (typeof error === "object" && error !== null) {
    const candidate = error as Partial<ApiError>;
    if (typeof candidate.code === "string" && typeof candidate.message === "string") {
      return {
        code: candidate.code,
        message: candidate.message,
        retryable: Boolean(candidate.retryable),
        ...(candidate.details ? { details: candidate.details } : {}),
      };
    }
  }
  if (typeof error === "string") {
    return { code: "INTERNAL", message: error, retryable: false };
  }
  return { code: "INTERNAL", message: "Unexpected error", retryable: false };
}
