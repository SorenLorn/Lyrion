import { describe, expect, it } from "vitest";
import type { TrackSummary } from "../../lib/types";
import { makeMockIpc } from "../../test/mockIpc";
import {
  createLibraryAdapter,
  mapTrackPageToFoliaSongs,
  mapTrackToFoliaSong,
} from "./libraryAdapter";

const track: TrackSummary = {
  id: "track-1",
  providerId: "local",
  title: "Mock Song",
  artistDisplay: "Folia Dev",
  artists: ["Folia Dev", "Guest"],
  albumId: "album-1",
  albumTitle: "Mock Album",
  trackNo: 2,
  discNo: 1,
  durationMs: 5000,
  year: 2026,
  format: "flac",
  coverKey: "cover-1",
  availability: "playable",
  availabilityReason: null,
  isLocal: true,
};

describe("library adapter mapping", () => {
  it("maps TrackSummary to a Folia song projection", () => {
    expect(mapTrackToFoliaSong(track)).toEqual({
      id: "track-1",
      name: "Mock Song",
      artists: [
        { id: "artist-name:Folia Dev", name: "Folia Dev" },
        { id: "artist-name:Guest", name: "Guest" },
      ],
      album: { id: "album-1", name: "Mock Album" },
      durationMs: 5000,
      sourceRef: { kind: "local", mediaId: "track-1" },
    });
  });

  it("falls back to artistDisplay and album title when structured fields are missing", () => {
    const sparse: TrackSummary = {
      ...track,
      artists: [],
      artistDisplay: "Unknown Artist",
      albumId: null,
      albumTitle: null,
      durationMs: null,
    };
    expect(mapTrackToFoliaSong(sparse)).toMatchObject({
      artists: [{ id: "artist-name:Unknown Artist", name: "Unknown Artist" }],
      album: { id: "album-title:", name: "" },
      durationMs: 0,
    });
  });

  it("maps pages while preserving pagination metadata", () => {
    const page = { items: [track], offset: 10, limit: 20, hasMore: true, total: 31 };
    expect(mapTrackPageToFoliaSongs(page)).toEqual({
      items: [mapTrackToFoliaSong(track)],
      offset: 10,
      limit: 20,
      hasMore: true,
      total: 31,
    });
  });
});

describe("createLibraryAdapter", () => {
  it("delegates read-only queries through the injected IPC bridge", async () => {
    const base = makeMockIpc();
    const queries: unknown[] = [];
    const bridge = {
      ...base,
      libraryListTracks: async (query: Parameters<typeof base.libraryListTracks>[0]) => {
        queries.push(query);
        return { items: [track], offset: 0, limit: 50, hasMore: false, total: 1 };
      },
    };
    const adapter = createLibraryAdapter(bridge);
    const query = { q: "mock", offset: 0, limit: 50 };
    const raw = await adapter.listTracks(query);
    expect(raw.items).toHaveLength(1);
    expect(queries).toEqual([query]);

    const mapped = await adapter.listFoliaSongs(query);
    expect(mapped.items[0]).toMatchObject({ id: "track-1", name: "Mock Song" });
    await adapter.listRoots();
    await adapter.listProviders();
    await adapter.getHistory();
    expect(bridge.calls).toEqual(
      expect.arrayContaining(["library_list_roots", "providers_list", "library_get_history"]),
    );
  });

  it("propagates backend errors instead of returning empty results", async () => {
    const base = makeMockIpc();
    const adapter = createLibraryAdapter(base);
    await expect(adapter.getTrack("missing")).rejects.toMatchObject({
      code: "NOT_FOUND",
      message: "Track not found",
    });
  });
});
