/**
 * Authoritative frontend playback state store.
 *
 * Initializes from `player_get_state`, then consumes all six `player:*` events
 * through the per-category rules in `playbackFreshness.ts`. Events that arrive
 * before the initial snapshot resolves are buffered and replayed in order
 * after the snapshot is applied, so neither ordering loses a newer event.
 */
import { useSyncExternalStore } from "react";
import { ipc, normalizeApiError, type IpcBridge, type PlayerUnsubscribe } from "../lib/ipc";
import type { ApiError } from "../lib/types";
import {
  applyPlayerEvent,
  createEmptyQueue,
  createFreshnessState,
  createIdlePlayback,
  type PlaybackFreshnessState,
  type PlayerEvent,
} from "./playbackFreshness";

export type PlayerStoreStatus = "idle" | "loading" | "ready" | "error";

export interface PlayerStoreState extends PlaybackFreshnessState {
  status: PlayerStoreStatus;
  loadError: ApiError | null;
}

export interface PlayerStore {
  getState(): PlayerStoreState;
  subscribe(listener: () => void): () => void;
  /** Initialize and attach listeners; returns an idempotent stop function. */
  start(): () => void;
  /** Re-fetch the authoritative snapshot (`player_get_state`). */
  refresh(): Promise<void>;
}

function createInitialState(): PlayerStoreState {
  const playback = createIdlePlayback();
  return {
    status: "idle",
    loadError: null,
    playback,
    queue: createEmptyQueue(),
    known: { epoch: playback.epoch, revision: playback.revision },
    lastProgress: null,
    lastEnded: null,
    endedKeys: [],
    errors: [],
    seenErrorSignatures: [],
    staleErrorCount: 0,
    underrunCount: 0,
  };
}

export function createPlayerStore(bridge: IpcBridge = ipc): PlayerStore {
  let state: PlayerStoreState = createInitialState();
  const listeners = new Set<() => void>();

  let activeStarts = 0;
  let startToken = 0;
  let initialized = false;
  let pendingEvents: PlayerEvent[] = [];
  let unsubscribeIpc: PlayerUnsubscribe | null = null;

  const notify = () => {
    for (const listener of [...listeners]) listener();
  };

  const setState = (next: PlayerStoreState) => {
    if (next === state) return;
    state = next;
    notify();
  };

  const dispatch = (event: PlayerEvent) => {
    if (!initialized) {
      pendingEvents.push(event);
      return;
    }
    setState(applyPlayerEvent(state, event));
  };

  const flushPending = (base: PlayerStoreState): PlayerStoreState => {
    let next = base;
    for (const event of pendingEvents) {
      next = applyPlayerEvent(next, event);
    }
    pendingEvents = [];
    return next;
  };

  const loadInitial = async (token: number) => {
    try {
      const view = await bridge.playerGetState();
      if (token !== startToken) return;
      const seeded: PlayerStoreState = {
        ...state,
        ...createFreshnessState(view),
        status: "ready",
        loadError: null,
      };
      const next = flushPending(seeded);
      initialized = true;
      setState(next);
    } catch (error: unknown) {
      if (token !== startToken) return;
      const failed: PlayerStoreState = {
        ...state,
        status: "error",
        loadError: normalizeApiError(error),
      };
      const next = flushPending(failed);
      initialized = true;
      setState(next);
    }
  };

  const start = (): (() => void) => {
    activeStarts += 1;
    if (activeStarts === 1) {
      const token = ++startToken;
      initialized = false;
      pendingEvents = [];
      state = { ...createInitialState(), status: "loading" };
      notify();

      void bridge
        .subscribePlayerEvents({
          state: (payload) => dispatch({ type: "state", payload }),
          progress: (payload) => dispatch({ type: "progress", payload }),
          trackEnded: (payload) => dispatch({ type: "trackEnded", payload }),
          error: (payload) => dispatch({ type: "error", payload }),
          device: (payload) => dispatch({ type: "device", payload }),
          underrun: (payload) => dispatch({ type: "underrun", payload }),
        })
        .then((unsubscribe) => {
          if (token !== startToken || activeStarts === 0) {
            unsubscribe();
            return;
          }
          unsubscribeIpc = unsubscribe;
        })
        .catch((error: unknown) => {
          if (token !== startToken) return;
          setState({ ...state, loadError: normalizeApiError(error) });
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
        const unsubscribe = unsubscribeIpc;
        unsubscribeIpc = null;
        unsubscribe?.();
        state = createInitialState();
        notify();
      }
    };
  };

  const refresh = async (): Promise<void> => {
    const token = startToken;
    try {
      const view = await bridge.playerGetState();
      if (token !== startToken) return;
      setState({
        ...state,
        ...createFreshnessState(view),
        status: "ready",
        loadError: null,
      });
    } catch (error: unknown) {
      if (token !== startToken) return;
      setState({ ...state, status: "error", loadError: normalizeApiError(error) });
    }
  };

  return {
    getState: () => state,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    start,
    refresh,
  };
}

/** Shared production store; `ipc` resolves the injected test bridge lazily. */
export const playerStore = createPlayerStore(ipc);

export function usePlayerStore(store: PlayerStore = playerStore): PlayerStoreState {
  return useSyncExternalStore(store.subscribe, store.getState, store.getState);
}
