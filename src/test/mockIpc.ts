import type { IpcBridge } from "../lib/ipc";
import type {
  BootstrapData,
  DiagnosticsData,
  LibraryRoot,
  ProviderInfo,
  SettingValues,
} from "../lib/types";

export function makeBootstrapData(overrides: Partial<BootstrapData> = {}): BootstrapData {
  return {
    apiVersion: 1,
    app: {
      name: "Lyrion",
      version: "0.1.0",
      tauriVersion: "2.13.1",
      os: "windows",
      arch: "x86_64",
    },
    settings: makeSettings(),
    librarySummary: {
      trackCount: 0,
      albumCount: 0,
      artistCount: 0,
      playlistCount: 0,
      missingCount: 0,
      rootCount: 0,
      lastScan: null,
      revision: 0,
    },
    player: {
      status: "idle",
      buffering: false,
      trackId: null,
      positionMs: 0,
      atUnixMs: 0,
      durationMs: null,
      epoch: 0,
      requestId: 0,
      revision: 0,
      volume: 1,
      muted: false,
      outputDevice: null,
      error: null,
    },
    queue: {
      revision: 0,
      currentIndex: null,
      items: [],
      context: null,
      repeat: "off",
      shuffle: false,
    },
    providers: [],
    activeScan: null,
    ...overrides,
  };
}

export function makeSettings(): SettingValues {
  return {
    audio: { volume: 1, muted: false, outputDeviceId: null },
    playback: { repeat: "off", shuffle: false, restoreQueueOnStartup: true },
    appearance: { theme: "system", reducedMotion: false },
    lyrics: { style: "classic", showTranslation: true, showRomanization: false },
    library: { autoScanOnStartup: false },
  };
}

export interface MockIpcState {
  bootstrap: BootstrapData;
  settings: SettingValues;
  roots: LibraryRoot[];
  providers: ProviderInfo[];
  diagnostics?: DiagnosticsData;
}

export function makeMockIpc(overrides: Partial<MockIpcState> = {}): IpcBridge & {
  calls: string[];
} {
  const state: MockIpcState = {
    bootstrap: overrides.bootstrap ?? makeBootstrapData(),
    settings: overrides.settings ?? makeSettings(),
    roots: overrides.roots ?? [],
    providers: overrides.providers ?? [],
    ...(overrides.diagnostics ? { diagnostics: overrides.diagnostics } : {}),
  };
  const calls: string[] = [];
  return {
    calls,
    appBootstrap: () => {
      calls.push("app_bootstrap");
      return Promise.resolve(state.bootstrap);
    },
    diagnosticsGet: () => {
      calls.push("diagnostics_get");
      if (!state.diagnostics) return Promise.reject({ code: "NOT_FOUND", message: "no diagnostics" });
      return Promise.resolve(state.diagnostics);
    },
    settingsGet: () => {
      calls.push("settings_get");
      return Promise.resolve(state.settings);
    },
    libraryListRoots: () => {
      calls.push("library_list_roots");
      return Promise.resolve(state.roots);
    },
    providersList: () => {
      calls.push("providers_list");
      return Promise.resolve(state.providers);
    },
  };
}
