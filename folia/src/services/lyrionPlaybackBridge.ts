/**
 * F3: runtime registration point between the Lyrion adapter and Folia.
 *
 * Folia hooks/stores call these helpers instead of owning a local playback
 * engine. When the runtime is not installed (plain static browser build), the
 * helpers are inert and upstream Folia keeps its browser behavior.
 */
import type { SongResult } from '../types';
import type { QueueItemId } from '../../../src/lib/types';
import i18n from '../i18n/config';
import { sayStatusResult } from '../stores/useStatusMessageStore';

export type LyrionPlaybackStateKind = 'IDLE' | 'PLAYING' | 'PAUSED';
export type LyrionRepeatMode = 'off' | 'all' | 'one';

export interface LyrionOutputDeviceOption {
  deviceId: string;
  label: string;
}

export interface LyrionPlaybackView {
  state: LyrionPlaybackStateKind;
  isLoadingToPlay: boolean;
  trackId: string | null;
  status: string;
  volume: number;
  muted: boolean;
  repeat: LyrionRepeatMode;
  shuffle: boolean;
  queueTrackIds: string[];
  currentIndex: number | null;
  durationMs: number | null;
}

export interface LyrionPlaySongOptions {
  autoplay?: boolean;
  startAtSec?: number;
}

export interface LyrionPlaybackRuntime {
  getView(): LyrionPlaybackView;
  getTimeSeconds(): number;
  play(): Promise<void>;
  pause(): Promise<void>;
  seek(seconds: number): Promise<void>;
  next(): Promise<boolean>;
  previous(): Promise<boolean>;
  playSong(song: SongResult, queue?: SongResult[], options?: LyrionPlaySongOptions): Promise<void>;
  setVolume(volume: number): Promise<void>;
  setMuted(muted: boolean): Promise<void>;
  setRepeat(mode: LyrionRepeatMode): Promise<void>;
  setShuffle(shuffle: boolean): Promise<void>;
  toggleShuffle(): Promise<void>;
  setOutputDevice(deviceId: string | null): Promise<void>;
  listOutputDevices(): Promise<LyrionOutputDeviceOption[]>;
  removeQueueItem(queueItemId: QueueItemId, expectedRevision: number): Promise<void>;
  moveQueueItem(queueItemId: QueueItemId, toIndex: number, expectedRevision: number): Promise<void>;
  refresh(): Promise<void>;
  clearQueue(): Promise<void>;
}

let activeRuntime: LyrionPlaybackRuntime | null = null;

export function registerLyrionPlaybackRuntime(runtime: LyrionPlaybackRuntime): () => void {
  activeRuntime = runtime;
  return () => {
    if (activeRuntime === runtime) activeRuntime = null;
  };
}

export function getLyrionPlaybackRuntime(): LyrionPlaybackRuntime | null {
  return activeRuntime;
}

export function isLyrionPlaybackActive(): boolean {
  return activeRuntime !== null;
}

/**
 * True when the Lyrion (Tauri) runtime owns playback and the queue. A Folia path that would write the
 * main play queue directly must refuse and re-sync from Rust instead, so the UI queue, its item ids and
 * the current row never drift from the authoritative engine.
 */
export function isLyrionQueueWriteBlocked(): boolean {
  return isLyrionPlaybackActive();
}

/**
 * Tells the user a queue write was refused because the Lyrion engine owns the queue, and re-syncs the
 * authoritative snapshot so the UI shows Rust's queue rather than a stale frontend copy.
 */
export function reportLyrionQueueWriteUnsupported(): void {
  sayStatusResult({
    type: 'info',
    text: i18n.t('queue.lyrionUnsupported', { defaultValue: 'Queue editing is not available with Lyrion yet' }),
    channel: 'queue-edit',
    durationMs: 1600,
  });
  void lyrionRefreshPlayback().catch(() => {});
}

export function lyrionPlaybackView(): LyrionPlaybackView | null {
  return activeRuntime ? activeRuntime.getView() : null;
}

export function lyrionPlaybackTimeSeconds(): number {
  return activeRuntime ? activeRuntime.getTimeSeconds() : 0;
}

export function lyrionPlay(): Promise<void> {
  return activeRuntime ? activeRuntime.play() : Promise.resolve();
}

export function lyrionPause(): Promise<void> {
  return activeRuntime ? activeRuntime.pause() : Promise.resolve();
}

export function lyrionSeek(seconds: number): Promise<void> {
  return activeRuntime ? activeRuntime.seek(seconds) : Promise.resolve();
}

export function lyrionNext(): Promise<boolean> {
  return activeRuntime ? activeRuntime.next() : Promise.resolve(false);
}

export function lyrionPrevious(): Promise<boolean> {
  return activeRuntime ? activeRuntime.previous() : Promise.resolve(false);
}

export function lyrionPlaySong(
  song: SongResult,
  queue?: SongResult[],
  options?: LyrionPlaySongOptions,
): Promise<void> {
  return activeRuntime ? activeRuntime.playSong(song, queue, options) : Promise.resolve();
}

export function lyrionSetVolume(volume: number): Promise<void> {
  return activeRuntime ? activeRuntime.setVolume(volume) : Promise.resolve();
}

export function lyrionSetMuted(muted: boolean): Promise<void> {
  return activeRuntime ? activeRuntime.setMuted(muted) : Promise.resolve();
}

export function lyrionSetRepeat(mode: LyrionRepeatMode): Promise<void> {
  return activeRuntime ? activeRuntime.setRepeat(mode) : Promise.resolve();
}

export function lyrionSetShuffle(shuffle: boolean): Promise<void> {
  return activeRuntime ? activeRuntime.setShuffle(shuffle) : Promise.resolve();
}

export function lyrionToggleShuffle(): Promise<void> {
  return activeRuntime ? activeRuntime.toggleShuffle() : Promise.resolve();
}

export function lyrionSetOutputDevice(deviceId: string | null): Promise<void> {
  return activeRuntime ? activeRuntime.setOutputDevice(deviceId) : Promise.resolve();
}

export function lyrionListOutputDevices(): Promise<LyrionOutputDeviceOption[]> {
  return activeRuntime ? activeRuntime.listOutputDevices() : Promise.resolve([]);
}

export function lyrionClearQueue(): Promise<void> {
  return activeRuntime ? activeRuntime.clearQueue() : Promise.resolve();
}

export interface LyrionQueueEditTarget {
  queueItemId: QueueItemId;
  expectedRevision: number;
}

interface LyrionQueueEditMeta {
  revision: number;
  itemIds: QueueItemId[];
}

const queueMetaBySongs = new WeakMap<SongResult[], LyrionQueueEditMeta>();

export function rememberLyrionQueueEditMeta(
  playQueue: SongResult[],
  meta: LyrionQueueEditMeta,
): void {
  const existing = queueMetaBySongs.get(playQueue);
  const itemIds =
    existing &&
    existing.itemIds.length === meta.itemIds.length &&
    existing.itemIds.every((id, index) => id === meta.itemIds[index])
      ? existing.itemIds
      : [...meta.itemIds];
  queueMetaBySongs.set(playQueue, { revision: meta.revision, itemIds });
}

export function lyrionResolveQueueEditTarget(
  playQueue: SongResult[],
  index: number,
): LyrionQueueEditTarget | null {
  if (!Number.isInteger(index) || index < 0 || index >= playQueue.length) return null;
  const meta = queueMetaBySongs.get(playQueue);
  if (!meta || meta.itemIds.length !== playQueue.length) return null;
  if (!Number.isSafeInteger(meta.revision) || meta.revision < 0) return null;
  const itemId = meta.itemIds[index];
  if (typeof itemId !== 'string' || itemId.length === 0) return null;
  return { queueItemId: itemId, expectedRevision: meta.revision };
}

/**
 * The authoritative QueueItemId for every row of the rendered queue, in the same order, or null when
 * this array is not the one the runtime mirrored (a copy, or a length mismatch). Reuses the same
 * WeakMap as queue edits so row identity and edit targeting cannot disagree.
 */
export function lyrionResolveQueueItemIds(
  playQueue: readonly SongResult[],
): readonly QueueItemId[] | null {
  const meta = queueMetaBySongs.get(playQueue as SongResult[]);
  if (!meta || meta.itemIds.length !== playQueue.length) return null;
  return meta.itemIds;
}

export function lyrionRemoveQueueItem(
  queueItemId: QueueItemId,
  expectedRevision: number,
): Promise<void> {
  return activeRuntime ? activeRuntime.removeQueueItem(queueItemId, expectedRevision) : Promise.resolve();
}

export function lyrionMoveQueueItem(
  queueItemId: QueueItemId,
  toIndex: number,
  expectedRevision: number,
): Promise<void> {
  return activeRuntime ? activeRuntime.moveQueueItem(queueItemId, toIndex, expectedRevision) : Promise.resolve();
}

export function lyrionRefreshPlayback(): Promise<void> {
  return activeRuntime ? activeRuntime.refresh() : Promise.resolve();
}
