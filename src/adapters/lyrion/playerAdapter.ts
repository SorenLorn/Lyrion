/**
 * Player state/event/command adapter for Folia (F1-B read-only, F3 transport).
 *
 * Lyrion Rust remains the single playback authority. This adapter consumes
 * `player_get_state` / `player_get_queue` + the six `player:*` events, applies
 * the existing freshness rules, dispatches the existing `player_*` commands,
 * and exposes a Folia-shaped projection. Folia's `usePlaybackStore` is driven
 * from this projection by `folia/src/services/lyrionPlaybackRuntime.ts`.
 */
import { ipc, normalizeApiError, type IpcBridge, type PlayerEventHandlers, type PlayerUnsubscribe } from "../../lib/ipc";
import type {
  ApiError,
  Id,
  OutputDevice,
  PlaybackStateSnapshot,
  PlaybackStatus,
  PlayerStateView,
  QueueContext,
  QueueItemId,
  QueueSnapshot,
  RepeatMode,
  TrackSummary,
} from "../../lib/types";
import {
  applyPlayerEvent,
  createEmptyQueue,
  createFreshnessState,
  createIdlePlayback,
  isFreshStateSnapshot,
  type PlaybackErrorEntry,
  type PlaybackFreshnessState,
  type PlayerEvent,
} from "../../stores/playbackFreshness";

export type FoliaPlayerState = "IDLE" | "PLAYING" | "PAUSED";
export type PlayerAdapterConnection = "idle" | "loading" | "ready" | "error";

export interface FoliaPlayerProjection {
  state: FoliaPlayerState;
  isLoadingToPlay: boolean;
  status: PlaybackStatus;
  buffering: boolean;
  trackId: string | null;
  positionMs: number;
  atUnixMs: number;
  durationMs: number | null;
  volume: number;
  muted: boolean;
  outputDevice: OutputDevice | null;
  repeat: RepeatMode;
  shuffle: boolean;
  queueTrackIds: string[];
  queueItemIds: QueueItemId[];
  queueItems: TrackSummary[];
  currentIndex: number | null;
  queue: QueueSnapshot;
  epoch: number;
  revision: number;
  playbackError: ApiError | null;
  lastError: PlaybackErrorEntry | null;
}

export interface PlayerAdapterSnapshot extends FoliaPlayerProjection {
  connection: PlayerAdapterConnection;
  loadError: ApiError | null;
  commandError: ApiError | null;
  syncPending: boolean;
}

export interface PlayerAdapter {
  getSnapshot(): PlayerAdapterSnapshot;
  /** Extrapolated authoritative position in seconds at `nowMs` (defaults to Date.now()). */
  getPositionSeconds(nowMs?: number): number;
  subscribe(listener: () => void): () => void;
  /** Load the authoritative snapshot and attach all six event listeners. */
  start(): () => void;
  /** Re-run `player_get_state` without dropping the subscriptions. */
  refresh(): Promise<void>;
  /** Fetch the current queue snapshot and merge it if it is not stale. */
  getQueue(): Promise<QueueSnapshot>;

  load(trackId: string, startMs?: number, autoplay?: boolean): Promise<PlaybackStateSnapshot>;
  play(): Promise<PlaybackStateSnapshot>;
  pause(): Promise<PlaybackStateSnapshot>;
  stop(): Promise<PlaybackStateSnapshot>;
  seek(positionMs: number): Promise<PlaybackStateSnapshot>;
  next(): Promise<PlayerStateView>;
  previous(): Promise<PlayerStateView>;
  setVolume(volume: number): Promise<PlaybackStateSnapshot>;
  setMuted(muted: boolean): Promise<PlaybackStateSnapshot>;
  setOutputDevice(deviceId: string | null): Promise<PlaybackStateSnapshot>;
  setRepeat(mode: RepeatMode): Promise<QueueSnapshot>;
  setShuffle(shuffle: boolean): Promise<QueueSnapshot>;
  setQueue(
    trackIds: string[],
    context?: QueueContext | null,
    startIndex?: number,
    autoplay?: boolean,
  ): Promise<PlayerStateView>;
  removeQueueItem(queueItemId: QueueItemId, expectedRevision: number): Promise<QueueSnapshot>;
  moveQueueItem(
    queueItemId: QueueItemId,
    toIndex: number,
    expectedRevision: number,
  ): Promise<QueueSnapshot>;
  listOutputDevices(): Promise<OutputDevice[]>;
}

export function mapPlaybackStatus(status: PlaybackStatus): {
  state: FoliaPlayerState;
  isLoadingToPlay: boolean;
} {
  switch (status) {
    case "playing":
      return { state: "PLAYING", isLoadingToPlay: false };
    case "paused":
    case "ready":
    case "seeking":
      return { state: "PAUSED", isLoadingToPlay: false };
    case "loading":
      return { state: "IDLE", isLoadingToPlay: true };
    default:
      return { state: "IDLE", isLoadingToPlay: false };
  }
}

/**
 * Extrapolate the authoritative position from the latest snapshot. While the
 * engine reports `playing`, `positionMs` is anchored at `atUnixMs`; paused and
 * stopped states stay at the reported position. Clamped to the known duration.
 */
export function projectPlaybackPositionSeconds(
  playback: PlaybackStateSnapshot,
  nowMs: number = Date.now(),
): number {
  let positionMs = Number.isFinite(playback.positionMs) ? Math.max(0, playback.positionMs) : 0;
  if (
    playback.status === "playing" &&
    Number.isFinite(playback.atUnixMs) &&
    playback.atUnixMs > 0 &&
    Number.isFinite(nowMs) &&
    nowMs > playback.atUnixMs
  ) {
    positionMs += nowMs - playback.atUnixMs;
  }
  if (playback.durationMs !== null && Number.isFinite(playback.durationMs) && playback.durationMs > 0) {
    positionMs = Math.min(positionMs, playback.durationMs);
  }
  return positionMs / 1000;
}

export function projectPlaybackState(state: PlaybackFreshnessState): FoliaPlayerProjection {
  const playback = state.playback;
  const mapped = mapPlaybackStatus(playback.status);
  return {
    state: mapped.state,
    isLoadingToPlay: mapped.isLoadingToPlay,
    status: playback.status,
    buffering: playback.buffering,
    trackId: playback.trackId,
    positionMs: playback.positionMs,
    atUnixMs: playback.atUnixMs,
    durationMs: playback.durationMs,
    volume: playback.volume,
    muted: playback.muted,
    outputDevice: playback.outputDevice,
    repeat: state.queue.repeat,
    shuffle: state.queue.shuffle,
    queueTrackIds: state.queue.items.map((item) => item.id),
    queueItemIds: state.queue.itemIds,
    queueItems: state.queue.items,
    currentIndex: state.queue.currentIndex,
    queue: state.queue,
    epoch: playback.epoch,
    revision: playback.revision,
    playbackError: playback.error,
    lastError: state.errors.length > 0 ? state.errors[state.errors.length - 1] ?? null : null,
  };
}

function createIdleFreshnessState(): PlaybackFreshnessState {
  return createFreshnessState({
    playback: createIdlePlayback(),
    queue: createEmptyQueue(),
  });
}

function playbackEqual(a: PlaybackStateSnapshot, b: PlaybackStateSnapshot): boolean {
  return (
    a.status === b.status &&
    a.buffering === b.buffering &&
    a.trackId === b.trackId &&
    a.positionMs === b.positionMs &&
    a.atUnixMs === b.atUnixMs &&
    a.durationMs === b.durationMs &&
    a.epoch === b.epoch &&
    a.revision === b.revision &&
    a.requestId === b.requestId &&
    a.errorRevision === b.errorRevision &&
    a.volume === b.volume &&
    a.muted === b.muted &&
    a.outputDevice?.id === b.outputDevice?.id &&
    a.outputDevice?.name === b.outputDevice?.name &&
    a.error?.code === b.error?.code &&
    a.error?.message === b.error?.message &&
    a.error?.retryable === b.error?.retryable
  );
}

function sameQueueContent(a: QueueSnapshot, b: QueueSnapshot): boolean {
  if (
    a.revision !== b.revision ||
    a.currentIndex !== b.currentIndex ||
    a.repeat !== b.repeat ||
    a.shuffle !== b.shuffle ||
    a.items.length !== b.items.length ||
    a.itemIds.length !== b.itemIds.length ||
    a.context?.type !== b.context?.type ||
    a.context?.id !== b.context?.id
  ) {
    return false;
  }
  for (let index = 0; index < a.itemIds.length; index += 1) {
    if (a.itemIds[index] !== b.itemIds[index]) return false;
  }
  for (let index = 0; index < a.items.length; index += 1) {
    const left = a.items[index];
    const right = b.items[index];
    if (!left || !right) return false;
    if (left.id !== right.id || left.title !== right.title || left.artistDisplay !== right.artistDisplay) {
      return false;
    }
  }
  return true;
}

function isValidQueueSnapshot(queue: QueueSnapshot | null | undefined): queue is QueueSnapshot {
  if (!queue || typeof queue !== "object") return false;
  if (!Number.isSafeInteger(queue.revision) || queue.revision < 0) return false;
  if (!Array.isArray(queue.items) || !Array.isArray(queue.itemIds)) return false;
  if (queue.items.length !== queue.itemIds.length) return false;
  if (
    queue.currentIndex !== null &&
    (!Number.isSafeInteger(queue.currentIndex) ||
      queue.currentIndex < 0 ||
      queue.currentIndex >= queue.items.length)
  ) {
    return false;
  }
  const seen = new Set<string>();
  for (const itemId of queue.itemIds) {
    if (typeof itemId !== "string" || itemId.length === 0 || seen.has(itemId)) return false;
    seen.add(itemId);
  }
  return true;
}

function invalidQueueSnapshotError(): ApiError {
  return {
    code: "INTERNAL",
    message: "Queue snapshot response is invalid or missing itemIds; synchronizing authoritative state",
    retryable: true,
  };
}

export function createPlayerAdapter(bridge: IpcBridge = ipc): PlayerAdapter {
  let freshness = createIdleFreshnessState();
  let connection: PlayerAdapterConnection = "idle";
  let loadError: ApiError | null = null;
  let commandError: ApiError | null = null;
  let syncPending = false;
  let initialized = false;
  let pendingEvents: PlayerEvent[] = [];
  let activeStarts = 0;
  let startToken = 0;
  let unsubscribeIpc: PlayerUnsubscribe | null = null;
  const listeners = new Set<() => void>();
  let queueRefreshInFlight: Promise<void> | null = null;
  let queueRefreshQueued = false;
  let queueEditTail: Promise<void> = Promise.resolve();
  let reconcileInFlight: Promise<void> | null = null;

  const notify = () => {
    for (const listener of [...listeners]) listener();
  };

  const snapshot = (): PlayerAdapterSnapshot => ({
    ...projectPlaybackState(freshness),
    connection,
    loadError,
    commandError,
    syncPending,
  });

  const requireValidQueueSnapshot = (queue: QueueSnapshot): QueueSnapshot => {
    if (!isValidQueueSnapshot(queue)) throw invalidQueueSnapshotError();
    return queue;
  };

  const applyFreshQueue = (incoming: QueueSnapshot): boolean => {
    requireValidQueueSnapshot(incoming);
    if (incoming.revision < freshness.queue.revision) return false;
    if (
      incoming.revision === freshness.queue.revision &&
      sameQueueContent(freshness.queue, incoming)
    ) {
      return false;
    }
    const contentChanged = !sameQueueContent(freshness.queue, incoming);
    freshness = { ...freshness, queue: incoming };
    if (contentChanged) notify();
    return contentChanged;
  };

  const applyPlaybackSnapshot = (incoming: PlaybackStateSnapshot): boolean => {
    const context = { epoch: incoming.epoch, revision: incoming.revision };
    if (isFreshStateSnapshot(freshness.known, context)) {
      const next = applyPlayerEvent(freshness, { type: "state", payload: incoming });
      if (next === freshness) return false;
      freshness = next;
      notify();
      return true;
    }
    // A command response can share the current (epoch, revision) with the
    // state event it caused. Accept it only when it actually differs; older
    // contexts are always ignored.
    if (
      context.epoch === freshness.known.epoch &&
      context.revision === freshness.known.revision &&
      !playbackEqual(freshness.playback, incoming)
    ) {
      freshness = {
        ...freshness,
        playback: incoming,
        lastProgress: {
          trackId: incoming.trackId,
          positionMs: incoming.positionMs,
          durationMs: incoming.durationMs,
          atUnixMs: incoming.atUnixMs,
          epoch: incoming.epoch,
          revision: incoming.revision,
          requestId: incoming.requestId,
        },
      };
      notify();
      return true;
    }
    return false;
  };

  const applyPlayerView = (view: PlayerStateView): void => {
    applyPlaybackSnapshot(view.playback);
    applyFreshQueue(view.queue);
  };

  const refreshQueue = async (): Promise<void> => {
    if (!initialized) return;
    if (queueRefreshInFlight) {
      queueRefreshQueued = true;
      return queueRefreshInFlight;
    }
    const token = startToken;
    const run = (async () => {
      try {
        const queue = await bridge.playerGetQueue();
        if (token !== startToken || !initialized) return;
        requireValidQueueSnapshot(queue);
        applyFreshQueue(queue);
      } catch {
        // Queue refresh after an event/command is best-effort; the connection
        // state is owned by player_get_state, not this secondary read.
      }
    })();
    queueRefreshInFlight = run;
    try {
      await run;
    } finally {
      queueRefreshInFlight = null;
      if (queueRefreshQueued) {
        queueRefreshQueued = false;
        void refreshQueue();
      }
    }
  };

  const applyEvent = (event: PlayerEvent) => {
    if (!initialized) {
      pendingEvents.push(event);
      return;
    }
    const previousTrackId = freshness.playback.trackId;
    const previous = freshness;
    freshness = applyPlayerEvent(freshness, event);
    if (freshness !== previous) notify();
    if (
      (event.type === "state" && event.payload.trackId !== previousTrackId) ||
      event.type === "trackEnded"
    ) {
      void refreshQueue();
    }
  };

  const flushPending = (seedTrackId: Id | null = null) => {
    let next = freshness;
    for (const event of pendingEvents) {
      next = applyPlayerEvent(next, event);
    }
    const trackChanged = next.playback.trackId !== seedTrackId;
    pendingEvents = [];
    freshness = next;
    return trackChanged;
  };

  const loadInitial = async (token: number) => {
    try {
      const view: PlayerStateView = await bridge.playerGetState();
      if (token !== startToken) return;
      requireValidQueueSnapshot(view.queue);
      freshness = createFreshnessState(view);
      connection = "ready";
      loadError = null;
      const trackChanged = flushPending(view.playback.trackId);
      initialized = true;
      notify();
      if (trackChanged) void refreshQueue();
    } catch (error: unknown) {
      if (token !== startToken) return;
      connection = "error";
      loadError = normalizeApiError(error);
      flushPending();
      initialized = true;
      notify();
    }
  };

  const start = (): (() => void) => {
    activeStarts += 1;
    if (activeStarts === 1) {
      const token = ++startToken;
      initialized = false;
      pendingEvents = [];
      queueRefreshInFlight = null;
      queueRefreshQueued = false;
      commandError = null;
      syncPending = false;
      reconcileInFlight = null;
      freshness = createIdleFreshnessState();
      connection = "loading";
      loadError = null;
      notify();

      const handlers: PlayerEventHandlers = {
        state: (payload) => applyEvent({ type: "state", payload }),
        progress: (payload) => applyEvent({ type: "progress", payload }),
        trackEnded: (payload) => applyEvent({ type: "trackEnded", payload }),
        error: (payload) => applyEvent({ type: "error", payload }),
        device: (payload) => applyEvent({ type: "device", payload }),
        underrun: (payload) => applyEvent({ type: "underrun", payload }),
      };

      void bridge
        .subscribePlayerEvents(handlers)
        .then((unsubscribe) => {
          if (token !== startToken || activeStarts === 0) {
            unsubscribe();
            return;
          }
          unsubscribeIpc = unsubscribe;
        })
        .catch((error: unknown) => {
          if (token !== startToken) return;
          loadError = normalizeApiError(error);
          notify();
        });

      void loadInitial(token);
    }

    let stopped = false;
    return () => {
      if (stopped) return;
      stopped = true;
      activeStarts = Math.max(0, activeStarts - 1);
      if (activeStarts === 0) {
        startToken += 1;
        initialized = false;
        pendingEvents = [];
        queueRefreshInFlight = null;
        queueRefreshQueued = false;
        freshness = createIdleFreshnessState();
        connection = "idle";
        loadError = null;
        commandError = null;
        syncPending = false;
        reconcileInFlight = null;
        const unsubscribe = unsubscribeIpc;
        unsubscribeIpc = null;
        unsubscribe?.();
        notify();
      }
    };
  };

  const refresh = async (): Promise<void> => {
    const token = startToken;
    try {
      const view = await bridge.playerGetState();
      if (token !== startToken) return;
      requireValidQueueSnapshot(view.queue);
      if (!initialized) {
        freshness = createFreshnessState(view);
      } else {
        applyPlayerView(view);
      }
      connection = "ready";
      loadError = null;
      const wasSyncPending = syncPending;
      syncPending = false;
      if (wasSyncPending) commandError = null;
      notify();
    } catch (error: unknown) {
      if (token !== startToken) return;
      const normalized = normalizeApiError(error);
      connection = "error";
      loadError = normalized;
      if (syncPending) commandError = normalized;
      notify();
    }
  };

  const getQueue = async (): Promise<QueueSnapshot> => {
    const token = startToken;
    const queue = await bridge.playerGetQueue();
    requireValidQueueSnapshot(queue);
    if (token === startToken && initialized) applyFreshQueue(queue);
    return queue;
  };

  const runCommand = async <T>(operation: () => Promise<T>): Promise<T> => {
    try {
      const result = await operation();
      if (commandError !== null && !syncPending) {
        commandError = null;
        notify();
      }
      return result;
    } catch (error: unknown) {
      const normalized = normalizeApiError(error);
      commandError = normalized;
      notify();
      throw normalized;
    }
  };

  const enqueueQueueEdit = <T>(task: () => Promise<T>): Promise<T> => {
    const result = queueEditTail.then(task, task);
    queueEditTail = result.then(
      () => {},
      () => {},
    );
    return result;
  };

  const refreshAuthoritativeAfterRejectedEdit = async (): Promise<void> => {
    const token = startToken;
    try {
      const queue = await bridge.playerGetQueue();
      if (token !== startToken) return;
      requireValidQueueSnapshot(queue);
      if (initialized) applyFreshQueue(queue);
      return;
    } catch {
      // Fall back to player_get_state below.
    }
    try {
      const view = await bridge.playerGetState();
      if (token !== startToken) return;
      requireValidQueueSnapshot(view.queue);
      if (initialized) applyPlayerView(view);
    } catch {
      // The original edit error remains in commandError; refresh()/start() can recover.
    }
  };

  const reconcileSyncPending = (): Promise<void> => {
    if (reconcileInFlight) return reconcileInFlight;
    const token = startToken;
    const run = (async () => {
      let lastError: ApiError = {
        code: "INTERNAL",
        message: "Failed to synchronize authoritative player state",
        retryable: true,
      };
      for (let attempt = 0; attempt < 2; attempt += 1) {
        try {
          const view = await bridge.playerGetState();
          if (token !== startToken) return;
          requireValidQueueSnapshot(view.queue);
          if (initialized) {
            applyPlayerView(view);
            connection = "ready";
            loadError = null;
          } else {
            freshness = createFreshnessState(view);
          }
          syncPending = false;
          commandError = null;
          notify();
          return;
        } catch (error: unknown) {
          if (token !== startToken) return;
          lastError = normalizeApiError(error);
        }
      }
      if (token !== startToken) return;
      syncPending = true;
      commandError = lastError;
      notify();
    })();
    reconcileInFlight = run;
    void run.finally(() => {
      if (reconcileInFlight === run) reconcileInFlight = null;
    });
    return run;
  };

  const enterSyncPending = (error: ApiError): void => {
    syncPending = true;
    commandError = error;
    notify();
    void reconcileSyncPending();
  };

  const runQueueEdit = (operation: () => Promise<QueueSnapshot>): Promise<QueueSnapshot> =>
    enqueueQueueEdit(async () => {
      if (syncPending) {
        void reconcileSyncPending();
        const blocked: ApiError = {
          code: "CONFLICT",
          message: "Queue synchronization is pending; edit blocked until authoritative state is restored",
          retryable: true,
        };
        throw blocked;
      }
      try {
        return await runCommand(async () => {
          const result = await operation();
          requireValidQueueSnapshot(result);
          if (result.revision < freshness.queue.revision) {
            const stale: ApiError = {
              code: "INTERNAL",
              message: "Queue snapshot response is older than the current state; synchronizing authoritative state",
              retryable: true,
            };
            throw stale;
          }
          applyFreshQueue(result);
          return result;
        });
      } catch (error: unknown) {
        const normalized = normalizeApiError(error);
        if (
          normalized.code === "CONFLICT" ||
          normalized.code === "NOT_FOUND" ||
          normalized.code === "VALIDATION"
        ) {
          await refreshAuthoritativeAfterRejectedEdit();
        } else {
          enterSyncPending(normalized);
        }
        throw normalized;
      }
    });

  return {
    getSnapshot: snapshot,
    getPositionSeconds: (nowMs?: number) => projectPlaybackPositionSeconds(freshness.playback, nowMs),
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    start,
    refresh,
    getQueue,
    load: (trackId, startMs = 0, autoplay = true) =>
      runCommand(async () => {
        const result = await bridge.playerLoad(trackId, startMs, autoplay);
        applyPlaybackSnapshot(result);
        await refreshQueue();
        return result;
      }),
    play: () =>
      runCommand(async () => {
        const result = await bridge.playerPlay();
        applyPlaybackSnapshot(result);
        return result;
      }),
    pause: () =>
      runCommand(async () => {
        const result = await bridge.playerPause();
        applyPlaybackSnapshot(result);
        return result;
      }),
    stop: () =>
      runCommand(async () => {
        const result = await bridge.playerStop();
        applyPlaybackSnapshot(result);
        return result;
      }),
    seek: (positionMs) =>
      runCommand(async () => {
        const result = await bridge.playerSeek(positionMs);
        applyPlaybackSnapshot(result);
        return result;
      }),
    next: () =>
      runCommand(async () => {
        const view = await bridge.playerNext();
        applyPlayerView(view);
        return view;
      }),
    previous: () =>
      runCommand(async () => {
        const view = await bridge.playerPrevious();
        applyPlayerView(view);
        return view;
      }),
    setVolume: (volume) =>
      runCommand(async () => {
        const result = await bridge.playerSetVolume(volume);
        applyPlaybackSnapshot(result);
        return result;
      }),
    setMuted: (muted) =>
      runCommand(async () => {
        const result = await bridge.playerSetMuted(muted);
        applyPlaybackSnapshot(result);
        return result;
      }),
    setOutputDevice: (deviceId) =>
      runCommand(async () => {
        const result = await bridge.playerSetOutputDevice(deviceId);
        applyPlaybackSnapshot(result);
        return result;
      }),
    setRepeat: (mode) =>
      runCommand(async () => {
        const queue = await bridge.playerSetRepeat(mode);
        applyFreshQueue(queue);
        return queue;
      }),
    setShuffle: (shuffle) =>
      runCommand(async () => {
        const queue = await bridge.playerSetShuffle(shuffle);
        applyFreshQueue(queue);
        return queue;
      }),
    setQueue: (trackIds, context = null, startIndex = 0, autoplay = true) =>
      runCommand(async () => {
        const view = await bridge.playerSetQueue(trackIds, context, startIndex, autoplay);
        applyPlayerView(view);
        return view;
      }),
    removeQueueItem: (queueItemId, expectedRevision) =>
      runQueueEdit(() => bridge.playerRemoveQueueItem(queueItemId, expectedRevision)),
    moveQueueItem: (queueItemId, toIndex, expectedRevision) =>
      runQueueEdit(() => bridge.playerMoveQueueItem(queueItemId, toIndex, expectedRevision)),
    listOutputDevices: () =>
      runCommand(async () => {
        const devices = await bridge.playerListOutputDevices();
        return devices.map((device) => ({ id: device.id ?? null, name: device.name }));
      }),
  };
}
