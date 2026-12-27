/**
 * Lyrion lyrics adapter.
 *
 * Tauri mode routes lyric parsing through the Rust `lyrion-lyrics` core via the
 * `lyrics_parse` IPC command. The frontend only renders and formats the parsed
 * timeline; it never re-implements LRC parsing or fetches lyrics itself.
 *
 * Web mode keeps the upstream Folia lyric implementation and does not use this
 * adapter (see `foliaBoot` runtime gating).
 */
import { ipc, type IpcBridge } from "../../lib/ipc";
import { normalizeApiError } from "../../lib/ipc";
import type { LyricsFormat, LyricsTimeline } from "../../lib/types";

export interface LyricsAdapter {
  /**
   * Parse a lyric payload (LRC or plain) via the Rust lyrics core.
   * Returns the authoritative timeline; throws a normalized error on failure.
   */
  parseLyrics(content: string, format: LyricsFormat): Promise<LyricsTimeline>;
}

export function createLyricsAdapter(bridge: IpcBridge = ipc): LyricsAdapter {
  return {
    parseLyrics: (content, format) => {
      if (typeof content !== "string" || content.length === 0) {
        return Promise.reject({
          code: "VALIDATION",
          message: "lyrics content must not be empty",
          retryable: false,
        });
      }
      return Promise.resolve()
        .then(() => bridge.lyricsParse(content, format))
        .catch((error: unknown) => {
          throw normalizeApiError(error);
        });
    },
  };
}
