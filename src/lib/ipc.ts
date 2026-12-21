/**
 * Single IPC boundary for Lyrion.
 *
 * Components and stores must call these functions rather than importing Tauri
 * APIs directly. Tests inject an in-memory bridge with `setIpcBridge`; the real
 * bridge wraps Tauri `invoke`. The frontend never accesses the file system,
 * SQLite, the network or credentials directly.
 */
import { invoke } from "@tauri-apps/api/core";
import type {
  ApiError,
  BootstrapData,
  DiagnosticsData,
  LibraryRoot,
  PlaybackStateSnapshot,
  PlayerStateView,
  ProviderInfo,
  QueueSnapshot,
  RepeatMode,
  SettingValues,
} from "./types";

export const IPC_CONTRACT_VERSION = 1;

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
  playerListOutputDevices(): Promise<Array<{ id: string | null; name: string }>>;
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
    playerListOutputDevices: () =>
      invoke<Array<{ id: string | null; name: string }>>("player_list_output_devices"),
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
  playerListOutputDevices: () => currentBridge().playerListOutputDevices(),
};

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
