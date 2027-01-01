/**
 * Lyrion KuGou (酷狗) online provider adapter.
 *
 * Thin wrapper over the single IPC boundary (`src/lib/ipc.ts`) for the Rust
 * `lyrion-providers::kugou` client: QR login, account playlists, playlist
 * tracks, search, song detail and audio source lookup. Like the Bodian
 * adapter, the frontend never performs the signed HTTP calls itself; Rust
 * owns the protocol, session storage (OS keyring) and network access.
 */
import { ipc, normalizeApiError, type IpcBridge } from "../../lib/ipc";
import type {
  KugouAudioSource,
  KugouCollection,
  KugouLoginState,
  KugouLyric,
  KugouPage,
  KugouSong,
  KugouUser,
} from "../../lib/types";

export interface KugouAdapter {
  loginQrKey(): Promise<string>;
  loginQrUrl(key: string): Promise<string>;
  loginQrCheck(key: string): Promise<KugouLoginState>;
  loginQrCancel(key: string): Promise<void>;
  loginStatus(): Promise<KugouUser | null>;
  logout(): Promise<void>;
  userPlaylists(limit?: number, offset?: number): Promise<KugouPage<KugouCollection>>;
  playlistTracks(id: string, limit?: number, offset?: number): Promise<KugouPage<KugouSong>>;
  songDetail(id: string): Promise<KugouSong>;
  search(query: string, limit?: number, offset?: number): Promise<KugouPage<KugouSong>>;
  audioSource(hash: string, albumAudioId?: string, quality?: string): Promise<KugouAudioSource>;
  lyric(
    hash: string,
    albumAudioId?: string,
    durationMs?: number,
    keyword?: string,
  ): Promise<KugouLyric>;
}

function requireNonEmpty(value: string, name: string): void {
  if (typeof value !== "string" || value.trim().length === 0) {
    throw normalizeApiError({
      code: "VALIDATION",
      message: `${name} must not be empty`,
      retryable: false,
    });
  }
}

export function createKugouAdapter(bridge: IpcBridge = ipc): KugouAdapter {
  const call = <T>(fn: () => Promise<T>): Promise<T> =>
    Promise.resolve()
      .then(fn)
      .catch((error: unknown) => {
        throw normalizeApiError(error);
      });

  return {
    loginQrKey: () => call(() => bridge.kugouLoginQrKey()),
    loginQrUrl: (key) => call(() => bridge.kugouLoginQrUrl(key)),
    loginQrCheck: (key) => call(() => bridge.kugouLoginQrCheck(key)),
    loginQrCancel: (key) => call(() => bridge.kugouLoginQrCancel(key)),
    loginStatus: () => call(() => bridge.kugouLoginStatus()),
    logout: () => call(() => bridge.kugouLogout()),
    userPlaylists: (limit, offset) =>
      call(() => bridge.kugouUserPlaylists(limit, offset)),
    playlistTracks: (id, limit, offset) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.kugouPlaylistTracks(id, limit, offset);
      }),
    songDetail: (id) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.kugouSongDetail(id);
      }),
    search: (query, limit, offset) =>
      call(() => {
        requireNonEmpty(query, "query");
        return bridge.kugouSearch(query, limit, offset);
      }),
    audioSource: (hash, albumAudioId, quality) =>
      call(() => {
        requireNonEmpty(hash, "hash");
        return bridge.kugouAudioSource(hash, albumAudioId, quality);
      }),
    lyric: (hash, albumAudioId, durationMs, keyword) =>
      call(() => {
        requireNonEmpty(hash, "hash");
        return bridge.kugouLyric(hash, albumAudioId, durationMs, keyword);
      }),
  };
}
