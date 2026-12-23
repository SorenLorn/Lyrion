import { CAPABILITY_BY_ID, LYrionCapabilities } from "./capabilities";
import { AdapterError, isAdapterError, toAdapterError } from "./errors";
import type { AdapterBoundary, AdapterCapability } from "./types";

export { LYrionCapabilities, CAPABILITY_BY_ID } from "./capabilities";
export { AdapterError, isAdapterError, toAdapterError } from "./errors";
export { createLyrionClient, normalizeClientError, isTauriRuntime } from "./client";
export type { LyrionClient } from "./client";
export {
  createPlayerAdapter,
  mapPlaybackStatus,
  projectPlaybackState,
} from "./playerAdapter";
export type {
  FoliaPlayerProjection,
  FoliaPlayerState,
  PlayerAdapter,
  PlayerAdapterConnection,
  PlayerAdapterSnapshot,
} from "./playerAdapter";
export {
  createLibraryAdapter,
  mapTrackToFoliaSong,
  mapTrackPageToFoliaSongs,
} from "./libraryAdapter";
export type {
  FoliaSong,
  FoliaSongAlbum,
  FoliaSongArtist,
  LibraryAdapter,
} from "./libraryAdapter";
export {
  createSettingsAdapter,
  mapSettingsToFoliaCompat,
} from "./settingsAdapter";
export type { FoliaCompatSettings, SettingsAdapter } from "./settingsAdapter";
export {
  createElectronFacade,
  installLyrionElectronFacade,
} from "./electronFacade";
export type {
  ElectronFacade,
  ElectronFacadeOptions,
  ElectronPlatform,
  FacadeWindowApi,
  InstallFacadeOptions,
} from "./electronFacade";
export { getActiveLyrionFoliaBridge, installLyrionFoliaBridge } from "./foliaBoot";
export type { FoliaBridgeOptions, FoliaLyrionBridge } from "./foliaBoot";
export {
  LYRION_FEATURE_FLAGS,
  isLyrionFeatureEnabled,
} from "./featureFlags";
export type { LyrionFeatureFlag } from "./featureFlags";
export {
  PAPER_SHADER_DEFAULT_STYLE,
  PAPER_SHADER_STYLE_SELECTOR,
  installPaperShaderStyleMarker,
  readDocumentCspNonce,
} from "./paperShaderStyle";
export type { PaperShaderStyleResult } from "./paperShaderStyle";
export type {
  AdapterBoundary,
  AdapterCapability,
  AdapterCapabilityStatus,
  AdapterErrorShape,
} from "./types";

/**
 * F1-B adapter boundary. Capabilities marked `supported` have a read-only or
 * desktop-shell adapter entry; others still fail loudly instead of returning
 * fabricated data.
 */
export const lyrionAdapterBoundary: AdapterBoundary = {
  getCapability(id: string): AdapterCapability | undefined {
    return CAPABILITY_BY_ID.get(id);
  },
  listCapabilities(): readonly AdapterCapability[] {
    return LYrionCapabilities;
  },
  assertConnected(id: string): void {
    const capability = CAPABILITY_BY_ID.get(id);
    if (!capability) {
      throw new AdapterError(
        "ADAPTER_UNKNOWN_CAPABILITY",
        `Unknown Lyrion adapter capability: ${id}`,
        { details: { capabilityId: id } },
      );
    }
    if (capability.status === "unsupported") {
      throw new AdapterError(
        "ADAPTER_UNSUPPORTED",
        `Lyrion backend does not support capability: ${id}`,
        { details: { capabilityId: id, lyrionInterfaces: capability.lyrionInterfaces } },
      );
    }
    if (capability.status === "not-connected") {
      throw new AdapterError(
        "ADAPTER_NOT_CONNECTED",
        `Lyrion adapter is not connected yet for capability: ${id}`,
        { details: { capabilityId: id, lyrionInterfaces: capability.lyrionInterfaces } },
      );
    }
  },
};
