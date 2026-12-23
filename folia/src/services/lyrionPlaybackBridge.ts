/**
 * F3: runtime registration point between the Lyrion adapter and Folia.
 *
 * Folia hooks/stores call these helpers instead of owning a local playback
 * engine. When the runtime is not installed (plain static browser build), the
 * helpers are inert and upstream Folia keeps its browser behavior.
 */
import type { SongResult } from '../types';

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
