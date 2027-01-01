import { describe, expect, it } from "vitest";
import { makeMockIpc } from "../../test/mockIpc";
import { createNeteaseAdapter } from "./neteaseAdapter";

describe("netease adapter", () => {
  it("starts a QR login and returns the QR image data URL", async () => {
    const mock = makeMockIpc();
    const adapter = createNeteaseAdapter(mock);

    const key = await adapter.loginQrKey();
    expect(typeof key).toBe("string");
    const image = await adapter.loginQrUrl(key);
    expect(image).toContain("data:image/svg+xml;base64,");
    expect(mock.calls).toContain("netease_login_qr_key");
    expect(mock.calls).toContain("netease_login_qr_url");
  });

  it("checks QR login state and reports the logged-in user", async () => {
    const mock = makeMockIpc();
    mock.neteaseLoginQrCheck = () => Promise.resolve({ state: "confirmed" });
    mock.neteaseLoginStatus = () =>
      Promise.resolve({ id: "42", nickname: "Listener" });
    const adapter = createNeteaseAdapter(mock);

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
    const adapter = createNeteaseAdapter(mock);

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
    expect(mock.calls).not.toContain("netease_song_detail");
    expect(mock.calls).not.toContain("netease_playlist_tracks");
    expect(mock.calls).not.toContain("netease_search");
    expect(mock.calls).not.toContain("netease_audio_source");
  });

  it("passes audio source arguments through to the IPC command", async () => {
    let received: { id: string; quality?: string } | null = null;
    const mock = makeMockIpc();
    mock.neteaseAudioSource = (id, quality) => {
      received = { id, ...(quality !== undefined ? { quality } : {}) };
      return Promise.resolve({ url: "https://example.invalid/a.mp3", quality: "exhigh" });
    };
    const adapter = createNeteaseAdapter(mock);
    await adapter.audioSource("492833245", "lossless");
    expect(received).toEqual({ id: "492833245", quality: "lossless" });
  });

  it("fetches lyrics and validates the id", async () => {
    const mock = makeMockIpc();
    const adapter = createNeteaseAdapter(mock);
    await expect(adapter.lyric("186016")).resolves.toMatchObject({
      mainText: expect.stringContaining("186016"),
    });
    expect(mock.calls).toContain("netease_lyric");
    await expect(adapter.lyric("")).rejects.toMatchObject({ code: "VALIDATION" });
  });

  it("normalizes rejected IPC errors", async () => {
    const mock = makeMockIpc();
    mock.neteaseAudioSource = () =>
      Promise.reject({ code: "PROVIDER_AUTH_FAILED", message: "NetEase sign-in is required" });
    const adapter = createNeteaseAdapter(mock);

    await expect(adapter.audioSource("492833245")).rejects.toMatchObject({
      code: "PROVIDER_AUTH_FAILED",
      message: "NetEase sign-in is required",
    });
  });
});
