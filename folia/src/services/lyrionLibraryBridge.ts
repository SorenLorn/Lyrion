/**
 * F4-A: runtime registration point between the Lyrion library adapter and
 * Folia's original local-library UI.
 *
 * Folia hooks/components call these helpers instead of reading Dexie's
 * `local_music` table as library authority. When the runtime is not installed
 * (plain static browser build), every helper is inert and upstream Folia keeps
 * its browser behavior.
 */
import { useSyncExternalStore } from 'react';
import type { LocalSong } from '../types';

export type LyrionLibraryStatus = 'idle' | 'loading' | 'ready' | 'error';

export interface LyrionLibraryError {
  code: string;
  message: string;
  retryable: boolean;
}

export interface LyrionLibrarySnapshot {
  status: LyrionLibraryStatus;
  songs: readonly LocalSong[];
  error: LyrionLibraryError | null;
}

export interface LyrionLibraryRuntime {
  getSnapshot(): LyrionLibrarySnapshot;
  subscribe(listener: () => void): () => void;
  loadSongs(options?: { force?: boolean }): Promise<LocalSong[]>;
}

const EMPTY_SNAPSHOT: LyrionLibrarySnapshot = {
  status: 'idle',
  songs: [],
  error: null,
};

let activeRuntime: LyrionLibraryRuntime | null = null;

export function registerLyrionLibraryRuntime(runtime: LyrionLibraryRuntime): () => void {
  activeRuntime = runtime;
  return () => {
    if (activeRuntime === runtime) activeRuntime = null;
  };
}

export function isLyrionLibraryActive(): boolean {
  return activeRuntime !== null;
}

export function getLyrionLibrarySnapshot(): LyrionLibrarySnapshot {
  return activeRuntime ? activeRuntime.getSnapshot() : EMPTY_SNAPSHOT;
}

export function subscribeLyrionLibrary(listener: () => void): () => void {
  return activeRuntime ? activeRuntime.subscribe(listener) : () => {};
}

export function loadLyrionLibrarySongs(options?: { force?: boolean }): Promise<LocalSong[]> {
  return activeRuntime ? activeRuntime.loadSongs(options) : Promise.resolve([]);
}

export function getLyrionLocalSong(id: string): LocalSong | undefined {
  return activeRuntime
    ? activeRuntime.getSnapshot().songs.find(song => song.id === id)
    : undefined;
}

export function getLyrionLibraryError(): LyrionLibraryError | null {
  const snapshot = activeRuntime?.getSnapshot();
  return snapshot?.status === 'error' ? snapshot.error : null;
}

/** Reactive library error for home empty/error states; null outside Tauri. */
export function useLyrionLibraryError(): LyrionLibraryError | null {
  return useSyncExternalStore(subscribeLyrionLibrary, getLyrionLibraryError, () => null);
}
