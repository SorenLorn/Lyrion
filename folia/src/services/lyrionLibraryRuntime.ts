/**
 * F4-A / F4-B / F4-D: Lyrion library runtime for Folia.
 *
 * Loads local tracks, albums and artists from the Lyrion adapter (Rust IPC) and
 * projects them into Folia's original local-library shapes, preserving the Rust
 * track / album / artist ids so the existing F3 playback runtime can drive
 * `player_set_queue` and the original album/artist pages can open by real ids.
 *
 * F4-D adds Rust-managed local roots and scan task state (`scan:state` /
 * `scan:progress`), with the runtime owning the single IPC event subscription
 * and broadcasting to Folia-side subscribers. Rust / SQLite remains the only
 * library and scan authority; no Dexie/IndexedDB read or write happens here.
 */
import type { FoliaLyrionBridge } from '../../../src/adapters/lyrion/foliaBoot';
import { normalizeClientError } from '../../../src/adapters/lyrion/client';
import {
  LYRION_LOCAL_ALBUM_QUERY,
  LYRION_LOCAL_ARTIST_QUERY,
  LYRION_LOCAL_TRACK_QUERY,
  mapAlbumToFoliaAlbum,
  mapArtistToFoliaArtist,
  mapTracksToFoliaLocalSongs,
} from '../../../src/adapters/lyrion/libraryAdapter';
import type { ScanEventHandlers } from '../../../src/lib/ipc';
import type {
  LibraryRoot,
  ScanInfo,
  ScanMode,
  ScanProgressEvent,
  ScanStatus,
  TrackSummary,
} from '../../../src/lib/types';
import { ARTIST_TOP_SONG_LIMIT } from '../library/core/artist/artistModel';
import type { LibraryArtistAlbum } from '../library/core/artist/artist.contract';
import type { LocalSong, SongResult } from '../types';
import {
  clearLyrionUnavailableTracks,
  markLyrionTrackUnavailable,
  registerLyrionLibraryRuntime,
  type LyrionAlbumResult,
  type LyrionArtistResult,
  type LyrionLibraryError,
  type LyrionLibraryRuntime,
  type LyrionLibrarySnapshot,
} from './lyrionLibraryBridge';
import { LIST_ROW_COVER_SIZE, buildLocalQueue } from './playbackAdapters';

function noteTrackAvailability(tracks: readonly TrackSummary[]): void {
  for (const track of tracks) {
    if (track && typeof track.id === 'string' && track.availability && track.availability !== 'playable') {
      markLyrionTrackUnavailable(track.id);
    }
  }
}

function tracksToPlaybackSongs(tracks: readonly TrackSummary[]): SongResult[] {
  noteTrackAvailability(tracks);
  const localSongs: LocalSong[] = mapTracksToFoliaLocalSongs(tracks);
  return buildLocalQueue(localSongs, undefined, undefined, LIST_ROW_COVER_SIZE);
}

function validationError(message: string): { code: string; message: string; retryable: boolean } {
  return { code: 'VALIDATION', message, retryable: false };
}

function isActiveScanStatus(status: ScanStatus | null | undefined): boolean {
  return status === 'queued' || status === 'running';
}

function isTerminalScanStatus(status: ScanStatus | null | undefined): boolean {
  return status === 'completed' || status === 'failed' || status === 'cancelled';
}

/**
 * Installs the adapter-backed local library runtime. Returns an idempotent teardown.
 */
export function installLyrionLibraryRuntime(bridge: FoliaLyrionBridge): () => void {
  const adapter = bridge.libraryAdapter;
  clearLyrionUnavailableTracks();
  let snapshot: LyrionLibrarySnapshot = {
    status: 'idle',
    songs: [],
    albums: [],
    artists: [],
    error: null,
    roots: [],
    scan: null,
    scanning: false,
    scanProgress: null,
  };
  let inFlight: Promise<LocalSong[]> | null = null;
  // Bumped on every real request (including forced refreshes) so an older,
  // still-running pagination run can never overwrite a newer result.
  let songsGeneration = 0;
  let disposed = false;
  const listeners = new Set<() => void>();
  const albumCache = new Map<string, Promise<LyrionAlbumResult>>();
  const artistCache = new Map<string, Promise<LyrionArtistResult>>();
  const scanEventSubscribers = new Set<ScanEventHandlers>();
  // The scan this runtime tracks. State/progress events for any other scan id
  // are ignored while a scan is active, preventing stale/out-of-order events
  // from old tasks from clobbering the current state.
  let activeScanId: string | null = null;
  const terminalHandledScanIds = new Set<string>();
  let unsubIpcScan: (() => void) | null = null;
  let ipcScanUnsubRequested = false;

  const commit = (next: LyrionLibrarySnapshot): void => {
    snapshot = next;
    for (const listener of listeners) listener();
  };

  const loadSongs = (options: { force?: boolean } = {}): Promise<LocalSong[]> => {
    if (disposed) return Promise.resolve([...snapshot.songs]);
    const force = options.force === true;
    if (!force && (snapshot.status === 'ready' || snapshot.status === 'error')) {
      // Ready: reuse the loaded library. Error: keep the previous data and the
      // recorded error until an explicit refresh asks again (no request spam).
      return Promise.resolve([...snapshot.songs]);
    }
    // Single-flight: concurrent non-force callers share one IPC pagination run.
    // A forced refresh always starts a new run and invalidates the old one.
    if (!force && inFlight) return inFlight;
    if (force) {
      // An explicit refresh re-reads album/artist detail pages as well.
      albumCache.clear();
      artistCache.clear();
      clearLyrionUnavailableTracks();
    }
    const generation = ++songsGeneration;
    if (snapshot.status !== 'loading') {
      commit({ ...snapshot, status: 'loading', error: null });
    }

    const run: Promise<LocalSong[]> = (async (): Promise<LocalSong[]> => {
      try {
        const [tracksResult, albumsResult, artistsResult] = await Promise.all([
          adapter.listAllTracks(LYRION_LOCAL_TRACK_QUERY),
          adapter.listAllAlbums(LYRION_LOCAL_ALBUM_QUERY),
          adapter.listAllArtists(LYRION_LOCAL_ARTIST_QUERY),
        ]);
        // A newer refresh superseded this run: discard without committing.
        if (disposed || generation !== songsGeneration) return [...snapshot.songs];
        noteTrackAvailability(tracksResult.items);
        const songs: LocalSong[] = mapTracksToFoliaLocalSongs(tracksResult.items);
        const albums = albumsResult.items
          .map(mapAlbumToFoliaAlbum)
          .filter(album => album.id.trim().length > 0);
        const artists = artistsResult.items
          .map(mapArtistToFoliaArtist)
          .filter(artist => artist.id.trim().length > 0);
        commit({ ...snapshot, status: 'ready', songs, albums, artists, error: null });
        return songs;
      } catch (error: unknown) {
        if (disposed || generation !== songsGeneration) return [...snapshot.songs];
        const normalized = normalizeClientError(error);
        const libraryError: LyrionLibraryError = {
          code: normalized.code,
          message: normalized.message,
          retryable: Boolean(normalized.retryable),
        };
        commit({ ...snapshot, status: 'error', error: libraryError });
        // Keep the previous list (empty on first load); callers inspect the
        // snapshot for the explicit error state instead of unhandled rejections.
        return [...snapshot.songs];
      }
    })();
    inFlight = run;
    // Clear the single-flight slot only while it still holds this run.
    const settle = (): void => {
      if (inFlight === run) inFlight = null;
    };
    void run.then(settle, settle);
    return run;
  };

  const loadAlbum = (albumId: string): Promise<LyrionAlbumResult> => {
    if (disposed) return Promise.reject(new Error('Lyrion library runtime is disposed'));
    const id = albumId.trim();
    if (!id) return Promise.reject(validationError('albumId must not be empty'));
    const cached = albumCache.get(id);
    if (cached) return cached;
    const request = (async (): Promise<LyrionAlbumResult> => {
      const [detailRaw, tracks] = await Promise.all([
        adapter.getAlbum(id),
        adapter.getAllAlbumTracks(id),
      ]);
      const detail = mapAlbumToFoliaAlbum(detailRaw);
      if (!detail.id.trim()) {
        throw { code: 'INTERNAL', message: 'Invalid library_get_album response', retryable: false };
      }
      return { detail, songs: tracksToPlaybackSongs(tracks.items) };
    })();
    albumCache.set(id, request);
    request.catch(() => {
      if (albumCache.get(id) === request) albumCache.delete(id);
    });
    return request;
  };

  const loadArtist = (artistId: string): Promise<LyrionArtistResult> => {
    if (disposed) return Promise.reject(new Error('Lyrion library runtime is disposed'));
    const id = artistId.trim();
    if (!id) return Promise.reject(validationError('artistId must not be empty'));
    const cached = artistCache.get(id);
    if (cached) return cached;
    const request = (async (): Promise<LyrionArtistResult> => {
      const [detailRaw, tracks] = await Promise.all([
        adapter.getArtist(id),
        adapter.getAllArtistTracks(id),
      ]);
      const detail = mapArtistToFoliaArtist(detailRaw);
      if (!detail.id.trim()) {
        throw { code: 'INTERNAL', message: 'Invalid library_get_artist response', retryable: false };
      }
      const songs = tracksToPlaybackSongs(tracks.items);
      // Albums come from the real albumId carried on the artist's Rust tracks;
      // albums without a real id are not invented.
      const albumMap = new Map<string, { id: string; name: string; trackCount: number; publishedAt?: number }>();
      for (const track of tracks.items) {
        const albumId = typeof track.albumId === 'string' && track.albumId.trim().length > 0
          ? track.albumId
          : null;
        if (!albumId) continue;
        const existing = albumMap.get(albumId);
        if (existing) {
          existing.trackCount += 1;
          continue;
        }
        const name = typeof track.albumTitle === 'string' ? track.albumTitle : '';
        const year = typeof track.year === 'number' && Number.isFinite(track.year) && track.year > 0
          ? track.year
          : undefined;
        albumMap.set(albumId, {
          id: albumId,
          name,
          trackCount: 1,
          ...(year !== undefined ? { publishedAt: new Date(year, 0, 1).getTime() } : {}),
        });
      }
      const albums: LibraryArtistAlbum[] = Array.from(albumMap.values());
      return { detail, topSongs: songs.slice(0, ARTIST_TOP_SONG_LIMIT), albums };
    })();
    artistCache.set(id, request);
    request.catch(() => {
      if (artistCache.get(id) === request) artistCache.delete(id);
    });
    return request;
  };

  const refreshRoots = async (): Promise<LibraryRoot[]> => {
    if (disposed) return [...snapshot.roots];
    const roots = await adapter.listRoots();
    if (!disposed) commit({ ...snapshot, roots });
    return roots;
  };

  const addRoot = async (path: string): Promise<LibraryRoot> => {
    if (disposed) throw new Error('Lyrion library runtime is disposed');
    const root = await adapter.addRoot(path);
    await refreshRoots();
    return root;
  };

  const removeRoot = async (rootId: string): Promise<void> => {
    if (disposed) throw new Error('Lyrion library runtime is disposed');
    await adapter.removeRoot(rootId);
    await refreshRoots();
  };

  const startScan = async (
    rootIds?: string[] | null,
    mode?: ScanMode | null,
  ): Promise<ScanInfo> => {
    if (disposed) throw new Error('Lyrion library runtime is disposed');
    const info = await adapter.startScan(rootIds ?? null, mode ?? null);
    if (!disposed && info && typeof info.id === 'string' && info.id.length > 0) {
      activeScanId = info.id;
      terminalHandledScanIds.delete(info.id);
      commit({
        ...snapshot,
        scan: info,
        scanning: isActiveScanStatus(info.status),
        scanProgress: null,
      });
    }
    return info;
  };

  const cancelScan = async (scanId?: string | null): Promise<void> => {
    if (disposed) throw new Error('Lyrion library runtime is disposed');
    const id = typeof scanId === 'string' && scanId.trim().length > 0
      ? scanId.trim()
      : activeScanId;
    if (!id) throw validationError('scanId must not be empty');
    await adapter.cancelScan(id);
  };

  const handleScanState = (payload: ScanInfo): void => {
    if (disposed || !payload || typeof payload.id !== 'string' || payload.id.length === 0) return;
    // Ignore events for an unrelated scan while the tracked scan is active.
    if (
      activeScanId !== null &&
      payload.id !== activeScanId &&
      isActiveScanStatus(snapshot.scan?.status)
    ) {
      return;
    }
    activeScanId = payload.id;
    const scanning = isActiveScanStatus(payload.status);
    if (snapshot.scan !== payload || snapshot.scanning !== scanning) {
      commit({
        ...snapshot,
        scan: payload,
        scanning,
        scanProgress: scanning ? snapshot.scanProgress : null,
      });
    }
    for (const subscriber of Array.from(scanEventSubscribers)) {
      try {
        subscriber.state?.(payload);
      } catch (error: unknown) {
        console.warn('[Lyrion] scan:state subscriber failed', error);
      }
    }
    if (isTerminalScanStatus(payload.status) && !terminalHandledScanIds.has(payload.id)) {
      terminalHandledScanIds.add(payload.id);
      // The scan has finished committing; reload the library once per task.
      void loadSongs({ force: true });
      void refreshRoots().catch((error: unknown) => {
        console.warn('[Lyrion] failed to refresh roots after scan', error);
      });
    }
  };

  const handleScanProgress = (payload: ScanProgressEvent): void => {
    if (
      disposed ||
      !payload ||
      typeof payload.scanId !== 'string' ||
      payload.scanId.length === 0
    ) {
      return;
    }
    // Ignore progress from a scan that is not the tracked task.
    if (activeScanId !== null && payload.scanId !== activeScanId) return;
    activeScanId = payload.scanId;
    const scanning = isActiveScanStatus(payload.status);
    if (snapshot.scanProgress !== payload || snapshot.scanning !== scanning) {
      commit({ ...snapshot, scanProgress: payload, scanning });
    }
    for (const subscriber of Array.from(scanEventSubscribers)) {
      try {
        subscriber.progress?.(payload);
      } catch (error: unknown) {
        console.warn('[Lyrion] scan:progress subscriber failed', error);
      }
    }
  };

  const subscribeScanEvents = (handlers: ScanEventHandlers): (() => void) => {
    scanEventSubscribers.add(handlers);
    return () => {
      scanEventSubscribers.delete(handlers);
    };
  };

  const runtime: LyrionLibraryRuntime = {
    getSnapshot: () => snapshot,
    subscribe: (listener: () => void) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    loadSongs,
    loadAlbum,
    loadArtist,
    refreshRoots,
    addRoot,
    removeRoot,
    startScan,
    cancelScan,
    subscribeScanEvents,
  };
  const unregister = registerLyrionLibraryRuntime(runtime);

  // Attach the single IPC scan event subscription for this runtime.
  void adapter
    .subscribeScanEvents({ state: handleScanState, progress: handleScanProgress })
    .then(unsub => {
      if (disposed || ipcScanUnsubRequested) {
        try {
          unsub();
        } catch {
          // ignore teardown races
        }
        return;
      }
      unsubIpcScan = unsub;
    })
    .catch((error: unknown) => {
      console.warn('[Lyrion] failed to subscribe to scan events', error);
    });

  // Initial roots + latest scan state from Rust.
  void (async () => {
    try {
      const [roots, latest] = await Promise.all([adapter.listRoots(), adapter.latestScan()]);
      if (disposed) return;
      const scan = latest ?? null;
      if (scan && typeof scan.id === 'string' && scan.id.length > 0) {
        activeScanId = scan.id;
      }
      commit({
        ...snapshot,
        roots,
        scan,
        scanning: isActiveScanStatus(scan?.status),
        scanProgress: isActiveScanStatus(scan?.status) ? snapshot.scanProgress : null,
      });
    } catch (error: unknown) {
      // Keep the runtime usable; library/scan errors surface on explicit calls.
      console.warn('[Lyrion] failed to load roots / latest scan', error);
    }
  })();

  return () => {
    if (disposed) return;
    disposed = true;
    ipcScanUnsubRequested = true;
    if (unsubIpcScan) {
      try {
        unsubIpcScan();
      } catch {
        // ignore
      }
      unsubIpcScan = null;
    }
    scanEventSubscribers.clear();
    listeners.clear();
    clearLyrionUnavailableTracks();
    unregister();
  };
}
