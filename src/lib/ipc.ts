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
  ProviderInfo,
  SettingValues,
} from "./types";

export const IPC_CONTRACT_VERSION = 1;

export interface IpcBridge {
  appBootstrap(): Promise<BootstrapData>;
  diagnosticsGet(): Promise<DiagnosticsData>;
  settingsGet(): Promise<SettingValues>;
  libraryListRoots(): Promise<LibraryRoot[]>;
  providersList(): Promise<ProviderInfo[]>;
}

function realBridge(): IpcBridge {
  return {
    appBootstrap: () => invoke<BootstrapData>("app_bootstrap"),
    diagnosticsGet: () => invoke<DiagnosticsData>("diagnostics_get"),
    settingsGet: () => invoke<SettingValues>("settings_get"),
    libraryListRoots: () => invoke<LibraryRoot[]>("library_list_roots"),
    providersList: () => invoke<ProviderInfo[]>("providers_list"),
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
