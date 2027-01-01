/**
 * Lyrion NetEase Cloud Music (网易云音乐) online provider adapter.
 *
 * Thin wrapper over the single IPC boundary (`src/lib/ipc.ts`) for the Rust
 * `lyrion-providers::netease` client: QR login, account playlists, playlist
 * tracks, search, song detail and audio source lookup. Rust owns the weapi
 * protocol, cookie session storage (OS keyring) and network access.
 */
import { ipc, normalizeApiError, type IpcBridge } from "../../lib/ipc";
import type {
  NeteaseAudioSource,
  NeteaseCollection,
  NeteaseLoginState,
  NeteaseLyric,
  NeteasePage,
  NeteaseSong,
  NeteaseUser,
} from "../../lib/types";

export interface NeteaseAdapter {
  loginQrKey(): Promise<string>;
  loginQrUrl(key: string): Promise<string>;
  loginQrCheck(key: string): Promise<NeteaseLoginState>;
  loginQrCancel(key: string): Promise<void>;
  loginStatus(): Promise<NeteaseUser | null>;
  logout(): Promise<void>;
  userPlaylists(limit?: number, offset?: number): Promise<NeteasePage<NeteaseCollection>>;
  playlistTracks(id: string, limit?: number, offset?: number): Promise<NeteasePage<NeteaseSong>>;
  songDetail(id: string): Promise<NeteaseSong>;
  search(query: string, limit?: number, offset?: number): Promise<NeteasePage<NeteaseSong>>;
  audioSource(id: string, quality?: string): Promise<NeteaseAudioSource>;
  lyric(id: string): Promise<NeteaseLyric>;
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

export function createNeteaseAdapter(bridge: IpcBridge = ipc): NeteaseAdapter {
  const call = <T>(fn: () => Promise<T>): Promise<T> =>
    Promise.resolve()
      .then(fn)
      .catch((error: unknown) => {
        throw normalizeApiError(error);
      });

  return {
    loginQrKey: () => call(() => bridge.neteaseLoginQrKey()),
    loginQrUrl: (key) => call(() => bridge.neteaseLoginQrUrl(key)),
    loginQrCheck: (key) => call(() => bridge.neteaseLoginQrCheck(key)),
    loginQrCancel: (key) => call(() => bridge.neteaseLoginQrCancel(key)),
    loginStatus: () => call(() => bridge.neteaseLoginStatus()),
    logout: () => call(() => bridge.neteaseLogout()),
    userPlaylists: (limit, offset) =>
      call(() => bridge.neteaseUserPlaylists(limit, offset)),
    playlistTracks: (id, limit, offset) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.neteasePlaylistTracks(id, limit, offset);
      }),
    songDetail: (id) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.neteaseSongDetail(id);
      }),
    search: (query, limit, offset) =>
      call(() => {
        requireNonEmpty(query, "query");
        return bridge.neteaseSearch(query, limit, offset);
      }),
    audioSource: (id, quality) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.neteaseAudioSource(id, quality);
      }),
    lyric: (id) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.neteaseLyric(id);
      }),
  };
}
