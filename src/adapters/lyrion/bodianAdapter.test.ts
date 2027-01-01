import { describe, expect, it } from "vitest";
import { makeMockIpc } from "../../test/mockIpc";
import { createBodianAdapter } from "./bodianAdapter";

describe("bodian adapter", () => {
  it("starts a QR login and returns the QR content URL", async () => {
    const mock = makeMockIpc();
    const adapter = createBodianAdapter(mock);

    const key = await adapter.loginQrKey();
    expect(typeof key).toBe("string");
    const url = await adapter.loginQrUrl(key);
    expect(url).toContain("data:image/svg+xml;base64,");
    expect(url.length).toBeGreaterThan(10);
    expect(mock.calls).toContain("bodian_login_qr_key");
    expect(mock.calls).toContain("bodian_login_qr_url");
  });

  it("checks QR login state and reports the logged-in user", async () => {
    const mock = makeMockIpc();
    mock.bodianLoginQrCheck = () => Promise.resolve({ state: "confirmed" });
    mock.bodianLoginStatus = () =>
      Promise.resolve({ id: "42", nickname: "Listener" });
    const adapter = createBodianAdapter(mock);

    await expect(adapter.loginQrCheck("k")).resolves.toEqual({
      state: "confirmed",
    });
    await expect(adapter.loginStatus()).resolves.toEqual({
      id: "42",
      nickname: "Listener",
    });
  });

  it("rejects empty ids and queries before any IPC call", async () => {
    const mock = makeMockIpc();
    const adapter = createBodianAdapter(mock);

    await expect(adapter.songDetail("")).rejects.toMatchObject({
      code: "VALIDATION",
    });
    await expect(adapter.playlistTracks("  ")).rejects.toMatchObject({
      code: "VALIDATION",
    });
    await expect(adapter.search("")).rejects.toMatchObject({
      code: "VALIDATION",
    });
    await expect(adapter.audioSource("")).rejects.toMatchObject({
      code: "VALIDATION",
    });
    expect(mock.calls).not.toContain("bodian_song_detail");
    expect(mock.calls).not.toContain("bodian_playlist_tracks");
    expect(mock.calls).not.toContain("bodian_search");
    expect(mock.calls).not.toContain("bodian_audio_source");
  });

  it("passes playlist source through to the IPC command", async () => {
    let received: { id: string; source?: number } | null = null;
    const mock = makeMockIpc();
    mock.bodianPlaylistTracks = (id, source) => {
      received = { id, ...(source !== undefined ? { source } : {}) };
      return Promise.resolve({ items: [], hasMore: false, nextOffset: 0 });
    };
    const adapter = createBodianAdapter(mock);
    await adapter.playlistTracks("123", 5, 50, 0);
    expect(received).toEqual({ id: "123", source: 5 });
  });

  it("fetches lyrics and validates the id", async () => {
    const mock = makeMockIpc();
    const adapter = createBodianAdapter(mock);
    await expect(adapter.lyric("228908")).resolves.toMatchObject({
      mainText: expect.stringContaining("228908"),
    });
    expect(mock.calls).toContain("bodian_lyric");
    await expect(adapter.lyric("  ")).rejects.toMatchObject({ code: "VALIDATION" });
  });

  it("normalizes rejected IPC errors", async () => {
    const mock = makeMockIpc();
    mock.bodianAudioSource = () =>
      Promise.reject({ code: "PROVIDER_AUTH_FAILED", message: "Bodian sign-in is required" });
    const adapter = createBodianAdapter(mock);

    await expect(adapter.audioSource("123")).rejects.toMatchObject({
      code: "PROVIDER_AUTH_FAILED",
      message: "Bodian sign-in is required",
    });
  });
});
