import { describe, expect, it } from "vitest";
import type { IpcBridge } from "../../lib/ipc";
import type {
  OutputDevice,
  PlaybackStateSnapshot,
  PlayerStateView,
  QueueSnapshot,
  TrackSummary,
} from "../../lib/types";
import {
  makeMockIpc,
  makePlaybackSnapshot,
  makeQueueSnapshot,
} from "../../test/mockIpc";
import {
  createPlayerAdapter,
  projectPlaybackPositionSeconds,
} from "./playerAdapter";

const track1: TrackSummary = {
  id: "track-1",
  providerId: "local",
  title: "First Track",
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

const track2: TrackSummary = {
  ...track1,
  id: "track-2",
  title: "Second Track",
  trackNo: 2,
};

const flush = async () => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
};

interface RecordingBridge {
  bridge: IpcBridge & {
    calls: string[];
    emitPlayerEvent: (event: string, payload: unknown) => void;
    subscriberCount: () => number;
  };
  view: PlayerStateView;
  commandCalls: Array<{ name: string; args: unknown[] }>;
}

function makeRecordingBridge(initial: PlayerStateView): RecordingBridge {
  const view = initial;
  const commandCalls: Array<{ name: string; args: unknown[] }> = [];
  let nextRequestId = 1;
  const mock = makeMockIpc({ player: view });
  const bump = (status: PlaybackStateSnapshot["status"], overrides: Partial<PlaybackStateSnapshot> = {}) => {
    const previous = view.playback;
    const snapshot = makePlaybackSnapshot({
      ...previous,
      status,
      epoch: previous.epoch,
      revision: previous.revision + 1,
      requestId: previous.requestId === null ? nextRequestId++ : previous.requestId + 1,
      atUnixMs: 10_000,
      ...overrides,
    });
    view.playback = snapshot;
    return snapshot;
  };
  const bumpQueue = (overrides: Partial<QueueSnapshot> = {}) => {
    const queue = makeQueueSnapshot({
      ...view.queue,
      revision: view.queue.revision + 1,
      ...overrides,
    });
    view.queue = queue;
    return queue;
  };
  const bridge = mock as unknown as RecordingBridge["bridge"];
  bridge.playerPlay = async () => {
    commandCalls.push({ name: "player_play", args: [] });
    return bump("playing", { trackId: track1.id, positionMs: 1000 });
  };
  bridge.playerPause = async () => {
    commandCalls.push({ name: "player_pause", args: [] });
    return bump("paused", { positionMs: 3000 });
  };
  bridge.playerStop = async () => {
    commandCalls.push({ name: "player_stop", args: [] });
    return bump("stopped", { positionMs: 0 });
  };
  bridge.playerSeek = async (positionMs) => {
    commandCalls.push({ name: "player_seek", args: [positionMs] });
    return bump("playing", { positionMs, atUnixMs: 12_000 });
  };
  bridge.playerSetVolume = async (volume) => {
    commandCalls.push({ name: "player_set_volume", args: [volume] });
    return bump(view.playback.status, { volume });
  };
  bridge.playerSetMuted = async (muted) => {
    commandCalls.push({ name: "player_set_muted", args: [muted] });
    return bump(view.playback.status, { muted });
  };
  bridge.playerSetOutputDevice = async (deviceId) => {
    commandCalls.push({ name: "player_set_output_device", args: [deviceId] });
    return bump(view.playback.status, {
      outputDevice: deviceId ? { id: deviceId, name: "Speakers" } : null,
    });
  };
  bridge.playerListOutputDevices = async () => {
    commandCalls.push({ name: "player_list_output_devices", args: [] });
    const devices: Array<{ id: string | null; name: string }> = [
      { id: "dev-1", name: "Speakers" },
      { id: null, name: "System Default" },
    ];
    return devices;
  };
  bridge.playerSetRepeat = async (mode) => {
    commandCalls.push({ name: "player_set_repeat", args: [mode] });
    return bumpQueue({ repeat: mode });
  };
  bridge.playerSetShuffle = async (shuffle) => {
    commandCalls.push({ name: "player_set_shuffle", args: [shuffle] });
    return bumpQueue({ shuffle });
  };
  bridge.playerNext = async () => {
    commandCalls.push({ name: "player_next", args: [] });
    view.queue = bumpQueue({ currentIndex: 1 });
    view.playback = bump("playing", { trackId: track2.id, positionMs: 0 });
    return { playback: view.playback, queue: view.queue };
  };
  bridge.playerPrevious = async () => {
    commandCalls.push({ name: "player_previous", args: [] });
    view.queue = bumpQueue({ currentIndex: 0 });
    view.playback = bump("playing", { trackId: track1.id, positionMs: 0 });
    return { playback: view.playback, queue: view.queue };
  };
  bridge.playerLoad = async (trackId, startMs, autoplay) => {
    commandCalls.push({ name: "player_load", args: [trackId, startMs, autoplay] });
    view.queue = makeQueueSnapshot({
      ...view.queue,
      revision: view.queue.revision + 1,
      currentIndex: 0,
      items: [track1],
      context: { type: "single" },
    });
    view.playback = bump(autoplay ? "playing" : "paused", {
      trackId,
      positionMs: startMs ?? 0,
    });
    return view.playback;
  };
  bridge.playerSetQueue = async (trackIds, context, startIndex, autoplay) => {
    commandCalls.push({
      name: "player_set_queue",
      args: [trackIds, context ?? null, startIndex ?? 0, autoplay ?? true],
    });
    const items = trackIds.map((id) => (id === track2.id ? track2 : track1));
    view.queue = makeQueueSnapshot({
      ...view.queue,
      revision: view.queue.revision + 1,
      currentIndex: startIndex ?? 0,
      items,
      context: context ?? null,
    });
    const current = items[startIndex ?? 0] ?? null;
    view.playback = bump(autoplay ? "playing" : "paused", {
      trackId: current?.id ?? null,
      positionMs: 0,
    });
    return { playback: view.playback, queue: view.queue };
  };
  bridge.playerGetQueue = async () => {
    bridge.calls.push("player_get_queue");
    return view.queue;
  };
  return { bridge, view, commandCalls };
}

function initialView(): PlayerStateView {
  return {
    playback: makePlaybackSnapshot({
      status: "paused",
      trackId: track1.id,
      positionMs: 0,
      durationMs: 5000,
      epoch: 1,
      revision: 1,
      volume: 0.5,
      muted: false,
    }),
    queue: makeQueueSnapshot({
      revision: 1,
      currentIndex: 0,
      items: [track1, track2],
      repeat: "off",
      shuffle: false,
    }),
  };
}

describe("player adapter progress projection", () => {
  it("extrapolates playing progress from atUnixMs and clamps to duration", () => {
    const playing = makePlaybackSnapshot({
      status: "playing",
      positionMs: 1000,
      atUnixMs: 10_000,
      durationMs: 5000,
    });
    expect(projectPlaybackPositionSeconds(playing, 10_000)).toBe(1);
    expect(projectPlaybackPositionSeconds(playing, 12_500)).toBe(3.5);
    expect(projectPlaybackPositionSeconds(playing, 99_999)).toBe(5);

    const paused = makePlaybackSnapshot({ ...playing, status: "paused" });
    expect(projectPlaybackPositionSeconds(paused, 99_999)).toBe(1);

    const unanchored = makePlaybackSnapshot({ ...playing, atUnixMs: 0 });
    expect(projectPlaybackPositionSeconds(unanchored, 99_999)).toBe(1);
  });
});

describe("player adapter commands", () => {
  it("dispatches transport/queue/volume/device commands and applies snapshots", async () => {
    const { bridge, commandCalls } = makeRecordingBridge(initialView());
    const adapter = createPlayerAdapter(bridge);
    const stop = adapter.start();
    await flush();
    expect(adapter.getSnapshot()).toMatchObject({
      connection: "ready",
      state: "PAUSED",
      trackId: "track-1",
      queueTrackIds: ["track-1", "track-2"],
    });

    await adapter.play();
    expect(adapter.getSnapshot()).toMatchObject({ state: "PLAYING", positionMs: 1000 });
    expect(adapter.getPositionSeconds(12_000)).toBe(3);

    await adapter.pause();
    expect(adapter.getSnapshot()).toMatchObject({ state: "PAUSED", positionMs: 3000 });

    await adapter.seek(2000);
    expect(adapter.getSnapshot()).toMatchObject({ status: "playing", positionMs: 2000 });
    expect(adapter.getPositionSeconds(12_000)).toBe(2);

    await adapter.setVolume(0.25);
    await adapter.setMuted(true);
    expect(adapter.getSnapshot()).toMatchObject({ volume: 0.25, muted: true });

    await adapter.setOutputDevice("dev-1");
    expect(adapter.getSnapshot().outputDevice).toEqual({ id: "dev-1", name: "Speakers" });
    await expect(adapter.listOutputDevices()).resolves.toEqual<OutputDevice[]>([
      { id: "dev-1", name: "Speakers" },
      { id: null, name: "System Default" },
    ]);

    await adapter.setRepeat("all");
    await adapter.setShuffle(true);
    expect(adapter.getSnapshot()).toMatchObject({ repeat: "all", shuffle: true });

    await adapter.next();
    expect(adapter.getSnapshot()).toMatchObject({
      trackId: "track-2",
      currentIndex: 1,
      queueTrackIds: ["track-1", "track-2"],
    });
    await adapter.previous();
    expect(adapter.getSnapshot()).toMatchObject({ trackId: "track-1", currentIndex: 0 });

    await adapter.setQueue(["track-1", "track-2"], { type: "library" }, 1, false);
    expect(adapter.getSnapshot()).toMatchObject({
      state: "PAUSED",
      trackId: "track-2",
      currentIndex: 1,
    });
    expect(adapter.getSnapshot().queue.context).toEqual({ type: "library" });

    await adapter.load("track-1", 500, true);
    expect(adapter.getSnapshot()).toMatchObject({
      state: "PLAYING",
      trackId: "track-1",
      queueTrackIds: ["track-1"],
      currentIndex: 0,
    });
    expect(adapter.getSnapshot().queue.context).toEqual({ type: "single" });

    await adapter.stop();
    expect(adapter.getSnapshot().state).toBe("IDLE");

    expect(commandCalls).toEqual([
      { name: "player_play", args: [] },
      { name: "player_pause", args: [] },
      { name: "player_seek", args: [2000] },
      { name: "player_set_volume", args: [0.25] },
      { name: "player_set_muted", args: [true] },
      { name: "player_set_output_device", args: ["dev-1"] },
      { name: "player_list_output_devices", args: [] },
      { name: "player_set_repeat", args: ["all"] },
      { name: "player_set_shuffle", args: [true] },
      { name: "player_next", args: [] },
      { name: "player_previous", args: [] },
      { name: "player_set_queue", args: [["track-1", "track-2"], { type: "library" }, 1, false] },
      { name: "player_load", args: ["track-1", 500, true] },
      { name: "player_stop", args: [] },
    ]);
    stop();
  });

  it("normalizes command errors, preserves connection, and clears on the next success", async () => {
    const { bridge } = makeRecordingBridge(initialView());
    bridge.playerNext = async () => {
      throw { code: "NOT_FOUND", message: "queue empty or at boundary", retryable: false };
    };
    const adapter = createPlayerAdapter(bridge);
    const stop = adapter.start();
    await flush();

    await expect(adapter.next()).rejects.toMatchObject({
      code: "NOT_FOUND",
      message: "queue empty or at boundary",
    });
    expect(adapter.getSnapshot()).toMatchObject({
      connection: "ready",
      commandError: { code: "NOT_FOUND", message: "queue empty or at boundary" },
    });

    await adapter.play();
    expect(adapter.getSnapshot().commandError).toBeNull();
    stop();
  });

  it("refreshes queue on state track change / track end and ignores older queue revisions", async () => {
    const { bridge, view } = makeRecordingBridge(initialView());
    const adapter = createPlayerAdapter(bridge);
    const stop = adapter.start();
    await flush();
    const queueCallsBefore = bridge.calls.filter((name) => name === "player_get_queue").length;

    // Newer state advances to track-2; the adapter fetches the new queue so
    // Folia sees the current track/queue item.
    view.queue = makeQueueSnapshot({
      ...view.queue,
      revision: 2,
      currentIndex: 1,
    });
    bridge.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({
        ...view.playback,
        status: "playing",
        trackId: track2.id,
        positionMs: 0,
        epoch: 1,
        revision: 5,
        atUnixMs: 20_000,
      }),
    );
    await flush();
    expect(bridge.calls.filter((name) => name === "player_get_queue").length).toBeGreaterThan(
      queueCallsBefore,
    );
    expect(adapter.getSnapshot()).toMatchObject({
      trackId: "track-2",
      currentIndex: 1,
      queueTrackIds: ["track-1", "track-2"],
    });

    // A stale queue response with a smaller revision must not overwrite it.
    const staleQueue = makeQueueSnapshot({
      ...view.queue,
      revision: 1,
      currentIndex: 0,
      items: [track1],
    });
    bridge.playerGetQueue = async () => staleQueue;
    await expect(adapter.getQueue()).resolves.toBe(staleQueue);
    expect(adapter.getSnapshot()).toMatchObject({
      currentIndex: 1,
      queueTrackIds: ["track-1", "track-2"],
    });

    // Track-ended also requests a fresh queue (auto-advance / queue end).
    const beforeEnded = bridge.calls.filter((name) => name === "player_get_queue").length;
    bridge.playerGetQueue = async () => {
      bridge.calls.push("player_get_queue");
      return view.queue;
    };
    bridge.emitPlayerEvent("trackEnded", {
      trackId: track2.id,
      epoch: 1,
      revision: 5,
      requestId: 1,
      atUnixMs: 21_000,
    });
    await flush();
    expect(bridge.calls.filter((name) => name === "player_get_queue").length).toBeGreaterThan(
      beforeEnded,
    );
    stop();
  });

  it("still drops stale progress/state events and maps error events", async () => {
    const { bridge } = makeRecordingBridge(initialView());
    const adapter = createPlayerAdapter(bridge);
    const stop = adapter.start();
    await flush();

    bridge.emitPlayerEvent("progress", {
      trackId: "track-1",
      positionMs: 2500,
      durationMs: 5000,
      atUnixMs: 20_000,
      epoch: 1,
      revision: 1,
      requestId: 1,
    });
    expect(adapter.getSnapshot().positionMs).toBe(2500);

    bridge.emitPlayerEvent("progress", {
      trackId: "track-1",
      positionMs: 100,
      durationMs: 5000,
      atUnixMs: 19_000,
      epoch: 1,
      revision: 1,
      requestId: 2,
    });
    expect(adapter.getSnapshot().positionMs).toBe(2500);

    bridge.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({ status: "stopped", epoch: 0, revision: 99 }),
    );
    expect(adapter.getSnapshot().state).toBe("PAUSED");

    bridge.emitPlayerEvent("error", {
      code: "AUDIO_DECODE_FAILED",
      message: "decode failed",
      retryable: false,
      details: null,
      trackId: "track-1",
      epoch: 1,
      revision: 1,
      requestId: null,
      atUnixMs: 21_000,
    });
    expect(adapter.getSnapshot().lastError).toMatchObject({
      code: "AUDIO_DECODE_FAILED",
      message: "decode failed",
      source: "event",
    });
    stop();
  });
});
