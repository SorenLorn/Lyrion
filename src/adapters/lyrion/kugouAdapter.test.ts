import { describe, expect, it } from "vitest";
import { makeMockIpc } from "../../test/mockIpc";
import { createKugouAdapter } from "./kugouAdapter";

describe("kugou adapter", () => {
  it("starts a QR login and returns the QR content URL", async () => {
    const mock = makeMockIpc();
    const adapter = createKugouAdapter(mock);

    const key = await adapter.loginQrKey();
    expect(typeof key).toBe("string");
    const url = await adapter.loginQrUrl(key);
    expect(url).toContain("data:image/svg+xml;base64,");
    expect(url.length).toBeGreaterThan(10);
    expect(mock.calls).toContain("kugou_login_qr_key");
    expect(mock.calls).toContain("kugou_login_qr_url");
  });

  it("checks QR login state and reports the logged-in user", async () => {
    const mock = makeMockIpc();
    mock.kugouLoginQrCheck = () => Promise.resolve({ state: "confirmed" });
    mock.kugouLoginStatus = () =>
      Promise.resolve({ id: "42", nickname: "Listener" });
    const adapter = createKugouAdapter(mock);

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
    const adapter = createKugouAdapter(mock);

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
    expect(mock.calls).not.toContain("kugou_song_detail");
    expect(mock.calls).not.toContain("kugou_playlist_tracks");
    expect(mock.calls).not.toContain("kugou_search");
    expect(mock.calls).not.toContain("kugou_audio_source");
  });

  it("passes audio source arguments through to the IPC command", async () => {
    let received: { hash: string; albumAudioId?: string; quality?: string } | null = null;
    const mock = makeMockIpc();
    mock.kugouAudioSource = (hash, albumAudioId, quality) => {
      received = {
        hash,
        ...(albumAudioId !== undefined ? { albumAudioId } : {}),
        ...(quality !== undefined ? { quality } : {}),
      };
      return Promise.resolve({ url: "https://example.invalid/a.mp3", quality: "320" });
    };
    const adapter = createKugouAdapter(mock);
    await adapter.audioSource("HASH001", "7778899", "lossless");
    expect(received).toEqual({ hash: "HASH001", albumAudioId: "7778899", quality: "lossless" });
  });

  it("fetches lyrics and validates the hash", async () => {
    let received: { hash: string; albumAudioId?: string; durationMs?: number; keyword?: string } | null = null;
    const mock = makeMockIpc();
    mock.kugouLyric = (hash, albumAudioId, durationMs, keyword) => {
      received = { hash, albumAudioId, durationMs, keyword };
      return Promise.resolve({ format: "lrc", text: "[00:00.000]hi" });
    };
    const adapter = createKugouAdapter(mock);
    await expect(adapter.lyric("HASH001", "20505418", 269000, "晴天")).resolves.toEqual({
      format: "lrc",
      text: "[00:00.000]hi",
    });
    expect(received).toEqual({
      hash: "HASH001",
      albumAudioId: "20505418",
      durationMs: 269000,
      keyword: "晴天",
    });
    await expect(adapter.lyric("  ")).rejects.toMatchObject({ code: "VALIDATION" });
  });

  it("normalizes rejected IPC errors", async () => {
    const mock = makeMockIpc();
    mock.kugouAudioSource = () =>
      Promise.reject({ code: "PROVIDER_AUTH_FAILED", message: "KuGou sign-in is required" });
    const adapter = createKugouAdapter(mock);

    await expect(adapter.audioSource("HASH001")).rejects.toMatchObject({
      code: "PROVIDER_AUTH_FAILED",
      message: "KuGou sign-in is required",
    });
  });
});
