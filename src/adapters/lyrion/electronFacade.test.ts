import { afterEach, describe, expect, it, vi } from "vitest";
import { makeMockIpc, makeSettings } from "../../test/mockIpc";
import {
  createElectronFacade,
  installLyrionElectronFacade,
  type FacadeWindowApi,
} from "./electronFacade";
import type { WindowWithTauri } from "./runtime";

function createFakeWindowApi() {
  let fullscreen = false;
  let maximized = false;
  let resizeHandler: (() => void) | null = null;
  const api: FacadeWindowApi = {
    minimize: vi.fn(async () => {}),
    toggleMaximize: vi.fn(async () => {
      maximized = !maximized;
    }),
    isMaximized: vi.fn(async () => maximized),
    isFullscreen: vi.fn(async () => fullscreen),
    setFullscreen: vi.fn(async (value: boolean) => {
      fullscreen = value;
    }),
    close: vi.fn(async () => {}),
    onResized: vi.fn(async (handler: () => void) => {
      resizeHandler = handler;
      return () => {
        resizeHandler = null;
      };
    }),
  };
  return {
    api,
    triggerResize: () => resizeHandler?.(),
    hasResizeHandler: () => resizeHandler !== null,
  };
}

afterEach(() => {
  const target = window as WindowWithTauri;
  delete target.electron;
  delete target.__TAURI_INTERNALS__;
});

describe("Electron compatibility facade", () => {
  it("exposes only the supported desktop subset", () => {
    const facade = createElectronFacade({
      bridge: makeMockIpc(),
      windowApi: createFakeWindowApi().api,
      platform: "win32",
    });
    expect(facade.platform).toBe("win32");
    expect(typeof facade.minimizeWindow).toBe("function");
    expect(typeof facade.getSettings).toBe("function");
    expect(typeof facade.openExternalUrl).toBe("function");
    // Unsupported Electron APIs are intentionally absent, not fake no-ops.
    expect((facade as unknown as Record<string, unknown>).saveSettings).toBeUndefined();
    expect((facade as unknown as Record<string, unknown>).mods).toBeUndefined();
    expect((facade as unknown as Record<string, unknown>).systemMediaControls).toBeUndefined();
  });

  it("routes window controls through the injected Tauri window API", async () => {
    const fake = createFakeWindowApi();
    const facade = createElectronFacade({ bridge: makeMockIpc(), windowApi: fake.api });
    await facade.minimizeWindow();
    expect(fake.api.minimize).toHaveBeenCalledTimes(1);
    expect(await facade.isWindowMaximized()).toBe(false);
    await facade.toggleMaximizeWindow();
    expect(await facade.isWindowMaximized()).toBe(true);
    await facade.toggleFullscreenWindow();
    expect(await facade.isWindowFullscreen()).toBe(true);
    await facade.toggleFullscreenWindow();
    expect(await facade.isWindowFullscreen()).toBe(false);
    await facade.closeWindow();
    expect(fake.api.close).toHaveBeenCalledTimes(1);
    expect(await facade.hasNativeTrafficLights()).toBe(false);
  });

  it("notifies fullscreen change listeners and cleans up", async () => {
    const fake = createFakeWindowApi();
    const facade = createElectronFacade({ bridge: makeMockIpc(), windowApi: fake.api });
    const listener = vi.fn();
    const unsubscribe = facade.onWindowFullscreenChanged(listener);
    await Promise.resolve();
    expect(fake.hasResizeHandler()).toBe(true);
    await facade.toggleFullscreenWindow();
    fake.triggerResize();
    await Promise.resolve();
    await Promise.resolve();
    expect(listener).toHaveBeenCalledWith(true);
    unsubscribe();
    expect(fake.hasResizeHandler()).toBe(false);
  });

  it("reads and maps settings through settings_get", async () => {
    const settings = makeSettings();
    settings.audio.volume = 0.25;
    const bridge = makeMockIpc({ settings });
    const facade = createElectronFacade({ bridge, windowApi: createFakeWindowApi().api });
    await expect(facade.getSettings()).resolves.toMatchObject({
      PLAYBACK_VOLUME: 0.25,
      PLAYBACK_MUTED: false,
    });
    expect(bridge.calls).toContain("settings_get");
  });

  it("allows only http/https external URLs and rejects credentials", async () => {
    const openExternal = vi.fn();
    const facade = createElectronFacade({
      bridge: makeMockIpc(),
      windowApi: createFakeWindowApi().api,
      openExternal,
    });
    await facade.openExternalUrl("https://example.com/path");
    expect(openExternal).toHaveBeenCalledWith("https://example.com/path");
    for (const url of [
      "javascript:alert(1)",
      "file:///C:/Windows/System32/cmd.exe",
      "data:text/html,<script>alert(1)</script>",
      "not a url",
      "https://user:pass@example.com/",
    ]) {
      await expect(facade.openExternalUrl(url)).rejects.toMatchObject({
        code: "ADAPTER_INVALID_ARGUMENT",
      });
    }
    expect(openExternal).toHaveBeenCalledTimes(1);
  });

  it("surfaces opener failures instead of resolving silently", async () => {
    const facade = createElectronFacade({
      bridge: makeMockIpc(),
      windowApi: createFakeWindowApi().api,
      openExternal: vi.fn(async () => {
        throw new Error("opener rejected");
      }),
    });
    await expect(facade.openExternalUrl("https://example.com/x")).rejects.toMatchObject({
      code: "ADAPTER_UNSUPPORTED",
    });
  });

  it("installs only in a Tauri runtime unless explicitly forced", () => {
    const target = window as WindowWithTauri;
    expect(installLyrionElectronFacade({ bridge: makeMockIpc() })).toBeNull();
    expect(target.electron).toBeUndefined();

    target.__TAURI_INTERNALS__ = {};
    const installed = installLyrionElectronFacade({
      bridge: makeMockIpc(),
      windowApi: createFakeWindowApi().api,
      platform: "linux",
    });
    expect(installed).not.toBeNull();
    expect(target.electron).toBe(installed);
    expect(installed?.platform).toBe("linux");
  });
});
