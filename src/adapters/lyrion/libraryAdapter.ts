/**
 * Read-only library adapter for Folia (F1-B / F4-A).
 *
 * Maps Lyrion read queries to Folia-compatible song and local-song
 * projections without creating a second library store. Rust / SQLite remains
 * the only library authority: Folia never reads IndexedDB or the file system
 * for library data once the Lyrion runtime is installed.
 */
import {
  ipc,
  type IpcBridge,
  type ScanEventHandlers,
  type ScanUnsubscribe,
} from "../../lib/ipc";
import type {
  AlbumDetail,
  AlbumQuery,
  AlbumSummary,
  ArtistDetail,
  ArtistQuery,
  ArtistSummary,
  HistoryEntry,
  Id,
  LibraryRoot,
  Page,
  PageQuery,
  PlaylistDetail,
  PlaylistSummary,
  PlaylistTrackItem,
  ProviderInfo,
  ScanInfo,
  ScanMode,
  TrackDetail,
  TrackQuery,
  TrackSummary,
} from "../../lib/types";
import { normalizeClientError } from "./client";

export interface FoliaSongArtist {
  id: string;
  name: string;
}

export interface FoliaSongAlbum {
  id: string;
  name: string;
}

/** Structural subset of Folia's `SongResult` needed by read-only projections. */
export interface FoliaSong {
  id: string;
  name: string;
  artists: FoliaSongArtist[];
  album: FoliaSongAlbum;
  durationMs: number;
  sourceRef: { kind: "local"; mediaId: string };
}

/**
 * Structural subset of Folia's `LocalSong` used by the upstream local-library
 * UI (home groups, GridView rows, LocalTab). Optional fields Folia's browser
 * importer fills from the file system are intentionally left empty rather than
 * invented: `TrackSummary` does not carry a file name/path/size.
 */
export interface FoliaLocalSong {
  id: string;
  fileName: string;
  filePath: string;
  duration: number;
  fileSize: number;
  mimeType: string;
  addedAt: number;
  title: string;
  titleOrigin: "import";
  importedMetadata: {
    title: string;
    titleSource: "embedded";
    artistNames: string[];
    artistSource: "embedded";
    albumName?: string;
  };
  trackNumber?: number;
  discNumber?: number;
}

/** Structural projection of Rust `AlbumSummary` / `AlbumDetail` for Folia. */
export interface FoliaAlbum {
  id: string;
  providerId: string | null;
  title: string;
  artistDisplay: string;
  releaseYear: number | null;
  trackCount: number;
  coverKey: string | null;
  isLocal: boolean;
  genres: string[];
  durationMs: number | null;
}

/** Structural projection of Rust `ArtistSummary` / `ArtistDetail` for Folia. */
export interface FoliaArtist {
  id: string;
  providerId: string | null;
  name: string;
  albumCount: number;
  trackCount: number;
  isLocal: boolean;
}

export interface TrackCollectionResult {
  items: TrackSummary[];
  total?: number;
  hasMore: boolean;
  pagesLoaded: number;
  truncated: boolean;
}

export interface AlbumCollectionResult {
  items: AlbumSummary[];
  total?: number;
  hasMore: boolean;
  pagesLoaded: number;
  truncated: boolean;
}

export interface ArtistCollectionResult {
  items: ArtistSummary[];
  total?: number;
  hasMore: boolean;
  pagesLoaded: number;
  truncated: boolean;
}

export interface ListAllTracksOptions {
  /** Rows requested per page (clamped to 1..200). Defaults to the query limit or 100. */
  pageSize?: number;
  /** Hard cap on the number of pages requested. Defaults to 100. */
  maxPages?: number;
}

export interface LibraryAdapter {
  listRoots(): Promise<LibraryRoot[]>;
  addRoot(path: string): Promise<LibraryRoot>;
  removeRoot(rootId: Id): Promise<void>;
  startScan(rootIds?: Id[] | null, mode?: ScanMode | null): Promise<ScanInfo>;
  cancelScan(scanId: Id): Promise<void>;
  getScan(scanId: Id): Promise<ScanInfo | null>;
  latestScan(): Promise<ScanInfo | null>;
  subscribeScanEvents(handlers: ScanEventHandlers): Promise<ScanUnsubscribe>;
  listProviders(): Promise<ProviderInfo[]>;
  listTracks(query: TrackQuery): Promise<Page<TrackSummary>>;
  /**
   * Fetches every page of `library_list_tracks` for the given query, advancing
   * `offset` by the number of rows the backend returned and stopping on
   * `hasMore === false`, an empty page, or the `maxPages` guard.
   */
  listAllTracks(query?: TrackQuery, options?: ListAllTracksOptions): Promise<TrackCollectionResult>;
  listFoliaSongs(query: TrackQuery): Promise<Page<FoliaSong>>;
  listAllAlbums(query?: AlbumQuery, options?: ListAllTracksOptions): Promise<AlbumCollectionResult>;
  listAllArtists(query?: ArtistQuery, options?: ListAllTracksOptions): Promise<ArtistCollectionResult>;
  getTrack(id: Id): Promise<TrackDetail>;
  listAlbums(query: AlbumQuery): Promise<Page<AlbumSummary>>;
  getAlbum(id: Id): Promise<AlbumDetail>;
  listArtists(query: ArtistQuery): Promise<Page<ArtistSummary>>;
  getArtist(id: Id): Promise<ArtistDetail>;
  getAlbumTracks(albumId: Id, offset?: number, limit?: number): Promise<Page<TrackSummary>>;
  getAllAlbumTracks(albumId: Id, options?: ListAllTracksOptions): Promise<TrackCollectionResult>;
  getArtistTracks(artistId: Id, offset?: number, limit?: number): Promise<Page<TrackSummary>>;
  getAllArtistTracks(artistId: Id, options?: ListAllTracksOptions): Promise<TrackCollectionResult>;
  listPlaylists(): Promise<PlaylistSummary[]>;
  getPlaylist(id: Id): Promise<PlaylistDetail>;
  getPlaylistTracks(playlistId: Id, offset?: number, limit?: number): Promise<Page<PlaylistTrackItem>>;
  getHistory(query?: PageQuery): Promise<Page<HistoryEntry>>;
}

/** Query used for Folia's local library view: real local provider tracks, playable only. */
export const LYRION_LOCAL_TRACK_QUERY: TrackQuery = {
  providerId: "local",
  availability: "playable",
  sort: "title",
  limit: 200,
};

/** Query used for Folia's local albums overview: real local provider albums. */
export const LYRION_LOCAL_ALBUM_QUERY: AlbumQuery = {
  providerId: "local",
  sort: "title",
  limit: 200,
};

/** Query used for Folia's local artists overview: real local provider artists. */
export const LYRION_LOCAL_ARTIST_QUERY: ArtistQuery = {
  providerId: "local",
  sort: "name",
  limit: 200,
};

const MAX_PAGE_LIMIT = 200;
const DEFAULT_PAGE_LIMIT = 100;
const DEFAULT_MAX_PAGES = 100;

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function asFiniteNonNegative(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : null;
}

function asPositiveInteger(value: unknown): number | undefined {
  return typeof value === "number" && Number.isInteger(value) && value > 0 ? value : undefined;
}

function asNonNegativeInteger(value: unknown): number {
  const numeric = asFiniteNonNegative(value);
  return numeric === null ? 0 : Math.trunc(numeric);
}

function normalizeArtistNames(track: TrackSummary | null | undefined): string[] {
  const names = Array.isArray(track?.artists)
    ? track.artists.filter((name): name is string => isNonEmptyString(name))
    : [];
  if (names.length > 0) return names;
  return isNonEmptyString(track?.artistDisplay) ? [track.artistDisplay] : [];
}

function normalizeTrackTitle(track: TrackSummary | null | undefined): string {
  return typeof track?.title === "string" ? track.title : "";
}

function clampInteger(value: unknown, min: number, max: number, fallback: number): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, Math.trunc(value)));
}

/**
 * Invalid page payloads are surfaced as an error instead of being turned into
 * an empty library (which would silently hide a backend contract failure).
 */
function invalidPageError(message: string): never {
  throw {
    code: "INTERNAL",
    message,
    retryable: false,
  };
}

interface SanitizedPage<T> {
  page: Page<T>;
  /** Number of rows the backend returned, before dropping rows with an unusable id. */
  rawCount: number;
}

function sanitizeEntityPage<T extends { id?: unknown }>(
  raw: Page<T> | null | undefined,
  requestedOffset: number,
  requestedLimit: number,
  invalidMessage: string,
): SanitizedPage<T> {
  if (!raw || typeof raw !== "object" || !Array.isArray(raw.items)) {
    invalidPageError(invalidMessage);
  }
  const rawItems = raw.items;
  const items = rawItems.filter((row): row is T => {
    if (!row || typeof row !== "object") return false;
    const id = (row as { id?: unknown }).id;
    return typeof id === "string" && id.trim().length > 0;
  });
  const offset = asFiniteNonNegative(raw.offset) ?? requestedOffset;
  const limit = asFiniteNonNegative(raw.limit) ?? requestedLimit;
  const total = asFiniteNonNegative(raw.total);
  const hasMore =
    typeof raw.hasMore === "boolean" ? raw.hasMore : items.length >= requestedLimit;
  return {
    page: {
      items,
      offset,
      limit,
      hasMore,
      ...(total !== null ? { total } : {}),
    },
    rawCount: rawItems.length,
  };
}

function sanitizeTrackPage(
  raw: Page<TrackSummary> | null | undefined,
  requestedOffset: number,
  requestedLimit: number,
): SanitizedPage<TrackSummary> {
  return sanitizeEntityPage(raw, requestedOffset, requestedLimit, "Invalid library_list_tracks response");
}

export function mapTrackToFoliaSong(track: TrackSummary): FoliaSong {
  const id = typeof track?.id === "string" ? track.id : "";
  const artistNames = normalizeArtistNames(track);
  // TrackSummary carries artist names only (no artist ids). Keep the names for
  // display but leave the id empty so Folia never treats a name-derived key as
  // a real artist entity id. Real ids are loaded from library_get_artist.
  const artists: FoliaSongArtist[] = artistNames.map((name) => ({
    id: "",
    name,
  }));
  const albumTitle = typeof track?.albumTitle === "string" ? track.albumTitle : null;
  const albumId = isNonEmptyString(track?.albumId) ? track.albumId : null;
  const durationMs = asFiniteNonNegative(track?.durationMs) ?? 0;
  return {
    id,
    name: normalizeTrackTitle(track),
    artists,
    album: {
      // Only the real Rust album id is used as an entity id; no title-based
      // placeholder is invented when the track has no album.
      id: albumId ?? "",
      name: albumTitle ?? "",
    },
    durationMs,
    sourceRef: { kind: "local", mediaId: id },
  };
}

export function mapTrackPageToFoliaSongs(page: Page<TrackSummary>): Page<FoliaSong> {
  const items = Array.isArray(page?.items) ? page.items : [];
  const songs = items
    .map(mapTrackToFoliaSong)
    .filter((song) => song.id.trim().length > 0);
  const total = asFiniteNonNegative(page?.total);
  return {
    items: songs,
    offset: asFiniteNonNegative(page?.offset) ?? 0,
    limit: asFiniteNonNegative(page?.limit) ?? items.length,
    hasMore: Boolean(page?.hasMore),
    ...(total !== null ? { total } : {}),
  };
}

/**
 * Maps a Rust `TrackSummary` to the local-song record Folia's original local
 * library UI expects. The Rust track id is preserved as both `id` and the
 * playback media id (through `buildUnifiedLocalSong`). Rows without an id are
 * rejected instead of being given a fabricated one.
 */
export function mapTrackToFoliaLocalSong(track: TrackSummary): FoliaLocalSong | null {
  if (!track || typeof track.id !== "string" || track.id.trim().length === 0) {
    return null;
  }
  const title = normalizeTrackTitle(track);
  const artistNames = normalizeArtistNames(track);
  const albumName = isNonEmptyString(track.albumTitle) ? track.albumTitle : undefined;
  const duration = asFiniteNonNegative(track.durationMs) ?? 0;
  const trackNumber = asPositiveInteger(track.trackNo);
  const discNumber = asPositiveInteger(track.discNo);
  return {
    id: track.id,
    fileName: "",
    filePath: "",
    duration,
    fileSize: 0,
    mimeType: "",
    addedAt: 0,
    title,
    titleOrigin: "import",
    importedMetadata: {
      title,
      titleSource: "embedded",
      artistNames,
      artistSource: "embedded",
      ...(albumName !== undefined ? { albumName } : {}),
    },
    ...(trackNumber !== undefined ? { trackNumber } : {}),
    ...(discNumber !== undefined ? { discNumber } : {}),
  };
}

/** Maps a page of Rust tracks to Folia local-song records, dropping unusable/duplicate ids. */
export function mapTracksToFoliaLocalSongs(tracks: readonly TrackSummary[]): FoliaLocalSong[] {
  const songs: FoliaLocalSong[] = [];
  const seenIds = new Set<string>();
  for (const track of tracks) {
    const mapped = mapTrackToFoliaLocalSong(track);
    if (!mapped || seenIds.has(mapped.id)) continue;
    seenIds.add(mapped.id);
    songs.push(mapped);
  }
  return songs;
}

/** Maps a Rust `AlbumSummary` / `AlbumDetail` to the Folia album projection, preserving its real id. */
export function mapAlbumToFoliaAlbum(album: AlbumSummary | AlbumDetail): FoliaAlbum {
  const detail = album as Partial<AlbumDetail>;
  const releaseYear =
    typeof album?.releaseYear === "number" && Number.isFinite(album.releaseYear)
      ? Math.trunc(album.releaseYear)
      : null;
  const genres = Array.isArray(detail.genres)
    ? detail.genres.filter((genre): genre is string => isNonEmptyString(genre))
    : [];
  return {
    id: typeof album?.id === "string" ? album.id : "",
    providerId: isNonEmptyString(album?.providerId) ? album.providerId : null,
    title: typeof album?.title === "string" ? album.title : "",
    artistDisplay: typeof album?.artistDisplay === "string" ? album.artistDisplay : "",
    releaseYear,
    trackCount: asNonNegativeInteger(album?.trackCount),
    coverKey: isNonEmptyString(album?.coverKey) ? album.coverKey : null,
    isLocal: Boolean(album?.isLocal),
    genres,
    durationMs: asFiniteNonNegative(detail.durationMs),
  };
}

/** Maps a Rust `ArtistSummary` / `ArtistDetail` to the Folia artist projection, preserving its real id. */
export function mapArtistToFoliaArtist(artist: ArtistSummary | ArtistDetail): FoliaArtist {
  return {
    id: typeof artist?.id === "string" ? artist.id : "",
    providerId: isNonEmptyString(artist?.providerId) ? artist.providerId : null,
    name: typeof artist?.name === "string" ? artist.name : "",
    albumCount: asNonNegativeInteger(artist?.albumCount),
    trackCount: asNonNegativeInteger(artist?.trackCount),
    isLocal: Boolean(artist?.isLocal),
  };
}

function rejectValidation(message: string): Promise<never> {
  return Promise.reject({
    code: "VALIDATION",
    message,
    retryable: false,
  });
}

function normalizeCall<T>(operation: () => Promise<T>): Promise<T> {
  return Promise.resolve()
    .then(operation)
    .catch((error: unknown) => {
      throw normalizeClientError(error);
    });
}

async function readTrackPage(
  bridge: IpcBridge,
  query: TrackQuery,
): Promise<SanitizedPage<TrackSummary>> {
  const offset = clampInteger(query.offset, 0, 1_000_000_000, 0);
  const limit = clampInteger(query.limit, 1, MAX_PAGE_LIMIT, DEFAULT_PAGE_LIMIT);
  const raw = await normalizeCall(() =>
    bridge.libraryListTracks({ ...query, offset, limit }),
  );
  return sanitizeTrackPage(raw, offset, limit);
}

async function readAlbumPage(
  bridge: IpcBridge,
  query: AlbumQuery,
): Promise<SanitizedPage<AlbumSummary>> {
  const offset = clampInteger(query.offset, 0, 1_000_000_000, 0);
  const limit = clampInteger(query.limit, 1, MAX_PAGE_LIMIT, DEFAULT_PAGE_LIMIT);
  const raw = await normalizeCall(() =>
    bridge.libraryListAlbums({ ...query, offset, limit }),
  );
  return sanitizeEntityPage(raw, offset, limit, "Invalid library_list_albums response");
}

async function readArtistPage(
  bridge: IpcBridge,
  query: ArtistQuery,
): Promise<SanitizedPage<ArtistSummary>> {
  const offset = clampInteger(query.offset, 0, 1_000_000_000, 0);
  const limit = clampInteger(query.limit, 1, MAX_PAGE_LIMIT, DEFAULT_PAGE_LIMIT);
  const raw = await normalizeCall(() =>
    bridge.libraryListArtists({ ...query, offset, limit }),
  );
  return sanitizeEntityPage(raw, offset, limit, "Invalid library_list_artists response");
}

async function readAlbumTrackPage(
  bridge: IpcBridge,
  albumId: Id,
  offset: number,
  limit: number,
): Promise<SanitizedPage<TrackSummary>> {
  const raw = await normalizeCall(() => bridge.libraryGetAlbumTracks(albumId, offset, limit));
  return sanitizeEntityPage(raw, offset, limit, "Invalid library_get_album_tracks response");
}

async function readArtistTrackPage(
  bridge: IpcBridge,
  artistId: Id,
  offset: number,
  limit: number,
): Promise<SanitizedPage<TrackSummary>> {
  const raw = await normalizeCall(() => bridge.libraryGetArtistTracks(artistId, offset, limit));
  return sanitizeEntityPage(raw, offset, limit, "Invalid library_get_artist_tracks response");
}

interface CollectPagesOptions {
  pageSize: number;
  startOffset: number;
  maxPages: number;
}

async function collectPages<T extends { id: string }>(
  readPage: (offset: number, limit: number) => Promise<SanitizedPage<T>>,
  options: CollectPagesOptions,
): Promise<{ items: T[]; total?: number; hasMore: boolean; pagesLoaded: number; truncated: boolean }> {
  let offset = options.startOffset;
  let pagesLoaded = 0;
  let hasMore = false;
  let truncated = false;
  let total: number | undefined;
  const seenIds = new Set<string>();
  const items: T[] = [];

  while (true) {
    const { page, rawCount } = await readPage(offset, options.pageSize);
    pagesLoaded += 1;
    if (typeof page.total === "number") total = page.total;
    for (const row of page.items) {
      if (seenIds.has(row.id)) continue;
      seenIds.add(row.id);
      items.push(row);
    }
    hasMore = page.hasMore;
    if (!hasMore) break;
    if (rawCount === 0) {
      // The backend claims more rows but returned none: stop instead of looping forever.
      truncated = true;
      break;
    }
    offset += rawCount;
    if (pagesLoaded >= options.maxPages) {
      truncated = true;
      break;
    }
  }

  return {
    items,
    ...(total !== undefined ? { total } : {}),
    hasMore,
    pagesLoaded,
    truncated,
  };
}

export function createLibraryAdapter(
  bridge: IpcBridge = ipc,
  options: ListAllTracksOptions = {},
): LibraryAdapter {
  const defaultMaxPages = clampInteger(options.maxPages, 1, 1000, DEFAULT_MAX_PAGES);
  const defaultPageSize = options.pageSize;

  return {
    listRoots: () => normalizeCall(() => bridge.libraryListRoots()),
    addRoot: (path) => {
      if (!isNonEmptyString(path)) {
        return rejectValidation("Root path must not be empty");
      }
      return normalizeCall(() => bridge.libraryAddRoot(path.trim()));
    },
    removeRoot: (rootId) => {
      if (!isNonEmptyString(rootId)) {
        return rejectValidation("rootId must not be empty");
      }
      return normalizeCall(() => bridge.libraryRemoveRoot(rootId.trim()));
    },
    startScan: (rootIds, mode) => {
      // Rust owns validation of empty root id lists and defaults `mode` to
      // incremental; pass the caller's intent through unchanged.
      return normalizeCall(() => bridge.scanStart(rootIds ?? null, mode ?? null));
    },
    cancelScan: (scanId) => {
      if (!isNonEmptyString(scanId)) {
        return rejectValidation("scanId must not be empty");
      }
      return normalizeCall(() => bridge.scanCancel(scanId.trim()));
    },
    getScan: (scanId) => {
      if (!isNonEmptyString(scanId)) {
        return rejectValidation("scanId must not be empty");
      }
      return normalizeCall(() => bridge.scanGet(scanId.trim()));
    },
    latestScan: () => normalizeCall(() => bridge.scanLatest()),
    subscribeScanEvents: (handlers) =>
      normalizeCall(() => bridge.subscribeScanEvents(handlers)),
    listProviders: () => normalizeCall(() => bridge.providersList()),
    listTracks: async (query) => (await readTrackPage(bridge, query)).page,
    listAllTracks: (query = {}, callOptions = {}) =>
      collectPages(
        (offset, limit) => readTrackPage(bridge, { ...query, offset, limit }),
        {
          pageSize: clampInteger(
            callOptions.pageSize ?? query.limit ?? defaultPageSize,
            1,
            MAX_PAGE_LIMIT,
            DEFAULT_PAGE_LIMIT,
          ),
          startOffset: clampInteger(query.offset, 0, 1_000_000_000, 0),
          maxPages: clampInteger(callOptions.maxPages, 1, 1000, defaultMaxPages),
        },
      ),
    listFoliaSongs: async (query) =>
      mapTrackPageToFoliaSongs((await readTrackPage(bridge, query)).page),
    listAllAlbums: (query = {}, callOptions = {}) =>
      collectPages(
        (offset, limit) => readAlbumPage(bridge, { ...query, offset, limit }),
        {
          pageSize: clampInteger(
            callOptions.pageSize ?? query.limit ?? defaultPageSize,
            1,
            MAX_PAGE_LIMIT,
            DEFAULT_PAGE_LIMIT,
          ),
          startOffset: clampInteger(query.offset, 0, 1_000_000_000, 0),
          maxPages: clampInteger(callOptions.maxPages, 1, 1000, defaultMaxPages),
        },
      ),
    listAllArtists: (query = {}, callOptions = {}) =>
      collectPages(
        (offset, limit) => readArtistPage(bridge, { ...query, offset, limit }),
        {
          pageSize: clampInteger(
            callOptions.pageSize ?? query.limit ?? defaultPageSize,
            1,
            MAX_PAGE_LIMIT,
            DEFAULT_PAGE_LIMIT,
          ),
          startOffset: clampInteger(query.offset, 0, 1_000_000_000, 0),
          maxPages: clampInteger(callOptions.maxPages, 1, 1000, defaultMaxPages),
        },
      ),
    getTrack: (id) => normalizeCall(() => bridge.libraryGetTrack(id)),
    listAlbums: async (query) => (await readAlbumPage(bridge, query)).page,
    getAlbum: (id) => normalizeCall(() => bridge.libraryGetAlbum(id)),
    listArtists: async (query) => (await readArtistPage(bridge, query)).page,
    getArtist: (id) => normalizeCall(() => bridge.libraryGetArtist(id)),
    getAlbumTracks: (albumId, offset, limit) =>
      normalizeCall(() => bridge.libraryGetAlbumTracks(albumId, offset, limit)),
    getAllAlbumTracks: (albumId, callOptions = {}) =>
      collectPages(
        (offset, limit) => readAlbumTrackPage(bridge, albumId, offset, limit),
        {
          pageSize: clampInteger(
            callOptions.pageSize ?? defaultPageSize,
            1,
            MAX_PAGE_LIMIT,
            DEFAULT_PAGE_LIMIT,
          ),
          startOffset: 0,
          maxPages: clampInteger(callOptions.maxPages, 1, 1000, defaultMaxPages),
        },
      ),
    getArtistTracks: (artistId, offset, limit) =>
      normalizeCall(() => bridge.libraryGetArtistTracks(artistId, offset, limit)),
    getAllArtistTracks: (artistId, callOptions = {}) =>
      collectPages(
        (offset, limit) => readArtistTrackPage(bridge, artistId, offset, limit),
        {
          pageSize: clampInteger(
            callOptions.pageSize ?? defaultPageSize,
            1,
            MAX_PAGE_LIMIT,
            DEFAULT_PAGE_LIMIT,
          ),
          startOffset: 0,
          maxPages: clampInteger(callOptions.maxPages, 1, 1000, defaultMaxPages),
        },
      ),
    listPlaylists: () => normalizeCall(() => bridge.libraryListPlaylists()),
    getPlaylist: (id) => normalizeCall(() => bridge.libraryGetPlaylist(id)),
    getPlaylistTracks: (playlistId, offset, limit) =>
      normalizeCall(() => bridge.libraryGetPlaylistTracks(playlistId, offset, limit)),
    getHistory: (query) => normalizeCall(() => bridge.libraryGetHistory(query)),
  };
}
