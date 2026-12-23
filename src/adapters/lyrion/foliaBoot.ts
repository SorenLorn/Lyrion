/**
 * Folia-side bootstrap for the Lyrion adapter (F1-B / F3).
 *
 * Runs only inside a Tauri runtime. In the plain static Folia build (F1-A) it
 * is a no-op, preserving the upstream browser fallback behavior. When active,
 * it installs the minimal Electron facade, starts the player adapter, and
 * leaves the Folia-side playback runtime (`lyrionPlaybackRuntime.ts`) to
 * mirror the adapter into Folia's view-model store and dispatch commands.
 */
import { ipc, type IpcBridge } from "../../lib/ipc";
import { createLyrionClient, type LyrionClient } from "./client";
import {
  installLyrionElectronFacade,
  type ElectronFacade,
  type InstallFacadeOptions,
} from "./electronFacade";
import { createLibraryAdapter, type LibraryAdapter } from "./libraryAdapter";
import { createPlayerAdapter, type PlayerAdapter } from "./playerAdapter";
import { installPaperShaderStyleMarker } from "./paperShaderStyle";
import { isTauriRuntime } from "./runtime";
import { createSettingsAdapter, type SettingsAdapter } from "./settingsAdapter";

export interface FoliaLyrionBridge {
  facade: ElectronFacade;
  client: LyrionClient;
  libraryAdapter: LibraryAdapter;
  playerAdapter: PlayerAdapter;
  settingsAdapter: SettingsAdapter;
  stop(): void;
}

let activeBridge: FoliaLyrionBridge | null = null;

export interface FoliaBridgeOptions extends InstallFacadeOptions {
  bridge?: IpcBridge;
}

export function installLyrionFoliaBridge(
  options: FoliaBridgeOptions = {},
): FoliaLyrionBridge | null {
  if (typeof window === "undefined") return null;
  if (options.force !== true && !isTauriRuntime(window)) return null;
  if (activeBridge) return activeBridge;

  const facade = installLyrionElectronFacade(options);
  if (!facade) return null;

  // F1-C.1: must run before any Paper Shaders mount is constructed so the
  // library finds the nonce-carrying marker instead of injecting its own
  // inline <style>, which the Tauri CSP refuses. Never let this break the
  // adapter bootstrap: on failure upstream behaviour stays in place.
  try {
    installPaperShaderStyleMarker();
  } catch (error: unknown) {
    console.warn("[Lyrion] Failed to install the Paper Shaders style marker", error);
  }

  const bridge = options.bridge ?? ipc;
  const client = createLyrionClient(bridge);
  const libraryAdapter = createLibraryAdapter(bridge);
  const playerAdapter = createPlayerAdapter(bridge);
  const settingsAdapter = createSettingsAdapter(bridge);
  const stopPlayer = playerAdapter.start();

  void client.getBootstrap().catch((error: unknown) => {
    console.warn("[Lyrion] app_bootstrap failed while starting Folia adapter", error);
  });

  const active: FoliaLyrionBridge = {
    facade,
    client,
    libraryAdapter,
    playerAdapter,
    settingsAdapter,
    stop() {
      stopPlayer();
      if (activeBridge === active) activeBridge = null;
    },
  };
  activeBridge = active;
  return active;
}

export function getActiveLyrionFoliaBridge(): FoliaLyrionBridge | null {
  return activeBridge;
}
