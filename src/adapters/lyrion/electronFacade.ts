/**
 * Minimal `window.electron` compatibility facade for Folia (F1-B).
 *
 * Only the supported desktop-shell subset is exposed. Unsupported Electron
 * methods (tray, tray/global shortcuts, mods, updates, remote/Stage/OBS,
 * wallpaper, AI, HiFi, audio cache, etc.) are intentionally absent so Folia's
 * existing optional-chaining paths degrade instead of calling a fake bridge.
 * No Node/fs/SQLite/audio-device APIs are exposed here.
 */
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ipc, type IpcBridge } from "../../lib/ipc";
import { AdapterError } from "./errors";
import { isTauriRuntime, type WindowWithTauri } from "./runtime";
import { createSettingsAdapter, type FoliaCompatSettings } from "./settingsAdapter";

export interface FacadeWindowApi {
  minimize(): Promise<void>;
  toggleMaximize(): Promise<void>;
  isMaximized(): Promise<boolean>;
  isFullscreen(): Promise<boolean>;
  setFullscreen(fullscreen: boolean): Promise<void>;
  close(): Promise<void>;
  onResized(handler: () => void): Promise<() => void>;
}

export type ElectronPlatform = "win32" | "darwin" | "linux";

export interface ElectronFacade {
  readonly platform: ElectronPlatform;
  minimizeWindow(): Promise<void>;
  toggleMaximizeWindow(): Promise<void>;
  toggleFullscreenWindow(): Promise<void>;
  closeWindow(): Promise<void>;
  isWindowMaximized(): Promise<boolean>;
  isWindowFullscreen(): Promise<boolean>;
  onWindowFullscreenChanged(listener: (fullscreen: boolean) => void): () => void;
  hasNativeTrafficLights(): Promise<boolean>;
  getSettings(): Promise<FoliaCompatSettings>;
  openExternalUrl(url: string): Promise<void>;
}

export interface ElectronFacadeOptions {
  bridge?: IpcBridge;
  windowApi?: FacadeWindowApi | null;
  platform?: ElectronPlatform;
  openExternal?: (url: string) => void | Promise<void>;
}

export interface InstallFacadeOptions extends ElectronFacadeOptions {
  /** Test-only: allow installing outside a Tauri webview. */
  force?: boolean;
}

function detectPlatform(target: Window | undefined): ElectronPlatform {
  const source =
    (target?.navigator?.platform ?? "") + " " + (target?.navigator?.userAgent ?? "");
  const lower = source.toLowerCase();
  if (lower.includes("mac")) return "darwin";
  if (lower.includes("win")) return "win32";
  return "linux";
}

function createTauriWindowApi(): FacadeWindowApi | null {
  if (!isTauriRuntime()) return null;
  try {
    const win = getCurrentWindow();
    return {
      minimize: () => win.minimize(),
      toggleMaximize: () => win.toggleMaximize(),
      isMaximized: () => win.isMaximized(),
      isFullscreen: () => win.isFullscreen(),
      setFullscreen: (fullscreen) => win.setFullscreen(fullscreen),
      close: () => win.close(),
      onResized: (handler) => win.onResized(() => handler()),
    };
  } catch (error) {
    console.warn("[Lyrion] Tauri window API is unavailable", error);
    return null;
  }
}

function validateExternalUrl(rawUrl: string): string {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    throw new AdapterError("ADAPTER_INVALID_ARGUMENT", `Invalid external URL: ${rawUrl}`, {
      details: { url: rawUrl },
    });
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new AdapterError(
      "ADAPTER_INVALID_ARGUMENT",
      `External URL protocol "${parsed.protocol}" is not allowed`,
      { details: { url: rawUrl, protocol: parsed.protocol } },
    );
  }
  if (parsed.username || parsed.password) {
    throw new AdapterError(
      "ADAPTER_INVALID_ARGUMENT",
      "External URL must not carry embedded credentials",
      { details: { url: rawUrl } },
    );
  }
  return parsed.toString();
}

async function defaultOpenExternal(url: string): Promise<void> {
  if (!isTauriRuntime()) {
    if (typeof window === "undefined" || typeof window.open !== "function") {
      throw new AdapterError("ADAPTER_UNSUPPORTED", "No external URL opener is available");
    }
    // Plain browser build only; inside Tauri the opener plugin is authoritative.
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  // F1-C.1: hand the URL to the system default browser through the official
  // opener plugin. The command resolves only after the OS accepted the URL.
  const { openUrl } = await import("@tauri-apps/plugin-opener");
  await openUrl(url);
}

export function createElectronFacade(options: ElectronFacadeOptions = {}): ElectronFacade {
  const bridge = options.bridge ?? ipc;
  const settingsAdapter = createSettingsAdapter(bridge);
  const windowApi = options.windowApi === undefined ? createTauriWindowApi() : options.windowApi;
  const platform =
    options.platform ?? detectPlatform(typeof window === "undefined" ? undefined : window);

  const requireWindow = (): FacadeWindowApi => {
    if (!windowApi) {
      throw new AdapterError(
        "ADAPTER_UNSUPPORTED",
        "Tauri window API is not available in this runtime",
        { details: { capabilityId: "window.controls" } },
      );
    }
    return windowApi;
  };

  const openExternal = options.openExternal ?? defaultOpenExternal;

  return {
    platform,
    minimizeWindow: async () => requireWindow().minimize(),
    toggleMaximizeWindow: async () => requireWindow().toggleMaximize(),
    toggleFullscreenWindow: async () => {
      const win = requireWindow();
      const fullscreen = await win.isFullscreen();
      await win.setFullscreen(!fullscreen);
    },
    closeWindow: async () => requireWindow().close(),
    isWindowMaximized: async () => requireWindow().isMaximized(),
    isWindowFullscreen: async () => requireWindow().isFullscreen(),
    onWindowFullscreenChanged: (listener) => {
      if (!windowApi) return () => {};
      let disposed = false;
      let unlisten: (() => void) | null = null;
      void windowApi
        .onResized(() => {
          if (disposed) return;
          void windowApi
            .isFullscreen()
            .then((fullscreen) => {
              if (!disposed) listener(fullscreen);
            })
            .catch((error: unknown) => {
              console.warn("[Lyrion] Failed to read fullscreen state", error);
            });
        })
        .then((stop) => {
          if (disposed) stop();
          else unlisten = stop;
        })
        .catch((error: unknown) => {
          console.warn("[Lyrion] Failed to subscribe to window resize", error);
        });
      return () => {
        disposed = true;
        const stop = unlisten;
        unlisten = null;
        stop?.();
      };
    },
    hasNativeTrafficLights: async () => false,
    getSettings: () => settingsAdapter.readFoliaCompat(),
    openExternalUrl: async (url) => {
      const safeUrl = validateExternalUrl(url);
      try {
        await openExternal(safeUrl);
      } catch (error: unknown) {
        // Never resolve silently when the OS refused the URL.
        throw new AdapterError(
          "ADAPTER_UNSUPPORTED",
          `Failed to open external URL in the system browser: ${
            error instanceof Error ? error.message : String(error)
          }`,
          { details: { url: safeUrl } },
        );
      }
    },
  };
}

export function installLyrionElectronFacade(
  options: InstallFacadeOptions = {},
): ElectronFacade | null {
  if (typeof window === "undefined") return null;
  const target = window as WindowWithTauri;
  const allowed = options.force === true || isTauriRuntime(window);
  if (!allowed) return null;
  if (!options.force && target.electron) {
    return target.electron as unknown as ElectronFacade;
  }
  const facade = createElectronFacade(options);
  target.electron = facade as unknown as NonNullable<WindowWithTauri["electron"]>;
  return facade;
}
