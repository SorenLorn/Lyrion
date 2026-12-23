/**
 * Feature flags for the Folia-in-Lyrion integration (F1-B).
 *
 * Unsupported Electron/desktop features stay disabled until a later phase
 * implements their backend or explicitly approves the capability. The flags
 * do not hide upstream source or rewrite pages; they document and centralize
 * which capability groups are not exposed by the Lyrion facade yet.
 */
export const LYRION_FEATURE_FLAGS = {
  // F1-B supported read-only / desktop-shell subset
  playerStateRead: true,
  playerEventsSubscribe: true,
  libraryReadOnly: true,
  settingsRead: true,
  windowControls: true,

  // F3: adapter-driven transport and whole-queue replacement; queue editing
  // (add/remove/move/clear) remains unsupported until F5.
  playerTransport: true,
  playerQueueWrite: true,

  // Backend capabilities not available yet or intentionally out of scope.
  libraryScanWrite: false,
  libraryPlaylistWrite: false,
  lyricsRead: false,
  coverArtRead: false,
  settingsWrite: false,
  audioAnalysis: false,
  onlineProviders: false,
  navidrome: false,
  ai: false,
  hifi: false,
  automix: false,
  mods: false,
  remoteControl: false,
  stage: false,
  obs: false,
  wallpaper: false,
  videoExport: false,
  updates: false,
  nativeSystemMedia: false,
  tray: false,
  globalShortcuts: false,
  audioEffects: false,
  replayGain: false,
} as const;

export type LyrionFeatureFlag = keyof typeof LYRION_FEATURE_FLAGS;

export function isLyrionFeatureEnabled(flag: LyrionFeatureFlag): boolean {
  return LYRION_FEATURE_FLAGS[flag];
}
