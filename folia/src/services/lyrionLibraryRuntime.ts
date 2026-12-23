/**
 * F4-A / F4-B: Lyrion library runtime for Folia.
 *
 * Loads local tracks, albums and artists from the Lyrion adapter (existing
 * read-only IPC) and projects them into Folia's original local-library shapes,
 * preserving the Rust track / album / artist ids so the existing F3 playback
 * runtime can drive `player_set_queue` and the original album/artist pages can
 * open by real ids. Rust / SQLite remains the only library authority; no
 * Dexie/IndexedDB library read or write happens here.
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
import type { TrackSummary } from '../../../src/lib/types';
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
  };
  let inFlight: Promise<LocalSong[]> | null = null;
  let disposed = false;
  const listeners = new Set<() => void>();
  const albumCache = new Map<string, Promise<LyrionAlbumResult>>();
  const artistCache = new Map<string, Promise<LyrionArtistResult>>();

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
    // Single-flight: concurrent callers share one IPC pagination run.
    if (inFlight) return inFlight;
    if (force) {
      // An explicit refresh re-reads album/artist detail pages as well.
      albumCache.clear();
      artistCache.clear();
      clearLyrionUnavailableTracks();
    }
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
        noteTrackAvailability(tracksResult.items);
        const songs: LocalSong[] = mapTracksToFoliaLocalSongs(tracksResult.items);
        const albums = albumsResult.items
          .map(mapAlbumToFoliaAlbum)
          .filter(album => album.id.trim().length > 0);
        const artists = artistsResult.items
          .map(mapArtistToFoliaArtist)
          .filter(artist => artist.id.trim().length > 0);
        if (!disposed) {
          commit({ status: 'ready', songs, albums, artists, error: null });
        }
        return songs;
      } catch (error: unknown) {
        const normalized = normalizeClientError(error);
        const libraryError: LyrionLibraryError = {
          code: normalized.code,
          message: normalized.message,
          retryable: Boolean(normalized.retryable),
        };
        if (!disposed) {
          commit({ ...snapshot, status: 'error', error: libraryError });
        }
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

  const runtime = {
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
  };
  const unregister = registerLyrionLibraryRuntime(runtime);

  return () => {
    if (disposed) return;
    disposed = true;
    listeners.clear();
    clearLyrionUnavailableTracks();
    unregister();
  };
}
