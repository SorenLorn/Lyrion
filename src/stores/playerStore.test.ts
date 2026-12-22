import { describe, expect, it } from "vitest";
import type { PlayerStateView } from "../lib/types";
import { createPlayerStore } from "./playerStore";
import { makeMockIpc, makePlaybackSnapshot, makeQueueSnapshot } from "../test/mockIpc";

function makeView(overrides: Partial<PlayerStateView> = {}): PlayerStateView {
  return {
    playback: makePlaybackSnapshot({ epoch: 1, revision: 5, status: "idle" }),
    queue: makeQueueSnapshot(),
    ...overrides,
  };
}

const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

describe("playerStore", () => {
  it("loads the authoritative snapshot on start and applies newer events", async () => {
    const view = makeView({
      playback: makePlaybackSnapshot({ epoch: 1, revision: 5, status: "paused", trackId: "t1" }),
    });
    const mock = makeMockIpc({ player: view });
    const store = createPlayerStore(mock);

    const stop = store.start();
    expect(store.getState().status).toBe("loading");
    await flush();

    expect(store.getState().status).toBe("ready");
    expect(store.getState().playback.status).toBe("paused");
    expect(store.getState().queue).toEqual(view.queue);
    expect(mock.calls).toEqual(["player:subscribe", "player_get_state"]);
    expect(mock.subscriberCount()).toBe(1);

    mock.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({ epoch: 1, revision: 6, status: "playing", trackId: "t1" }),
    );
    expect(store.getState().playback.status).toBe("playing");
    expect(store.getState().known).toEqual({ epoch: 1, revision: 6 });

    // Older revision is ignored.
    mock.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({ epoch: 1, revision: 4, status: "stopped", trackId: "t1" }),
    );
    expect(store.getState().playback.status).toBe("playing");

    stop();
    expect(mock.subscriberCount()).toBe(0);
  });

  it("buffers events that arrive before the initial snapshot and replays newer ones", async () => {
    const mock = makeMockIpc();
    let resolveView: (view: PlayerStateView) => void = () => {};
    mock.playerGetState = () =>
      new Promise<PlayerStateView>((resolve) => {
        resolveView = resolve;
      });
    const store = createPlayerStore(mock);

    const stop = store.start();
    // Event (revision 6) arrives before snapshot (revision 5).
    mock.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({ epoch: 1, revision: 6, status: "playing", trackId: "t1" }),
    );
    resolveView(
      makeView({
        playback: makePlaybackSnapshot({ epoch: 1, revision: 5, status: "idle", trackId: "t1" }),
      }),
    );
    await flush();

    expect(store.getState().status).toBe("ready");
    expect(store.getState().playback.revision).toBe(6);
    expect(store.getState().playback.status).toBe("playing");
    stop();
  });

  it("dedups an error event arriving before a snapshot with the same ErrorSig", async () => {
    const mock = makeMockIpc();
    let resolveView: (view: PlayerStateView) => void = () => {};
    mock.playerGetState = () =>
      new Promise<PlayerStateView>((resolve) => {
        resolveView = resolve;
      });
    const store = createPlayerStore(mock);

    const stop = store.start();
    mock.emitPlayerEvent("error", {
      code: "AUDIO_DECODE_FAILED",
      message: "decode failed",
      retryable: false,
      details: null,
      trackId: "t1",
      epoch: 1,
      revision: 6,
      requestId: 3,
      atUnixMs: 100,
    });
    resolveView(
      makeView({
        playback: makePlaybackSnapshot({
          epoch: 1,
          revision: 6,
          errorRevision: 6,
          error: { code: "AUDIO_DECODE_FAILED", message: "decode failed", retryable: false },
        }),
      }),
    );
    await flush();

    expect(store.getState().errors).toHaveLength(1);
    expect(store.getState().errors[0]?.signature).toBe(
      JSON.stringify([1, 6, "AUDIO_DECODE_FAILED", "decode failed"]),
    );
    stop();
  });

  it("applies a snapshot-first flow and dedups the following error event", async () => {
    const mock = makeMockIpc({
      player: makeView({
        playback: makePlaybackSnapshot({
          epoch: 1,
          revision: 6,
          errorRevision: 6,
          error: { code: "AUDIO_SEEK_UNSUPPORTED", message: "seek failed", retryable: false },
        }),
      }),
    });
    const store = createPlayerStore(mock);
    const stop = store.start();
    await flush();

    expect(store.getState().errors).toHaveLength(1);
    mock.emitPlayerEvent("error", {
      code: "AUDIO_SEEK_UNSUPPORTED",
      message: "seek failed",
      retryable: false,
      details: null,
      trackId: null,
      epoch: 1,
      revision: 6,
      requestId: 9,
      atUnixMs: 200,
    });
    expect(store.getState().errors).toHaveLength(1);

    // A genuinely new error occurrence is still reported.
    mock.emitPlayerEvent("error", {
      code: "AUDIO_SEEK_UNSUPPORTED",
      message: "seek failed",
      retryable: false,
      details: null,
      trackId: null,
      epoch: 1,
      revision: 8,
      requestId: 10,
      atUnixMs: 300,
    });
    expect(store.getState().errors).toHaveLength(2);
    stop();
  });

  it("ref-counts concurrent starts and detaches only when the last caller stops", async () => {
    const mock = makeMockIpc({ player: makeView() });
    const store = createPlayerStore(mock);

    const stopA = store.start();
    const stopB = store.start();
    await flush();
    expect(mock.subscriberCount()).toBe(1);
    expect(mock.calls.filter((call) => call === "player_get_state")).toHaveLength(1);

    stopA();
    expect(mock.subscriberCount()).toBe(1);
    stopB();
    expect(mock.subscriberCount()).toBe(0);
    expect(store.getState().status).toBe("idle");
  });

  it("reports a normalized load error and still applies events", async () => {
    const mock = makeMockIpc();
    mock.playerGetState = () =>
      Promise.reject({ code: "DB_ERROR", message: "db unavailable", retryable: true });
    const store = createPlayerStore(mock);
    const stop = store.start();
    await flush();

    expect(store.getState().status).toBe("error");
    expect(store.getState().loadError).toEqual({
      code: "DB_ERROR",
      message: "db unavailable",
      retryable: true,
    });

    mock.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({ epoch: 1, revision: 1, status: "playing", trackId: "t1" }),
    );
    expect(store.getState().playback.status).toBe("playing");
    stop();
  });

  it("refresh replaces state from the authoritative snapshot", async () => {
    const mock = makeMockIpc({ player: makeView() });
    const store = createPlayerStore(mock);
    const stop = store.start();
    await flush();

    mock.playerGetState = () =>
      Promise.resolve(
        makeView({
          playback: makePlaybackSnapshot({ epoch: 2, revision: 1, status: "paused", trackId: "t2" }),
        }),
      );
    await store.refresh();
    expect(store.getState().playback.epoch).toBe(2);
    expect(store.getState().playback.trackId).toBe("t2");
    expect(store.getState().known).toEqual({ epoch: 2, revision: 1 });
    stop();
  });

  it("never uses requestId for state freshness", async () => {
    const mock = makeMockIpc({
      player: makeView({
        playback: makePlaybackSnapshot({ epoch: 1, revision: 5, requestId: 1, status: "idle" }),
      }),
    });
    const store = createPlayerStore(mock);
    const stop = store.start();
    await flush();

    mock.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({ epoch: 1, revision: 5, requestId: 2, status: "playing" }),
    );
    expect(store.getState().playback.status).toBe("idle");
    stop();
  });
});
