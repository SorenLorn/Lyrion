/**
 * Lyrion IPC client for the F1-B adapter.
 *
 * Wraps the existing single IPC bridge (`src/lib/ipc.ts`) so Folia-side
 * adapters depend on one injectable boundary. This module never creates fake
 * data and never falls back to browser storage when a Tauri call fails.
 */
import { ipc, normalizeApiError, type IpcBridge, type PlayerEventHandlers, type PlayerUnsubscribe } from "../../lib/ipc";
import type { ApiError, BootstrapData, SettingValues, PlayerStateView } from "../../lib/types";
import { isTauriRuntime } from "./runtime";

export interface LyrionClient {
  getBootstrap(): Promise<BootstrapData>;
  getSettings(): Promise<SettingValues>;
  getPlayerState(): Promise<PlayerStateView>;
  subscribePlayer(handlers: PlayerEventHandlers): Promise<PlayerUnsubscribe>;
}

/** Convert an arbitrary rejection into the IPC contract's ApiError shape. */
export function normalizeClientError(error: unknown): ApiError {
  return normalizeApiError(error);
}

export function createLyrionClient(bridge: IpcBridge = ipc): LyrionClient {
  return {
    getBootstrap: () => bridge.appBootstrap(),
    getSettings: () => bridge.settingsGet(),
    getPlayerState: () => bridge.playerGetState(),
    subscribePlayer: (handlers) => bridge.subscribePlayerEvents(handlers),
  };
}

export { isTauriRuntime };
