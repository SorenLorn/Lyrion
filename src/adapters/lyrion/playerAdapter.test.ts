import { describe, expect, it } from "vitest";
import type { TrackSummary } from "../../lib/types";
import { makeMockIpc, makePlaybackSnapshot, makeQueueSnapshot } from "../../test/mockIpc";
import {
  createPlayerAdapter,
  mapPlaybackStatus,
  projectPlaybackState,
} from "./playerAdapter";
import { createFreshnessState } from "../../stores/playbackFreshness";

const track: TrackSummary = {
  id: "track-1",
  providerId: "local",
  title: "Mock Song",
  artistDisplay: "Folia Dev",
  artists: ["Folia Dev"],
  albumId: "album-1",
  albumTitle: "Mock Album",
  trackNo: 1,
  discNo: 1,
  durationMs: 5000,
  year: 2026,
  format: "flac",
  coverKey: null,
  availability: "playable",
  availabilityReason: null,
  isLocal: true,
};

const flush = async () => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
};

describe("player adapter status mapping", () => {
  it("maps Lyrion's nine playback states to Folia's three-state shape", () => {
    expect(mapPlaybackStatus("playing")).toEqual({ state: "PLAYING", isLoadingToPlay: false });
    expect(mapPlaybackStatus("paused")).toEqual({ state: "PAUSED", isLoadingToPlay: false });
    expect(mapPlaybackStatus("ready")).toEqual({ state: "PAUSED", isLoadingToPlay: false });
    expect(mapPlaybackStatus("seeking")).toEqual({ state: "PAUSED", isLoadingToPlay: false });
    expect(mapPlaybackStatus("loading")).toEqual({ state: "IDLE", isLoadingToPlay: true });
    for (const status of ["idle", "ended", "stopped", "error"] as const) {
      expect(mapPlaybackStatus(status)).toEqual({ state: "IDLE", isLoadingToPlay: false });
    }
  });

  it("projects playback snapshot, queue and errors", () => {
    const view = {
      playback: makePlaybackSnapshot({
        status: "playing",
        trackId: "track-1",
        positionMs: 1200,
        atUnixMs: 1000,
        durationMs: 5000,
        epoch: 2,
        revision: 5,
        volume: 0.4,
        muted: true,
        outputDevice: { id: "dev-1", name: "Speakers" },
      }),
      queue: makeQueueSnapshot({
        revision: 3,
        currentIndex: 0,
        items: [track],
        repeat: "all",
        shuffle: true,
      }),
    };
    const projection = projectPlaybackState(createFreshnessState(view));
    expect(projection).toMatchObject({
      state: "PLAYING",
      isLoadingToPlay: false,
      trackId: "track-1",
      positionMs: 1200,
      durationMs: 5000,
      volume: 0.4,
      muted: true,
      outputDevice: { id: "dev-1", name: "Speakers" },
      repeat: "all",
      shuffle: true,
      queueTrackIds: ["track-1"],
      currentIndex: 0,
      epoch: 2,
      revision: 5,
    });
  });
});

describe("createPlayerAdapter", () => {
  it("reads player_get_state, subscribes to events, and ignores stale state", async () => {
    const bridge = makeMockIpc({
      player: {
        playback: makePlaybackSnapshot({
          status: "playing",
          trackId: "track-1",
          positionMs: 1000,
          atUnixMs: 100,
          durationMs: 5000,
          epoch: 2,
          revision: 5,
        }),
        queue: makeQueueSnapshot({
          revision: 2,
          currentIndex: 0,
          items: [track],
          repeat: "off",
          shuffle: false,
        }),
      },
    });
    const adapter = createPlayerAdapter(bridge);
    const notifications: number[] = [];
    const unsubscribe = adapter.subscribe(() => notifications.push(1));

    const stop = adapter.start();
    expect(bridge.calls).toContain("player_get_state");
    expect(bridge.calls).toContain("player:subscribe");
    expect(adapter.getSnapshot().connection).toBe("loading");

    await flush();
    expect(adapter.getSnapshot()).toMatchObject({
      connection: "ready",
      state: "PLAYING",
      trackId: "track-1",
      queueTrackIds: ["track-1"],
    });

    bridge.emitPlayerEvent("progress", {
      trackId: "track-1",
      positionMs: 2500,
      durationMs: 5000,
      atUnixMs: 200,
      epoch: 2,
      revision: 5,
      requestId: 1,
    });
    expect(adapter.getSnapshot().positionMs).toBe(2500);

    // Stale progress tick (older atUnixMs in the same context) is ignored.
    bridge.emitPlayerEvent("progress", {
      trackId: "track-1",
      positionMs: 100,
      durationMs: 5000,
      atUnixMs: 150,
      epoch: 2,
      revision: 5,
      requestId: 2,
    });
    expect(adapter.getSnapshot().positionMs).toBe(2500);

    // Older epoch state is ignored.
    bridge.emitPlayerEvent("state", makePlaybackSnapshot({ status: "paused", epoch: 1, revision: 99 }));
    expect(adapter.getSnapshot().state).toBe("PLAYING");

    // Newer state is applied.
    bridge.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({
        status: "paused",
        trackId: "track-1",
        positionMs: 3000,
        atUnixMs: 300,
        epoch: 2,
        revision: 6,
      }),
    );
    expect(adapter.getSnapshot()).toMatchObject({ state: "PAUSED", positionMs: 3000, revision: 6 });

    bridge.emitPlayerEvent("device", {
      deviceId: "dev-2",
      name: "Headphones",
      epoch: 2,
      revision: 6,
      requestId: null,
      atUnixMs: 301,
    });
    expect(adapter.getSnapshot().outputDevice).toEqual({ id: "dev-2", name: "Headphones" });

    bridge.emitPlayerEvent("error", {
      code: "AUDIO_DECODE_FAILED",
      message: "decode failed",
      retryable: false,
      details: null,
      trackId: "track-1",
      epoch: 2,
      revision: 6,
      requestId: null,
      atUnixMs: 302,
    });
    expect(adapter.getSnapshot().lastError).toMatchObject({
      code: "AUDIO_DECODE_FAILED",
      message: "decode failed",
      source: "event",
    });

    expect(notifications.length).toBeGreaterThan(0);
    stop();
    unsubscribe();
    expect(adapter.getSnapshot().connection).toBe("idle");
    expect(bridge.subscriberCount()).toBe(0);
  });

  it("reports a load error without fabricating an idle success", async () => {
    const base = makeMockIpc();
    const bridge = {
      ...base,
      playerGetState: () =>
        Promise.reject({ code: "INTERNAL", message: "player unavailable", retryable: false }),
    };
    const adapter = createPlayerAdapter(bridge);
    const stop = adapter.start();
    await flush();
    expect(adapter.getSnapshot()).toMatchObject({
      connection: "error",
      loadError: { code: "INTERNAL", message: "player unavailable" },
    });
    expect(adapter.getSnapshot().trackId).toBeNull();
    stop();
  });
});
