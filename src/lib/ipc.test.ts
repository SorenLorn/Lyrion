import { afterEach, describe, expect, it } from "vitest";
import { ipc, normalizeApiError, resetIpcBridge, setIpcBridge } from "./ipc";
import { makeMockIpc } from "../test/mockIpc";

afterEach(() => {
  resetIpcBridge();
});

describe("ipc boundary", () => {
  it("routes calls through the injected bridge and restores real bridge", async () => {
    const mock = makeMockIpc();
    setIpcBridge(mock);
    const bootstrap = await ipc.appBootstrap();
    expect(bootstrap.apiVersion).toBe(1);
    expect((await ipc.settingsGet()).audio.volume).toBe(1);
    expect(await ipc.libraryListRoots()).toEqual([]);
    expect(await ipc.providersList()).toEqual([]);
    expect(mock.calls).toEqual([
      "app_bootstrap",
      "settings_get",
      "library_list_roots",
      "providers_list",
    ]);
    resetIpcBridge();
  });

  it("normalizes rejected errors into ApiError", () => {
    expect(normalizeApiError({ code: "VALIDATION", message: "bad", retryable: false })).toEqual({
      code: "VALIDATION",
      message: "bad",
      retryable: false,
    });
    expect(normalizeApiError("boom")).toEqual({
      code: "INTERNAL",
      message: "boom",
      retryable: false,
    });
    expect(normalizeApiError({ weird: true })).toEqual({
      code: "INTERNAL",
      message: "Unexpected error",
      retryable: false,
    });
  });
});
