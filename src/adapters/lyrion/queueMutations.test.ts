import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  setPlayQueue: vi.fn(),
  setStatusMessage: vi.fn(),
  refreshPrefetchAfterQueueEdit: vi.fn(),
  applyQueueBatchOperation: vi.fn(),
  buildNavidromeQueue: vi.fn(),
  applyQueueAddBehavior: vi.fn(),
  queueIndexOf: vi.fn((queue: unknown[], song: unknown) => queue.indexOf(song)),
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
}));
vi.mock("../../../folia/src/stores/usePlaybackStore", () => ({
  setPlayQueue: mocks.setPlayQueue,
}));

type Song = { id: string; title: string };

interface QueueMutations {
  removeQueueSong(index: number): void;
  moveQueueSongToEnd(index: number): void;
  moveQueueSongToNext(index: number): void;
  moveQueueSong(from: number, to: number): void;
  setQueueOrder(nextQueue: Song[]): void;
  applyQueueBatchOperation(action: string, targetIndices: number[]): boolean;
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
});
