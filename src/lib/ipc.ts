/**
 * Single IPC boundary for Lyrion (M0 skeleton).
 *
 * No commands are registered in M0. All future frontend/backend communication
 * must go through this module; components must not import Tauri APIs directly.
 */
export const IPC_CONTRACT_VERSION = 1;
