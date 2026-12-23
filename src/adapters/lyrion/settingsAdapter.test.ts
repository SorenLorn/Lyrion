import { describe, expect, it } from "vitest";
import { makeMockIpc, makeSettings } from "../../test/mockIpc";
import { AdapterError } from "./errors";
import { createSettingsAdapter, mapSettingsToFoliaCompat } from "./settingsAdapter";

describe("settings adapter", () => {
  it("maps Lyrion core settings into the Folia-compatible read subset", () => {
    const settings = makeSettings();
    settings.audio = { volume: 0.65, muted: true, outputDeviceId: "dev-1" };
    settings.playback = { repeat: "one", shuffle: true, restoreQueueOnStartup: false };
    settings.appearance = { theme: "dark", reducedMotion: true };
    settings.lyrics = { style: "luminous", showTranslation: false, showRomanization: true };
    settings.library = { autoScanOnStartup: true };

    expect(mapSettingsToFoliaCompat(settings)).toEqual({
      PLAYBACK_VOLUME: 0.65,
      PLAYBACK_MUTED: true,
      PLAYBACK_REPEAT: "one",
      PLAYBACK_SHUFFLE: true,
      THEME: "dark",
      REDUCED_MOTION: true,
      LYRICS_STYLE: "luminous",
      LYRICS_SHOW_TRANSLATION: false,
      LYRICS_SHOW_ROMANIZATION: true,
      LIBRARY_AUTO_SCAN_ON_STARTUP: true,
    });
  });

  it("reads settings via settings_get", async () => {
    const bridge = makeMockIpc();
    const adapter = createSettingsAdapter(bridge);
    const core = await adapter.readCore();
    expect(core.audio.volume).toBe(1);
    expect(bridge.calls).toContain("settings_get");
    const compat = await adapter.readFoliaCompat();
    expect(compat.PLAYBACK_VOLUME).toBe(1);
    expect(bridge.calls.filter((call) => call === "settings_get")).toHaveLength(2);
  });

  it("rejects writes explicitly because settings_update does not exist", async () => {
    const adapter = createSettingsAdapter(makeMockIpc());
    await expect(adapter.writeSetting("PLAYBACK_VOLUME", 0.5)).rejects.toBeInstanceOf(AdapterError);
    await expect(adapter.writeSetting("PLAYBACK_VOLUME", 0.5)).rejects.toMatchObject({
      code: "ADAPTER_UNSUPPORTED",
    });
  });
});
