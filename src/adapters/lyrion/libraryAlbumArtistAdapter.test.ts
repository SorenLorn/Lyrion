import { describe, expect, it } from "vitest";
import type {
  AlbumDetail,
  AlbumSummary,
  ArtistDetail,
  ArtistSummary,
  Page,
  TrackSummary,
} from "../../lib/types";
import { makeMockIpc } from "../../test/mockIpc";
import {
  LYRION_LOCAL_ALBUM_QUERY,
  LYRION_LOCAL_ARTIST_QUERY,
  createLibraryAdapter,
  mapAlbumToFoliaAlbum,
  mapArtistToFoliaArtist,
  mapTrackToFoliaSong,
} from "./libraryAdapter";

const albumSummary: AlbumSummary = {
  id: "album-1",
  providerId: "local",
  title: "Mock Album One",
  artistDisplay: "Mock Artist",
  releaseYear: 2026,
  trackCount: 2,
  coverKey: null,
  isLocal: true,
};

const albumDetail: AlbumDetail = {
  ...albumSummary,
  genres: ["Rock", "Indie"],
  durationMs: 12000,
};

const artistSummary: ArtistSummary = {
  id: "artist-1",
  providerId: "local",
  name: "Mock Artist",
  albumCount: 1,
  trackCount: 2,
  isLocal: true,
};

const artistDetail: ArtistDetail = {
  ...artistSummary,
};

const trackOne: TrackSummary = {
  id: "track-1",
  providerId: "local",
  title: "Track One",
  artistDisplay: "Mock Artist",
  artists: ["Mock Artist"],
  albumId: "album-1",
  albumTitle: "Mock Album One",
  trackNo: 1,
  discNo: 1,
  durationMs: 6000,
  year: 2026,
  format: "wav",
  coverKey: null,
  availability: "playable",
  availabilityReason: null,
  isLocal: true,
};

const trackTwo: TrackSummary = {
  ...trackOne,
  id: "track-2",
  title: "Track Two",
  trackNo: 2,
};

describe("F4-B album and artist mapping", () => {
  it("maps AlbumSummary with empty detail-only fields", () => {
    expect(mapAlbumToFoliaAlbum(albumSummary)).toEqual({
      id: "album-1",
      providerId: "local",
      title: "Mock Album One",
      artistDisplay: "Mock Artist",
      releaseYear: 2026,
      trackCount: 2,
      coverKey: null,
      isLocal: true,
      genres: [],
      durationMs: null,
    });
  });

  it("maps AlbumDetail genres and duration while keeping the real id", () => {
    const mapped = mapAlbumToFoliaAlbum(albumDetail);
    expect(mapped.id).toBe("album-1");
    expect(mapped.genres).toEqual(["Rock", "Indie"]);
    expect(mapped.durationMs).toBe(12000);
  });

  it("maps ArtistSummary and ArtistDetail preserving the real id", () => {
    expect(mapArtistToFoliaArtist(artistSummary)).toEqual({
      id: "artist-1",
      providerId: "local",
      name: "Mock Artist",
      albumCount: 1,
      trackCount: 2,
      isLocal: true,
    });
    expect(mapArtistToFoliaArtist(artistDetail).id).toBe("artist-1");
  });

  it("does not invent entity ids from names when mapping tracks", () => {
    const mapped = mapTrackToFoliaSong({ ...trackOne, albumId: null, albumTitle: null });
    expect(mapped.artists).toEqual([{ id: "", name: "Mock Artist" }]);
    expect(mapped.album).toEqual({ id: "", name: "" });
    expect(mapped.id).toBe("track-1");
    expect(mapped.sourceRef).toEqual({ kind: "local", mediaId: "track-1" });
  });
});

describe("F4-B listAllAlbums / listAllArtists pagination", () => {
  it("paginates albums, preserves real ids and deduplicates", async () => {
    const base = makeMockIpc();
    const offsets: number[] = [];
    const bridge = {
      ...base,
      libraryListAlbums: async (query: { offset?: number; limit?: number; providerId?: string }) => {
        expect(query.providerId).toBe("local");
        offsets.push(query.offset ?? 0);
        const second: AlbumSummary = { ...albumSummary, id: "album-2", title: "Mock Album Two" };
        const page: Page<AlbumSummary> = offsets.length === 1
          ? { items: [albumSummary, { ...albumSummary, id: "shared" }], offset: query.offset ?? 0, limit: 2, hasMore: true, total: 3 }
          : { items: [{ ...albumSummary, id: "shared" }, second], offset: query.offset ?? 0, limit: 2, hasMore: false, total: 3 };
        return page;
      },
    };
    const adapter = createLibraryAdapter(bridge);
    const result = await adapter.listAllAlbums(LYRION_LOCAL_ALBUM_QUERY);
    expect(offsets).toEqual([0, 2]);
    expect(result.items.map(album => album.id)).toEqual(["album-1", "shared", "album-2"]);
    expect(result.pagesLoaded).toBe(2);
    expect(result.truncated).toBe(false);
    expect(result.total).toBe(3);
  });

  it("returns empty album/artist lists cleanly", async () => {
    const adapter = createLibraryAdapter(makeMockIpc());
    const albums = await adapter.listAllAlbums(LYRION_LOCAL_ALBUM_QUERY);
    expect(albums.items).toEqual([]);
    expect(albums.truncated).toBe(false);
    const artists = await adapter.listAllArtists(LYRION_LOCAL_ARTIST_QUERY);
    expect(artists.items).toEqual([]);
    expect(artists.truncated).toBe(false);
  });

  it("paginates artists and stops at page cap with truncated flag", async () => {
    const base = makeMockIpc();
    let calls = 0;
    const bridge = {
      ...base,
      libraryListArtists: async (query: { offset?: number; limit?: number; providerId?: string }) => {
        expect(query.providerId).toBe("local");
        calls += 1;
        return {
          items: [{ ...artistSummary, id: `artist-${query.offset}` }],
          offset: query.offset ?? 0,
          limit: 1,
          hasMore: true,
        };
      },
    };
    const adapter = createLibraryAdapter(bridge);
    const result = await adapter.listAllArtists({ ...LYRION_LOCAL_ARTIST_QUERY, limit: 1 }, { maxPages: 2 });
    expect(calls).toBe(2);
    expect(result.items.map(artist => artist.id)).toEqual(["artist-0", "artist-1"]);
    expect(result.truncated).toBe(true);
  });

  it("surfaces malformed album/artist pages and backend errors instead of empty data", async () => {
    const base = makeMockIpc();
    const malformedAlbumBridge = {
      ...base,
      libraryListAlbums: async () => ({ items: "bad" }) as unknown as Page<AlbumSummary>,
    };
    await expect(
      createLibraryAdapter(malformedAlbumBridge).listAllAlbums(LYRION_LOCAL_ALBUM_QUERY),
    ).rejects.toMatchObject({ code: "INTERNAL", message: "Invalid library_list_albums response" });

    const malformedArtistBridge = {
      ...base,
      libraryListArtists: async () => ({ items: "bad" }) as unknown as Page<ArtistSummary>,
    };
    await expect(
      createLibraryAdapter(malformedArtistBridge).listArtists(LYRION_LOCAL_ARTIST_QUERY),
    ).rejects.toMatchObject({ code: "INTERNAL", message: "Invalid library_list_artists response" });

    const failingBridge = {
      ...base,
      libraryListAlbums: async () => {
        throw { code: "NOT_FOUND", message: "Album list unavailable", retryable: true };
      },
      libraryListArtists: async () => {
        throw { code: "INTERNAL", message: "artist list failed", retryable: true };
      },
    };
    const adapter = createLibraryAdapter(failingBridge);
    await expect(adapter.listAllAlbums(LYRION_LOCAL_ALBUM_QUERY)).rejects.toMatchObject({
      code: "NOT_FOUND",
      message: "Album list unavailable",
      retryable: true,
    });
    await expect(adapter.listAllArtists(LYRION_LOCAL_ARTIST_QUERY)).rejects.toMatchObject({
      code: "INTERNAL",
      message: "artist list failed",
      retryable: true,
    });
  });
});

describe("F4-B album and artist details and tracks", () => {
  it("reads album detail and paginated album tracks keeping real ids", async () => {
    const base = makeMockIpc();
    const calls: string[] = [];
    const offsets: number[] = [];
    const bridge = {
      ...base,
      libraryGetAlbum: async (id: string) => {
        calls.push(`album:${id}`);
        return albumDetail;
      },
      libraryGetAlbumTracks: async (albumId: string, offset?: number) => {
        calls.push(`albumTracks:${albumId}`);
        offsets.push(offset ?? 0);
        return {
          items: offset ? [trackTwo] : [trackOne],
          offset: offset ?? 0,
          limit: 1,
          hasMore: !offset,
          total: 2,
        } satisfies Page<TrackSummary>;
      },
    };
    const adapter = createLibraryAdapter(bridge);
    const detail = await adapter.getAlbum("album-1");
    expect(detail.id).toBe("album-1");
    expect(detail.genres).toEqual(["Rock", "Indie"]);
    const tracks = await adapter.getAllAlbumTracks("album-1", { pageSize: 1 });
    expect(offsets).toEqual([0, 1]);
    expect(tracks.items.map(track => track.id)).toEqual(["track-1", "track-2"]);
    expect(calls).toEqual(["album:album-1", "albumTracks:album-1", "albumTracks:album-1"]);
  });

  it("reads artist detail and paginated artist tracks keeping real ids", async () => {
    const base = makeMockIpc();
    const offsets: number[] = [];
    const bridge = {
      ...base,
      libraryGetArtist: async (id: string) => ({ ...artistDetail, id }),
      libraryGetArtistTracks: async (artistId: string, offset?: number) => {
        expect(artistId).toBe("artist-1");
        offsets.push(offset ?? 0);
        return {
          items: offset ? [trackTwo] : [trackOne],
          offset: offset ?? 0,
          limit: 1,
          hasMore: !offset,
          total: 2,
        } satisfies Page<TrackSummary>;
      },
    };
    const adapter = createLibraryAdapter(bridge);
    const detail = await adapter.getArtist("artist-1");
    expect(detail).toMatchObject({ id: "artist-1", name: "Mock Artist", albumCount: 1, trackCount: 2 });
    const tracks = await adapter.getAllArtistTracks("artist-1", { pageSize: 1 });
    expect(offsets).toEqual([0, 1]);
    expect(tracks.items.map(track => track.id)).toEqual(["track-1", "track-2"]);
    expect(tracks.pagesLoaded).toBe(2);
  });

  it("propagates missing album/artist and track-list errors from Rust", async () => {
    const adapter = createLibraryAdapter(makeMockIpc());
    await expect(adapter.getAlbum("missing")).rejects.toMatchObject({ code: "NOT_FOUND", message: "Album not found" });
    await expect(adapter.getArtist("missing")).rejects.toMatchObject({ code: "NOT_FOUND", message: "Artist not found" });

    const failingBridge = {
      ...makeMockIpc(),
      libraryGetAlbumTracks: async () => {
        throw { code: "NOT_FOUND", message: "Album not found", retryable: false };
      },
      libraryGetArtistTracks: async () => {
        throw { code: "NOT_FOUND", message: "Artist not found", retryable: false };
      },
    };
    const failing = createLibraryAdapter(failingBridge);
    await expect(failing.getAllAlbumTracks("missing")).rejects.toMatchObject({ code: "NOT_FOUND" });
    await expect(failing.getAllArtistTracks("missing")).rejects.toMatchObject({ code: "NOT_FOUND" });
  });

  it("keeps the real Rust availability on album/artist tracks instead of hiding missing rows", async () => {
    const missing: TrackSummary = {
      ...trackTwo,
      id: "track-missing",
      title: "Missing Track",
      availability: "missing",
      availabilityReason: "file missing",
    };
    const bridge = {
      ...makeMockIpc(),
      libraryGetAlbumTracks: async () => ({
        items: [trackOne, missing],
        offset: 0,
        limit: 200,
        hasMore: false,
        total: 2,
      } satisfies Page<TrackSummary>),
      libraryGetArtistTracks: async () => ({
        items: [missing],
        offset: 0,
        limit: 200,
        hasMore: false,
        total: 1,
      } satisfies Page<TrackSummary>),
    };
    const adapter = createLibraryAdapter(bridge);
    const albumTracks = await adapter.getAllAlbumTracks("album-1");
    expect(albumTracks.items.map(track => [track.id, track.availability])).toEqual([
      ["track-1", "playable"],
      ["track-missing", "missing"],
    ]);
    const artistTracks = await adapter.getAllArtistTracks("artist-1");
    expect(artistTracks.items[0]).toMatchObject({
      id: "track-missing",
      availability: "missing",
      availabilityReason: "file missing",
    });
  });
});
