/**
 * Single IPC boundary for Lyrion.
 *
 * Components and stores must call these functions rather than importing Tauri
 * APIs directly. Tests inject an in-memory bridge with `setIpcBridge`; the real
 * bridge wraps Tauri `invoke` and `listen`. The frontend never accesses the
 * file system, SQLite, the network or credentials directly.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  ApiError,
  BootstrapData,
  DiagnosticsData,
  LibraryRoot,
  PlaybackStateSnapshot,
  PlayerDeviceEvent,
  PlayerErrorEvent,
  PlayerProgress,
  PlayerStateView,
  PlayerTrackEnded,
  PlayerUnderrunEvent,
  ProviderInfo,
  QueueContext,
  QueueSnapshot,
  RepeatMode,
  SettingValues,
} from "./types";

export const IPC_CONTRACT_VERSION = 1;

/** Canonical Tauri event names emitted by PlayerService. */
export const PLAYER_EVENT_NAMES = {
  state: "player:state",
  progress: "player:progress",
  trackEnded: "player:track-ended",
  error: "player:error",
  device: "player:device",
  underrun: "player:underrun",
} as const;

export interface PlayerEventHandlers {
  state?: (payload: PlaybackStateSnapshot) => void;
  progress?: (payload: PlayerProgress) => void;
  trackEnded?: (payload: PlayerTrackEnded) => void;
  error?: (payload: PlayerErrorEvent) => void;
  device?: (payload: PlayerDeviceEvent) => void;
  underrun?: (payload: PlayerUnderrunEvent) => void;
}

export type PlayerUnsubscribe = () => void;

export interface IpcBridge {
  appBootstrap(): Promise<BootstrapData>;
  diagnosticsGet(): Promise<DiagnosticsData>;
  settingsGet(): Promise<SettingValues>;
  libraryListRoots(): Promise<LibraryRoot[]>;
  providersList(): Promise<ProviderInfo[]>;
  playerGetState(): Promise<PlayerStateView>;
  playerGetQueue(): Promise<QueueSnapshot>;
  playerLoad(
    trackId: string,
    startMs?: number,
    autoplay?: boolean,
  ): Promise<PlaybackStateSnapshot>;
  playerPlay(): Promise<PlaybackStateSnapshot>;
  playerPause(): Promise<PlaybackStateSnapshot>;
  playerStop(): Promise<PlaybackStateSnapshot>;
  playerSeek(positionMs: number): Promise<PlaybackStateSnapshot>;
  playerSetVolume(volume: number): Promise<PlaybackStateSnapshot>;
  playerSetMuted(muted: boolean): Promise<PlaybackStateSnapshot>;
  playerSetOutputDevice(deviceId: string | null): Promise<PlaybackStateSnapshot>;
  playerNext(): Promise<PlayerStateView>;
  playerPrevious(): Promise<PlayerStateView>;
  playerSetRepeat(mode: RepeatMode): Promise<QueueSnapshot>;
  playerSetShuffle(shuffle: boolean): Promise<QueueSnapshot>;
  playerSetQueue(
    trackIds: string[],
    context?: QueueContext | null,
    startIndex?: number,
    autoplay?: boolean,
  ): Promise<PlayerStateView>;
  playerListOutputDevices(): Promise<Array<{ id: string | null; name: string }>>;
  /**
   * Unified subscription entry for all `player:*` events. Returns one
   * unsubscribe function that detaches every registered listener.
   */
  subscribePlayerEvents(handlers: PlayerEventHandlers): Promise<PlayerUnsubscribe>;
}

function realBridge(): IpcBridge {
  return {
    appBootstrap: () => invoke<BootstrapData>("app_bootstrap"),
    diagnosticsGet: () => invoke<DiagnosticsData>("diagnostics_get"),
    settingsGet: () => invoke<SettingValues>("settings_get"),
    libraryListRoots: () => invoke<LibraryRoot[]>("library_list_roots"),
    providersList: () => invoke<ProviderInfo[]>("providers_list"),
    playerGetState: () => invoke<PlayerStateView>("player_get_state"),
    playerGetQueue: () => invoke<QueueSnapshot>("player_get_queue"),
    playerLoad: (trackId, startMs, autoplay) =>
      invoke<PlaybackStateSnapshot>("player_load", {
        trackId,
        startMs: startMs ?? 0,
        autoplay: autoplay ?? true,
      }),
    playerPlay: () => invoke<PlaybackStateSnapshot>("player_play"),
    playerPause: () => invoke<PlaybackStateSnapshot>("player_pause"),
    playerStop: () => invoke<PlaybackStateSnapshot>("player_stop"),
    playerSeek: (positionMs) =>
      invoke<PlaybackStateSnapshot>("player_seek", { positionMs }),
    playerSetVolume: (volume) =>
      invoke<PlaybackStateSnapshot>("player_set_volume", { volume }),
    playerSetMuted: (muted) =>
      invoke<PlaybackStateSnapshot>("player_set_muted", { muted }),
    playerSetOutputDevice: (deviceId) =>
      invoke<PlaybackStateSnapshot>("player_set_output_device", { deviceId }),
    playerNext: () => invoke<PlayerStateView>("player_next"),
    playerPrevious: () => invoke<PlayerStateView>("player_previous"),
    playerSetRepeat: (mode) =>
      invoke<QueueSnapshot>("player_set_repeat", { mode }),
    playerSetShuffle: (shuffle) =>
      invoke<QueueSnapshot>("player_set_shuffle", { shuffle }),
    playerSetQueue: (trackIds, context, startIndex, autoplay) =>
      invoke<PlayerStateView>("player_set_queue", {
        trackIds,
        context: context ?? null,
        startIndex: startIndex ?? 0,
        autoplay: autoplay ?? true,
      }),
    playerListOutputDevices: () =>
      invoke<Array<{ id: string | null; name: string }>>("player_list_output_devices"),
    subscribePlayerEvents: async (handlers) => {
      const entries: Array<[string, (payload: unknown) => void]> = [];
      const add = <K extends keyof PlayerEventHandlers>(key: K, name: string) => {
        const handler = handlers[key];
        if (!handler) return;
        entries.push([name, (payload) => (handler as (value: unknown) => void)(payload)]);
      };
      add("state", PLAYER_EVENT_NAMES.state);
      add("progress", PLAYER_EVENT_NAMES.progress);
      add("trackEnded", PLAYER_EVENT_NAMES.trackEnded);
      add("error", PLAYER_EVENT_NAMES.error);
      add("device", PLAYER_EVENT_NAMES.device);
      add("underrun", PLAYER_EVENT_NAMES.underrun);

      let cancelled = false;
      const unlistens: UnlistenFn[] = [];
      await Promise.all(
        entries.map(async ([name, handler]) => {
          const unlisten = await listen<unknown>(name, (event) => handler(event.payload));
          if (cancelled) {
            unlisten();
          } else {
            unlistens.push(unlisten);
          }
        }),
      );
      return () => {
        if (cancelled) return;
        cancelled = true;
        for (const unlisten of unlistens.splice(0)) {
          unlisten();
        }
      };
    },
  };
}

let bridgeOverride: IpcBridge | null = null;

/** Inject a test/mock bridge; pass `null` to restore the real Tauri bridge. */
export function setIpcBridge(bridge: IpcBridge | null): void {
  bridgeOverride = bridge;
}

export function resetIpcBridge(): void {
  bridgeOverride = null;
}

function currentBridge(): IpcBridge {
  return bridgeOverride ?? realBridge();
}

export const ipc: IpcBridge = {
  appBootstrap: () => currentBridge().appBootstrap(),
  diagnosticsGet: () => currentBridge().diagnosticsGet(),
  settingsGet: () => currentBridge().settingsGet(),
  libraryListRoots: () => currentBridge().libraryListRoots(),
  providersList: () => currentBridge().providersList(),
  playerGetState: () => currentBridge().playerGetState(),
  playerGetQueue: () => currentBridge().playerGetQueue(),
  playerLoad: (trackId, startMs, autoplay) =>
    currentBridge().playerLoad(trackId, startMs, autoplay),
  playerPlay: () => currentBridge().playerPlay(),
  playerPause: () => currentBridge().playerPause(),
  playerStop: () => currentBridge().playerStop(),
  playerSeek: (positionMs) => currentBridge().playerSeek(positionMs),
  playerSetVolume: (volume) => currentBridge().playerSetVolume(volume),
  playerSetMuted: (muted) => currentBridge().playerSetMuted(muted),
  playerSetOutputDevice: (deviceId) =>
    currentBridge().playerSetOutputDevice(deviceId),
  playerNext: () => currentBridge().playerNext(),
  playerPrevious: () => currentBridge().playerPrevious(),
  playerSetRepeat: (mode) => currentBridge().playerSetRepeat(mode),
  playerSetShuffle: (shuffle) => currentBridge().playerSetShuffle(shuffle),
  playerSetQueue: (trackIds, context, startIndex, autoplay) =>
    currentBridge().playerSetQueue(trackIds, context, startIndex, autoplay),
  playerListOutputDevices: () => currentBridge().playerListOutputDevices(),
  subscribePlayerEvents: (handlers) => currentBridge().subscribePlayerEvents(handlers),
};

/**
 * Freshness helper for `player:state` / `player:progress` payloads: an event
 * from an older epoch, or the same epoch with a smaller revision, must be
 * discarded by the UI state layer.
 *
 * This is strictly a *state context* freshness rule (per the M2-C.3 IPC
 * contract §5.2): `player:state` accepts only strictly newer `(epoch,
 * revision)`; `player:progress` rejects only older contexts and never
 * drops ticks that share the current `(epoch, revision)`. Error/device/
 * underrun events are not discarded by revision — see the category rules in
 * the same contract. `requestId` is never used to order or discard events.
 */
export function isStalePlaybackEvent(
  known: { epoch: number; revision?: number },
  incoming: { epoch: number; revision?: number },
): boolean {
  if (incoming.epoch < known.epoch) return true;
  if (
    incoming.epoch === known.epoch &&
    known.revision !== undefined &&
    incoming.revision !== undefined &&
    incoming.revision < known.revision
  ) {
    return true;
  }
  return false;
}

/** Normalize unknown rejected values into the contract `ApiError` shape. */
export function normalizeApiError(error: unknown): ApiError {
  if (typeof error === "object" && error !== null) {
    const candidate = error as Partial<ApiError>;
    if (typeof candidate.code === "string" && typeof candidate.message === "string") {
      return {
        code: candidate.code,
        message: candidate.message,
        retryable: Boolean(candidate.retryable),
        ...(candidate.details ? { details: candidate.details } : {}),
      };
    }
  }
  if (typeof error === "string") {
    return { code: "INTERNAL", message: error, retryable: false };
  }
  return { code: "INTERNAL", message: "Unexpected error", retryable: false };
}
