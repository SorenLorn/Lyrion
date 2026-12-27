import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueueSnapshot, TrackSummary } from "../../lib/types";
import { makeQueueSnapshot } from "../../test/mockIpc";

const mocks = vi.hoisted(() => {
  const playbackState: Record<string, unknown> = {
    playQueue: [],
    currentSong: null,
    queueCurrentItem: null,
    queueIdentityStatus: "web",
    audioSrc: null,
    playerState: "IDLE",
    isLoadingToPlay: false,
    duration: 0,
    isFmMode: false,
    playbackRoute: "web",
    transitionDisplay: null,
    lyrics: null,
    cachedCoverUrl: null,
    currentLineIndex: -1,
    handoffLineIndex: -1,
    lyricTimelineOffsetMs: 0,
  };
  const audioState: Record<string, unknown> = {
    volume: 1,
    isMuted: false,
    loopMode: "off",
    audioOutputDeviceId: "",
  };
  return {
    playbackState,
    audioState,
    makeSongCurrent: vi.fn((song: unknown) => {
      playbackState.currentSong = song;
    }),
    sayStatusResult: vi.fn(),
    mapTrackToFoliaSong: vi.fn((track: TrackSummary) => ({
      id: track.id,
      title: track.title,
      artist: track.artistDisplay,
    })),
    getLocalSongId: vi.fn((song: { id: string }) => `local-${song.id}`),
    getPlaybackSongKey: vi.fn((song: { localRef?: { songId?: string }; id?: string } | null) =>
      song?.localRef?.songId ?? song?.id ?? "",
    ),
    isLyrionTrackUnavailable: vi.fn(() => false),
  };
});

vi.mock("./libraryAdapter", () => ({
  mapTrackToFoliaSong: mocks.mapTrackToFoliaSong,
}));
vi.mock("../../../folia/src/i18n/config", () => ({
  default: { t: (key: string, options?: { defaultValue?: string }) => options?.defaultValue ?? key },
}));
vi.mock("../../../folia/src/components/app/playback/currentSong", () => ({
  makeSongCurrent: mocks.makeSongCurrent,
}));
vi.mock("../../../folia/src/stores/useAudioSettingsStore", () => ({
  useAudioSettingsStore: {
    getState: () => mocks.audioState,
    setState: (partial: Record<string, unknown>) => Object.assign(mocks.audioState, partial),
  },
}));
vi.mock("../../../folia/src/stores/usePlaybackStore", () => ({
  usePlaybackStore: {
    getState: () => mocks.playbackState,
    setState: (partial: Record<string, unknown>) => Object.assign(mocks.playbackState, partial),
  },
}));
vi.mock("../../../folia/src/types", () => ({
  PlayerState: { PLAYING: "PLAYING", PAUSED: "PAUSED", IDLE: "IDLE" },
}));
vi.mock("../../../folia/src/utils/appPlaybackGuards", () => ({
  getPlaybackSongKey: mocks.getPlaybackSongKey,
}));
vi.mock("../../../folia/src/services/playbackAdapters", () => ({
  getLocalSongId: mocks.getLocalSongId,
}));
vi.mock("../../../folia/src/stores/useStatusMessageStore", () => ({
  sayStatusResult: mocks.sayStatusResult,
}));
vi.mock("../../../folia/src/services/lyrionLibraryBridge", () => ({
  isLyrionTrackUnavailable: mocks.isLyrionTrackUnavailable,
}));

interface BridgeModule {
  isLyrionPlaybackActive(): boolean;
  getLyrionPlaybackRuntime(): {
    removeQueueItem(queueItemId: string, expectedRevision: number): Promise<void>;
    moveQueueItem(queueItemId: string, toIndex: number, expectedRevision: number): Promise<void>;
    refresh(): Promise<void>;
  } | null;
  lyrionResolveQueueEditTarget(
    playQueue: unknown[],
    index: number,
  ): { queueItemId: string; expectedRevision: number } | null;
}

// Runtime-computed paths keep root `tsc --noEmit` from pulling Folia sources
// into the root program (Folia is typechecked with its own tsconfig).
const runtimePath = ["../../../folia/src/services/lyrionPlaybackRuntime.ts"].join("");
const bridgePath = ["../../../folia/src/services/lyrionPlaybackBridge.ts"].join("");
const runtimeModule = (await import(runtimePath)) as {
  installLyrionPlaybackRuntime: (bridge: { playerAdapter: unknown }) => () => void;
};
const bridge = (await import(bridgePath)) as BridgeModule;

function makeTrack(id: string, title: string): TrackSummary {
  return {
    id,
    providerId: "local",
    title,
    artistDisplay: "Artist",
    artists: ["Artist"],
    albumId: "album-1",
    albumTitle: "Album",
    trackNo: 1,
    discNo: 1,
    durationMs: 5000,
    year: 2026,
    format: "wav",
    coverKey: null,
    availability: "playable",
    availabilityReason: null,
    isLocal: true,
  };
}

const trackAFirst = makeTrack("track-a", "First A");
const trackB = makeTrack("track-b", "Track B");
const trackASecond = makeTrack("track-a", "Second A");

function makeSnapshot(queue: QueueSnapshot, trackId: string | null, currentIndex: number | null) {
  return {
    state: "PAUSED",
    isLoadingToPlay: false,
    status: "paused",
    buffering: false,
    trackId,
    positionMs: 1000,
    atUnixMs: 10_000,
    durationMs: 5000,
    volume: 0.8,
    muted: false,
    outputDevice: null,
    repeat: queue.repeat,
    shuffle: queue.shuffle,
    queueTrackIds: queue.items.map((item) => item.id),
    queueItemIds: queue.itemIds,
    queueItems: queue.items,
    currentIndex,
    queue,
    epoch: 2,
    revision: 1,
    playbackError: null,
    lastError: null,
    connection: "ready",
    loadError: null,
    commandError: null,
    syncPending: false,
  };
}

describe("lyrion playback runtime queue editing integration", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.playbackState.playQueue = [];
    mocks.playbackState.currentSong = null;
    mocks.playbackState.queueCurrentItem = null;
    mocks.playbackState.queueIdentityStatus = "web";
    mocks.audioState.volume = 1;
    mocks.audioState.isMuted = false;
    mocks.audioState.loopMode = "off";
    mocks.audioState.audioOutputDeviceId = "";
  });

  afterEach(() => {
    expect(bridge.isLyrionPlaybackActive()).toBe(false);
  });

  it("tracks rendered queue metadata, duplicate current tracks, and forwards edit commands", async () => {
    let snapshot = makeSnapshot(
      makeQueueSnapshot({
        revision: 5,
        currentIndex: 2,
        items: [trackAFirst, trackB, trackASecond],
        itemIds: ["qi-a1", "qi-b", "qi-a2"],
      }),
      "track-a",
      2,
    );
    const listeners = new Set<() => void>();
    const adapter = {
      getSnapshot: () => snapshot,
      subscribe: (listener: () => void) => {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
      getPositionSeconds: () => 1,
      refresh: vi.fn(async () => {}),
      removeQueueItem: vi.fn(async () => snapshot.queue),
      moveQueueItem: vi.fn(async () => snapshot.queue),
    };
    const emit = () => {
      for (const listener of [...listeners]) listener();
    };

    const uninstall = runtimeModule.installLyrionPlaybackRuntime({ playerAdapter: adapter });
    try {
      expect(bridge.isLyrionPlaybackActive()).toBe(true);
      expect(mocks.playbackState.queueIdentityStatus).toBe("lyrion-valid");
      const liveQueue = mocks.playbackState.playQueue as unknown[];
      expect(liveQueue).toHaveLength(3);
      expect(mocks.makeSongCurrent).toHaveBeenCalledWith(
        expect.objectContaining({ title: "Second A" }),
      );
      expect(mocks.playbackState.queueCurrentItem).toEqual({
        index: 2,
        itemId: "qi-a2",
      });
      expect(bridge.lyrionResolveQueueEditTarget(liveQueue, 0)).toEqual({
        queueItemId: "qi-a1",
        expectedRevision: 5,
      });
      expect(bridge.lyrionResolveQueueEditTarget(liveQueue, 1)).toEqual({
        queueItemId: "qi-b",
        expectedRevision: 5,
      });
      expect(bridge.lyrionResolveQueueEditTarget(liveQueue, 2)).toEqual({
        queueItemId: "qi-a2",
        expectedRevision: 5,
      });

      // Same rendered sequence, newer revision: the live array stays and its
      // metadata is refreshed to the newest revision.
      snapshot = {
        ...snapshot,
        queue: { ...snapshot.queue, revision: 6 },
      };
      emit();
      expect(mocks.playbackState.playQueue).toBe(liveQueue);
      expect(bridge.lyrionResolveQueueEditTarget(liveQueue, 0)).toEqual({
        queueItemId: "qi-a1",
        expectedRevision: 6,
      });
      expect(mocks.playbackState.queueCurrentItem).toEqual({
        index: 2,
        itemId: "qi-a2",
      });

      // Sequence change replaces the store array; the old rendered array keeps
      // its old revision while the new array receives the new one.
      snapshot = {
        ...snapshot,
        trackId: "track-b",
        currentIndex: 0,
        queue: makeQueueSnapshot({
          revision: 7,
          currentIndex: 0,
          items: [trackB, trackAFirst, trackASecond],
          itemIds: ["qi-b", "qi-a1", "qi-a2"],
        }),
      };
      emit();
      const nextQueue = mocks.playbackState.playQueue as unknown[];
      expect(nextQueue).not.toBe(liveQueue);
      expect(bridge.lyrionResolveQueueEditTarget(liveQueue, 0)).toEqual({
        queueItemId: "qi-a1",
        expectedRevision: 6,
      });
      expect(bridge.lyrionResolveQueueEditTarget(nextQueue, 0)).toEqual({
        queueItemId: "qi-b",
        expectedRevision: 7,
      });
      expect(mocks.playbackState.queueCurrentItem).toEqual({
        index: 0,
        itemId: "qi-b",
      });

      // Moving the current duplicate-track entry keeps its QueueItemId and
      // moves the authoritative index with it.
      snapshot = {
        ...snapshot,
        trackId: "track-a",
        currentIndex: 0,
        queue: makeQueueSnapshot({
          revision: 8,
          currentIndex: 0,
          items: [trackASecond, trackAFirst, trackB],
          itemIds: ["qi-a2", "qi-a1", "qi-b"],
        }),
      };
      emit();
      expect(mocks.playbackState.queueCurrentItem).toEqual({
        index: 0,
        itemId: "qi-a2",
      });
      expect((mocks.playbackState.playQueue as Array<{ title?: string }>).map((song) => song.title)).toEqual([
        "Second A",
        "First A",
        "Track B",
      ]);

      const runtime = bridge.getLyrionPlaybackRuntime();
      expect(runtime).not.toBeNull();
      await runtime?.removeQueueItem("qi-a1", 7);
      expect(adapter.removeQueueItem).toHaveBeenCalledWith("qi-a1", 7);
      await runtime?.moveQueueItem("qi-b", 2, 8);
      expect(adapter.moveQueueItem).toHaveBeenCalledWith("qi-b", 2, 8);
      await runtime?.refresh();
      expect(adapter.refresh).toHaveBeenCalledTimes(1);

      snapshot = {
        ...snapshot,
        trackId: null,
        currentIndex: null,
        queue: makeQueueSnapshot({ revision: 9, currentIndex: null, items: [], itemIds: [] }),
      };
      emit();
      expect(mocks.playbackState.queueCurrentItem).toEqual({ index: null, itemId: null });
      expect(mocks.playbackState.queueIdentityStatus).toBe("lyrion-none");
    } finally {
      uninstall();
    }
    expect(mocks.playbackState.queueCurrentItem).toBeNull();
    expect(mocks.playbackState.queueIdentityStatus).toBe("web");
  });

  it("fails closed when the authoritative index does not match the playing track (no client re-derivation)", async () => {
    let snapshot = makeSnapshot(
      makeQueueSnapshot({
        revision: 1,
        currentIndex: 1,
        items: [trackAFirst, trackASecond],
        itemIds: ["qi-a1", "qi-a2"],
      }),
      "track-a",
      1,
    );
    const listeners = new Set<() => void>();
    const adapter = {
      getSnapshot: () => snapshot,
      subscribe: (listener: () => void) => {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
      getPositionSeconds: () => 1,
      refresh: vi.fn(async () => {}),
      removeQueueItem: vi.fn(async () => snapshot.queue),
      moveQueueItem: vi.fn(async () => snapshot.queue),
    };
    const emit = () => {
      for (const listener of [...listeners]) listener();
    };

    const uninstall = runtimeModule.installLyrionPlaybackRuntime({ playerAdapter: adapter });
    try {
      // Authoritative index 1 -> the second duplicate entry.
      emit();
      expect(mocks.makeSongCurrent).toHaveBeenCalledWith(
        expect.objectContaining({ title: "Second A" }),
      );

      // Mismatch: the authoritative index now points at a different track
      // while `trackId` still names a duplicate elsewhere. The client must not
      // re-derive the index via findIndex (it would resolve the first
      // duplicate and show the wrong song); it fails closed instead.
      snapshot = {
        ...snapshot,
        trackId: "track-a",
        currentIndex: 0,
        queue: makeQueueSnapshot({
          revision: 2,
          currentIndex: 0,
          items: [trackB, trackAFirst],
          itemIds: ["qi-b", "qi-a1"],
        }),
      };
      emit();
      // The client must not re-derive the index via findIndex (it would
      // resolve the first duplicate and show "First A"); the mismatch falls
      // back to the cached song for the same trackId, so the correct duplicate
      // ("Second A") stays and the wrong one never appears.
      expect(mocks.playbackState.currentSong).toEqual(
        expect.objectContaining({ title: "Second A" }),
      );
      expect(mocks.playbackState.queueCurrentItem).toEqual({ index: 0, itemId: "qi-b" });
    } finally {
      uninstall();
    }
    expect(mocks.playbackState.queueCurrentItem).toBeNull();
    expect(mocks.playbackState.queueIdentityStatus).toBe("web");
  });

  it("fails closed while the adapter is not ready or sync is pending, then restores identity", async () => {
    let snapshot = makeSnapshot(
      makeQueueSnapshot({
        revision: 1,
        currentIndex: 0,
        items: [trackB],
        itemIds: ["qi-b"],
      }),
      "track-b",
      0,
    );
    const listeners = new Set<() => void>();
    const adapter = {
      getSnapshot: () => snapshot,
      subscribe: (listener: () => void) => {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
      getPositionSeconds: () => 0,
      refresh: vi.fn(async () => {}),
      removeQueueItem: vi.fn(async () => snapshot.queue),
      moveQueueItem: vi.fn(async () => snapshot.queue),
    };
    const emit = () => {
      for (const listener of [...listeners]) listener();
    };

    snapshot = { ...snapshot, connection: "loading", syncPending: false };
    const uninstall = runtimeModule.installLyrionPlaybackRuntime({ playerAdapter: adapter });
    try {
      // Not ready yet: fail closed.
      expect(mocks.playbackState.queueIdentityStatus).toBe("lyrion-invalid");
      expect(mocks.playbackState.queueCurrentItem).toEqual({ index: null, itemId: null });

      // Ready: accurate identity.
      snapshot = { ...snapshot, connection: "ready", syncPending: false };
      emit();
      expect(mocks.playbackState.queueIdentityStatus).toBe("lyrion-valid");
      expect(mocks.playbackState.queueCurrentItem).toEqual({ index: 0, itemId: "qi-b" });

      // Pending sync: fail closed again.
      snapshot = { ...snapshot, syncPending: true };
      emit();
      expect(mocks.playbackState.queueIdentityStatus).toBe("lyrion-invalid");
      expect(mocks.playbackState.queueCurrentItem).toEqual({ index: null, itemId: null });

      // Recovered: identity restored from the new snapshot.
      snapshot = { ...snapshot, syncPending: false };
      emit();
      expect(mocks.playbackState.queueIdentityStatus).toBe("lyrion-valid");
      expect(mocks.playbackState.queueCurrentItem).toEqual({ index: 0, itemId: "qi-b" });
    } finally {
      uninstall();
    }
    expect(mocks.playbackState.queueIdentityStatus).toBe("web");
    expect(mocks.playbackState.queueCurrentItem).toBeNull();
  });
});
