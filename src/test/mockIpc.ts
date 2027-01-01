import type { IpcBridge, PlayerEventHandlers, ScanEventHandlers } from "../lib/ipc";
import type {
  BootstrapData,
  DiagnosticsData,
  LibraryRoot,
  Page,
  PlaybackStateSnapshot,
  PlayerStateView,
  ProviderInfo,
  QueueSnapshot,
  RepeatMode,
  ScanInfo,
  SettingValues,
} from "../lib/types";

function emptyPage<T>(): Page<T> {
  return { items: [], offset: 0, limit: 50, hasMore: false, total: 0 };
}

export function makeBootstrapData(overrides: Partial<BootstrapData> = {}): BootstrapData {
  return {
    apiVersion: 1,
    app: {
      name: "Lyrion",
      version: "0.1.0",
      tauriVersion: "2.13.1",
      os: "windows",
      arch: "x86_64",
    },
    settings: makeSettings(),
    librarySummary: {
      trackCount: 0,
      albumCount: 0,
      artistCount: 0,
      playlistCount: 0,
      missingCount: 0,
      rootCount: 0,
      lastScan: null,
      revision: 0,
    },
    player: {
      status: "idle",
      buffering: false,
      trackId: null,
      positionMs: 0,
      atUnixMs: 0,
      durationMs: null,
      epoch: 0,
      requestId: null,
      revision: 0,
      errorRevision: null,
      volume: 1,
      muted: false,
      outputDevice: null,
      error: null,
    },
    queue: {
      revision: 0,
      currentIndex: null,
      itemIds: [],
      items: [],
      context: null,
      repeat: "off",
      shuffle: false,
    },
    providers: [],
    activeScan: null,
    ...overrides,
  };
}

export function makeSettings(): SettingValues {
  return {
    audio: { volume: 1, muted: false, outputDeviceId: null },
    playback: { repeat: "off", shuffle: false, restoreQueueOnStartup: true },
    appearance: { theme: "system", reducedMotion: false },
    lyrics: { style: "classic", showTranslation: true, showRomanization: false },
    library: { autoScanOnStartup: false },
  };
}

export interface MockIpcState {
  bootstrap: BootstrapData;
  settings: SettingValues;
  roots: LibraryRoot[];
  providers: ProviderInfo[];
  diagnostics?: DiagnosticsData;
  player?: PlayerStateView;
  queue?: QueueSnapshot;
  scan?: ScanInfo | null;
}

export function makePlaybackSnapshot(
  overrides: Partial<PlaybackStateSnapshot> = {},
): PlaybackStateSnapshot {
  return {
    status: "idle",
    buffering: false,
    trackId: null,
    positionMs: 0,
    atUnixMs: 0,
    durationMs: null,
    epoch: 0,
    requestId: null,
    revision: 0,
    errorRevision: null,
    volume: 1,
    muted: false,
    outputDevice: null,
    error: null,
    ...overrides,
  };
}

export function makeQueueSnapshot(overrides: Partial<QueueSnapshot> = {}): QueueSnapshot {
  const { items = [], itemIds, ...rest } = overrides;
  const resolvedItemIds =
    itemIds && itemIds.length === items.length
      ? itemIds
      : items.map((_, index) => `qi-${index + 1}`);
  return {
    revision: 0,
    currentIndex: null,
    itemIds: resolvedItemIds,
    items,
    context: null,
    repeat: "off",
    shuffle: false,
    ...rest,
  };
}

function makeIdleSnapshot(): PlaybackStateSnapshot {
  return makePlaybackSnapshot();
}

export function makeMockIpc(overrides: Partial<MockIpcState> = {}): IpcBridge & {
  calls: string[];
  emitPlayerEvent(event: keyof PlayerEventHandlers, payload: unknown): void;
  subscriberCount(): number;
  emitScanEvent(event: keyof ScanEventHandlers, payload: unknown): void;
  scanSubscriberCount(): number;
} {
  const state: MockIpcState = {
    bootstrap: overrides.bootstrap ?? makeBootstrapData(),
    settings: overrides.settings ?? makeSettings(),
    roots: overrides.roots ?? [],
    providers: overrides.providers ?? [],
    ...(overrides.diagnostics ? { diagnostics: overrides.diagnostics } : {}),
    ...(overrides.player ? { player: overrides.player } : {}),
    ...(overrides.queue ? { queue: overrides.queue } : {}),
    ...(overrides.scan !== undefined ? { scan: overrides.scan } : {}),
  };
  const calls: string[] = [];
  const subscribers = new Set<PlayerEventHandlers>();
  const scanSubscribers = new Set<ScanEventHandlers>();
  const playerSnapshot = (): PlaybackStateSnapshot =>
    state.player?.playback ?? makeIdleSnapshot();
  const playerView = (): PlayerStateView =>
    state.player ?? {
      playback: makeIdleSnapshot(),
      queue: state.queue ?? {
        revision: 0,
        currentIndex: null,
        itemIds: [],
        items: [],
        context: null,
        repeat: "off",
        shuffle: false,
      },
    };
  return {
    calls,
    appBootstrap: () => {
      calls.push("app_bootstrap");
      return Promise.resolve(state.bootstrap);
    },
    diagnosticsGet: () => {
      calls.push("diagnostics_get");
      if (!state.diagnostics) return Promise.reject({ code: "NOT_FOUND", message: "no diagnostics" });
      return Promise.resolve(state.diagnostics);
    },
    settingsGet: () => {
      calls.push("settings_get");
      return Promise.resolve(state.settings);
    },
    libraryListRoots: () => {
      calls.push("library_list_roots");
      return Promise.resolve(state.roots);
    },
    libraryAddRoot: (path) => {
      calls.push("library_add_root");
      return Promise.reject({ code: "VALIDATION", message: "mock add root", retryable: false });
    },
    libraryRemoveRoot: (rootId) => {
      calls.push("library_remove_root");
      return Promise.resolve();
    },
    libraryListTracks: () => {
      calls.push("library_list_tracks");
      return Promise.resolve(emptyPage());
    },
    libraryGetTrack: () => {
      calls.push("library_get_track");
      return Promise.reject({ code: "NOT_FOUND", message: "Track not found", retryable: false });
    },
    libraryListAlbums: () => {
      calls.push("library_list_albums");
      return Promise.resolve(emptyPage());
    },
    libraryGetAlbum: () => {
      calls.push("library_get_album");
      return Promise.reject({ code: "NOT_FOUND", message: "Album not found", retryable: false });
    },
    libraryListArtists: () => {
      calls.push("library_list_artists");
      return Promise.resolve(emptyPage());
    },
    libraryGetArtist: () => {
      calls.push("library_get_artist");
      return Promise.reject({ code: "NOT_FOUND", message: "Artist not found", retryable: false });
    },
    libraryGetAlbumTracks: () => {
      calls.push("library_get_album_tracks");
      return Promise.resolve(emptyPage());
    },
    libraryGetArtistTracks: () => {
      calls.push("library_get_artist_tracks");
      return Promise.resolve(emptyPage());
    },
    libraryListPlaylists: () => {
      calls.push("library_list_playlists");
      return Promise.resolve([]);
    },
    libraryGetPlaylist: () => {
      calls.push("library_get_playlist");
      return Promise.reject({ code: "NOT_FOUND", message: "Playlist not found", retryable: false });
    },
    libraryGetPlaylistTracks: () => {
      calls.push("library_get_playlist_tracks");
      return Promise.resolve(emptyPage());
    },
    libraryGetHistory: () => {
      calls.push("library_get_history");
      return Promise.resolve(emptyPage());
    },
    lyricsParse: (content: string, format: string) => {
      calls.push("lyrics_parse");
      return Promise.resolve({
        meta: { title: null, artist: null, album: null, author: null, offsetMs: 0 },
        lines: format === "plain"
          ? content.split("\n").filter((l) => l.trim() !== "")
              .map((text) => ({ timeMs: -1, text }))
          : [],
      });
    },
    providersList: () => {
      calls.push("providers_list");
      return Promise.resolve(state.providers);
    },
    bodianLoginQrKey: () => {
      calls.push("bodian_login_qr_key");
      return Promise.resolve("mock-qr-key");
    },
    bodianLoginQrUrl: (key: string) => {
      calls.push("bodian_login_qr_url");
      return Promise.resolve("data:image/svg+xml;base64,Ym9kaWFuLXFy");
    },
    bodianLoginQrCheck: () => {
      calls.push("bodian_login_qr_check");
      return Promise.resolve({ state: "waiting" as const });
    },
    bodianLoginQrCancel: () => {
      calls.push("bodian_login_qr_cancel");
      return Promise.resolve();
    },
    bodianLoginStatus: () => {
      calls.push("bodian_login_status");
      return Promise.resolve(null);
    },
    bodianLogout: () => {
      calls.push("bodian_logout");
      return Promise.resolve();
    },
    bodianUserPlaylists: () => {
      calls.push("bodian_user_playlists");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    bodianPlaylistTracks: () => {
      calls.push("bodian_playlist_tracks");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    bodianSongDetail: (id: string) => {
      calls.push("bodian_song_detail");
      return Promise.resolve({ id, title: "Mock Song", artists: [] });
    },
    bodianSearch: () => {
      calls.push("bodian_search");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    bodianAudioSource: (musicId: string) => {
      calls.push("bodian_audio_source");
      return Promise.resolve({ url: `https://example.invalid/${musicId}.mp3`, quality: "high" });
    },
    bodianLyric: (id: string) => {
      calls.push("bodian_lyric");
      return Promise.resolve({ mainText: `[00:00.000]${id}` });
    },
    kugouLoginQrKey: () => {
      calls.push("kugou_login_qr_key");
      return Promise.resolve("mock-kugou-qr-key");
    },
    kugouLoginQrUrl: (key: string) => {
      calls.push("kugou_login_qr_url");
      return Promise.resolve("data:image/svg+xml;base64,a3Vnb3UtcXI=" );
    },
    kugouLoginQrCheck: () => {
      calls.push("kugou_login_qr_check");
      return Promise.resolve({ state: "waiting" as const });
    },
    kugouLoginQrCancel: () => {
      calls.push("kugou_login_qr_cancel");
      return Promise.resolve();
    },
    kugouLoginStatus: () => {
      calls.push("kugou_login_status");
      return Promise.resolve(null);
    },
    kugouLogout: () => {
      calls.push("kugou_logout");
      return Promise.resolve();
    },
    kugouUserPlaylists: () => {
      calls.push("kugou_user_playlists");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    kugouPlaylistTracks: () => {
      calls.push("kugou_playlist_tracks");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    kugouSongDetail: (id: string) => {
      calls.push("kugou_song_detail");
      return Promise.resolve({ id, hash: "mock-hash", title: "Mock Song", artists: [] });
    },
    kugouSearch: () => {
      calls.push("kugou_search");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    kugouAudioSource: (hash: string) => {
      calls.push("kugou_audio_source");
      return Promise.resolve({ url: `https://example.invalid/${hash}.mp3`, quality: "320" });
    },
    kugouLyric: (hash: string) => {
      calls.push("kugou_lyric");
      return Promise.resolve({ format: "lrc", text: `[00:00.000]${hash}` });
    },
    neteaseLoginQrKey: () => {
      calls.push("netease_login_qr_key");
      return Promise.resolve("mock-netease-qr-key");
    },
    neteaseLoginQrUrl: (key: string) => {
      calls.push("netease_login_qr_url");
      return Promise.resolve("data:image/svg+xml;base64,bmV0ZWFzZS1xcg==");
    },
    neteaseLoginQrCheck: () => {
      calls.push("netease_login_qr_check");
      return Promise.resolve({ state: "waiting" as const });
    },
    neteaseLoginQrCancel: () => {
      calls.push("netease_login_qr_cancel");
      return Promise.resolve();
    },
    neteaseLoginStatus: () => {
      calls.push("netease_login_status");
      return Promise.resolve(null);
    },
    neteaseLogout: () => {
      calls.push("netease_logout");
      return Promise.resolve();
    },
    neteaseUserPlaylists: () => {
      calls.push("netease_user_playlists");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    neteasePlaylistTracks: () => {
      calls.push("netease_playlist_tracks");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    neteaseSongDetail: (id: string) => {
      calls.push("netease_song_detail");
      return Promise.resolve({ id, title: "Mock Song", artists: [] });
    },
    neteaseSearch: () => {
      calls.push("netease_search");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    neteaseAudioSource: (id: string) => {
      calls.push("netease_audio_source");
      return Promise.resolve({ url: `https://example.invalid/${id}.mp3`, quality: "standard" });
    },
    neteaseLyric: (id: string) => {
      calls.push("netease_lyric");
      return Promise.resolve({ mainText: `[00:00.000]${id}` });
    },
    qqLoginQrKey: () => {
      calls.push("qq_login_qr_key");
      return Promise.resolve("mock-qq-qr-key");
    },
    qqLoginQrUrl: (key: string) => {
      calls.push("qq_login_qr_url");
      return Promise.resolve("data:image/png;base64,cXFtdXNpYy1xcg==");
    },
    qqLoginQrCheck: () => {
      calls.push("qq_login_qr_check");
      return Promise.resolve({ state: "waiting" as const });
    },
    qqLoginQrCancel: () => {
      calls.push("qq_login_qr_cancel");
      return Promise.resolve();
    },
    qqLoginStatus: () => {
      calls.push("qq_login_status");
      return Promise.resolve(null);
    },
    qqLogout: () => {
      calls.push("qq_logout");
      return Promise.resolve();
    },
    qqUserPlaylists: () => {
      calls.push("qq_user_playlists");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    qqPlaylistTracks: () => {
      calls.push("qq_playlist_tracks");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    qqSongDetail: (id: string) => {
      calls.push("qq_song_detail");
      return Promise.resolve({
        id,
        mediaMid: "mock-media-mid",
        title: "Mock Song",
        artists: [],
      });
    },
    qqSearch: () => {
      calls.push("qq_search");
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    },
    qqAudioSource: (songmid: string) => {
      calls.push("qq_audio_source");
      return Promise.resolve({ url: `https://example.invalid/${songmid}.mp3`, quality: "128" });
    },
    qqLyric: (songmid: string) => {
      calls.push("qq_lyric");
      return Promise.resolve({ format: "lrc", text: `[00:00.000]${songmid}` });
    },
    playerGetState: () => {
      calls.push("player_get_state");
      return Promise.resolve(playerView());
    },
    playerGetQueue: () => {
      calls.push("player_get_queue");
      return Promise.resolve(
        state.queue ?? {
          revision: 0,
          currentIndex: null,
          itemIds: [],
          items: [],
          context: null,
          repeat: "off",
          shuffle: false,
        },
      );
    },
    playerLoad: (trackId, startMs, autoplay) => {
      calls.push("player_load");
      return Promise.resolve(playerSnapshot());
    },
    playerPlay: () => {
      calls.push("player_play");
      return Promise.resolve(playerSnapshot());
    },
    playerPause: () => {
      calls.push("player_pause");
      return Promise.resolve(playerSnapshot());
    },
    playerStop: () => {
      calls.push("player_stop");
      return Promise.resolve(playerSnapshot());
    },
    playerSeek: (positionMs) => {
      calls.push("player_seek");
      return Promise.resolve(playerSnapshot());
    },
    playerSetVolume: (volume) => {
      calls.push("player_set_volume");
      return Promise.resolve(playerSnapshot());
    },
    playerSetMuted: (muted) => {
      calls.push("player_set_muted");
      return Promise.resolve(playerSnapshot());
    },
    playerSetOutputDevice: (deviceId) => {
      calls.push("player_set_output_device");
      return Promise.resolve(playerSnapshot());
    },
    playerNext: () => {
      calls.push("player_next");
      return Promise.resolve(playerView());
    },
    playerPrevious: () => {
      calls.push("player_previous");
      return Promise.resolve(playerView());
    },
    playerSetRepeat: (mode: RepeatMode) => {
      calls.push("player_set_repeat");
      return Promise.resolve(
        state.queue ?? {
          revision: 0,
          currentIndex: null,
          itemIds: [],
          items: [],
          context: null,
          repeat: mode,
          shuffle: false,
        },
      );
    },
    playerSetShuffle: (shuffle) => {
      calls.push("player_set_shuffle");
      return Promise.resolve(
        state.queue ?? {
          revision: 0,
          currentIndex: null,
          itemIds: [],
          items: [],
          context: null,
          repeat: "off",
          shuffle,
        },
      );
    },
    playerListOutputDevices: () => {
      calls.push("player_list_output_devices");
      return Promise.resolve([]);
    },
    playerSetQueue: (trackIds, context, startIndex, autoplay) => {
      calls.push("player_set_queue");
      return Promise.resolve(playerView());
    },
    playerRemoveQueueItem: (queueItemId, expectedRevision) => {
      calls.push("player_remove_queue_item");
      return Promise.resolve(playerView().queue);
    },
    playerMoveQueueItem: (queueItemId, toIndex, expectedRevision) => {
      calls.push("player_move_queue_item");
      return Promise.resolve(playerView().queue);
    },
    subscribePlayerEvents: async (handlers) => {
      calls.push("player:subscribe");
      subscribers.add(handlers);
      return () => {
        subscribers.delete(handlers);
      };
    },
    emitPlayerEvent: (event, payload) => {
      for (const subscriber of subscribers) {
        const handler = subscriber[event] as ((value: unknown) => void) | undefined;
        handler?.(payload);
      }
    },
    subscriberCount: () => subscribers.size,
    scanStart: () => {
      calls.push("scan_start");
      return Promise.reject({ code: "VALIDATION", message: "mock scan start", retryable: false });
    },
    scanCancel: (scanId) => {
      calls.push("scan_cancel");
      return Promise.resolve();
    },
    scanGet: (scanId) => {
      calls.push("scan_get");
      return Promise.resolve(state.scan ?? null);
    },
    scanLatest: () => {
      calls.push("scan_latest");
      return Promise.resolve(state.scan ?? null);
    },
    subscribeScanEvents: async (handlers) => {
      calls.push("scan:subscribe");
      scanSubscribers.add(handlers);
      return () => {
        scanSubscribers.delete(handlers);
      };
    },
    emitScanEvent: (event, payload) => {
      for (const subscriber of scanSubscribers) {
        const handler = subscriber[event] as ((value: unknown) => void) | undefined;
        handler?.(payload);
      }
    },
    scanSubscriberCount: () => scanSubscribers.size,
  };
}
