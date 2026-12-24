import { describe, expect, it } from "vitest";
import type { Page, TrackSummary } from "../../lib/types";
import { makeMockIpc } from "../../test/mockIpc";
import {
  createLibraryAdapter,
  mapTrackPageToFoliaSongs,
  mapTrackToFoliaLocalSong,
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
      // TrackSummary has no artist ids: names stay for display, ids stay empty
      // (never fabricated from names).
      artists: [
        { id: "", name: "Folia Dev" },
        { id: "", name: "Guest" },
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
      artists: [{ id: "", name: "Unknown Artist" }],
      album: { id: "", name: "" },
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

describe("F4-A local-song projection", () => {
  it("maps a track to a local-song record that keeps the Rust track id", () => {
    const mapped = mapTrackToFoliaLocalSong(track);
    expect(mapped).toMatchObject({
      id: "track-1",
      title: "Mock Song",
      duration: 5000,
      importedMetadata: {
        title: "Mock Song",
        titleSource: "embedded",
        artistNames: ["Folia Dev", "Guest"],
        artistSource: "embedded",
        albumName: "Mock Album",
      },
      trackNumber: 2,
      discNumber: 1,
    });
    // The playback media id must stay the Rust track id (F3 plays through it).
    expect(mapped?.id).toBe("track-1");
  });

  it("leaves file-only fields empty instead of inventing them", () => {
    const mapped = mapTrackToFoliaLocalSong(track);
    expect(mapped).toMatchObject({
      fileName: "",
      filePath: "",
      fileSize: 0,
      mimeType: "",
    });
  });

  it("drops rows without a usable id instead of fabricating one", () => {
    expect(mapTrackToFoliaLocalSong({ ...track, id: "" })).toBeNull();
    expect(mapTrackToFoliaLocalSong({ ...track, id: "   " })).toBeNull();
    expect(mapTrackToFoliaLocalSong(null as unknown as TrackSummary)).toBeNull();
  });

  it("omits track/disc numbers when the DTO carries null", () => {
    const mapped = mapTrackToFoliaLocalSong({ ...track, trackNo: null, discNo: null });
    expect(mapped).not.toHaveProperty("trackNumber");
    expect(mapped).not.toHaveProperty("discNumber");
  });
});

describe("F4-A listAllTracks pagination", () => {
  it("walks every page until hasMore is false and reports the totals", async () => {
    const base = makeMockIpc();
    const pages: TrackSummary[][] = [
      Array.from({ length: 3 }, (_, index) => ({ ...track, id: `p1-${index}` })),
      Array.from({ length: 3 }, (_, index) => ({ ...track, id: `p2-${index}` })),
      [{ ...track, id: "p3-last" }],
    ];
    const offsets: number[] = [];
    const bridge = {
      ...base,
      libraryListTracks: async (query: { offset?: number; limit?: number }) => {
        offsets.push(query.offset ?? 0);
        const pageIndex = offsets.length - 1;
        const items = pages[pageIndex] ?? [];
        return {
          items,
          offset: query.offset ?? 0,
          limit: query.limit ?? 100,
          hasMore: pageIndex < pages.length - 1,
          total: 7,
        };
      },
    };
    const adapter = createLibraryAdapter(bridge, { maxPages: 10 });
    const result = await adapter.listAllTracks({ limit: 3 });
    expect(result.items.map(item => item.id)).toEqual([
      "p1-0", "p1-1", "p1-2", "p2-0", "p2-1", "p2-2", "p3-last",
    ]);
    expect(result.pagesLoaded).toBe(3);
    expect(result.hasMore).toBe(false);
    expect(result.truncated).toBe(false);
    expect(result.total).toBe(7);
    expect(offsets).toEqual([0, 3, 6]);
  });

  it("deduplicates rows that repeat across page boundaries", async () => {
    const base = makeMockIpc();
    let call = 0;
    const bridge = {
      ...base,
      libraryListTracks: async (query: { offset?: number }) => {
        call += 1;
        return {
          items: call === 1 ? [track, { ...track, id: "shared" }] : [{ ...track, id: "shared" }, { ...track, id: "tail" }],
          offset: query.offset ?? 0,
          limit: 2,
          hasMore: call === 1,
          total: 3,
        };
      },
    };
    const adapter = createLibraryAdapter(bridge);
    const result = await adapter.listAllTracks({ limit: 2 });
    expect(result.items.map(item => item.id)).toEqual(["track-1", "shared", "tail"]);
  });

  it("stops at the page cap and marks the result truncated", async () => {
    const base = makeMockIpc();
    let calls = 0;
    const bridge = {
      ...base,
      libraryListTracks: async (query: { offset?: number }) => {
        calls += 1;
        return {
          items: [{ ...track, id: `row-${query.offset}` }],
          offset: query.offset ?? 0,
          limit: 1,
          hasMore: true,
        };
      },
    };
    const adapter = createLibraryAdapter(bridge);
    const result = await adapter.listAllTracks({ limit: 1 }, { maxPages: 2 });
    expect(calls).toBe(2);
    expect(result.truncated).toBe(true);
    expect(result.hasMore).toBe(true);
  });

  it("stops instead of looping when the backend promises more but returns an empty page", async () => {
    const base = makeMockIpc();
    let calls = 0;
    const bridge = {
      ...base,
      libraryListTracks: async () => {
        calls += 1;
        return {
          items: calls === 1 ? [track] : [],
          offset: 0,
          limit: 1,
          hasMore: true,
        };
      },
    };
    const adapter = createLibraryAdapter(bridge);
    const result = await adapter.listAllTracks({ limit: 1 });
    expect(calls).toBe(2);
    expect(result.items).toHaveLength(1);
    expect(result.truncated).toBe(true);
  });

  it("uses a default maxPages guard when none is given", async () => {
    const base = makeMockIpc();
    let calls = 0;
    const bridge = {
      ...base,
      libraryListTracks: async (query: { offset?: number }) => {
        calls += 1;
        return {
          items: [{ ...track, id: `row-${query.offset}` }],
          offset: query.offset ?? 0,
          limit: 1,
          hasMore: true,
        };
      },
    };
    const adapter = createLibraryAdapter(bridge);
    const result = await adapter.listAllTracks({ limit: 1 });
    expect(calls).toBe(100);
    expect(result.truncated).toBe(true);
  });
});

describe("F4-A error and contract handling", () => {
  it("normalizes unknown rejections into the ApiError contract", async () => {
    const base = makeMockIpc();
    const bridge = {
      ...base,
      libraryListTracks: async () => {
        throw "plain library failure";
      },
    };
    const adapter = createLibraryAdapter(bridge);
    await expect(adapter.listTracks({})).rejects.toMatchObject({
      code: "INTERNAL",
      message: "plain library failure",
      retryable: false,
    });
    await expect(adapter.listAllTracks()).rejects.toMatchObject({ code: "INTERNAL" });
  });

  it("treats a malformed page payload as an error instead of an empty library", async () => {
    const base = makeMockIpc();
    const bridge = {
      ...base,
      libraryListTracks: async () => ({ items: "not-an-array" }) as unknown as Page<TrackSummary>,
    };
    const adapter = createLibraryAdapter(bridge);
    await expect(adapter.listTracks({})).rejects.toMatchObject({
      code: "INTERNAL",
      message: "Invalid library_list_tracks response",
    });
  });

  it("drops rows with an unusable id and keeps pagination intact", async () => {
    const base = makeMockIpc();
    const bridge = {
      ...base,
      libraryListTracks: async () => ({
        items: [track, { ...track, id: "" }, null as unknown as TrackSummary],
        offset: 0,
        limit: 3,
        hasMore: false,
        total: 3,
      }),
    };
    const adapter = createLibraryAdapter(bridge);
    const result = await adapter.listTracks({});
    expect(result.items).toHaveLength(1);
    expect(result.items[0]?.id).toBe("track-1");
    expect(result.total).toBe(3);
  });

  it("keeps the backend offset/limit when the page omits them", async () => {
    const base = makeMockIpc();
    const bridge = {
      ...base,
      libraryListTracks: async () => ({ items: [track], hasMore: false }) as unknown as Page<TrackSummary>,
    };
    const adapter = createLibraryAdapter(bridge);
    const result = await adapter.listTracks({ offset: 40, limit: 25 });
    expect(result.offset).toBe(40);
    expect(result.limit).toBe(25);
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

describe("F4-D scan and root management", () => {
  it("subscribes to scan events and detaches on unsubscribe", async () => {
    const base = makeMockIpc();
    const adapter = createLibraryAdapter(base);
    const states: unknown[] = [];
    const progresses: unknown[] = [];
    const unsubscribe = await adapter.subscribeScanEvents({
      state: payload => states.push(payload),
      progress: payload => progresses.push(payload),
    });
    expect(base.scanSubscriberCount()).toBe(1);

    const statePayload = { id: "scan-1", status: "running" };
    base.emitScanEvent("state", statePayload);
    base.emitScanEvent("progress", { scanId: "scan-1", processed: 3 });
    expect(states).toEqual([statePayload]);
    expect(progresses).toEqual([{ scanId: "scan-1", processed: 3 }]);

    unsubscribe();
    expect(base.scanSubscriberCount()).toBe(0);
    base.emitScanEvent("state", { id: "scan-2" });
    expect(states).toHaveLength(1);
  });

  it("normalizes a scan subscription rejection into the ApiError contract", async () => {
    const base = makeMockIpc();
    const bridge = {
      ...base,
      subscribeScanEvents: async () => {
        throw "listen failed";
      },
    };
    const adapter = createLibraryAdapter(bridge);
    await expect(adapter.subscribeScanEvents({})).rejects.toMatchObject({
      code: "INTERNAL",
      message: "listen failed",
      retryable: false,
    });
  });

  it("passes root ids and mode through scanStart while null-coalescing omissions", async () => {
    const base = makeMockIpc();
    const args: Array<[unknown, unknown]> = [];
    const bridge = {
      ...base,
      scanStart: async (rootIds?: string[] | null, mode?: string | null) => {
        args.push([rootIds ?? null, mode ?? null]);
        return {} as never;
      },
    };
    const adapter = createLibraryAdapter(bridge);
    await adapter.startScan();
    await adapter.startScan([], "full");
    await adapter.startScan(["root-1"], null);
    expect(args).toEqual([
      [null, null],
      [[], "full"],
      [["root-1"], null],
    ]);
  });

  it("rejects empty ids for root and scan mutations before hitting the bridge", async () => {
    const base = makeMockIpc();
    const adapter = createLibraryAdapter(base);
    const callsBefore = base.calls.length;
    await expect(adapter.addRoot("   ")).rejects.toMatchObject({ code: "VALIDATION" });
    await expect(adapter.removeRoot("")).rejects.toMatchObject({ code: "VALIDATION" });
    await expect(adapter.cancelScan(" ")).rejects.toMatchObject({ code: "VALIDATION" });
    await expect(adapter.getScan("")).rejects.toMatchObject({ code: "VALIDATION" });
    expect(base.calls.length).toBe(callsBefore);
  });

  it("trims ids for root and scan commands and delegates latestScan", async () => {
    const base = makeMockIpc();
    const passed: Array<[string, unknown]> = [];
    const bridge = {
      ...base,
      libraryAddRoot: async (path: string) => {
        passed.push(["add", path]);
        return {} as never;
      },
      libraryRemoveRoot: async (rootId: string) => {
        passed.push(["remove", rootId]);
      },
      scanCancel: async (scanId: string) => {
        passed.push(["cancel", scanId]);
      },
      scanGet: async (scanId: string) => {
        passed.push(["get", scanId]);
        return null;
      },
    };
    const adapter = createLibraryAdapter(bridge);
    await adapter.addRoot("  C:/Music  ");
    await adapter.removeRoot(" root-1 ");
    await adapter.cancelScan(" scan-1 ");
    await adapter.getScan(" scan-1 ");
    expect(await adapter.latestScan()).toBeNull();
    expect(passed).toEqual([
      ["add", "C:/Music"],
      ["remove", "root-1"],
      ["cancel", "scan-1"],
      ["get", "scan-1"],
    ]);
    expect(base.calls).toContain("scan_latest");
  });
});
