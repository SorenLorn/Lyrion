/**
 * Core settings adapter (F1-B).
 *
 * Lyrion currently exposes `settings_get` only. Reads map to a Folia-compatible
 * subset for the compat facade; writes are explicitly unsupported until a
 * `settings_update` command exists. UI-only Folia preferences keep their
 * existing localStorage fallback and are not treated as backend authority.
 */
import { ipc, type IpcBridge } from "../../lib/ipc";
import type { RepeatMode, SettingValues } from "../../lib/types";
import { AdapterError } from "./errors";

export interface FoliaCompatSettings {
  PLAYBACK_VOLUME: number;
  PLAYBACK_MUTED: boolean;
  PLAYBACK_REPEAT: RepeatMode;
  PLAYBACK_SHUFFLE: boolean;
  THEME: "system" | "light" | "dark";
  REDUCED_MOTION: boolean;
  LYRICS_STYLE: "classic" | "luminous" | "minimal";
  LYRICS_SHOW_TRANSLATION: boolean;
  LYRICS_SHOW_ROMANIZATION: boolean;
  LIBRARY_AUTO_SCAN_ON_STARTUP: boolean;
}

export interface SettingsAdapter {
  readCore(): Promise<SettingValues>;
  readFoliaCompat(): Promise<FoliaCompatSettings>;
  writeSetting(key: string, value: unknown): Promise<never>;
}

export function mapSettingsToFoliaCompat(settings: SettingValues): FoliaCompatSettings {
  return {
    PLAYBACK_VOLUME: settings.audio.volume,
    PLAYBACK_MUTED: settings.audio.muted,
    PLAYBACK_REPEAT: settings.playback.repeat,
    PLAYBACK_SHUFFLE: settings.playback.shuffle,
    THEME: settings.appearance.theme,
    REDUCED_MOTION: settings.appearance.reducedMotion,
    LYRICS_STYLE: settings.lyrics.style,
    LYRICS_SHOW_TRANSLATION: settings.lyrics.showTranslation,
    LYRICS_SHOW_ROMANIZATION: settings.lyrics.showRomanization,
    LIBRARY_AUTO_SCAN_ON_STARTUP: settings.library.autoScanOnStartup,
  };
}

export function createSettingsAdapter(bridge: IpcBridge = ipc): SettingsAdapter {
  return {
    readCore: () => bridge.settingsGet(),
    readFoliaCompat: async () => mapSettingsToFoliaCompat(await bridge.settingsGet()),
    writeSetting: async (key: string) => {
      throw new AdapterError(
        "ADAPTER_UNSUPPORTED",
        `Lyrion settings_update is not available; cannot persist setting "${key}" yet`,
        { details: { capabilityId: "settings.write", key } },
      );
    },
  };
}
