/**
 * F4-A / F4-B / F4-D: runtime registration point between the Lyrion library
 * adapter and Folia's original local-library UI.
 *
 * Folia hooks/components call these helpers instead of reading Dexie's
 * `local_music` / entity tables as library authority. When the runtime is not
 * installed (plain static browser build), every helper is inert and upstream
 * Folia keeps its browser behavior.
 */
import { useSyncExternalStore } from 'react';
import type { FoliaAlbum, FoliaArtist } from '../../../src/adapters/lyrion/libraryAdapter';
import type { ScanEventHandlers } from '../../../src/lib/ipc';
import type {
  LibraryRoot,
  ScanInfo,
  ScanMode,
  ScanProgressEvent,
} from '../../../src/lib/types';
import type { LibraryArtistAlbum } from '../library/core/artist/artist.contract';
import type { LocalSong, SongResult } from '../types';

export type LyrionLibraryStatus = 'idle' | 'loading' | 'ready' | 'error';

export interface LyrionLibraryError {
  code: string;
  message: string;
  retryable: boolean;
}

export interface LyrionLibrarySnapshot {
  status: LyrionLibraryStatus;
  songs: readonly LocalSong[];
  albums: readonly FoliaAlbum[];
  artists: readonly FoliaArtist[];
  error: LyrionLibraryError | null;
  /** F4-D: Rust-managed local roots and the latest scan task state. */
  roots: readonly LibraryRoot[];
  scan: ScanInfo | null;
  scanning: boolean;
  scanProgress: ScanProgressEvent | null;
}

/** Album detail + tracks loaded through `library_get_album` / `library_get_album_tracks`. */
export interface LyrionAlbumResult {
  detail: FoliaAlbum;
  songs: SongResult[];
}

/** Artist detail + relative albums loaded through `library_get_artist` / `library_get_artist_tracks`. */
export interface LyrionArtistResult {
  detail: FoliaArtist;
  topSongs: SongResult[];
  albums: LibraryArtistAlbum[];
}

export interface LyrionLibraryRuntime {
  getSnapshot(): LyrionLibrarySnapshot;
  subscribe(listener: () => void): () => void;
  loadSongs(options?: { force?: boolean }): Promise<LocalSong[]>;
  loadAlbum(albumId: string): Promise<LyrionAlbumResult>;
  loadArtist(artistId: string): Promise<LyrionArtistResult>;
  refreshRoots(): Promise<LibraryRoot[]>;
  addRoot(path: string): Promise<LibraryRoot>;
  removeRoot(rootId: string): Promise<void>;
  startScan(rootIds?: string[] | null, mode?: ScanMode | null): Promise<ScanInfo>;
  cancelScan(scanId?: string | null): Promise<void>;
  /** Local scan event subscription (dispatched by the runtime's single IPC listener). */
  subscribeScanEvents(handlers: ScanEventHandlers): () => void;
}

export const EMPTY_SNAPSHOT: LyrionLibrarySnapshot = {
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

let activeRuntime: LyrionLibraryRuntime | null = null;

// F4-B: Rust tracks that exist in the library but are not playable (e.g. `missing`).
// Album/artist pages still show them (real track count/content) while Folia's
// existing availability rules grey them out and leave them out of playback queues.
let unavailableTrackIds = new Set<string>();

export function clearLyrionUnavailableTracks(): void {
  unavailableTrackIds = new Set<string>();
}

export function markLyrionTrackUnavailable(trackId: string): void {
  if (trackId.trim().length > 0) unavailableTrackIds.add(trackId);
}

export function isLyrionTrackUnavailable(songOrId: SongResult | string | null | undefined): boolean {
  if (!songOrId) return false;
  if (typeof songOrId === 'string') return unavailableTrackIds.has(songOrId);
  const sourceRef = songOrId.sourceRef;
  const id = sourceRef && sourceRef.kind === 'local'
    ? String(sourceRef.mediaId ?? '')
    : ((songOrId as { localRef?: { songId?: string } }).localRef?.songId
      ?? ((songOrId as { isLocal?: boolean }).isLocal ? String(songOrId.id) : ''));
  return id.length > 0 && unavailableTrackIds.has(id);
}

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

export function loadLyrionAlbum(albumId: string): Promise<LyrionAlbumResult> {
  if (!activeRuntime) {
    return Promise.reject(new Error('Lyrion library runtime is not active'));
  }
  return activeRuntime.loadAlbum(albumId);
}

export function loadLyrionArtist(artistId: string): Promise<LyrionArtistResult> {
  if (!activeRuntime) {
    return Promise.reject(new Error('Lyrion library runtime is not active'));
  }
  return activeRuntime.loadArtist(artistId);
}

export function findLyrionAlbum(albumId: string): FoliaAlbum | undefined {
  const id = albumId.trim();
  if (!id) return undefined;
  return activeRuntime?.getSnapshot().albums.find(album => album.id === id);
}

export function findLyrionArtist(artistId: string): FoliaArtist | undefined {
  const id = artistId.trim();
  if (!id) return undefined;
  return activeRuntime?.getSnapshot().artists.find(artist => artist.id === id);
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

/** Reactive library snapshot (tracks + albums + artists + roots + scan); empty outside Tauri. */
export function useLyrionLibrarySnapshot(): LyrionLibrarySnapshot {
  return useSyncExternalStore(subscribeLyrionLibrary, getLyrionLibrarySnapshot, () => EMPTY_SNAPSHOT);
}

function requireRuntime(): LyrionLibraryRuntime {
  if (!activeRuntime) {
    throw new Error('Lyrion library runtime is not active');
  }
  return activeRuntime;
}

export function getLyrionLibraryRoots(): readonly LibraryRoot[] {
  return activeRuntime?.getSnapshot().roots ?? EMPTY_SNAPSHOT.roots;
}

export function useLyrionLibraryRoots(): readonly LibraryRoot[] {
  return useSyncExternalStore(subscribeLyrionLibrary, getLyrionLibraryRoots, () => EMPTY_SNAPSHOT.roots);
}

const EMPTY_SCAN_STATE: Pick<LyrionLibrarySnapshot, 'scan' | 'scanning' | 'scanProgress'> = {
  scan: null,
  scanning: false,
  scanProgress: null,
};

// `useSyncExternalStore` requires a stable snapshot identity between commits.
let cachedScanSource: LyrionLibrarySnapshot | null = null;
let cachedScanState: Pick<LyrionLibrarySnapshot, 'scan' | 'scanning' | 'scanProgress'> = EMPTY_SCAN_STATE;

export function getLyrionScanState(): Pick<LyrionLibrarySnapshot, 'scan' | 'scanning' | 'scanProgress'> {
  const snapshot = activeRuntime?.getSnapshot() ?? EMPTY_SNAPSHOT;
  if (snapshot !== cachedScanSource) {
    cachedScanSource = snapshot;
    cachedScanState = { scan: snapshot.scan, scanning: snapshot.scanning, scanProgress: snapshot.scanProgress };
  }
  return cachedScanState;
}

export function useLyrionScanState(): Pick<LyrionLibrarySnapshot, 'scan' | 'scanning' | 'scanProgress'> {
  return useSyncExternalStore(subscribeLyrionLibrary, getLyrionScanState, () => EMPTY_SCAN_STATE);
}

export function refreshLyrionRoots(): Promise<LibraryRoot[]> {
  return activeRuntime ? activeRuntime.refreshRoots() : Promise.resolve([]);
}

export function addLyrionRoot(path: string): Promise<LibraryRoot> {
  return Promise.resolve().then(() => requireRuntime().addRoot(path));
}

export function removeLyrionRoot(rootId: string): Promise<void> {
  return Promise.resolve().then(() => requireRuntime().removeRoot(rootId));
}

export function startLyrionScan(
  rootIds?: string[] | null,
  mode?: ScanMode | null,
): Promise<ScanInfo> {
  return Promise.resolve().then(() => requireRuntime().startScan(rootIds ?? null, mode ?? null));
}

export function cancelLyrionScan(scanId?: string | null): Promise<void> {
  return Promise.resolve().then(() => requireRuntime().cancelScan(scanId ?? null));
}

export function subscribeLyrionScanEvents(handlers: ScanEventHandlers): () => void {
  return activeRuntime ? activeRuntime.subscribeScanEvents(handlers) : () => {};
}
