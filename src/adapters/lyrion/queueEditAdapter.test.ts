import { describe, expect, it } from "vitest";
import type { PlayerStateView, QueueSnapshot, TrackSummary } from "../../lib/types";
import { makeMockIpc, makePlaybackSnapshot, makeQueueSnapshot } from "../../test/mockIpc";
import { createPlayerAdapter } from "./playerAdapter";

const flush = async () => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
};

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeTrack(id: string, title: string = id): TrackSummary {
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

const track1 = makeTrack("track-1", "First Track");
const track2 = makeTrack("track-2", "Second Track");
const track3 = makeTrack("track-3", "Third Track");

function makeQueue(
  items: TrackSummary[] = [track1, track2, track3],
  itemIds: string[] = ["qi-1", "qi-2", "qi-3"],
  overrides: Partial<QueueSnapshot> = {},
): QueueSnapshot {
  return makeQueueSnapshot({
    revision: 5,
    currentIndex: 0,
    items,
    itemIds,
    ...overrides,
  });
}

function makeInitialView(): PlayerStateView {
  return {
    playback: makePlaybackSnapshot({
      status: "paused",
      trackId: "track-1",
      positionMs: 1200,
      durationMs: 5000,
      epoch: 3,
      revision: 2,
    }),
    queue: makeQueue(),
  };
}

function makeBridge(initial: PlayerStateView) {
  const view = initial;
  const editCalls: Array<{ name: string; args: unknown[] }> = [];
  const mock = makeMockIpc({ player: view });
  mock.playerGetState = async () => {
    mock.calls.push("player_get_state");
    return { playback: view.playback, queue: view.queue };
  };
  mock.playerGetQueue = async () => {
    mock.calls.push("player_get_queue");
    return view.queue;
  };
  mock.playerRemoveQueueItem = async (queueItemId, expectedRevision) => {
    editCalls.push({ name: "player_remove_queue_item", args: [queueItemId, expectedRevision] });
    return view.queue;
  };
  mock.playerMoveQueueItem = async (queueItemId, toIndex, expectedRevision) => {
    editCalls.push({
      name: "player_move_queue_item",
      args: [queueItemId, toIndex, expectedRevision],
    });
    return view.queue;
  };
  return { bridge: mock, view, editCalls };
}

async function startedAdapter(view: PlayerStateView = makeInitialView()) {
  const rig = makeBridge(view);
  const adapter = createPlayerAdapter(rig.bridge);
  const stop = adapter.start();
  await flush();
  rig.bridge.calls.length = 0;
  return { ...rig, adapter, stop };
}

describe("player adapter queue editing", () => {
  it("applies authoritative QueueSnapshot returned by remove/move without touching playback", async () => {
    const view = makeInitialView();
    const { bridge, editCalls, adapter, stop } = await startedAdapter(view);

    const removedQueue = makeQueue([track1, track2], ["qi-1", "qi-2"], {
      revision: 6,
      currentIndex: 0,
    });
    bridge.playerRemoveQueueItem = async (queueItemId, expectedRevision) => {
      editCalls.push({ name: "player_remove_queue_item", args: [queueItemId, expectedRevision] });
      view.queue = removedQueue;
      return removedQueue;
    };

    const removed = await adapter.removeQueueItem("qi-3", 5);
    expect(removed).toEqual(removedQueue);
    expect(editCalls).toEqual([{ name: "player_remove_queue_item", args: ["qi-3", 5] }]);
    expect(adapter.getSnapshot()).toMatchObject({
      queue: removedQueue,
      queueTrackIds: ["track-1", "track-2"],
      queueItemIds: ["qi-1", "qi-2"],
      currentIndex: 0,
      trackId: "track-1",
      positionMs: 1200,
      epoch: 3,
      state: "PAUSED",
      syncPending: false,
      commandError: null,
    });

    const movedQueue = makeQueue([track1, track3, track2], ["qi-1", "qi-3", "qi-2"], {
      revision: 7,
      currentIndex: 0,
    });
    bridge.playerMoveQueueItem = async (queueItemId, toIndex, expectedRevision) => {
      editCalls.push({
        name: "player_move_queue_item",
        args: [queueItemId, toIndex, expectedRevision],
      });
      view.queue = movedQueue;
      return movedQueue;
    };

    const moved = await adapter.moveQueueItem("qi-3", 1, 6);
    expect(moved).toEqual(movedQueue);
    expect(editCalls[1]).toEqual({
      name: "player_move_queue_item",
      args: ["qi-3", 1, 6],
    });
    expect(adapter.getSnapshot()).toMatchObject({
      queue: movedQueue,
      queueTrackIds: ["track-1", "track-3", "track-2"],
      queueItemIds: ["qi-1", "qi-3", "qi-2"],
      currentIndex: 0,
      trackId: "track-1",
      positionMs: 1200,
      epoch: 3,
      state: "PAUSED",
    });
    stop();
  });

  it("rejects conflicts without optimistic mutation, refreshes authoritative state, and never auto-retries", async () => {
    const { bridge, view, editCalls, adapter, stop } = await startedAdapter();

    let removeCalls = 0;
    bridge.playerRemoveQueueItem = async (queueItemId, expectedRevision) => {
      removeCalls += 1;
      editCalls.push({ name: "player_remove_queue_item", args: [queueItemId, expectedRevision] });
      throw { code: "CONFLICT", message: "queue revision mismatch", retryable: false };
    };

    const authoritative = makeQueue([track1, track2, track3], ["qi-1", "qi-2", "qi-3"], {
      revision: 6,
      currentIndex: 1,
    });
    view.queue = authoritative;
    const getQueueBefore = bridge.calls.filter((name) => name === "player_get_queue").length;

    await expect(adapter.removeQueueItem("qi-2", 5)).rejects.toMatchObject({
      code: "CONFLICT",
      message: "queue revision mismatch",
    });
    expect(removeCalls).toBe(1);
    expect(bridge.calls.filter((name) => name === "player_get_queue").length).toBe(getQueueBefore + 1);
    expect(adapter.getSnapshot()).toMatchObject({
      queue: authoritative,
      currentIndex: 1,
      commandError: { code: "CONFLICT", message: "queue revision mismatch" },
      syncPending: false,
    });

    const nextQueue = makeQueue([track1, track3, track2], ["qi-1", "qi-3", "qi-2"], {
      revision: 7,
      currentIndex: 1,
    });
    bridge.playerMoveQueueItem = async (queueItemId, toIndex, expectedRevision) => {
      editCalls.push({
        name: "player_move_queue_item",
        args: [queueItemId, toIndex, expectedRevision],
      });
      view.queue = nextQueue;
      return nextQueue;
    };
    await adapter.moveQueueItem("qi-3", 1, 6);
    expect(adapter.getSnapshot().commandError).toBeNull();
    stop();
  });

  it("keeps monotonic queue freshness and compares itemIds when revision is equal", async () => {
    const { bridge, adapter, stop } = await startedAdapter();

    const stale = makeQueue([track1], ["qi-old"], { revision: 4, currentIndex: 0 });
    bridge.playerGetQueue = async () => {
      bridge.calls.push("player_get_queue");
      return stale;
    };
    await expect(adapter.getQueue()).resolves.toBe(stale);
    expect(adapter.getSnapshot()).toMatchObject({
      queue: { revision: 5, itemIds: ["qi-1", "qi-2", "qi-3"], currentIndex: 0 },
      queueItemIds: ["qi-1", "qi-2", "qi-3"],
    });

    const sameRevisionNewIds = makeQueue(
      [track1, track2, track3],
      ["qi-x", "qi-y", "qi-z"],
      { revision: 5, currentIndex: 0 },
    );
    bridge.playerGetQueue = async () => {
      bridge.calls.push("player_get_queue");
      return sameRevisionNewIds;
    };
    await adapter.getQueue();
    expect(adapter.getSnapshot().queue.itemIds).toEqual(["qi-x", "qi-y", "qi-z"]);
    expect(adapter.getSnapshot().queueItemIds).toEqual(["qi-x", "qi-y", "qi-z"]);
    stop();
  });

  it("rejects malformed queue snapshots from player_get_queue without applying them", async () => {
    const { bridge, adapter, stop } = await startedAdapter();
    const malformed = {
      ...adapter.getSnapshot().queue,
      revision: 9,
      itemIds: ["qi-1"],
    } as QueueSnapshot;
    bridge.playerGetQueue = async () => malformed;

    await expect(adapter.getQueue()).rejects.toMatchObject({ code: "INTERNAL" });
    expect(adapter.getSnapshot().queue.revision).toBe(5);
    expect(adapter.getSnapshot().queue.itemIds).toEqual(["qi-1", "qi-2", "qi-3"]);
    stop();
  });

  it("serializes concurrent queue edits so the next command waits for the previous one", async () => {
    const { bridge, editCalls, adapter, stop } = await startedAdapter();
    const first = deferred<QueueSnapshot>();
    const second = deferred<QueueSnapshot>();
    bridge.playerRemoveQueueItem = async (queueItemId, expectedRevision) => {
      editCalls.push({ name: "player_remove_queue_item", args: [queueItemId, expectedRevision] });
      return first.promise;
    };
    bridge.playerMoveQueueItem = async (queueItemId, toIndex, expectedRevision) => {
      editCalls.push({
        name: "player_move_queue_item",
        args: [queueItemId, toIndex, expectedRevision],
      });
      return second.promise;
    };

    const p1 = adapter.removeQueueItem("qi-2", 5);
    const p2 = adapter.moveQueueItem("qi-1", 1, 6);
    await flush();
    expect(editCalls).toEqual([{ name: "player_remove_queue_item", args: ["qi-2", 5] }]);

    const q1 = makeQueue([track1, track3], ["qi-1", "qi-3"], { revision: 6, currentIndex: 0 });
    first.resolve(q1);
    await flush();
    expect(editCalls).toEqual([
      { name: "player_remove_queue_item", args: ["qi-2", 5] },
      { name: "player_move_queue_item", args: ["qi-1", 1, 6] },
    ]);

    const q2 = makeQueue([track3, track1], ["qi-3", "qi-1"], { revision: 7, currentIndex: 0 });
    second.resolve(q2);
    await expect(p1).resolves.toEqual(q1);
    await expect(p2).resolves.toEqual(q2);
    expect(adapter.getSnapshot()).toMatchObject({
      queue: q2,
      queueItemIds: ["qi-3", "qi-1"],
      currentIndex: 0,
      syncPending: false,
    });
    stop();
  });

  it("continues the edit chain after a rejected command", async () => {
    const { bridge, view, editCalls, adapter, stop } = await startedAdapter();
    bridge.playerMoveQueueItem = async (queueItemId, toIndex, expectedRevision) => {
      editCalls.push({
        name: "player_move_queue_item",
        args: [queueItemId, toIndex, expectedRevision],
      });
      throw { code: "VALIDATION", message: "queue index is out of range", retryable: false };
    };
    const nextQueue = makeQueue([track1, track3], ["qi-1", "qi-3"], {
      revision: 6,
      currentIndex: 0,
    });
    bridge.playerRemoveQueueItem = async (queueItemId, expectedRevision) => {
      editCalls.push({ name: "player_remove_queue_item", args: [queueItemId, expectedRevision] });
      view.queue = nextQueue;
      return nextQueue;
    };

    const first = adapter.moveQueueItem("qi-1", 99, 5);
    const second = adapter.removeQueueItem("qi-2", 5);
    await expect(first).rejects.toMatchObject({ code: "VALIDATION" });
    await expect(second).resolves.toEqual(nextQueue);
    expect(editCalls.map((call) => call.name)).toEqual([
      "player_move_queue_item",
      "player_remove_queue_item",
    ]);
    expect(adapter.getSnapshot()).toMatchObject({
      queue: nextQueue,
      commandError: null,
      syncPending: false,
    });
    stop();
  });

  it("falls back to player_get_state on refresh and leaves queue untouched when all reads fail", async () => {
    const { bridge, view, editCalls, adapter, stop } = await startedAdapter();
    bridge.playerRemoveQueueItem = async (queueItemId, expectedRevision) => {
      editCalls.push({ name: "player_remove_queue_item", args: [queueItemId, expectedRevision] });
      throw { code: "CONFLICT", message: "queue revision mismatch", retryable: false };
    };
    bridge.playerGetQueue = async () => {
      bridge.calls.push("player_get_queue");
      throw { code: "INTERNAL", message: "queue read failed", retryable: true };
    };
    const originalQueue = adapter.getSnapshot().queue;
    const originalGetState = bridge.playerGetState;
    bridge.playerGetState = async () => {
      bridge.calls.push("player_get_state");
      throw { code: "INTERNAL", message: "state read failed", retryable: true };
    };

    await expect(adapter.removeQueueItem("qi-2", 5)).rejects.toMatchObject({ code: "CONFLICT" });
    expect(adapter.getSnapshot().queue).toEqual(originalQueue);
    expect(adapter.getSnapshot().commandError).toMatchObject({ code: "CONFLICT" });
    expect(editCalls).toHaveLength(1);

    const authoritative = makeQueue([track1, track2], ["qi-1", "qi-2"], {
      revision: 6,
      currentIndex: 0,
    });
    view.queue = authoritative;
    bridge.playerGetState = originalGetState;
    await adapter.refresh();
    expect(adapter.getSnapshot().queue).toEqual(authoritative);
    expect(adapter.getSnapshot().syncPending).toBe(false);
    stop();
  });

  it("enters syncPending on malformed edit responses, blocks edits, and unlocks after convergence", async () => {
    const { bridge, view, editCalls, adapter, stop } = await startedAdapter();
    const originalQueue = adapter.getSnapshot().queue;
    const malformed = {
      ...originalQueue,
      revision: 6,
      itemIds: undefined,
    } as unknown as QueueSnapshot;
    bridge.playerRemoveQueueItem = async (queueItemId, expectedRevision) => {
      editCalls.push({ name: "player_remove_queue_item", args: [queueItemId, expectedRevision] });
      return malformed;
    };
    const stateDeferred = deferred<PlayerStateView>();
    const stateCallsBefore = bridge.calls.filter((name) => name === "player_get_state").length;
    bridge.playerGetState = async () => {
      bridge.calls.push("player_get_state");
      return stateDeferred.promise;
    };

    const first = adapter.removeQueueItem("qi-2", 5);
    await expect(first).rejects.toMatchObject({ code: "INTERNAL" });
    expect(adapter.getSnapshot().syncPending).toBe(true);
    expect(adapter.getSnapshot().queue).toEqual(originalQueue);

    const blocked = adapter.moveQueueItem("qi-1", 1, 5);
    await expect(blocked).rejects.toMatchObject({
      code: "CONFLICT",
      message: expect.stringContaining("pending"),
    });
    expect(editCalls).toHaveLength(1);
    expect(bridge.calls.filter((name) => name === "player_get_state").length).toBe(
      stateCallsBefore + 1,
    );

    const authoritativeQueue = makeQueue(
      [track1, track2, track3],
      ["qi-1", "qi-2", "qi-3"],
      { revision: 6, currentIndex: 0 },
    );
    stateDeferred.resolve({ playback: view.playback, queue: authoritativeQueue });
    await flush();
    expect(adapter.getSnapshot()).toMatchObject({
      queue: authoritativeQueue,
      syncPending: false,
      commandError: null,
    });

    const afterQueue = makeQueue([track1, track3], ["qi-1", "qi-3"], {
      revision: 7,
      currentIndex: 0,
    });
    bridge.playerMoveQueueItem = async (queueItemId, toIndex, expectedRevision) => {
      editCalls.push({
        name: "player_move_queue_item",
        args: [queueItemId, toIndex, expectedRevision],
      });
      return afterQueue;
    };
    await expect(adapter.moveQueueItem("qi-1", 1, 6)).resolves.toEqual(afterQueue);
    stop();
  });

  it("enters syncPending on AUDIO_INTERNAL without resending and recovers via refresh", async () => {
    const { bridge, view, editCalls, adapter, stop } = await startedAdapter();
    let removeCalls = 0;
    bridge.playerRemoveQueueItem = async (queueItemId, expectedRevision) => {
      removeCalls += 1;
      editCalls.push({ name: "player_remove_queue_item", args: [queueItemId, expectedRevision] });
      throw { code: "AUDIO_INTERNAL", message: "player command timed out", retryable: true };
    };
    let stateAttempts = 0;
    bridge.playerGetState = async () => {
      stateAttempts += 1;
      bridge.calls.push("player_get_state");
      throw { code: "INTERNAL", message: "state unavailable", retryable: true };
    };

    await expect(adapter.removeQueueItem("qi-2", 5)).rejects.toMatchObject({
      code: "AUDIO_INTERNAL",
    });
    await flush();
    expect(removeCalls).toBe(1);
    expect(adapter.getSnapshot().syncPending).toBe(true);
    expect(adapter.getSnapshot().commandError).toMatchObject({
      code: "INTERNAL",
      message: "state unavailable",
    });
    expect(stateAttempts).toBe(2);
    expect(adapter.getSnapshot().queue.revision).toBe(5);

    const authoritativeQueue = makeQueue([track1, track2], ["qi-1", "qi-2"], {
      revision: 6,
      currentIndex: 0,
    });
    bridge.playerGetState = async () => {
      bridge.calls.push("player_get_state");
      return { playback: view.playback, queue: authoritativeQueue };
    };
    await adapter.refresh();
    expect(adapter.getSnapshot()).toMatchObject({
      queue: authoritativeQueue,
      syncPending: false,
      commandError: null,
    });
    expect(removeCalls).toBe(1);
    stop();
  });

  it("reconciles a timed-out edit with player_get_state without resending", async () => {
    const { bridge, view, editCalls, adapter, stop } = await startedAdapter();
    let removeCalls = 0;
    bridge.playerRemoveQueueItem = async (queueItemId, expectedRevision) => {
      removeCalls += 1;
      editCalls.push({ name: "player_remove_queue_item", args: [queueItemId, expectedRevision] });
      throw { code: "AUDIO_INTERNAL", message: "player command timed out", retryable: true };
    };
    const stateDeferred = deferred<PlayerStateView>();
    bridge.playerGetState = async () => {
      bridge.calls.push("player_get_state");
      return stateDeferred.promise;
    };

    await expect(adapter.removeQueueItem("qi-2", 5)).rejects.toMatchObject({
      code: "AUDIO_INTERNAL",
    });
    expect(adapter.getSnapshot().syncPending).toBe(true);
    expect(editCalls).toHaveLength(1);

    const authoritativeQueue = makeQueue([track1, track3], ["qi-1", "qi-3"], {
      revision: 6,
      currentIndex: 0,
    });
    stateDeferred.resolve({ playback: view.playback, queue: authoritativeQueue });
    await flush();
    expect(adapter.getSnapshot()).toMatchObject({
      queue: authoritativeQueue,
      syncPending: false,
      commandError: null,
    });
    expect(removeCalls).toBe(1);
    stop();
  });
});
