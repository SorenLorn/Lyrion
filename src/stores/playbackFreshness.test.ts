import { describe, expect, it } from "vitest";
import type {
  PlayerDeviceEvent,
  PlayerErrorEvent,
  PlayerProgress,
  PlayerStateView,
  PlayerTrackEnded,
  PlayerUnderrunEvent,
} from "../lib/types";
import {
  applyDeviceEvent,
  applyErrorEvent,
  applyPlayerEvent,
  applyProgressEvent,
  applyStateEvent,
  applyTrackEndedEvent,
  applyUnderrunEvent,
  createFreshnessState,
  errorSignature,
  isFreshStateSnapshot,
  isStaleProgressContext,
} from "./playbackFreshness";
import { makePlaybackSnapshot, makeQueueSnapshot } from "../test/mockIpc";

function baseView(overrides: Partial<PlayerStateView> = {}): PlayerStateView {
  return {
    playback: makePlaybackSnapshot({ epoch: 1, revision: 5, status: "playing", trackId: "t1" }),
    queue: makeQueueSnapshot(),
    ...overrides,
  };
}

function errorEvent(overrides: Partial<PlayerErrorEvent> = {}): PlayerErrorEvent {
  return {
    code: "AUDIO_DECODE_FAILED",
    message: "decode failed",
    retryable: false,
    details: null,
    trackId: "t1",
    epoch: 1,
    revision: 5,
    requestId: 10,
    atUnixMs: 1000,
    ...overrides,
  };
}

function progressEvent(overrides: Partial<PlayerProgress> = {}): PlayerProgress {
  return {
    trackId: "t1",
    positionMs: 1000,
    durationMs: 3000,
    atUnixMs: 1000,
    epoch: 1,
    revision: 5,
    requestId: null,
    ...overrides,
  };
}

function endedEvent(overrides: Partial<PlayerTrackEnded> = {}): PlayerTrackEnded {
  return {
    trackId: "t1",
    epoch: 1,
    revision: 5,
    requestId: null,
    atUnixMs: 1000,
    ...overrides,
  };
}

describe("freshness predicates", () => {
  it("state requires strictly newer (epoch, revision)", () => {
    expect(isFreshStateSnapshot({ epoch: 1, revision: 5 }, { epoch: 1, revision: 6 })).toBe(true);
    expect(isFreshStateSnapshot({ epoch: 1, revision: 5 }, { epoch: 1, revision: 5 })).toBe(false);
    expect(isFreshStateSnapshot({ epoch: 1, revision: 5 }, { epoch: 1, revision: 4 })).toBe(false);
    expect(isFreshStateSnapshot({ epoch: 1, revision: 5 }, { epoch: 2, revision: 1 })).toBe(true);
    expect(isFreshStateSnapshot({ epoch: 1, revision: 5 }, { epoch: 0, revision: 99 })).toBe(false);
  });

  it("progress rejects only older contexts and allows equal revision", () => {
    expect(isStaleProgressContext({ epoch: 1, revision: 5 }, { epoch: 1, revision: 5 })).toBe(false);
    expect(isStaleProgressContext({ epoch: 1, revision: 5 }, { epoch: 1, revision: 6 })).toBe(false);
    expect(isStaleProgressContext({ epoch: 1, revision: 5 }, { epoch: 1, revision: 4 })).toBe(true);
    expect(isStaleProgressContext({ epoch: 1, revision: 5 }, { epoch: 0, revision: 99 })).toBe(true);
  });
});

describe("player:state freshness", () => {
  it("accepts strictly newer state and ignores same or older revision", () => {
    const state = createFreshnessState(baseView());
    const applied = applyStateEvent(
      state,
      makePlaybackSnapshot({ epoch: 1, revision: 6, status: "paused", trackId: "t1" }),
    );
    expect(applied.playback.status).toBe("paused");
    expect(applied.known).toEqual({ epoch: 1, revision: 6 });

    const same = applyStateEvent(
      applied,
      makePlaybackSnapshot({ epoch: 1, revision: 6, status: "stopped", trackId: "t2" }),
    );
    expect(same).toBe(applied);

    const older = applyStateEvent(
      applied,
      makePlaybackSnapshot({ epoch: 1, revision: 5, status: "error", trackId: "t3" }),
    );
    expect(older).toBe(applied);

    const olderEpoch = applyStateEvent(
      applied,
      makePlaybackSnapshot({ epoch: 0, revision: 99, status: "error", trackId: "t4" }),
    );
    expect(olderEpoch).toBe(applied);
  });

  it("never uses requestId for state freshness", () => {
    const state = createFreshnessState(baseView());
    const applied = applyStateEvent(
      state,
      makePlaybackSnapshot({ epoch: 1, revision: 6, status: "playing", trackId: "t1", requestId: 99 }),
    );
    expect(applied.known).toEqual({ epoch: 1, revision: 6 });
    // Same (epoch, revision) with a different requestId is still ignored.
    const ignored = applyStateEvent(
      applied,
      makePlaybackSnapshot({ epoch: 1, revision: 6, status: "paused", trackId: "t1", requestId: 100 }),
    );
    expect(ignored).toBe(applied);
  });

  it("records snapshot errors idempotently by ErrorSig", () => {
    const state = createFreshnessState(
      baseView({
        playback: makePlaybackSnapshot({
          epoch: 1,
          revision: 6,
          errorRevision: 5,
          error: { code: "AUDIO_DECODE_FAILED", message: "decode failed", retryable: false },
        }),
      }),
    );
    expect(state.errors).toHaveLength(1);
    expect(state.errors[0]?.signature).toBe(
      errorSignature({ epoch: 1, revision: 5, code: "AUDIO_DECODE_FAILED", message: "decode failed" }),
    );

    // Same error occurrence arriving as an event (even with another requestId) is deduped.
    const same = applyErrorEvent(state, errorEvent({ revision: 5, requestId: 11 }));
    expect(same.errors).toHaveLength(1);

    // A new error occurrence with a newer errorRevision is kept even if code/message match.
    const newer = applyErrorEvent(
      state,
      errorEvent({ revision: 7, requestId: 12, message: "decode failed" }),
    );
    expect(newer.errors).toHaveLength(2);
  });
});

describe("player:progress handling", () => {
  it("accepts ticks sharing the current (epoch, revision)", () => {
    const state = createFreshnessState(baseView());
    const first = applyProgressEvent(state, progressEvent({ positionMs: 1000, atUnixMs: 1000 }));
    expect(first.playback.positionMs).toBe(1000);
    expect(first.lastProgress?.positionMs).toBe(1000);

    const second = applyProgressEvent(first, progressEvent({ positionMs: 1500, atUnixMs: 2000 }));
    expect(second.playback.positionMs).toBe(1500);
    expect(second.playback.revision).toBe(5);
    expect(second.known).toEqual({ epoch: 1, revision: 5 });
  });

  it("rejects older context and out-of-order ticks in the same context", () => {
    const state = createFreshnessState(baseView());
    const staleRevision = applyProgressEvent(state, progressEvent({ revision: 4 }));
    expect(staleRevision).toBe(state);
    const staleEpoch = applyProgressEvent(state, progressEvent({ epoch: 0, revision: 99 }));
    expect(staleEpoch).toBe(state);

    const first = applyProgressEvent(state, progressEvent({ positionMs: 1000, atUnixMs: 2000 }));
    const outOfOrder = applyProgressEvent(first, progressEvent({ positionMs: 500, atUnixMs: 1000 }));
    expect(outOfOrder).toBe(first);
  });

  it("accepts newer epoch ticks without mutating the old epoch playback", () => {
    const state = createFreshnessState(baseView());
    const newer = applyProgressEvent(state, progressEvent({ epoch: 2, revision: 1, positionMs: 50 }));
    expect(newer.lastProgress?.epoch).toBe(2);
    expect(newer.playback.epoch).toBe(1);
    expect(newer.playback.positionMs).toBe(0);
  });

  it("ignores requestId for progress freshness", () => {
    const state = createFreshnessState(baseView());
    const applied = applyProgressEvent(state, progressEvent({ requestId: 123, positionMs: 400 }));
    expect(applied.playback.positionMs).toBe(400);
  });
});

describe("player:track-ended handling", () => {
  it("ignores older epochs", () => {
    const state = createFreshnessState(baseView());
    const ignored = applyTrackEndedEvent(state, endedEvent({ epoch: 0 }));
    expect(ignored).toBe(state);
  });

  it("processes each (epoch, trackId) at most once", () => {
    const state = createFreshnessState(baseView());
    const first = applyTrackEndedEvent(state, endedEvent({ trackId: "t1" }));
    expect(first.lastEnded?.trackId).toBe("t1");
    const duplicate = applyTrackEndedEvent(first, endedEvent({ trackId: "t1", requestId: 77 }));
    expect(duplicate).toBe(first);

    const nextTrack = applyTrackEndedEvent(first, endedEvent({ trackId: "t2" }));
    expect(nextTrack.lastEnded?.trackId).toBe("t2");
    expect(nextTrack.endedKeys).toHaveLength(2);

    const nextEpoch = applyTrackEndedEvent(nextTrack, endedEvent({ epoch: 2, trackId: "t1" }));
    expect(nextEpoch.lastEnded?.epoch).toBe(2);
  });
});

describe("player:error handling", () => {
  it("does not drop errors by revision", () => {
    const state = createFreshnessState(baseView());
    const applied = applyErrorEvent(state, errorEvent({ revision: 1, requestId: 1 }));
    expect(applied.errors).toHaveLength(1);
    expect(applied.errors[0]?.revision).toBe(1);
  });

  it("dedups identical ErrorSig regardless of requestId", () => {
    const state = createFreshnessState(baseView());
    const first = applyErrorEvent(state, errorEvent({ requestId: 1 }));
    const duplicate = applyErrorEvent(first, errorEvent({ requestId: 2 }));
    expect(duplicate).toBe(first);
    expect(duplicate.errors).toHaveLength(1);
  });

  it("keeps same code/message errors from different revisions (P1-07 regression)", () => {
    const state = createFreshnessState(baseView());
    const first = applyErrorEvent(state, errorEvent({ revision: 5, requestId: 1 }));
    const second = applyErrorEvent(first, errorEvent({ revision: 7, requestId: 2 }));
    expect(second.errors).toHaveLength(2);
    expect(second.errors.map((entry) => entry.requestId)).toEqual([1, 2]);
  });

  it("does not let older-epoch errors pollute the current UI state", () => {
    const state = createFreshnessState(baseView());
    const stale = applyErrorEvent(state, errorEvent({ epoch: 0, revision: 99, trackId: "old" }));
    expect(stale.errors).toHaveLength(0);
    expect(stale.staleErrorCount).toBe(1);
    expect(stale.playback).toBe(state.playback);
    expect(stale.playback.error).toBeNull();
  });

  it("keeps errors from a newer epoch without touching current playback", () => {
    const state = createFreshnessState(baseView());
    const applied = applyErrorEvent(state, errorEvent({ epoch: 2, revision: 1, trackId: "t9" }));
    expect(applied.errors).toHaveLength(1);
    expect(applied.errors[0]?.trackId).toBe("t9");
    expect(applied.playback.epoch).toBe(1);
    expect(applied.playback.error).toBeNull();
  });
});

describe("player:device and player:underrun handling", () => {
  it("applies device events in arrival order regardless of revision", () => {
    const state = createFreshnessState(baseView());
    const older: PlayerDeviceEvent = {
      deviceId: "d1",
      name: "Speakers A",
      epoch: 1,
      revision: 1,
      requestId: null,
      atUnixMs: 10,
    };
    const first = applyDeviceEvent(state, older);
    expect(first.playback.outputDevice).toEqual({ id: "d1", name: "Speakers A" });

    const second = applyDeviceEvent(first, {
      deviceId: "d2",
      name: "Speakers B",
      epoch: 1,
      revision: 1,
      requestId: 5,
      atUnixMs: 20,
    });
    expect(second.playback.outputDevice).toEqual({ id: "d2", name: "Speakers B" });
  });

  it("accumulates underrun countDelta regardless of revision", () => {
    const state = createFreshnessState(baseView());
    const one: PlayerUnderrunEvent = {
      countDelta: 2,
      epoch: 1,
      revision: 1,
      requestId: null,
      atUnixMs: 10,
    };
    const first = applyUnderrunEvent(state, one);
    expect(first.underrunCount).toBe(2);
    const second = applyUnderrunEvent(first, { ...one, countDelta: 3, revision: 5 });
    expect(second.underrunCount).toBe(5);
  });

  it("dispatches all event categories through applyPlayerEvent", () => {
    let state = createFreshnessState(baseView());
    state = applyPlayerEvent(state, {
      type: "state",
      payload: makePlaybackSnapshot({ epoch: 1, revision: 6, status: "playing", trackId: "t1" }),
    });
    state = applyPlayerEvent(state, { type: "progress", payload: progressEvent({ revision: 6 }) });
    state = applyPlayerEvent(state, { type: "trackEnded", payload: endedEvent({ revision: 6 }) });
    state = applyPlayerEvent(state, { type: "error", payload: errorEvent({ revision: 6 }) });
    state = applyPlayerEvent(state, {
      type: "device",
      payload: { deviceId: null, name: "Default", epoch: 1, revision: 6, requestId: null, atUnixMs: 1 },
    });
    state = applyPlayerEvent(state, {
      type: "underrun",
      payload: { countDelta: 1, epoch: 1, revision: 6, requestId: null, atUnixMs: 1 },
    });
    expect(state.known).toEqual({ epoch: 1, revision: 6 });
    expect(state.errors).toHaveLength(1);
    expect(state.underrunCount).toBe(1);
    expect(state.lastEnded?.trackId).toBe("t1");
    expect(state.playback.outputDevice?.name).toBe("Default");
  });
});
