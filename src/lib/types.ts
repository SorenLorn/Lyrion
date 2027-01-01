/**
 * TypeScript mirror of `TAURI_API_CONTRACT.md` (V0.1). Field names and enum
 * strings must stay in sync with the Rust DTOs in `lyrion-core`.
 * Manually maintained; no codegen dependency is introduced in M1.
 */

export type Id = string;
export type QueueItemId = string;

export type ApiErrorCode =
  | "VALIDATION"
  | "NOT_FOUND"
  | "CONFLICT"
  | "DB_ERROR"
  | "IO_ERROR"
  | "KEYRING_UNAVAILABLE"
  | "SCAN_IN_PROGRESS"
  | "SCAN_CANCELLED"
  | "PROVIDER_NOT_CONFIGURED"
  | "PROVIDER_AUTH_FAILED"
  | "PROVIDER_NETWORK"
  | "PROVIDER_TIMEOUT"
  | "PROVIDER_UNSUPPORTED"
  | "PROVIDER_RATE_LIMITED"
  | "PROVIDER_PREVIEW_ONLY"
  | "PROVIDER_REDIRECT_BLOCKED"
  | "AUDIO_SOURCE_NOT_FOUND"
  | "AUDIO_UNSUPPORTED_FORMAT"
  | "AUDIO_DECODE_FAILED"
  | "AUDIO_SEEK_UNSUPPORTED"
  | "AUDIO_DEVICE_UNAVAILABLE"
  | "AUDIO_DEVICE_LOST"
  | "AUDIO_STREAM_ERROR"
  | "AUDIO_UNDERRUN"
  | "AUDIO_NETWORK"
  | "AUDIO_HTTP_ERROR"
  | "AUDIO_CANCELLED"
  | "AUDIO_INTERNAL"
  | "CANCELLED"
  | "INTERNAL";

export interface ApiError {
  code: ApiErrorCode;
  message: string;
  retryable: boolean;
  details?: Record<string, unknown>;
}

export interface Page<T> {
  items: T[];
  offset: number;
  limit: number;
  hasMore: boolean;
  total?: number;
}

export interface PageQuery {
  offset?: number;
  limit?: number;
}

export type TrackAvailabilityFilter = TrackAvailability | "all";
export type TrackSort = "title" | "artist" | "album" | "added" | "year" | "duration";
export type AlbumSort = "title" | "artist" | "year" | "added";
export type ArtistSort = "name" | "added";

export interface TrackQuery extends PageQuery {
  q?: string;
  albumId?: Id;
  artistId?: Id;
  playlistId?: Id;
  providerId?: Id;
  availability?: TrackAvailabilityFilter;
  sort?: TrackSort;
}

export interface AlbumQuery extends PageQuery {
  q?: string;
  providerId?: Id;
  sort?: AlbumSort;
}

export interface ArtistQuery extends PageQuery {
  q?: string;
  providerId?: Id;
  sort?: ArtistSort;
}

export type TrackAvailability = "playable" | "unsupported" | "missing" | "unavailable";

export interface TrackSummary {
  id: Id;
  providerId: Id | null;
  title: string;
  artistDisplay: string;
  artists: string[];
  albumId: Id | null;
  albumTitle: string | null;
  trackNo: number | null;
  discNo: number | null;
  durationMs: number | null;
  year: number | null;
  format: string | null;
  coverKey: string | null;
  availability: TrackAvailability;
  availabilityReason: string | null;
  isLocal: boolean;
}

export interface TrackDetail extends TrackSummary {
  filePath: string | null;
  sampleRate: number | null;
  bitDepth: number | null;
  channels: number | null;
  bitrateKbps: number | null;
  fileSizeBytes: number | null;
  genre: string | null;
  hasLyrics: boolean;
  metadataOverriddenFields: string[];
}

export interface AlbumSummary {
  id: Id;
  providerId: Id | null;
  title: string;
  artistDisplay: string;
  releaseYear: number | null;
  trackCount: number;
  coverKey: string | null;
  isLocal: boolean;
}

export interface AlbumDetail extends AlbumSummary {
  genres: string[];
  durationMs: number | null;
}

export interface ArtistSummary {
  id: Id;
  providerId: Id | null;
  name: string;
  albumCount: number;
  trackCount: number;
  isLocal: boolean;
}

export interface ArtistDetail extends ArtistSummary {}

export interface PlaylistSummary {
  id: Id;
  providerId: Id | null;
  name: string;
  description: string | null;
  trackCount: number;
  durationMs: number | null;
  updatedAt: number;
  isLocal: boolean;
}

export interface PlaylistTrackItem {
  position: number;
  track: TrackSummary;
}

export interface PlaylistDetail extends PlaylistSummary {
  entriesPreview?: PlaylistTrackItem[];
}

export interface HistoryTrackSnapshot {
  title: string;
  artistDisplay: string | null;
  albumTitle: string | null;
}

export type HistoryContextKind =
  | "queue"
  | "album"
  | "artist"
  | "playlist"
  | "search"
  | "provider"
  | "single";

export interface HistoryContext {
  kind: HistoryContextKind;
  id: Id | null;
}

export interface HistoryEntry {
  id: string;
  trackId: Id | null;
  trackSnapshot: HistoryTrackSnapshot | null;
  providerId: Id | null;
  startedAt: number;
  endedAt: number | null;
  playedMs: number;
  completed: boolean;
  skipped: boolean;
  context: HistoryContext | null;
}

export type ProviderKind = "local" | "navidrome";
export type ProviderSeekCapability = "none" | "range" | "unknown";
export type ProviderStatus =
  | "disabled"
  | "configured"
  | "initializing"
  | "ready"
  | "auth-required"
  | "error"
  | "unavailable";

export interface ProviderCapabilities {
  browseLibrary: boolean;
  search: boolean;
  playlists: boolean;
  streamPlayback: boolean;
  seek: ProviderSeekCapability;
  lyrics: boolean;
  artwork: boolean;
}

export interface ProviderInfo {
  id: Id;
  kind: ProviderKind;
  name: string;
  enabled: boolean;
  removed: boolean;
  removedAt: number | null;
  baseUrl: string | null;
  username: string | null;
  hasStoredCredential: boolean;
  status: ProviderStatus;
  statusMessage: string | null;
  capabilities: ProviderCapabilities;
  lastErrorCode: ApiErrorCode | null;
}

export type LibraryRootScanStatus = "never" | "running" | "completed" | "failed" | "cancelled";

export interface LibraryRoot {
  id: Id;
  path: string;
  displayName: string;
  trackCount: number;
  status: "ok" | "unavailable";
  lastScanId: Id | null;
  lastScanStatus: LibraryRootScanStatus;
  lastCompleteScanAt: number | null;
  lastScanError: string | null;
  createdAt: number;
}

export type ScanMode = "full" | "incremental";
export type ScanStatus = "queued" | "running" | "completed" | "failed" | "cancelled";
export type ScanPhase = "traverse" | "parse" | "persist" | "finalize" | null;
export type ScanRootStatus = "pending" | "running" | "completed" | "failed" | "cancelled";

export interface ScanRootResult {
  rootId: Id;
  status: ScanRootStatus;
  discovered: number;
  processed: number;
  added: number;
  updated: number;
  moved: number;
  missingMarked: number;
  skipped: number;
  errors: number;
  errorMessage: string | null;
}

export interface ScanInfo {
  id: Id;
  rootIds: Id[];
  mode: ScanMode;
  status: ScanStatus;
  phase: ScanPhase;
  startedAt: number | null;
  finishedAt: number | null;
  discovered: number;
  processed: number;
  added: number;
  updated: number;
  moved: number;
  missingMarked: number;
  skipped: number;
  errors: number;
  errorMessage: string | null;
  currentPathHint: string | null;
  rootResults: ScanRootResult[];
}

/** High-frequency scan progress payload from `scan:progress` (F4-D). */
export interface ScanProgressEvent {
  scanId: Id;
  status: ScanStatus;
  phase: ScanPhase;
  rootId: Id | null;
  rootIndex: number;
  rootCount: number;
  discovered: number;
  processed: number;
  currentPathHint: string | null;
  atUnixMs: number;
}

export type PlaybackStatus =
  | "idle"
  | "loading"
  | "ready"
  | "playing"
  | "paused"
  | "seeking"
  | "ended"
  | "stopped"
  | "error";

export interface OutputDevice {
  id: string | null;
  name: string;
}

export interface PlaybackStateSnapshot {
  status: PlaybackStatus;
  buffering: boolean;
  trackId: Id | null;
  positionMs: number;
  atUnixMs: number;
  durationMs: number | null;
  epoch: number;
  requestId: number | null;
  revision: number;
  errorRevision: number | null;
  volume: number;
  muted: boolean;
  outputDevice: OutputDevice | null;
  error: ApiError | null;
}

export type RepeatMode = "off" | "all" | "one";

export interface QueueContext {
  type: "library" | "album" | "artist" | "playlist" | "search" | "provider" | "single";
  id?: Id;
}

export interface QueueSnapshot {
  revision: number;
  currentIndex: number | null;
  itemIds: QueueItemId[];
  items: TrackSummary[];
  context: QueueContext | null;
  repeat: RepeatMode;
  shuffle: boolean;
}

export interface PlayerStateView {
  playback: PlaybackStateSnapshot;
  queue: QueueSnapshot;
}

export interface PlayerProgress {
  trackId: Id | null;
  positionMs: number;
  durationMs: number | null;
  atUnixMs: number;
  epoch: number;
  revision: number;
  requestId: number | null;
}

export interface PlayerTrackEnded {
  trackId: Id | null;
  epoch: number;
  revision: number;
  requestId: number | null;
  atUnixMs: number;
}

export interface PlayerErrorEvent {
  code: ApiErrorCode;
  message: string;
  retryable: boolean;
  details: Record<string, unknown> | null;
  trackId: Id | null;
  epoch: number;
  revision: number;
  requestId: number | null;
  atUnixMs: number;
}

export interface PlayerDeviceEvent {
  deviceId: string | null;
  name: string;
  epoch: number;
  revision: number;
  requestId: number | null;
  atUnixMs: number;
}

export interface PlayerUnderrunEvent {
  countDelta: number;
  epoch: number;
  revision: number;
  requestId: number | null;
  atUnixMs: number;
}

export interface SettingValues {
  audio: { volume: number; muted: boolean; outputDeviceId: string | null };
  playback: { repeat: RepeatMode; shuffle: boolean; restoreQueueOnStartup: boolean };
  appearance: { theme: "system" | "light" | "dark"; reducedMotion: boolean };
  lyrics: { style: "classic" | "luminous" | "minimal"; showTranslation: boolean; showRomanization: boolean };
  library: { autoScanOnStartup: boolean };
}

export interface AppInfo {
  name: string;
  version: string;
  tauriVersion: string;
  os: string;
  arch: string;
}

export interface LibrarySummary {
  trackCount: number;
  albumCount: number;
  artistCount: number;
  playlistCount: number;
  missingCount: number;
  rootCount: number;
  lastScan: ScanInfo | null;
  revision: number;
}

export interface BootstrapData {
  apiVersion: number;
  app: AppInfo;
  settings: SettingValues;
  librarySummary: LibrarySummary;
  player: PlaybackStateSnapshot;
  queue: QueueSnapshot;
  providers: ProviderInfo[];
  activeScan: ScanInfo | null;
}

export interface DiagnosticsData {
  app: AppInfo;
  db: { schemaVersion: number; pathHint: string; sizeBytes: number | null };
  logDir: string;
  audio: { status: string; deviceId: string | null; deviceName: string | null; underrunCount: number };
  scan: { active: ScanInfo | null; last: ScanInfo | null };
  providers: Array<
    Pick<ProviderInfo, "id" | "kind" | "name" | "enabled" | "removed" | "status" | "statusMessage" | "lastErrorCode">
  >;
}

/** A single timed lyric line, mirroring the Rust `LyricLine` DTO. */
export interface LyricLine {
  timeMs: number;
  text: string;
}

/** Lyric metadata carried by LRC header tags, mirroring `LyricMeta`. */
export interface LyricMeta {
  title: string | null;
  artist: string | null;
  album: string | null;
  author: string | null;
  offsetMs: number;
}

/** A parsed lyric timeline, mirroring the Rust `LyricTimeline` DTO. */
export interface LyricsTimeline {
  meta: LyricMeta;
  lines: LyricLine[];
}

/** Lyrics parse format: `lrc` (timed) or `plain` (untimelined). */
export type LyricsFormat = "lrc" | "plain";

/** Bodian online provider DTOs (mirror `lyrion-providers::bodian`). */
export interface BodianNamedRef {
  id: string;
  name: string;
  ref?: boolean;
}

export interface BodianAlbumRef extends BodianNamedRef {
  coverUrl?: string;
}

export interface BodianSong {
  id: string;
  title: string;
  artists: BodianNamedRef[];
  album?: BodianAlbumRef;
  durationMs?: number;
  coverUrl?: string;
  data?: Record<string, unknown>;
}

export interface BodianCollection {
  id: string;
  type: string;
  name: string;
  coverUrl?: string;
  description?: string;
  trackCount?: number;
  isOwned?: boolean;
  isLiked?: boolean;
  data?: Record<string, unknown>;
}

export interface BodianPage<T> {
  items: T[];
  total?: number;
  hasMore: boolean;
  nextOffset: number;
}

export interface BodianUser {
  id: string;
  nickname: string;
  avatarUrl?: string;
}

export interface BodianLoginState {
  state: "waiting" | "scanned" | "confirmed" | "expired";
  message?: string;
}

export interface BodianAudioSource {
  url: string;
  quality: string;
  preview?: boolean;
  clipStartMs?: number;
}

/** KuGou online provider DTOs (mirror `lyrion-providers::kugou`). */
export interface KugouNamedRef {
  id: string;
  name: string;
}

export interface KugouAlbumRef extends KugouNamedRef {
  coverUrl?: string;
}

export interface KugouSong {
  /** `album_audio_id`: the canonical media id used in track ids. */
  id: string;
  /** Song file hash needed for audio URL resolution. */
  hash: string;
  title: string;
  artists: KugouNamedRef[];
  album?: KugouAlbumRef;
  durationMs?: number;
  coverUrl?: string;
  data?: Record<string, unknown>;
}

export interface KugouCollection {
  id: string;
  /** `playlist` (KuGou only exposes playlists at the account level). */
  kind: string;
  name: string;
  coverUrl?: string;
  description?: string;
  trackCount?: number;
  isOwned?: boolean;
  isLiked?: boolean;
  data?: Record<string, unknown>;
}

export interface KugouPage<T> {
  items: T[];
  total?: number;
  hasMore: boolean;
  nextOffset: number;
}

export interface KugouUser {
  id: string;
  nickname: string;
  avatarUrl?: string;
}

export interface KugouLoginState {
  state: "waiting" | "scanned" | "confirmed" | "expired";
  message?: string;
}

export interface KugouAudioSource {
  url: string;
  quality: string;
  preview?: boolean;
}

/** NetEase Cloud Music (网易云音乐) online provider DTOs (mirror `lyrion-providers::netease`). */
export interface NeteaseNamedRef {
  id: string;
  name: string;
}

export interface NeteaseAlbumRef extends NeteaseNamedRef {
  coverUrl?: string;
}

export interface NeteaseSong {
  /** Numeric NetEase song id as a string. */
  id: string;
  title: string;
  artists: NeteaseNamedRef[];
  album?: NeteaseAlbumRef;
  durationMs?: number;
  coverUrl?: string;
  data?: Record<string, unknown>;
}

export interface NeteaseCollection {
  id: string;
  kind: string;
  name: string;
  coverUrl?: string;
  description?: string;
  trackCount?: number;
  isOwned?: boolean;
  isLiked?: boolean;
  data?: Record<string, unknown>;
}

export interface NeteasePage<T> {
  items: T[];
  total?: number;
  hasMore: boolean;
  nextOffset: number;
}

export interface NeteaseUser {
  id: string;
  nickname: string;
  avatarUrl?: string;
}

export interface NeteaseLoginState {
  state: "waiting" | "scanned" | "confirmed" | "expired";
  message?: string;
}

export interface NeteaseAudioSource {
  url: string;
  quality: string;
  preview?: boolean;
  clipStartMs?: number;
}

/** QQ Music online provider DTOs (mirror `lyrion-providers::qq`). */
export interface QqNamedRef {
  id: string;
  name: string;
}

export interface QqAlbumRef extends QqNamedRef {
  coverUrl?: string;
}

export interface QqSong {
  /** Song mid: the canonical QQ media id used in track ids. */
  id: string;
  /** `file.media_mid` used to build vkey filenames. */
  mediaMid?: string;
  title: string;
  artists: QqNamedRef[];
  album?: QqAlbumRef;
  durationMs?: number;
  coverUrl?: string;
  data?: Record<string, unknown>;
}

export interface QqCollection {
  id: string;
  kind: string;
  name: string;
  coverUrl?: string;
  description?: string;
  trackCount?: number;
  isOwned?: boolean;
  data?: Record<string, unknown>;
}

export interface QqPage<T> {
  items: T[];
  total?: number;
  hasMore: boolean;
  nextOffset: number;
}

export interface QqUser {
  id: string;
  nickname: string;
  avatarUrl?: string;
}

export interface QqLoginState {
  state: "waiting" | "scanned" | "confirmed" | "expired";
  message?: string;
}

export interface QqAudioSource {
  url: string;
  quality: string;
  preview?: boolean;
}

/** Online provider lyric DTOs (mirror the `*_lyric` IPC commands). */
export interface BodianLyric {
  /** Line-timed LRC text (word-timing tags stripped). */
  mainText: string;
  /** Word-timed `awlrc` text when the source carries `<kuwo>` timing pairs. */
  wordByWordText?: string;
}

export interface KugouLyric {
  /** `krc` (word-timed, decoded) or `lrc` (plain lines). */
  format: string;
  text: string;
}

export interface NeteaseLyric {
  mainText?: string;
  translationText?: string;
  romanizationText?: string;
  pureMusic?: boolean;
}

export interface QqLyric {
  /** `qrc` (word-timed) or `lrc` (line-timed). */
  format: string;
  text: string;
  translationText?: string;
  romanizationText?: string;
}
