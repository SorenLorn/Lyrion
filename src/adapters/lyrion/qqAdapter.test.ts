import { describe, expect, it } from "vitest";
import { makeMockIpc } from "../../test/mockIpc";
import { createQqAdapter } from "./qqAdapter";

describe("qq adapter", () => {
  it("starts a QR login and returns the QR image data URL", async () => {
    const mock = makeMockIpc();
    const adapter = createQqAdapter(mock);

    const key = await adapter.loginQrKey();
    expect(typeof key).toBe("string");
    const image = await adapter.loginQrUrl(key);
    expect(image).toContain("data:image/png;base64,");
    expect(mock.calls).toContain("qq_login_qr_key");
    expect(mock.calls).toContain("qq_login_qr_url");
  });

  it("checks QR login state and reports the logged-in user", async () => {
    const mock = makeMockIpc();
    mock.qqLoginQrCheck = () => Promise.resolve({ state: "confirmed" });
    mock.qqLoginStatus = () =>
      Promise.resolve({ id: "10001", nickname: "Listener" });
    const adapter = createQqAdapter(mock);

    await expect(adapter.loginQrCheck("k")).resolves.toEqual({
      state: "confirmed",
    });
    await expect(adapter.loginStatus()).resolves.toEqual({
      id: "10001",
      nickname: "Listener",
    });
  });

  it("rejects empty ids and queries before any IPC call", async () => {
    const mock = makeMockIpc();
    const adapter = createQqAdapter(mock);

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
    expect(mock.calls).not.toContain("qq_song_detail");
    expect(mock.calls).not.toContain("qq_playlist_tracks");
    expect(mock.calls).not.toContain("qq_search");
    expect(mock.calls).not.toContain("qq_audio_source");
  });

  it("passes audio source arguments through to the IPC command", async () => {
    let received: { songmid: string; mediaId?: string; quality?: string } | null = null;
    const mock = makeMockIpc();
    mock.qqAudioSource = (songmid, mediaId, quality) => {
      received = {
        songmid,
        ...(mediaId !== undefined ? { mediaId } : {}),
        ...(quality !== undefined ? { quality } : {}),
      };
      return Promise.resolve({ url: "https://example.invalid/a.mp3", quality: "128" });
    };
    const adapter = createQqAdapter(mock);
    await adapter.audioSource("0039MnYb0qxYhV", "003Qui1q2u1Zho", "flac");
    expect(received).toEqual({
      songmid: "0039MnYb0qxYhV",
      mediaId: "003Qui1q2u1Zho",
      quality: "flac",
    });
  });

  it("fetches lyrics and validates the songmid", async () => {
    const mock = makeMockIpc();
    const adapter = createQqAdapter(mock);
    await expect(adapter.lyric("0039MnYb0qxYhV")).resolves.toMatchObject({
      format: "lrc",
      text: expect.stringContaining("0039MnYb0qxYhV"),
    });
    expect(mock.calls).toContain("qq_lyric");
    await expect(adapter.lyric(" ")).rejects.toMatchObject({ code: "VALIDATION" });
  });

  it("normalizes rejected IPC errors", async () => {
    const mock = makeMockIpc();
    mock.qqAudioSource = () =>
      Promise.reject({ code: "PROVIDER_AUTH_FAILED", message: "QQ sign-in is required" });
    const adapter = createQqAdapter(mock);

    await expect(adapter.audioSource("0039MnYb0qxYhV")).rejects.toMatchObject({
      code: "PROVIDER_AUTH_FAILED",
      message: "QQ sign-in is required",
    });
  });
});
