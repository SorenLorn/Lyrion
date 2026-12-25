import { afterEach, describe, expect, it, vi } from "vitest";
import { isStalePlaybackEvent, ipc, normalizeApiError, resetIpcBridge, setIpcBridge } from "./ipc";
import { makeBootstrapData, makeMockIpc, makeQueueSnapshot } from "../test/mockIpc";

afterEach(() => {
  resetIpcBridge();
});

describe("ipc boundary", () => {
  it("routes calls through the injected bridge and restores real bridge", async () => {
    const mock = makeMockIpc();
    setIpcBridge(mock);
    const bootstrap = await ipc.appBootstrap();
    expect(bootstrap.apiVersion).toBe(1);
    expect((await ipc.settingsGet()).audio.volume).toBe(1);
    expect(await ipc.libraryListRoots()).toEqual([]);
    expect(await ipc.providersList()).toEqual([]);
    expect(mock.calls).toEqual([
      "app_bootstrap",
      "settings_get",
      "library_list_roots",
      "providers_list",
    ]);
    resetIpcBridge();
  });

  it("normalizes rejected errors into ApiError", () => {
    expect(normalizeApiError({ code: "VALIDATION", message: "bad", retryable: false })).toEqual({
      code: "VALIDATION",
      message: "bad",
      retryable: false,
    });
    expect(normalizeApiError("boom")).toEqual({
      code: "INTERNAL",
      message: "boom",
      retryable: false,
    });
    expect(normalizeApiError({ weird: true })).toEqual({
      code: "INTERNAL",
      message: "Unexpected error",
      retryable: false,
    });
  });

  it("routes player_set_queue through the bridge", async () => {
    const mock = makeMockIpc();
    setIpcBridge(mock);
    const view = await ipc.playerSetQueue(["a", "b"], { type: "album", id: "alb" }, 1, true);
    expect(view.playback.status).toBe("idle");
    expect(mock.calls).toContain("player_set_queue");
  });

  it("routes queue edit commands through the bridge with expected arguments", async () => {
    const mock = makeMockIpc();
    const queue = makeQueueSnapshot({ revision: 5 });
    const remove = vi.fn(async () => queue);
    const move = vi.fn(async () => queue);
    mock.playerRemoveQueueItem = remove;
    mock.playerMoveQueueItem = move;
    setIpcBridge(mock);

    await expect(ipc.playerRemoveQueueItem("qi-2", 4)).resolves.toEqual(queue);
    expect(remove).toHaveBeenCalledWith("qi-2", 4);

    await expect(ipc.playerMoveQueueItem("qi-1", 0, 5)).resolves.toEqual(queue);
    expect(move).toHaveBeenCalledWith("qi-1", 0, 5);
  });

  it("subscribes and unsubscribes all six player events through one entry", async () => {
    const mock = makeMockIpc();
    setIpcBridge(mock);
    const seen: Array<[string, unknown]> = [];
    const unsubscribe = await ipc.subscribePlayerEvents({
      state: (payload) => seen.push(["state", payload]),
      progress: (payload) => seen.push(["progress", payload]),
      trackEnded: (payload) => seen.push(["trackEnded", payload]),
      error: (payload) => seen.push(["error", payload]),
      device: (payload) => seen.push(["device", payload]),
      underrun: (payload) => seen.push(["underrun", payload]),
    });

    const statePayload = makeBootstrapData().player;
    mock.emitPlayerEvent("state", statePayload);
    mock.emitPlayerEvent("progress", {
      trackId: "t1",
      positionMs: 100,
      durationMs: 1000,
      atUnixMs: 1,
      epoch: 1,
      requestId: 1,
    });
    mock.emitPlayerEvent("trackEnded", {
      trackId: "t1",
      epoch: 1,
      requestId: 1,
      atUnixMs: 2,
    });
    mock.emitPlayerEvent("error", {
      code: "AUDIO_DECODE_FAILED",
      message: "bad",
      retryable: false,
      details: null,
      trackId: "t1",
      epoch: 1,
      requestId: 1,
      atUnixMs: 3,
    });
    mock.emitPlayerEvent("device", {
      deviceId: null,
      name: "Speakers",
      epoch: 1,
      requestId: 1,
      atUnixMs: 4,
    });
    mock.emitPlayerEvent("underrun", {
      countDelta: 2,
      epoch: 1,
      requestId: 1,
      atUnixMs: 5,
    });

    expect(seen.map(([name]) => name)).toEqual([
      "state",
      "progress",
      "trackEnded",
      "error",
      "device",
      "underrun",
    ]);
    expect(seen[1]?.[1]).toMatchObject({ trackId: "t1", positionMs: 100, requestId: 1 });

    unsubscribe();
    mock.emitPlayerEvent("state", statePayload);
    expect(seen).toHaveLength(6);
  });

  it("routes library read queries through the bridge", async () => {
    const mock = makeMockIpc();
    setIpcBridge(mock);
    const tracks = await ipc.libraryListTracks({ q: "song", sort: "title", limit: 20 });
    expect(tracks.items).toEqual([]);
    expect(tracks.hasMore).toBe(false);
    await expect(ipc.libraryGetTrack("missing")).rejects.toMatchObject({ code: "NOT_FOUND" });
    expect((await ipc.libraryListAlbums({})).items).toEqual([]);
    expect((await ipc.libraryListArtists({})).items).toEqual([]);
    expect((await ipc.libraryGetAlbumTracks("a1", 0, 10)).items).toEqual([]);
    expect((await ipc.libraryGetArtistTracks("ar1")).items).toEqual([]);
    expect(await ipc.libraryListPlaylists()).toEqual([]);
    expect((await ipc.libraryGetPlaylistTracks("p1")).items).toEqual([]);
    expect((await ipc.libraryGetHistory({ limit: 10 })).items).toEqual([]);
    expect(mock.calls).toEqual([
      "library_list_tracks",
      "library_get_track",
      "library_list_albums",
      "library_list_artists",
      "library_get_album_tracks",
      "library_get_artist_tracks",
      "library_list_playlists",
      "library_get_playlist_tracks",
      "library_get_history",
    ]);
  });

  it("discards events from an older epoch or revision", () => {
    expect(isStalePlaybackEvent({ epoch: 2, revision: 10 }, { epoch: 1, revision: 99 })).toBe(true);
    expect(isStalePlaybackEvent({ epoch: 2, revision: 10 }, { epoch: 2, revision: 9 })).toBe(true);
    expect(isStalePlaybackEvent({ epoch: 2, revision: 10 }, { epoch: 2, revision: 11 })).toBe(false);
    expect(isStalePlaybackEvent({ epoch: 2, revision: 10 }, { epoch: 3, revision: 1 })).toBe(false);
    // Progress payloads have no revision: epoch alone decides.
    expect(isStalePlaybackEvent({ epoch: 2 }, { epoch: 1 })).toBe(true);
    expect(isStalePlaybackEvent({ epoch: 2 }, { epoch: 2 })).toBe(false);
  });
});
