/**
 * Lyrion QQ Music (QQ 音乐) online provider adapter.
 *
 * Thin wrapper over the single IPC boundary (`src/lib/ipc.ts`) for the Rust
 * `lyrion-providers::qq` client: QR login (QQ Connect ptlogin), account
 * playlists, playlist tracks, search, song detail and audio source lookup.
 * Rust owns the protocol, credential session storage (OS keyring) and network
 * access.
 */
import { ipc, normalizeApiError, type IpcBridge } from "../../lib/ipc";
import type {
  QqAudioSource,
  QqCollection,
  QqLoginState,
  QqLyric,
  QqPage,
  QqSong,
  QqUser,
} from "../../lib/types";

export interface QqAdapter {
  loginQrKey(): Promise<string>;
  loginQrUrl(key: string): Promise<string>;
  loginQrCheck(key: string): Promise<QqLoginState>;
  loginQrCancel(key: string): Promise<void>;
  loginStatus(): Promise<QqUser | null>;
  logout(): Promise<void>;
  userPlaylists(limit?: number, offset?: number): Promise<QqPage<QqCollection>>;
  playlistTracks(id: string, limit?: number, offset?: number): Promise<QqPage<QqSong>>;
  songDetail(id: string): Promise<QqSong>;
  search(query: string, limit?: number, offset?: number): Promise<QqPage<QqSong>>;
  audioSource(songmid: string, mediaId?: string, quality?: string): Promise<QqAudioSource>;
  lyric(songmid: string): Promise<QqLyric>;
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

export function createQqAdapter(bridge: IpcBridge = ipc): QqAdapter {
  const call = <T>(fn: () => Promise<T>): Promise<T> =>
    Promise.resolve()
      .then(fn)
      .catch((error: unknown) => {
        throw normalizeApiError(error);
      });

  return {
    loginQrKey: () => call(() => bridge.qqLoginQrKey()),
    loginQrUrl: (key) => call(() => bridge.qqLoginQrUrl(key)),
    loginQrCheck: (key) => call(() => bridge.qqLoginQrCheck(key)),
    loginQrCancel: (key) => call(() => bridge.qqLoginQrCancel(key)),
    loginStatus: () => call(() => bridge.qqLoginStatus()),
    logout: () => call(() => bridge.qqLogout()),
    userPlaylists: (limit, offset) =>
      call(() => bridge.qqUserPlaylists(limit, offset)),
    playlistTracks: (id, limit, offset) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.qqPlaylistTracks(id, limit, offset);
      }),
    songDetail: (id) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.qqSongDetail(id);
      }),
    search: (query, limit, offset) =>
      call(() => {
        requireNonEmpty(query, "query");
        return bridge.qqSearch(query, limit, offset);
      }),
    audioSource: (songmid, mediaId, quality) =>
      call(() => {
        requireNonEmpty(songmid, "songmid");
        return bridge.qqAudioSource(songmid, mediaId, quality);
      }),
    lyric: (songmid) =>
      call(() => {
        requireNonEmpty(songmid, "songmid");
        return bridge.qqLyric(songmid);
      }),
  };
}
