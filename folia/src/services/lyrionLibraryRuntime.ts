/**
 * F4-A: Lyrion library runtime for Folia.
 *
 * Loads local tracks from the Lyrion adapter (`library_list_tracks` via the
 * existing read-only IPC) and projects them into Folia's original `LocalSong`
 * shape, preserving the Rust track id so the existing F3 playback runtime can
 * drive `player_set_queue`. Rust / SQLite remains the only library authority;
 * no Dexie/IndexedDB library read or write happens here.
 */
import type { FoliaLyrionBridge } from '../../../src/adapters/lyrion/foliaBoot';
import { normalizeClientError } from '../../../src/adapters/lyrion/client';
import {
  LYRION_LOCAL_TRACK_QUERY,
  mapTracksToFoliaLocalSongs,
} from '../../../src/adapters/lyrion/libraryAdapter';
import type { LocalSong } from '../types';
import {
  registerLyrionLibraryRuntime,
  type LyrionLibraryError,
  type LyrionLibrarySnapshot,
} from './lyrionLibraryBridge';

/**
 * Installs the adapter-backed local library runtime. Returns an idempotent teardown.
 */
export function installLyrionLibraryRuntime(bridge: FoliaLyrionBridge): () => void {
  const adapter = bridge.libraryAdapter;
  let snapshot: LyrionLibrarySnapshot = { status: 'idle', songs: [], error: null };
  let inFlight: Promise<LocalSong[]> | null = null;
  let disposed = false;
  const listeners = new Set<() => void>();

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
    if (snapshot.status !== 'loading') {
      commit({ status: 'loading', songs: snapshot.songs, error: null });
    }

    const run: Promise<LocalSong[]> = (async (): Promise<LocalSong[]> => {
      try {
        const result = await adapter.listAllTracks(LYRION_LOCAL_TRACK_QUERY);
        const songs: LocalSong[] = mapTracksToFoliaLocalSongs(result.items);
        if (!disposed) {
          commit({ status: 'ready', songs, error: null });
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
          commit({ status: 'error', songs: snapshot.songs, error: libraryError });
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

  const runtime = {
    getSnapshot: () => snapshot,
    subscribe: (listener: () => void) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    loadSongs,
  };
  const unregister = registerLyrionLibraryRuntime(runtime);

  return () => {
    if (disposed) return;
    disposed = true;
    listeners.clear();
    unregister();
  };
}
