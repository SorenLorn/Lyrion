/**
 * Lyrion ↔ Folia adapter boundary types (F1-A).
 *
 * This module deliberately defines contracts only. It does not call Tauri
 * commands, does not fake playback state, and does not create a second
 * authoritative player/library state source. Real IPC wiring belongs to F2+.
 */

export type AdapterCapabilityStatus =
  | "supported"
  | "not-connected"
  | "unsupported";

export interface AdapterCapability {
  readonly id: string;
  readonly status: AdapterCapabilityStatus;
  /** Existing Lyrion command/event names backing this capability, if any. */
  readonly lyrionInterfaces: readonly string[];
  /** Folia feature area that consumes this capability. */
  readonly foliaArea: string;
  readonly notes?: string;
}

export interface AdapterErrorShape {
  readonly code: string;
  readonly message: string;
  readonly retryable: boolean;
  readonly details?: Record<string, unknown>;
}

export interface AdapterBoundary {
  getCapability(id: string): AdapterCapability | undefined;
  listCapabilities(): readonly AdapterCapability[];
  /** Throws AdapterError instead of returning fabricated success/data. */
  assertConnected(id: string): void;
}
