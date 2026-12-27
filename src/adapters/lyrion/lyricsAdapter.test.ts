import { describe, expect, it } from "vitest";
import { makeMockIpc } from "../../test/mockIpc";
import { createLyricsAdapter } from "./lyricsAdapter";

describe("lyrics adapter", () => {
  it("parses plain lyrics through the Rust lyrics core via IPC", async () => {
    const mock = makeMockIpc();
    const adapter = createLyricsAdapter(mock);

    const timeline = await adapter.parseLyrics("line one\nline two", "plain");

    expect(mock.calls).toContain("lyrics_parse");
    expect(timeline.lines).toHaveLength(2);
    expect(timeline.lines[0]).toEqual({ timeMs: -1, text: "line one" });
    expect(timeline.lines[1]).toEqual({ timeMs: -1, text: "line two" });
    expect(timeline.meta.offsetMs).toBe(0);
  });

  it("rejects empty lyric content with a validation error", async () => {
    const mock = makeMockIpc();
    const adapter = createLyricsAdapter(mock);

    await expect(adapter.parseLyrics("", "lrc")).rejects.toMatchObject({
      code: "VALIDATION",
    });
    // The empty-content guard fires before any IPC call.
    expect(mock.calls).not.toContain("lyrics_parse");
  });

  it("propagates IPC errors as normalized errors", async () => {
    const mock = makeMockIpc();
    mock.lyricsParse = () =>
      Promise.reject({ code: "VALIDATION", message: "lyrics parse failed: bad timestamp" });
    const adapter = createLyricsAdapter(mock);

    await expect(adapter.parseLyrics("[00:xx]bad", "lrc")).rejects.toMatchObject({
      code: "VALIDATION",
      message: "lyrics parse failed: bad timestamp",
    });
  });
});
