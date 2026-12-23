/**
 * Read-only library adapter for Folia (F1-B).
 *
 * Maps Lyrion read queries to Folia-compatible song projections without
 * creating a second library store. Folia pages/library UI wiring is deferred
 * to F4; no local scan, IndexedDB authority, or file-system access is added.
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

export interface LibraryAdapter {
  listRoots(): Promise<LibraryRoot[]>;
  listProviders(): Promise<ProviderInfo[]>;
  listTracks(query: TrackQuery): Promise<Page<TrackSummary>>;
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

export function mapTrackToFoliaSong(track: TrackSummary): FoliaSong {
  const artists: FoliaSongArtist[] =
    track.artists.length > 0
      ? track.artists.map((name) => ({ id: `artist-name:${name}`, name }))
      : [
          {
            id: `artist-name:${track.artistDisplay}`,
            name: track.artistDisplay,
          },
        ];
  return {
    id: track.id,
    name: track.title,
    artists,
    album: {
      id: track.albumId ?? `album-title:${track.albumTitle ?? ""}`,
      name: track.albumTitle ?? "",
    },
    durationMs: track.durationMs ?? 0,
    sourceRef: { kind: "local", mediaId: track.id },
  };
}

export function mapTrackPageToFoliaSongs(page: Page<TrackSummary>): Page<FoliaSong> {
  return {
    ...page,
    items: page.items.map(mapTrackToFoliaSong),
  };
}

export function createLibraryAdapter(bridge: IpcBridge = ipc): LibraryAdapter {
  return {
    listRoots: () => bridge.libraryListRoots(),
    listProviders: () => bridge.providersList(),
    listTracks: (query) => bridge.libraryListTracks(query),
    listFoliaSongs: async (query) => mapTrackPageToFoliaSongs(await bridge.libraryListTracks(query)),
    getTrack: (id) => bridge.libraryGetTrack(id),
    listAlbums: (query) => bridge.libraryListAlbums(query),
    getAlbum: (id) => bridge.libraryGetAlbum(id),
    listArtists: (query) => bridge.libraryListArtists(query),
    getArtist: (id) => bridge.libraryGetArtist(id),
    getAlbumTracks: (albumId, offset, limit) =>
      bridge.libraryGetAlbumTracks(albumId, offset, limit),
    getArtistTracks: (artistId, offset, limit) =>
      bridge.libraryGetArtistTracks(artistId, offset, limit),
    listPlaylists: () => bridge.libraryListPlaylists(),
    getPlaylist: (id) => bridge.libraryGetPlaylist(id),
    getPlaylistTracks: (playlistId, offset, limit) =>
      bridge.libraryGetPlaylistTracks(playlistId, offset, limit),
    getHistory: (query) => bridge.libraryGetHistory(query),
  };
}
