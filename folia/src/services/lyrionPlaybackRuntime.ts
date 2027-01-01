/**
 * F3: Lyrion playback runtime for Folia.
 *
 * Subscribes to the Lyrion `playerAdapter` (Rust playback authority), mirrors
 * its projection into Folia's existing `usePlaybackStore` / audio-settings
 * store, and exposes transport/queue commands to Folia's UI hooks. It never
 * creates an audio element or Web Audio graph: the Rust engine is the only
 * decoder/output path.
 */
import type { FoliaLyrionBridge } from '../../../src/adapters/lyrion/foliaBoot';
import type { PlayerAdapterSnapshot } from '../../../src/adapters/lyrion/playerAdapter';
import { mapTrackToFoliaSong } from '../../../src/adapters/lyrion/libraryAdapter';
import type { TrackSummary } from '../../../src/lib/types';
import i18n from '../i18n/config';
import { makeSongCurrent } from '../components/app/playback/currentSong';
import { useAudioSettingsStore } from '../stores/useAudioSettingsStore';
import { PlayerState, type LocalSong, type SongResult } from '../types';
import { usePlaybackStore, type QueueCurrentItemIdentity, type QueueIdentityStatus } from '../stores/usePlaybackStore';
import { getPlaybackSongKey } from '../utils/appPlaybackGuards';
import { getLocalSongId } from './playbackAdapters';
import { sayStatusResult } from '../stores/useStatusMessageStore';
import { isLyrionTrackUnavailable } from './lyrionLibraryBridge';
import {
  registerLyrionPlaybackRuntime,
  rememberLyrionQueueEditMeta,
  type LyrionOutputDeviceOption,
  type LyrionPlaybackRuntime,
  type LyrionPlaybackView,
  type LyrionPlaySongOptions,
  type LyrionRepeatMode,
} from './lyrionPlaybackBridge';

function trackIdOf(song: SongResult | null | undefined): string | null {
  if (!song) return null;
  if (song.sourceRef?.kind === 'local') return String(song.sourceRef.mediaId);
  if (song.sourceRef?.kind === 'online') {
    // A direction: online tracks implemented in Rust are resolved through the
    // `online:<provider>:<mediaId>` track-id convention. Providers not
    // implemented in Rust yet stay unplayable.
    const providerId = song.sourceRef.providerId;
    const mediaId = String(song.sourceRef.mediaId ?? '');
    if (providerId === 'bodian' && mediaId.length > 0) {
      return `online:bodian:${mediaId}`;
    }
    if (providerId === 'kugou' && mediaId.length > 0) {
      // KuGou media id encodes `albumAudioId|hash`; without the hash Rust
      // falls back to the song detail lookup.
      const hash = song.sourceRef.providerData?.hash;
      return typeof hash === 'string' && hash.length > 0
        ? `online:kugou:${mediaId}|${hash}`
        : `online:kugou:${mediaId}`;
    }
    if (providerId === 'netease' && mediaId.length > 0) {
      return `online:netease:${mediaId}`;
    }
    if (providerId === 'qq' && mediaId.length > 0) {
      // QQ media id is the songmid; Rust resolves `media_mid` from song detail.
      return `online:qq:${mediaId}`;
    }
    return null;
  }
  const localRef = (song as SongResult & { localRef?: { songId?: string } }).localRef;
  if (localRef?.songId) return localRef.songId;
  if ((song as SongResult & { isLocal?: boolean }).isLocal) return String(song.id);
  return null;
}

function toFoliaSong(track: TrackSummary): SongResult {
  const base = mapTrackToFoliaSong(track);
  return {
    ...base,
    id: getLocalSongId({ id: track.id } as LocalSong),
    isLocal: true,
    localRef: { songId: track.id },
    sourceRef: { kind: 'local', mediaId: track.id },
  } as SongResult;
}

function sameSongSequence(left: readonly SongResult[], right: readonly SongResult[]): boolean {
  if (left === right) return true;
  if (left.length !== right.length) return false;
  for (let index = 0; index < left.length; index += 1) {
    const a = left[index];
    const b = right[index];
    if (!a || !b || getPlaybackSongKey(a) !== getPlaybackSongKey(b)) return false;
  }
  return true;
}

function clampVolume(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(1, Math.max(0, value));
}

function errorMessageOf(error: unknown): string {
  if (typeof error === 'object' && error !== null && 'message' in error) {
    const message = (error as { message?: unknown }).message;
    if (typeof message === 'string' && message.trim()) return message;
  }
  if (typeof error === 'string' && error.trim()) return error;
  return 'Lyrion playback command failed';
}

function isBoundaryError(error: unknown): boolean {
  if (typeof error !== 'object' || error === null) return false;
  const candidate = error as { code?: unknown; message?: unknown };
  return (
    candidate.code === 'NOT_FOUND' &&
    typeof candidate.message === 'string' &&
    /boundary|queue empty/i.test(candidate.message)
  );
}

function reportPlaybackError(error: unknown): void {
  sayStatusResult({
    type: 'error',
    text: i18n.t('status.playbackError', { defaultValue: 'Playback error' }),
    note: errorMessageOf(error),
    channel: 'playback-load',
  });
}

function showUnsupported(message: string): void {
  sayStatusResult({
    type: 'info',
    text: message,
    channel: 'playback-load',
  });
}

function resolveQueueIdentity(snapshot: PlayerAdapterSnapshot): {
  status: Exclude<QueueIdentityStatus, 'web'>;
  current: QueueCurrentItemIdentity;
} {
  const { currentIndex, itemIds, items } = snapshot.queue;
  // Not yet synchronized, or a queue snapshot whose item ids do not line up with its items:
  // fail closed rather than guess which row is current.
  if (
    snapshot.connection !== 'ready' ||
    snapshot.syncPending ||
    itemIds.length !== items.length ||
    itemIds.some((itemId) => typeof itemId !== 'string' || itemId.length === 0)
  ) {
    return { status: 'lyrion-invalid', current: { index: null, itemId: null } };
  }
  if (currentIndex === null) {
    return { status: 'lyrion-none', current: { index: null, itemId: null } };
  }
  if (!Number.isInteger(currentIndex) || currentIndex < 0 || currentIndex >= items.length) {
    return { status: 'lyrion-invalid', current: { index: null, itemId: null } };
  }
  const itemId = itemIds[currentIndex];
  if (typeof itemId !== 'string' || itemId.length === 0) {
    return { status: 'lyrion-invalid', current: { index: null, itemId: null } };
  }
  return { status: 'lyrion-valid', current: { index: currentIndex, itemId } };
}

/**
 * Install the adapter-driven playback runtime. Returns an idempotent teardown.
 */
export function installLyrionPlaybackRuntime(bridge: FoliaLyrionBridge): () => void {
  const adapter = bridge.playerAdapter;
  let disposed = false;
  let cachedQueueKey = '';
  let cachedQueueSongs: SongResult[] = [];
  let cachedCurrentTrackId: string | null = null;
  let cachedCurrentSong: SongResult | null = null;
  let lastErrorSignature: string | null = null;
  let lastErrorInitialized = false;

  const mapQueue = (snapshot: PlayerAdapterSnapshot): SongResult[] => {
    const queue = snapshot.queue;
    const key = `${queue.revision}:${queue.itemIds.join('\u0001')}:${queue.items.map((item) => item.id).join('\u0001')}`;
    if (key === cachedQueueKey) return cachedQueueSongs;
    cachedQueueKey = key;
    cachedQueueSongs = queue.items.map(toFoliaSong);
    return cachedQueueSongs;
  };

  const pickCurrentTrack = (
    snapshot: PlayerAdapterSnapshot,
    queueSongs: SongResult[],
  ): { trackId: string | null; song: SongResult | null } => {
    if (snapshot.trackId) {
      const queue = snapshot.queue;
      // `currentIndex` is authoritative and comes from Rust; the client never
      // re-derives it. When the item at the authoritative index does not match
      // the playing track, fail closed to the cached song (only if it still
      // belongs to this track) instead of guessing via `findIndex`, which would
      // resolve the first duplicate track id and could show the wrong song.
      const authoritativeIndex = queue.currentIndex;
      if (
        authoritativeIndex !== null &&
        authoritativeIndex >= 0 &&
        authoritativeIndex < queue.items.length &&
        queue.items[authoritativeIndex]?.id === snapshot.trackId
      ) {
        const song = queueSongs[authoritativeIndex] ?? null;
        if (song) return { trackId: snapshot.trackId, song };
      }
      if (cachedCurrentSong && cachedCurrentTrackId === snapshot.trackId) {
        return { trackId: snapshot.trackId, song: cachedCurrentSong };
      }
      return { trackId: snapshot.trackId, song: null };
    }
    return { trackId: null, song: null };
  };

  const sync = (): void => {
    if (disposed) return;
    const snapshot = adapter.getSnapshot();
    const queueSongs = mapQueue(snapshot);
    const current = pickCurrentTrack(snapshot, queueSongs);
    cachedCurrentTrackId = current.trackId;
    cachedCurrentSong = current.song;

    const store = usePlaybackStore.getState();
    const currentStoreKey = store.currentSong ? getPlaybackSongKey(store.currentSong) : null;
    const desiredKey = current.song ? getPlaybackSongKey(current.song) : null;
    const trackChanged = currentStoreKey !== desiredKey;

    if (trackChanged) {
      makeSongCurrent(current.song);
    }

    const partial: Partial<ReturnType<typeof usePlaybackStore.getState>> = {};
    const nextPlayerState =
      snapshot.state === 'PLAYING'
        ? PlayerState.PLAYING
        : snapshot.state === 'PAUSED'
          ? PlayerState.PAUSED
          : PlayerState.IDLE;
    const currentDurationSec =
      ((snapshot.durationMs ?? snapshot.queue.items.find((item) => item.id === current.trackId)?.durationMs ?? 0) /
        1000);

    if (store.audioSrc !== null) partial.audioSrc = null;
    if (store.playerState !== nextPlayerState) partial.playerState = nextPlayerState;
    if (store.isLoadingToPlay !== snapshot.isLoadingToPlay) partial.isLoadingToPlay = snapshot.isLoadingToPlay;
    if (store.duration !== currentDurationSec) partial.duration = currentDurationSec;
    if (store.isFmMode) partial.isFmMode = false;
    if (store.playbackRoute !== 'web') partial.playbackRoute = 'web';
    if (store.transitionDisplay !== null) partial.transitionDisplay = null;
    if (!sameSongSequence(store.playQueue, queueSongs)) partial.playQueue = queueSongs;
    const currentQueueItem = resolveQueueIdentity(snapshot);
    const previousQueueItem = store.queueCurrentItem;
    if (
      !previousQueueItem ||
      previousQueueItem.index !== currentQueueItem.current.index ||
      previousQueueItem.itemId !== currentQueueItem.current.itemId
    ) {
      partial.queueCurrentItem = currentQueueItem.current;
    }
    if (store.queueIdentityStatus !== currentQueueItem.status) {
      partial.queueIdentityStatus = currentQueueItem.status;
    }
    if (trackChanged) {
      partial.lyrics = null;
      partial.cachedCoverUrl = null;
      partial.currentLineIndex = -1;
      partial.handoffLineIndex = -1;
      if (store.lyricTimelineOffsetMs !== 0) partial.lyricTimelineOffsetMs = 0;
    }
    // Associate the row ids before any subscriber can render the new queue.
    const nextQueue = partial.playQueue ?? store.playQueue;
    rememberLyrionQueueEditMeta(nextQueue, {
      revision: snapshot.queue.revision,
      itemIds: snapshot.queue.itemIds,
    });
    if (Object.keys(partial).length > 0) {
      usePlaybackStore.setState(partial);
    }

    const audioState = useAudioSettingsStore.getState();
    const audioPartial: Partial<ReturnType<typeof useAudioSettingsStore.getState>> = {};
    const volume = clampVolume(snapshot.volume);
    if (Math.abs(audioState.volume - volume) > 1e-4) audioPartial.volume = volume;
    if (audioState.isMuted !== snapshot.muted) audioPartial.isMuted = snapshot.muted;
    if (audioState.loopMode !== snapshot.repeat) audioPartial.loopMode = snapshot.repeat;
    const outputDeviceId = snapshot.outputDevice?.id ?? '';
    if (audioState.audioOutputDeviceId !== outputDeviceId) audioPartial.audioOutputDeviceId = outputDeviceId;
    if (Object.keys(audioPartial).length > 0) {
      useAudioSettingsStore.setState(audioPartial);
    }

    const error = snapshot.lastError;
    if (!lastErrorInitialized) {
      lastErrorInitialized = true;
      lastErrorSignature = error?.signature ?? null;
    } else if (error && error.signature !== lastErrorSignature) {
      lastErrorSignature = error.signature;
      sayStatusResult({
        type: 'error',
        text: i18n.t('status.playbackError', { defaultValue: 'Playback error' }),
        note: error.message,
        channel: 'playback-load',
      });
    }
  };

  const runCommand = async <T>(operation: () => Promise<T>): Promise<T> => {
    try {
      return await operation();
    } catch (error: unknown) {
      reportPlaybackError(error);
      throw error;
    }
  };

  const getView = (): LyrionPlaybackView => {
    const snapshot = adapter.getSnapshot();
    return {
      state: snapshot.state,
      isLoadingToPlay: snapshot.isLoadingToPlay,
      trackId: snapshot.trackId,
      status: snapshot.status,
      volume: clampVolume(snapshot.volume),
      muted: snapshot.muted,
      repeat: snapshot.repeat,
      shuffle: snapshot.shuffle,
      queueTrackIds: snapshot.queueTrackIds,
      currentIndex: snapshot.currentIndex,
      durationMs: snapshot.durationMs,
    };
  };

  const runtime: LyrionPlaybackRuntime = {
    getView,
    getTimeSeconds: () => adapter.getPositionSeconds(),
    play: () => runCommand(async () => {
      await adapter.play();
    }),
    pause: () => runCommand(async () => {
      await adapter.pause();
    }),
    seek: (seconds) => runCommand(async () => {
      const ms = Number.isFinite(seconds) ? Math.max(0, Math.round(seconds * 1000)) : 0;
      await adapter.seek(ms);
    }),
    next: async () => {
      try {
        await adapter.next();
        return true;
      } catch (error: unknown) {
        if (isBoundaryError(error)) return false;
        reportPlaybackError(error);
        throw error;
      }
    },
    previous: async () => {
      try {
        await adapter.previous();
        return true;
      } catch (error: unknown) {
        if (isBoundaryError(error)) return false;
        reportPlaybackError(error);
        throw error;
      }
    },
    playSong: (song, queue = [], options: LyrionPlaySongOptions = {}) =>
      runCommand(async () => {
        const requestedId = trackIdOf(song);
        if (!requestedId || isLyrionTrackUnavailable(requestedId)) {
          throw new Error('Track is not playable in the Lyrion library');
        }
        // Rust player_set_queue rejects a queue containing a missing/unavailable
        // track, so keep those visible in the UI but out of the playback queue.
        const isPlayable = (candidate: SongResult): boolean => {
          const id = trackIdOf(candidate);
          return id !== null && !isLyrionTrackUnavailable(id);
        };
        const live = usePlaybackStore.getState();
        const requestedKey = getPlaybackSongKey(song);
        const givenQueue = queue.filter(isPlayable);
        let candidates: SongResult[];
        if (givenQueue.length > 0) {
          candidates = givenQueue;
        } else if (live.playQueue.some((candidate) => isPlayable(candidate) && getPlaybackSongKey(candidate) === requestedKey)) {
          candidates = live.playQueue.filter(isPlayable);
        } else {
          candidates = [song];
        }
        let startIndex = candidates.findIndex((candidate) => getPlaybackSongKey(candidate) === requestedKey);
        if (startIndex < 0) {
          candidates = [song, ...candidates];
          startIndex = 0;
        }
        const ids: string[] = [];
        for (const candidate of candidates) {
          const trackId = trackIdOf(candidate);
          if (!trackId) {
            throw new Error('Lyrion only plays local library and supported online tracks');
          }
          ids.push(trackId);
        }
        const autoplay = options.autoplay !== false;
        const startAtMs = Number.isFinite(options.startAtSec) ? Math.max(0, Math.round((options.startAtSec ?? 0) * 1000)) : 0;
        if (startAtMs > 0) {
          await adapter.setQueue(ids, null, startIndex, false);
          await adapter.seek(startAtMs);
          if (autoplay) await adapter.play();
        } else {
          await adapter.setQueue(ids, null, startIndex, autoplay);
        }
      }),
    setVolume: (volume) => runCommand(async () => {
      const clamped = clampVolume(volume);
      await adapter.setVolume(clamped);
      if (clamped > 0 && adapter.getSnapshot().muted) {
        await adapter.setMuted(false);
      }
    }),
    setMuted: (muted) => runCommand(async () => {
      await adapter.setMuted(muted);
    }),
    setRepeat: (mode: LyrionRepeatMode) => runCommand(async () => {
      await adapter.setRepeat(mode);
    }),
    setShuffle: (shuffle) => runCommand(async () => {
      await adapter.setShuffle(shuffle);
    }),
    toggleShuffle: () => runCommand(async () => {
      const next = !adapter.getSnapshot().shuffle;
      await adapter.setShuffle(next);
    }),
    setOutputDevice: (deviceId) => runCommand(async () => {
      const normalized = deviceId && deviceId !== 'default' ? deviceId : null;
      await adapter.setOutputDevice(normalized);
    }),
    listOutputDevices: async (): Promise<LyrionOutputDeviceOption[]> => {
      try {
        const devices = await adapter.listOutputDevices();
        return devices.map((device) => ({
          deviceId: device.id ?? '',
          label: device.name,
        }));
      } catch (error: unknown) {
        reportPlaybackError(error);
        throw error;
      }
    },
    removeQueueItem: (queueItemId, expectedRevision) =>
      runCommand(async () => {
        await adapter.removeQueueItem(queueItemId, expectedRevision);
      }),
    moveQueueItem: (queueItemId, toIndex, expectedRevision) =>
      runCommand(async () => {
        await adapter.moveQueueItem(queueItemId, toIndex, expectedRevision);
      }),
    refresh: () => adapter.refresh(),
    clearQueue: async () => {
      showUnsupported('Queue editing is not available yet; the Lyrion engine owns the queue.');
    },
  };

  const unregister = registerLyrionPlaybackRuntime(runtime);
  const unsubscribe = adapter.subscribe(sync);
  sync();

  return () => {
    if (disposed) return;
    disposed = true;
    unsubscribe();
    unregister();
    const state = usePlaybackStore.getState();
    if (state.queueCurrentItem !== null || state.queueIdentityStatus !== 'web') {
      usePlaybackStore.setState({ queueCurrentItem: null, queueIdentityStatus: 'web' });
    }
  };
}
