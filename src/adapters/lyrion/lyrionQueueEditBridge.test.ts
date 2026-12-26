import { describe, expect, it, vi } from "vitest";

vi.mock("../../../folia/src/i18n/config", () => ({
  default: { t: (key: string, options?: { defaultValue?: string }) => options?.defaultValue ?? key },
}));

type Song = { id: string };
type QueueSongs = Song[];
type LyrionQueueEditTarget = { queueItemId: string; expectedRevision: number };

interface LyrionPlaybackRuntime {
  removeQueueItem(queueItemId: string, expectedRevision: number): Promise<void>;
  moveQueueItem(queueItemId: string, toIndex: number, expectedRevision: number): Promise<void>;
  refresh(): Promise<void>;
}

interface BridgeModule {
  isLyrionPlaybackActive(): boolean;
  registerLyrionPlaybackRuntime(runtime: LyrionPlaybackRuntime): () => void;
  rememberLyrionQueueEditMeta(
    playQueue: QueueSongs,
    meta: { revision: number; itemIds: string[] },
  ): void;
  lyrionResolveQueueEditTarget(
    playQueue: QueueSongs,
    index: number,
  ): LyrionQueueEditTarget | null;
  lyrionRemoveQueueItem(queueItemId: string, expectedRevision: number): Promise<void>;
  lyrionMoveQueueItem(
    queueItemId: string,
    toIndex: number,
    expectedRevision: number,
  ): Promise<void>;
  lyrionRefreshPlayback(): Promise<void>;
}

// Runtime-computed path keeps root `tsc --noEmit` from pulling Folia sources
// into the root program (Folia is typechecked with its own tsconfig).
const bridgePath = ["../../../folia/src/services/lyrionPlaybackBridge.ts"].join("");
const bridge = (await import(bridgePath)) as BridgeModule;

const songA: Song = { id: "a" };
const songB: Song = { id: "b" };

describe("lyrion queue edit bridge helpers", () => {
  it("resolves queueItemId and expectedRevision from the rendered snapshot only", () => {
    const playQueue: QueueSongs = [songA, songB, songA];
    bridge.rememberLyrionQueueEditMeta(playQueue, {
      revision: 7,
      itemIds: ["qi-a1", "qi-b", "qi-a2"],
    });

    expect(bridge.lyrionResolveQueueEditTarget(playQueue, 0)).toEqual({
      queueItemId: "qi-a1",
      expectedRevision: 7,
    });
    expect(bridge.lyrionResolveQueueEditTarget(playQueue, 1)).toEqual({
      queueItemId: "qi-b",
      expectedRevision: 7,
    });
    expect(bridge.lyrionResolveQueueEditTarget(playQueue, 2)).toEqual({
      queueItemId: "qi-a2",
      expectedRevision: 7,
    });
    expect(bridge.lyrionResolveQueueEditTarget(playQueue, -1)).toBeNull();
    expect(bridge.lyrionResolveQueueEditTarget(playQueue, 3)).toBeNull();
    expect(bridge.lyrionResolveQueueEditTarget(playQueue, 1.5)).toBeNull();
    expect(bridge.lyrionResolveQueueEditTarget([songA], 0)).toBeNull();

    const mismatchedQueue: QueueSongs = [songA];
    bridge.rememberLyrionQueueEditMeta(mismatchedQueue, {
      revision: 7,
      itemIds: ["qi-a1", "qi-extra"],
    });
    expect(bridge.lyrionResolveQueueEditTarget(mismatchedQueue, 0)).toBeNull();
  });

  it("keeps old rendered arrays on their old revision while updating the live array", () => {
    const oldQueue: QueueSongs = [songA, songB, songA];
    bridge.rememberLyrionQueueEditMeta(oldQueue, {
      revision: 7,
      itemIds: ["qi-a1", "qi-b", "qi-a2"],
    });
    const newQueue: QueueSongs = [...oldQueue];
    bridge.rememberLyrionQueueEditMeta(newQueue, {
      revision: 8,
      itemIds: ["qi-a1", "qi-b", "qi-a2"],
    });

    expect(bridge.lyrionResolveQueueEditTarget(oldQueue, 0)).toEqual({
      queueItemId: "qi-a1",
      expectedRevision: 7,
    });
    expect(bridge.lyrionResolveQueueEditTarget(newQueue, 0)).toEqual({
      queueItemId: "qi-a1",
      expectedRevision: 8,
    });

    bridge.rememberLyrionQueueEditMeta(newQueue, {
      revision: 9,
      itemIds: ["qi-x", "qi-y", "qi-z"],
    });
    expect(bridge.lyrionResolveQueueEditTarget(newQueue, 1)).toEqual({
      queueItemId: "qi-y",
      expectedRevision: 9,
    });
    expect(bridge.lyrionResolveQueueEditTarget(oldQueue, 1)).toEqual({
      queueItemId: "qi-b",
      expectedRevision: 7,
    });
  });

  it("is inert without a runtime and forwards to the active runtime", async () => {
    expect(bridge.isLyrionPlaybackActive()).toBe(false);
    await expect(bridge.lyrionRemoveQueueItem("qi-1", 1)).resolves.toBeUndefined();
    await expect(bridge.lyrionMoveQueueItem("qi-1", 0, 1)).resolves.toBeUndefined();
    await expect(bridge.lyrionRefreshPlayback()).resolves.toBeUndefined();

    const removeQueueItem = vi.fn(async () => {});
    const moveQueueItem = vi.fn(async () => {});
    const refresh = vi.fn(async () => {});
    const unregister = bridge.registerLyrionPlaybackRuntime({
      removeQueueItem,
      moveQueueItem,
      refresh,
    });

    expect(bridge.isLyrionPlaybackActive()).toBe(true);
    await bridge.lyrionRemoveQueueItem("qi-2", 3);
    await bridge.lyrionMoveQueueItem("qi-3", 1, 4);
    await bridge.lyrionRefreshPlayback();
    expect(removeQueueItem).toHaveBeenCalledWith("qi-2", 3);
    expect(moveQueueItem).toHaveBeenCalledWith("qi-3", 1, 4);
    expect(refresh).toHaveBeenCalledTimes(1);

    unregister();
    expect(bridge.isLyrionPlaybackActive()).toBe(false);
    await expect(bridge.lyrionRemoveQueueItem("qi-2", 3)).resolves.toBeUndefined();
    await expect(bridge.lyrionMoveQueueItem("qi-3", 1, 4)).resolves.toBeUndefined();
    await expect(bridge.lyrionRefreshPlayback()).resolves.toBeUndefined();
    expect(removeQueueItem).toHaveBeenCalledTimes(1);
    expect(moveQueueItem).toHaveBeenCalledTimes(1);
    expect(refresh).toHaveBeenCalledTimes(1);
  });
});
