import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  setPlayQueue: vi.fn(),
  setStatusMessage: vi.fn(),
  sayStatusResult: vi.fn(),
  refreshPrefetchAfterQueueEdit: vi.fn(),
  applyQueueBatchOperation: vi.fn(),
  buildNavidromeQueue: vi.fn(),
  applyQueueAddBehavior: vi.fn(),
  queueIndexOf: vi.fn((queue: unknown[], song: unknown) => queue.indexOf(song)),
  queueCurrentItem: null as { index: number | null; itemId: string | null } | null,
  queueIdentityStatus: "web" as "web" | "lyrion-valid" | "lyrion-none" | "lyrion-invalid",
}));

vi.mock("../../../folia/src/services/playbackAdapters", () => ({
  buildNavidromeQueue: mocks.buildNavidromeQueue,
}));
vi.mock("../../../folia/src/utils/queueAddBehavior", () => ({
  applyQueueAddBehavior: mocks.applyQueueAddBehavior,
}));
vi.mock("../../../folia/src/utils/playbackNeighbors", () => ({
  queueIndexOf: mocks.queueIndexOf,
}));
vi.mock("../../../folia/src/utils/queueBatchOperations", () => ({
  applyQueueBatchOperation: mocks.applyQueueBatchOperation,
}));
vi.mock("../../../folia/src/services/prefetchService", () => ({
  refreshPrefetchAfterQueueEdit: mocks.refreshPrefetchAfterQueueEdit,
}));
vi.mock("../../../folia/src/stores/useStatusMessageStore", () => ({
  setStatusMessage: mocks.setStatusMessage,
  sayStatusResult: mocks.sayStatusResult,
}));
vi.mock("../../../folia/src/stores/usePlaybackStore", () => ({
  setPlayQueue: mocks.setPlayQueue,
  usePlaybackStore: {
    getState: () => ({
      queueCurrentItem: mocks.queueCurrentItem,
      queueIdentityStatus: mocks.queueIdentityStatus,
    }),
  },
}));
vi.mock("../../../folia/src/i18n/config", () => ({
  default: { t: (key: string, options?: { defaultValue?: string }) => options?.defaultValue ?? key },
}));

type Song = { id: string; title: string };

interface QueueMutations {
  removeQueueSong(index: number): void;
  moveQueueSongToEnd(index: number): void;
  moveQueueSongToNext(index: number): void;
  moveQueueSong(from: number, to: number): void;
  setQueueOrder(nextQueue: Song[]): void;
  applyQueueBatchOperation(action: string, targetIndices: number[]): boolean;
  addNavidromeSongsToQueue(songs: Song[]): void;
}

type CreateQueueMutations = (params: {
  currentSong: Song | null;
  playQueue: Song[];
  persistLastPlaybackCache: (song: Song | null, queue: Song[]) => Promise<void>;
  t: (key: string) => string;
  queueAddBehavior: string;
  audioQuality: string;
  userId?: string | null;
}) => QueueMutations;

interface BridgeModule {
  isLyrionPlaybackActive(): boolean;
  registerLyrionPlaybackRuntime(runtime: {
    removeQueueItem(queueItemId: string, expectedRevision: number): Promise<void>;
    moveQueueItem(queueItemId: string, toIndex: number, expectedRevision: number): Promise<void>;
    refresh(): Promise<void>;
  }): () => void;
  rememberLyrionQueueEditMeta(
    playQueue: Song[],
    meta: { revision: number; itemIds: string[] },
  ): void;
}

// Runtime-computed paths keep root `tsc --noEmit` from pulling Folia sources
// into the root program (Folia is typechecked with its own tsconfig).
const mutationsPath = [
  "../../../folia/src/components/app/player-panel/createQueueMutations.ts",
].join("");
const bridgePath = ["../../../folia/src/services/lyrionPlaybackBridge.ts"].join("");
const mutationsModule = (await import(mutationsPath)) as {
  createQueueMutations?: CreateQueueMutations;
  default?: CreateQueueMutations;
};
const createQueueMutations = (mutationsModule.createQueueMutations ??
  mutationsModule.default) as CreateQueueMutations;
const bridge = (await import(bridgePath)) as BridgeModule;

const song1: Song = { id: "s1", title: "Song 1" };
const song2: Song = { id: "s2", title: "Song 2" };
const song3: Song = { id: "s3", title: "Song 3" };
const trackA1: Song = { id: "track-a", title: "A1" };
const trackA2: Song = { id: "track-a", title: "A2" };
const trackB: Song = { id: "track-b", title: "B" };
const trackB1: Song = { id: "track-b", title: "B1" };
const trackB2: Song = { id: "track-b", title: "B2" };
const trackC: Song = { id: "track-c", title: "C" };

function installLyrionRuntime() {
  const removeQueueItem = vi.fn(async () => {});
  const moveQueueItem = vi.fn(async () => {});
  const refresh = vi.fn(async () => {});
  const unregister = bridge.registerLyrionPlaybackRuntime({
    removeQueueItem,
    moveQueueItem,
    refresh,
  });
  return { removeQueueItem, moveQueueItem, refresh, unregister };
}

function setLyrionCurrent(index: number | null, itemId: string | null): void {
  mocks.queueIdentityStatus = "lyrion-valid";
  mocks.queueCurrentItem = { index, itemId };
}

function makeParams(
  playQueue: Song[],
  currentSong: Song | null,
  persist: (song: Song | null, queue: Song[]) => Promise<void> = vi.fn(async () => {}),
) {
  return {
    currentSong,
    playQueue,
    persistLastPlaybackCache: persist,
    t: (key: string) => key,
    queueAddBehavior: "end",
    audioQuality: "lossless",
    userId: null,
  };
}

describe("createQueueMutations", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.queueCurrentItem = null;
    mocks.queueIdentityStatus = "web";
    mocks.queueIndexOf.mockImplementation((queue: unknown[], song: unknown) =>
      queue.indexOf(song),
    );
    mocks.applyQueueBatchOperation.mockReturnValue({
      nextQueue: [song2, song3],
      affectedCount: 1,
      changed: true,
    });
  });

  it("preserves Web queue editing when the Lyrion runtime is not installed", () => {
    expect(bridge.isLyrionPlaybackActive()).toBe(false);
    const playQueue = [song1, song2, song3];
    const persist = vi.fn(async () => {});
    const mutations = createQueueMutations(makeParams(playQueue, song2, persist));

    mutations.removeQueueSong(1);
    expect(mocks.setPlayQueue).toHaveBeenLastCalledWith([song1, song3]);
    expect(persist).toHaveBeenLastCalledWith(song2, [song1, song3]);
    expect(mocks.refreshPrefetchAfterQueueEdit).toHaveBeenLastCalledWith(
      song2,
      playQueue,
      [song1, song3],
      "lossless",
      null,
    );

    mutations.moveQueueSongToEnd(0);
    expect(mocks.setPlayQueue).toHaveBeenLastCalledWith([song2, song3, song1]);

    mutations.moveQueueSongToNext(0);
    expect(mocks.setPlayQueue).toHaveBeenLastCalledWith([song2, song1, song3]);

    mutations.moveQueueSong(2, 0);
    expect(mocks.setPlayQueue).toHaveBeenLastCalledWith([song3, song1, song2]);

    const order = [song3, song2, song1];
    mutations.setQueueOrder(order);
    expect(mocks.setPlayQueue).toHaveBeenLastCalledWith(order);

    expect(mutations.applyQueueBatchOperation("remove", [0])).toBe(true);
    expect(mocks.setPlayQueue).toHaveBeenLastCalledWith([song2, song3]);
    expect(mocks.setStatusMessage).toHaveBeenCalledWith(
      expect.objectContaining({
        type: "success",
        text: "status.queueBatchRemoved",
        channel: "queue-edit",
      }),
    );
    expect(mocks.setPlayQueue).toHaveBeenCalledTimes(6);
    expect(mocks.setStatusMessage).not.toHaveBeenCalledWith(
      expect.objectContaining({ text: "Queue editing is not available with Lyrion yet" }),
    );
  });

  it("routes Lyrion queue edits through resolved target pairs without local writes", async () => {
    const removeQueueItem = vi.fn(async () => {});
    const moveQueueItem = vi.fn(async () => {});
    const refresh = vi.fn(async () => {});
    const unregister = bridge.registerLyrionPlaybackRuntime({
      removeQueueItem,
      moveQueueItem,
      refresh,
    });

    try {
      expect(bridge.isLyrionPlaybackActive()).toBe(true);
      const playQueue = [song1, song2, song3];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 12,
        itemIds: ["qi-1", "qi-2", "qi-3"],
      });
      setLyrionCurrent(1, "qi-2");
      const persist = vi.fn(async () => {});
      const mutations = createQueueMutations(makeParams(playQueue, song2, persist));

      mutations.removeQueueSong(1);
      mutations.moveQueueSongToEnd(0);
      mutations.moveQueueSongToNext(0);
      mutations.moveQueueSong(2, 0);
      mutations.moveQueueSong(1, 1);
      mutations.moveQueueSongToNext(1);
      await Promise.resolve();

      expect(removeQueueItem).toHaveBeenCalledTimes(1);
      expect(removeQueueItem).toHaveBeenCalledWith("qi-2", 12);
      expect(moveQueueItem.mock.calls).toEqual([
        ["qi-1", 2, 12],
        ["qi-1", 1, 12],
        ["qi-3", 0, 12],
      ]);
      expect(mocks.setPlayQueue).not.toHaveBeenCalled();
      expect(persist).not.toHaveBeenCalled();
      expect(mocks.refreshPrefetchAfterQueueEdit).not.toHaveBeenCalled();

      mutations.setQueueOrder([song3, song2, song1]);
      expect(mutations.applyQueueBatchOperation("remove", [0])).toBe(false);
      expect(mocks.setStatusMessage).toHaveBeenCalledWith(
        expect.objectContaining({ text: "Queue editing is not available with Lyrion yet" }),
      );
      expect(moveQueueItem).toHaveBeenCalledTimes(3);

      const staleQueue = [song1, song2, song3];
      const staleMutations = createQueueMutations(makeParams(staleQueue, song2, persist));
      staleMutations.removeQueueSong(0);
      expect(removeQueueItem).toHaveBeenCalledTimes(1);
      expect(refresh).toHaveBeenCalledTimes(1);
      expect(mocks.setStatusMessage).toHaveBeenCalledWith(
        expect.objectContaining({ text: "Queue has changed; refreshing" }),
      );
    } finally {
      unregister();
    }
    expect(bridge.isLyrionPlaybackActive()).toBe(false);
  });

  it("refuses Lyrion Navidrome enqueue without writing the queue, and keeps Web enqueue", async () => {
    mocks.buildNavidromeQueue.mockReturnValue([song1]);
    mocks.applyQueueAddBehavior.mockReturnValue({
      nextQueue: [song1, song2],
      affectedSongs: [song1],
      changed: true,
    });

    // Web mode: the enqueue writes the store as before.
    const webMutations = createQueueMutations(makeParams([song2], song2));
    webMutations.addNavidromeSongsToQueue([song1]);
    expect(mocks.setPlayQueue).toHaveBeenLastCalledWith([song1, song2]);
    expect(mocks.sayStatusResult).not.toHaveBeenCalled();

    // Lyrion mode: the enqueue is refused and the store is left alone.
    const unregister = bridge.registerLyrionPlaybackRuntime({
      removeQueueItem: vi.fn(async () => {}),
      moveQueueItem: vi.fn(async () => {}),
      refresh: vi.fn(async () => {}),
    });
    try {
      expect(bridge.isLyrionPlaybackActive()).toBe(true);
      const persist = vi.fn(async () => {});
      const mutations = createQueueMutations(makeParams([song2], song2, persist));
      mutations.addNavidromeSongsToQueue([song1]);
      expect(mocks.setPlayQueue).not.toHaveBeenCalledTimes(2);
      expect(persist).not.toHaveBeenCalled();
      expect(mocks.sayStatusResult).toHaveBeenCalledWith(
        expect.objectContaining({ type: "info", channel: "queue-edit" }),
      );
    } finally {
      unregister();
    }
    expect(bridge.isLyrionPlaybackActive()).toBe(false);
  });

  it("does not optimistically mutate the queue when a Lyrion remove fails", async () => {
    const removeQueueItem = vi.fn(async () => {
      throw { code: "CONFLICT", message: "cannot remove the currently playing queue item", retryable: false };
    });
    const unregister = bridge.registerLyrionPlaybackRuntime({
      removeQueueItem,
      moveQueueItem: vi.fn(async () => {}),
      refresh: vi.fn(async () => {}),
    });

    try {
      const playQueue = [song1, song2, song3];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 4,
        itemIds: ["qi-1", "qi-2", "qi-3"],
      });
      const persist = vi.fn(async () => {});
      const mutations = createQueueMutations(makeParams(playQueue, song1, persist));

      mutations.removeQueueSong(0);
      await Promise.resolve();
      await Promise.resolve();

      expect(removeQueueItem).toHaveBeenCalledWith("qi-1", 4);
      expect(mocks.setPlayQueue).not.toHaveBeenCalled();
      expect(persist).not.toHaveBeenCalled();
      expect(mocks.refreshPrefetchAfterQueueEdit).not.toHaveBeenCalled();
      expect(playQueue).toEqual([song1, song2, song3]);
    } finally {
      unregister();
    }
  });

  it("moves B after the authoritative current duplicate track when A2 is current", async () => {
    const runtime = installLyrionRuntime();
    try {
      const playQueue = [trackA1, trackB, trackA2];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 12,
        itemIds: ["qi-1", "qi-2", "qi-3"],
      });
      setLyrionCurrent(2, "qi-3");
      const persist = vi.fn(async () => {});
      const mutations = createQueueMutations(makeParams(playQueue, trackA2, persist));

      mutations.moveQueueSongToNext(1);
      await Promise.resolve();

      expect(runtime.moveQueueItem.mock.calls).toEqual([["qi-2", 2, 12]]);
      expect(runtime.removeQueueItem).not.toHaveBeenCalled();
      expect(runtime.refresh).not.toHaveBeenCalled();
      expect(mocks.setPlayQueue).not.toHaveBeenCalled();
      expect(persist).not.toHaveBeenCalled();
    } finally {
      runtime.unregister();
    }
  });

  it("keeps B already next to A1 as a no-op and still targets the clicked duplicate row", async () => {
    const runtime = installLyrionRuntime();
    try {
      const playQueue = [trackA1, trackB, trackA2];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 7,
        itemIds: ["qi-1", "qi-2", "qi-3"],
      });
      setLyrionCurrent(0, "qi-1");
      const mutations = createQueueMutations(makeParams(playQueue, trackA1));

      mutations.moveQueueSongToNext(1);
      await Promise.resolve();
      expect(runtime.moveQueueItem).not.toHaveBeenCalled();

      mutations.moveQueueSongToNext(2);
      await Promise.resolve();
      expect(runtime.moveQueueItem.mock.calls).toEqual([["qi-3", 1, 7]]);
      expect(runtime.refresh).not.toHaveBeenCalled();
    } finally {
      runtime.unregister();
    }
  });

  it("moves only the clicked B2 when duplicate-B rows share the same track id", async () => {
    const runtime = installLyrionRuntime();
    try {
      const playQueue = [trackA1, trackB1, trackB2, trackA2];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 21,
        itemIds: ["qi-1", "qi-2", "qi-3", "qi-4"],
      });
      setLyrionCurrent(3, "qi-4");
      const mutations = createQueueMutations(makeParams(playQueue, trackA2));

      mutations.moveQueueSongToNext(2);
      await Promise.resolve();

      expect(runtime.moveQueueItem.mock.calls).toEqual([["qi-3", 3, 21]]);
      expect(mocks.setPlayQueue).not.toHaveBeenCalled();
    } finally {
      runtime.unregister();
    }
  });

  it("moves the clicked row when current and target share a track id but have different QueueItemIds", async () => {
    const runtime = installLyrionRuntime();
    try {
      const playQueue = [trackA1, trackB, trackA2];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 31,
        itemIds: ["qi-1", "qi-2", "qi-3"],
      });

      setLyrionCurrent(0, "qi-1");
      let mutations = createQueueMutations(makeParams(playQueue, trackA1));
      mutations.moveQueueSongToNext(2);
      await Promise.resolve();
      expect(runtime.moveQueueItem.mock.calls).toEqual([["qi-3", 1, 31]]);

      setLyrionCurrent(2, "qi-3");
      mutations = createQueueMutations(makeParams(playQueue, trackA2));
      mutations.moveQueueSongToNext(0);
      await Promise.resolve();
      expect(runtime.moveQueueItem.mock.calls).toEqual([
        ["qi-3", 1, 31],
        ["qi-1", 2, 31],
      ]);
    } finally {
      runtime.unregister();
    }
  });

  it("rejects and refreshes when the authoritative current index is out of range", async () => {
    const runtime = installLyrionRuntime();
    try {
      const playQueue = [trackA1, trackB, trackA2];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 12,
        itemIds: ["qi-1", "qi-2", "qi-3"],
      });
      setLyrionCurrent(3, "qi-4");
      const mutations = createQueueMutations(makeParams(playQueue, trackA2));

      mutations.moveQueueSongToNext(1);
      await Promise.resolve();

      expect(runtime.moveQueueItem).not.toHaveBeenCalled();
      expect(runtime.refresh).toHaveBeenCalledTimes(1);
      expect(mocks.setStatusMessage).toHaveBeenCalledWith(
        expect.objectContaining({ text: "Queue has changed; refreshing" }),
      );
      expect(mocks.setPlayQueue).not.toHaveBeenCalled();
    } finally {
      runtime.unregister();
    }
  });

  it("rejects and refreshes when the current itemId does not match the row metadata", async () => {
    const runtime = installLyrionRuntime();
    try {
      const playQueue = [trackA1, trackB, trackA2];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 12,
        itemIds: ["qi-1", "qi-2", "qi-3"],
      });
      setLyrionCurrent(2, "qi-1");
      const mutations = createQueueMutations(makeParams(playQueue, trackA2));

      mutations.moveQueueSongToNext(1);
      await Promise.resolve();

      expect(runtime.moveQueueItem).not.toHaveBeenCalled();
      expect(runtime.refresh).toHaveBeenCalledTimes(1);
      expect(mocks.setStatusMessage).toHaveBeenCalledWith(
        expect.objectContaining({ text: "Queue has changed; refreshing" }),
      );
      expect(mocks.setPlayQueue).not.toHaveBeenCalled();
    } finally {
      runtime.unregister();
    }
  });

  it("rejects and refreshes when the target QueueItemId or queue metadata is missing or invalid", async () => {
    const runtime = installLyrionRuntime();
    try {
      // The queue array was never mirrored by the runtime: no metadata at all.
      const staleQueue = [trackA1, trackB, trackA2];
      setLyrionCurrent(2, "qi-3");
      const staleMutations = createQueueMutations(makeParams(staleQueue, trackA2));
      staleMutations.moveQueueSongToNext(1);
      await Promise.resolve();
      expect(runtime.moveQueueItem).not.toHaveBeenCalled();
      expect(runtime.refresh).toHaveBeenCalledTimes(1);

      // The clicked row has no QueueItemId while the current row is still valid.
      const invalidTargetQueue = [trackA1, trackB, trackA2];
      bridge.rememberLyrionQueueEditMeta(invalidTargetQueue, {
        revision: 14,
        itemIds: ["qi-1", "", "qi-3"],
      });
      setLyrionCurrent(2, "qi-3");
      const invalidTargetMutations = createQueueMutations(
        makeParams(invalidTargetQueue, trackA2),
      );
      invalidTargetMutations.moveQueueSongToNext(1);
      await Promise.resolve();
      expect(runtime.moveQueueItem).not.toHaveBeenCalled();
      expect(runtime.refresh).toHaveBeenCalledTimes(2);

      // Metadata itemIds do not align in length with this queue array.
      const misalignedQueue = [trackA1, trackB, trackA2];
      bridge.rememberLyrionQueueEditMeta(misalignedQueue, {
        revision: 15,
        itemIds: ["qi-1", "qi-2"],
      });
      setLyrionCurrent(0, "qi-1");
      const misalignedMutations = createQueueMutations(makeParams(misalignedQueue, trackA1));
      misalignedMutations.moveQueueSongToNext(1);
      await Promise.resolve();
      expect(runtime.moveQueueItem).not.toHaveBeenCalled();
      expect(runtime.refresh).toHaveBeenCalledTimes(3);
      expect(mocks.setPlayQueue).not.toHaveBeenCalled();
    } finally {
      runtime.unregister();
    }
  });

  it("does not move or refresh when the clicked row is the current QueueItemId", async () => {
    const runtime = installLyrionRuntime();
    try {
      const playQueue = [trackA1, trackB, trackA2];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 12,
        itemIds: ["qi-1", "qi-2", "qi-3"],
      });
      setLyrionCurrent(2, "qi-3");
      const mutations = createQueueMutations(makeParams(playQueue, trackA2));

      mutations.moveQueueSongToNext(2);
      await Promise.resolve();

      expect(runtime.moveQueueItem).not.toHaveBeenCalled();
      expect(runtime.refresh).not.toHaveBeenCalled();
      expect(mocks.setPlayQueue).not.toHaveBeenCalled();
    } finally {
      runtime.unregister();
    }
  });

  it("computes list-index from/to so Rust applies Shuffle semantics to unplayed rows", async () => {
    const runtime = installLyrionRuntime();
    try {
      const playQueue = [trackA1, trackB, trackA2, trackC];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 40,
        itemIds: ["qi-1", "qi-2", "qi-3", "qi-4"],
      });
      setLyrionCurrent(2, "qi-3");
      const mutations = createQueueMutations(makeParams(playQueue, trackA2));

      mutations.moveQueueSongToNext(1);
      mutations.moveQueueSongToNext(0);
      mutations.moveQueueSongToNext(3);
      await Promise.resolve();

      expect(runtime.moveQueueItem.mock.calls).toEqual([
        ["qi-2", 2, 40],
        ["qi-1", 2, 40],
      ]);
    } finally {
      runtime.unregister();
    }
  });

  it("rejects and refreshes when Lyrion identity status is not valid", async () => {
    const runtime = installLyrionRuntime();
    try {
      const playQueue = [trackA1, trackB, trackA2];
      bridge.rememberLyrionQueueEditMeta(playQueue, {
        revision: 12,
        itemIds: ["qi-1", "qi-2", "qi-3"],
      });

      mocks.queueIdentityStatus = "lyrion-invalid";
      mocks.queueCurrentItem = { index: 2, itemId: "qi-3" };
      let mutations = createQueueMutations(makeParams(playQueue, trackA2));
      mutations.moveQueueSongToNext(1);
      await Promise.resolve();
      expect(runtime.moveQueueItem).not.toHaveBeenCalled();
      expect(runtime.refresh).toHaveBeenCalledTimes(1);

      mocks.queueIdentityStatus = "lyrion-none";
      mocks.queueCurrentItem = { index: null, itemId: null };
      mutations = createQueueMutations(makeParams(playQueue, trackA2));
      mutations.moveQueueSongToNext(1);
      await Promise.resolve();
      expect(runtime.moveQueueItem).not.toHaveBeenCalled();
      expect(runtime.refresh).toHaveBeenCalledTimes(2);
      expect(mocks.setPlayQueue).not.toHaveBeenCalled();
    } finally {
      runtime.unregister();
    }
  });

  it("keeps Web moveQueueSongToNext behavior unchanged without Lyrion identity", async () => {
    const playQueue = [trackA1, trackB, trackA2];
    mocks.queueIndexOf.mockImplementation((queue: unknown[], song: unknown) =>
      (queue as Song[]).findIndex(item => item.id === (song as Song).id),
    );
    const mutations = createQueueMutations(makeParams(playQueue, trackA2));
    expect(bridge.isLyrionPlaybackActive()).toBe(false);

    mutations.moveQueueSongToNext(2);

    expect(mocks.setPlayQueue).toHaveBeenLastCalledWith([trackA1, trackA2, trackB]);
    expect(mocks.setStatusMessage).not.toHaveBeenCalledWith(
      expect.objectContaining({ text: "Queue has changed; refreshing" }),
    );
  });
});
