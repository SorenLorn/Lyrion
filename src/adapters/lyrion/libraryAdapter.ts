/**
 * Read-only library adapter for Folia (F1-B / F4-A).
 *
 * Maps Lyrion read queries to Folia-compatible song and local-song
 * projections without creating a second library store. Rust / SQLite remains
 * the only library authority: Folia never reads IndexedDB or the file system
 * for library data once the Lyrion runtime is installed.
 */
import { ipc, type IpcBridge } from "../../lib/ipc";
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

export interface TrackCollectionResult {
  items: TrackSummary[];
  total?: number;
  hasMore: boolean;
  pagesLoaded: number;
  truncated: boolean;
}

export interface ListAllTracksOptions {
  /** Hard cap on the number of pages requested. Defaults to 100 (10,000 rows at limit 100). */
  maxPages?: number;
}

export interface LibraryAdapter {
  listRoots(): Promise<LibraryRoot[]>;
  listProviders(): Promise<ProviderInfo[]>;
  listTracks(query: TrackQuery): Promise<Page<TrackSummary>>;
  /**
   * Fetches every page of `library_list_tracks` for the given query, advancing
   * `offset` by the number of rows the backend returned and stopping on
   * `hasMore === false`, an empty page, or the `maxPages` guard.
   */
  listAllTracks(query?: TrackQuery, options?: ListAllTracksOptions): Promise<TrackCollectionResult>;
  listFoliaSongs(query: TrackQuery): Promise<Page<FoliaSong>>;
  getTrack(id: Id): Promise<TrackDetail>;
  listAlbums(query: AlbumQuery): Promise<Page<AlbumSummary>>;
  getAlbum(id: Id): Promise<AlbumDetail>;
  listArtists(query: ArtistQuery): Promise<Page<ArtistSummary>>;
  getArtist(id: Id): Promise<ArtistDetail>;
  getAlbumTracks(albumId: Id, offset?: number, limit?: number): Promise<Page<TrackSummary>>;
  getArtistTracks(artistId: Id, offset?: number, limit?: number): Promise<Page<TrackSummary>>;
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
function invalidPageError(): never {
  throw {
    code: "INTERNAL",
    message: "Invalid library_list_tracks response",
    retryable: false,
  };
}

interface SanitizedTrackPage {
  page: Page<TrackSummary>;
  /** Number of rows the backend returned, before dropping rows with an unusable id. */
  rawCount: number;
}

function sanitizeTrackPage(
  raw: Page<TrackSummary> | null | undefined,
  requestedOffset: number,
  requestedLimit: number,
): SanitizedTrackPage {
  if (!raw || typeof raw !== "object" || !Array.isArray(raw.items)) {
    invalidPageError();
  }
  const rawItems = raw.items;
  const items = rawItems.filter(
    (row): row is TrackSummary =>
      Boolean(row) && typeof row.id === "string" && row.id.trim().length > 0,
  );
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

export function mapTrackToFoliaSong(track: TrackSummary): FoliaSong {
  const id = typeof track?.id === "string" ? track.id : "";
  const artistNames = normalizeArtistNames(track);
  const artists: FoliaSongArtist[] = artistNames.map((name) => ({
    id: `artist-name:${name}`,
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
      id: albumId ?? `album-title:${albumTitle ?? ""}`,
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
): Promise<SanitizedTrackPage> {
  const offset = clampInteger(query.offset, 0, 1_000_000_000, 0);
  const limit = clampInteger(query.limit, 1, MAX_PAGE_LIMIT, DEFAULT_PAGE_LIMIT);
  const raw = await normalizeCall(() =>
    bridge.libraryListTracks({ ...query, offset, limit }),
  );
  return sanitizeTrackPage(raw, offset, limit);
}

export function createLibraryAdapter(
  bridge: IpcBridge = ipc,
  options: ListAllTracksOptions = {},
): LibraryAdapter {
  const defaultMaxPages = clampInteger(options.maxPages, 1, 1000, DEFAULT_MAX_PAGES);
  return {
    listRoots: () => normalizeCall(() => bridge.libraryListRoots()),
    listProviders: () => normalizeCall(() => bridge.providersList()),
    listTracks: async (query) => (await readTrackPage(bridge, query)).page,
    listAllTracks: async (query = {}, callOptions = {}) => {
      const pageSize = clampInteger(query.limit, 1, MAX_PAGE_LIMIT, DEFAULT_PAGE_LIMIT);
      const maxPages = clampInteger(callOptions.maxPages, 1, 1000, defaultMaxPages);
      const requestedOffset = clampInteger(query.offset, 0, 1_000_000_000, 0);
      let offset = requestedOffset;
      let pagesLoaded = 0;
      let hasMore = false;
      let truncated = false;
      let total: number | undefined;
      const seenIds = new Set<string>();
      const items: TrackSummary[] = [];

      while (true) {
        const { page, rawCount } = await readTrackPage(bridge, {
          ...query,
          offset,
          limit: pageSize,
        });
        pagesLoaded += 1;
        if (typeof page.total === "number") total = page.total;
        for (const track of page.items) {
          if (seenIds.has(track.id)) continue;
          seenIds.add(track.id);
          items.push(track);
        }
        hasMore = page.hasMore;
        if (!hasMore) break;
        if (rawCount === 0) {
          // The backend claims more rows but returned none: stop instead of looping forever.
          truncated = true;
          break;
        }
        offset += rawCount;
        if (pagesLoaded >= maxPages) {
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
    },
    listFoliaSongs: async (query) =>
      mapTrackPageToFoliaSongs((await readTrackPage(bridge, query)).page),
    getTrack: (id) => normalizeCall(() => bridge.libraryGetTrack(id)),
    listAlbums: (query) => normalizeCall(() => bridge.libraryListAlbums(query)),
    getAlbum: (id) => normalizeCall(() => bridge.libraryGetAlbum(id)),
    listArtists: (query) => normalizeCall(() => bridge.libraryListArtists(query)),
    getArtist: (id) => normalizeCall(() => bridge.libraryGetArtist(id)),
    getAlbumTracks: (albumId, offset, limit) =>
      normalizeCall(() => bridge.libraryGetAlbumTracks(albumId, offset, limit)),
    getArtistTracks: (artistId, offset, limit) =>
      normalizeCall(() => bridge.libraryGetArtistTracks(artistId, offset, limit)),
    listPlaylists: () => normalizeCall(() => bridge.libraryListPlaylists()),
    getPlaylist: (id) => normalizeCall(() => bridge.libraryGetPlaylist(id)),
    getPlaylistTracks: (playlistId, offset, limit) =>
      normalizeCall(() => bridge.libraryGetPlaylistTracks(playlistId, offset, limit)),
    getHistory: (query) => normalizeCall(() => bridge.libraryGetHistory(query)),
  };
}
