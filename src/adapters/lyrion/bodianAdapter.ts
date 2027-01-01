/**
 * Lyrion Bodian (波点) online provider adapter.
 *
 * Thin wrapper over the single IPC boundary (`src/lib/ipc.ts`) for the Rust
 * `lyrion-providers::bodian` client: QR login, account playlists, playlist
 * tracks, search, song detail and audio source lookup. The frontend never
 * performs the signed HTTP calls itself; Rust owns the protocol, session
 * storage (OS keyring) and network access.
 */
import { ipc, type IpcBridge } from "../../lib/ipc";
import type {
  BodianAudioSource,
  BodianCollection,
  BodianLoginState,
  BodianLyric,
  BodianPage,
  BodianSong,
  BodianUser,
} from "../../lib/types";
import { normalizeApiError } from "../../lib/ipc";

export interface BodianAdapter {
  loginQrKey(): Promise<string>;
  loginQrUrl(key: string): Promise<string>;
  loginQrCheck(key: string): Promise<BodianLoginState>;
  loginQrCancel(key: string): Promise<void>;
  loginStatus(): Promise<BodianUser | null>;
  logout(): Promise<void>;
  userPlaylists(limit?: number, offset?: number): Promise<BodianPage<BodianCollection>>;
  playlistTracks(
    id: string,
    source?: number,
    limit?: number,
    offset?: number,
  ): Promise<BodianPage<BodianSong>>;
  songDetail(id: string): Promise<BodianSong>;
  search(query: string, limit?: number, offset?: number): Promise<BodianPage<BodianSong>>;
  audioSource(musicId: string, freeSign?: string, quality?: string): Promise<BodianAudioSource>;
  lyric(id: string): Promise<BodianLyric>;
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

export function createBodianAdapter(bridge: IpcBridge = ipc): BodianAdapter {
  const call = <T>(fn: () => Promise<T>): Promise<T> =>
    Promise.resolve()
      .then(fn)
      .catch((error: unknown) => {
        throw normalizeApiError(error);
      });

  return {
    loginQrKey: () => call(() => bridge.bodianLoginQrKey()),
    loginQrUrl: (key) => call(() => bridge.bodianLoginQrUrl(key)),
    loginQrCheck: (key) => call(() => bridge.bodianLoginQrCheck(key)),
    loginQrCancel: (key) => call(() => bridge.bodianLoginQrCancel(key)),
    loginStatus: () => call(() => bridge.bodianLoginStatus()),
    logout: () => call(() => bridge.bodianLogout()),
    userPlaylists: (limit, offset) =>
      call(() => bridge.bodianUserPlaylists(limit, offset)),
    playlistTracks: (id, source, limit, offset) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.bodianPlaylistTracks(id, source, limit, offset);
      }),
    songDetail: (id) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.bodianSongDetail(id);
      }),
    search: (query, limit, offset) =>
      call(() => {
        requireNonEmpty(query, "query");
        return bridge.bodianSearch(query, limit, offset);
      }),
    audioSource: (musicId, freeSign, quality) =>
      call(() => {
        requireNonEmpty(musicId, "musicId");
        return bridge.bodianAudioSource(musicId, freeSign, quality);
      }),
    lyric: (id) =>
      call(() => {
        requireNonEmpty(id, "id");
        return bridge.bodianLyric(id);
      }),
  };
}
