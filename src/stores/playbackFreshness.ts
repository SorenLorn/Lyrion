/**
 * Per-category freshness and merge rules for `player:*` events
 * (`docs/M2C3_DESIGN.md` §5.2).
 *
 * These reducers are pure and never mutate their input. The frontend treats
 * Rust (`player_get_state` snapshots and `player:*` events) as the single
 * authoritative source: stale events are ignored, `requestId` is kept for
 * correlation/diagnostics only and is never used for ordering or dropping.
 */
import type {
  ApiErrorCode,
  Id,
  OutputDevice,
  PlaybackStateSnapshot,
  PlayerDeviceEvent,
  PlayerErrorEvent,
  PlayerProgress,
  PlayerStateView,
  PlayerTrackEnded,
  PlayerUnderrunEvent,
  QueueSnapshot,
} from "../lib/types";

export interface PlaybackContext {
  epoch: number;
  revision: number;
}

export interface PlaybackErrorEntry {
  signature: string;
  code: ApiErrorCode;
  message: string;
  retryable: boolean;
  details: Record<string, unknown> | null;
  trackId: Id | null;
  epoch: number;
  revision: number;
  requestId: number | null;
  atUnixMs: number;
  source: "event" | "snapshot";
}

export interface PlaybackFreshnessState {
  playback: PlaybackStateSnapshot;
  queue: QueueSnapshot;
  known: PlaybackContext;
  lastProgress: PlayerProgress | null;
  lastEnded: PlayerTrackEnded | null;
  endedKeys: string[];
  errors: PlaybackErrorEntry[];
  seenErrorSignatures: string[];
  staleErrorCount: number;
  underrunCount: number;
}

export const MAX_ERROR_HISTORY = 50;
export const MAX_SEEN_ERROR_SIGNATURES = 100;
export const MAX_ENDED_KEYS = 64;

export function createIdlePlayback(nowMs = 0): PlaybackStateSnapshot {
  return {
    status: "idle",
    buffering: false,
    trackId: null,
    positionMs: 0,
    atUnixMs: nowMs,
    durationMs: null,
    epoch: 0,
    requestId: null,
    revision: 0,
    errorRevision: null,
    volume: 1,
    muted: false,
    outputDevice: null,
    error: null,
  };
}

export function createEmptyQueue(): QueueSnapshot {
  return {
    revision: 0,
    currentIndex: null,
    itemIds: [],
    items: [],
    context: null,
    repeat: "off",
    shuffle: false,
  };
}

/** `player:state` accepts only strictly newer `(epoch, revision)` contexts. */
export function isFreshStateSnapshot(known: PlaybackContext, incoming: PlaybackContext): boolean {
  if (incoming.epoch > known.epoch) return true;
  return incoming.epoch === known.epoch && incoming.revision > known.revision;
}

/**
 * `player:progress` rejects only older state contexts; ticks that share the
 * current `(epoch, revision)` are valid and must not be dropped.
 */
export function isStaleProgressContext(known: PlaybackContext, incoming: PlaybackContext): boolean {
  if (incoming.epoch < known.epoch) return true;
  return incoming.epoch === known.epoch && incoming.revision < known.revision;
}

/** Error identity shared with the backend `ErrorSig` (`epoch, revision, code, message`). */
export function errorSignature(input: {
  epoch: number;
  revision: number;
  code: ApiErrorCode;
  message: string;
}): string {
  return JSON.stringify([input.epoch, input.revision, input.code, input.message]);
}

function appendBounded<T>(items: T[], value: T, limit: number): T[] {
  const next = [...items, value];
  return next.length > limit ? next.slice(next.length - limit) : next;
}

function snapshotErrorEntry(snapshot: PlaybackStateSnapshot): PlaybackErrorEntry | null {
  if (!snapshot.error) return null;
  const revision = snapshot.errorRevision ?? snapshot.revision;
  return {
    signature: errorSignature({
      epoch: snapshot.epoch,
      revision,
      code: snapshot.error.code,
      message: snapshot.error.message,
    }),
    code: snapshot.error.code,
    message: snapshot.error.message,
    retryable: snapshot.error.retryable,
    details: snapshot.error.details ?? null,
    trackId: snapshot.trackId,
    epoch: snapshot.epoch,
    revision,
    requestId: snapshot.requestId,
    atUnixMs: snapshot.atUnixMs,
    source: "snapshot",
  };
}

function eventErrorEntry(event: PlayerErrorEvent): PlaybackErrorEntry {
  const revision = Number.isFinite(event.revision) ? event.revision : 0;
  return {
    signature: errorSignature({
      epoch: event.epoch,
      revision,
      code: event.code,
      message: event.message,
    }),
    code: event.code,
    message: event.message,
    retryable: event.retryable,
    details: event.details ?? null,
    trackId: event.trackId,
    epoch: event.epoch,
    revision,
    requestId: event.requestId,
    atUnixMs: event.atUnixMs,
    source: "event",
  };
}

function addErrorEntry<T extends PlaybackFreshnessState>(state: T, entry: PlaybackErrorEntry): T {
  if (state.seenErrorSignatures.includes(entry.signature)) return state;
  return {
    ...state,
    errors: appendBounded(state.errors, entry, MAX_ERROR_HISTORY),
    seenErrorSignatures: appendBounded(
      state.seenErrorSignatures,
      entry.signature,
      MAX_SEEN_ERROR_SIGNATURES,
    ),
  };
}

/** Seed the state from the authoritative `player_get_state` view. */
export function createFreshnessState(view: PlayerStateView): PlaybackFreshnessState {
  const snapshot = view.playback;
  const entry = snapshotErrorEntry(snapshot);
  return {
    playback: snapshot,
    queue: view.queue,
    known: { epoch: snapshot.epoch, revision: snapshot.revision },
    lastProgress: null,
    lastEnded: null,
    endedKeys: [],
    errors: entry ? [entry] : [],
    seenErrorSignatures: entry ? [entry.signature] : [],
    staleErrorCount: 0,
    underrunCount: 0,
  };
}

/** `player:state`: accept strictly newer `(epoch, revision)`; otherwise ignore. */
export function applyStateEvent<T extends PlaybackFreshnessState>(
  state: T,
  snapshot: PlaybackStateSnapshot,
): T {
  const incoming: PlaybackContext = { epoch: snapshot.epoch, revision: snapshot.revision };
  if (!isFreshStateSnapshot(state.known, incoming)) return state;

  const epochChanged = snapshot.epoch !== state.known.epoch;
  let next: T = {
    ...state,
    playback: snapshot,
    known: incoming,
    lastProgress: epochChanged ? null : state.lastProgress,
  };
  const entry = snapshotErrorEntry(snapshot);
  if (entry) {
    next = addErrorEntry(next, entry);
  }
  return next;
}

/**
 * `player:progress`: reject older contexts only; same `(epoch, revision)` ticks
 * are accepted. Out-of-order ticks in the same context are ignored by
 * `atUnixMs`. Position fields are only merged into the matching epoch.
 */
export function applyProgressEvent<T extends PlaybackFreshnessState>(
  state: T,
  progress: PlayerProgress,
): T {
  const revision = Number.isFinite(progress.revision) ? progress.revision : 0;
  const incoming: PlaybackContext = { epoch: progress.epoch, revision };
  if (isStaleProgressContext(state.known, incoming)) return state;

  const last = state.lastProgress;
  if (
    last &&
    last.epoch === progress.epoch &&
    last.revision === revision &&
    progress.atUnixMs < last.atUnixMs
  ) {
    return state;
  }

  const playback =
    progress.epoch === state.playback.epoch
      ? {
          ...state.playback,
          positionMs: progress.positionMs,
          atUnixMs: progress.atUnixMs,
          ...(progress.durationMs !== null ? { durationMs: progress.durationMs } : {}),
        }
      : state.playback;

  return { ...state, playback, lastProgress: progress };
}

/**
 * `player:track-ended`: ignore older epochs; process each `(epoch, trackId)`
 * at most once even though the backend already guarantees at-most-once.
 */
export function applyTrackEndedEvent<T extends PlaybackFreshnessState>(
  state: T,
  ended: PlayerTrackEnded,
): T {
  if (ended.epoch < state.known.epoch) return state;
  const key = `${ended.epoch}:${ended.trackId ?? ""}`;
  if (state.endedKeys.includes(key)) return state;
  return {
    ...state,
    lastEnded: ended,
    endedKeys: appendBounded(state.endedKeys, key, MAX_ENDED_KEYS),
  };
}

/**
 * `player:error`: never dropped by revision. Errors from an older epoch are
 * not shown as current-track errors and do not touch the current UI state
 * (only counted for diagnostics). Same `ErrorSig` is idempotent; `requestId`
 * does not affect identity.
 */
export function applyErrorEvent<T extends PlaybackFreshnessState>(
  state: T,
  event: PlayerErrorEvent,
): T {
  if (event.epoch < state.known.epoch) {
    return { ...state, staleErrorCount: state.staleErrorCount + 1 };
  }
  return addErrorEntry(state, eventErrorEntry(event));
}

/**
 * `player:device`: not dropped by revision; latest event in arrival order wins.
 */
export function applyDeviceEvent<T extends PlaybackFreshnessState>(
  state: T,
  event: PlayerDeviceEvent,
): T {
  const device: OutputDevice = { id: event.deviceId, name: event.name };
  return { ...state, playback: { ...state.playback, outputDevice: device } };
}

/** `player:underrun`: not dropped by revision; accumulate `countDelta`. */
export function applyUnderrunEvent<T extends PlaybackFreshnessState>(
  state: T,
  event: PlayerUnderrunEvent,
): T {
  const delta = Number.isFinite(event.countDelta) ? Math.max(0, event.countDelta) : 0;
  if (delta === 0) return state;
  return { ...state, underrunCount: state.underrunCount + delta };
}

export type PlayerEvent =
  | { type: "state"; payload: PlaybackStateSnapshot }
  | { type: "progress"; payload: PlayerProgress }
  | { type: "trackEnded"; payload: PlayerTrackEnded }
  | { type: "error"; payload: PlayerErrorEvent }
  | { type: "device"; payload: PlayerDeviceEvent }
  | { type: "underrun"; payload: PlayerUnderrunEvent };

export function applyPlayerEvent<T extends PlaybackFreshnessState>(
  state: T,
  event: PlayerEvent,
): T {
  switch (event.type) {
    case "state":
      return applyStateEvent(state, event.payload);
    case "progress":
      return applyProgressEvent(state, event.payload);
    case "trackEnded":
      return applyTrackEndedEvent(state, event.payload);
    case "error":
      return applyErrorEvent(state, event.payload);
    case "device":
      return applyDeviceEvent(state, event.payload);
    case "underrun":
      return applyUnderrunEvent(state, event.payload);
  }
}
