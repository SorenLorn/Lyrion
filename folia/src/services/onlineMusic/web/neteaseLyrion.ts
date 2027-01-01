/**
 * Lyrion NetEase Cloud Music (网易云音乐) source for Tauri mode.
 *
 * Registers the `netease` online source on Folia's source registry using the
 * Rust `lyrion-providers::netease` client (via the single IPC boundary), the
 * same A-direction implementation as the Bodian / KuGou sources: QR login,
 * account playlists, playlist tracks, search, song detail and audio source
 * lookup all execute in Rust; Folia's login window, source switcher and
 * library UI consume the source through the same Folium 2.0 source contract.
 *
 * The song id is the numeric NetEase song id; its audio URL is resolved in
 * Rust by song id (`playback.audio@1`). Scope: auth@1, library@1, catalog@1,
 * songs@1, playback.audio@1, search@1, lyrics@1.
 */
import { createNeteaseAdapter, type NeteaseAdapter } from '../../../../../src/adapters/lyrion/neteaseAdapter';
import { onlineCoverProxyUrl } from '../../../../../src/adapters/lyrion/coverProxy';
import { ipc } from '../../../../../src/lib/ipc';
import type { NeteaseCollection, NeteaseSong } from '../../../../../src/lib/types';
import type {
    FoliumSourceDef,
    FoliumSourcePage,
    FoliumSourceSong,
    FoliumSourceUser,
} from '../../../mods/folium/sources/contract';
import { registerFoliumWebSource } from './foliumWebSource';

const MOD_ID = 'netease';
const SOURCE_ID = 'netease';

const manifest = {
    id: MOD_ID,
    name: '网易云音乐',
    version: '1.0.0',
    sources: [
        {
            id: SOURCE_ID,
            name: '网易云音乐',
            requires: ['search@1', 'songs@1', 'auth@1', 'library@1', 'catalog@1', 'lyrics@1', 'playback.audio@1'],
        },
    ],
};

const locales = {
    'zh-CN': { login: { title: '网易云音乐', note: '打开网易云音乐 App 扫描二维码登录' } },
    en: { login: { title: 'NetEase Cloud Music', note: 'Scan the QR code with the NetEase Cloud Music app to sign in' } },
};

const toSourceSong = (song: NeteaseSong): FoliumSourceSong => {
    const albumCover = onlineCoverProxyUrl(song.album?.coverUrl);
    const coverUrl = onlineCoverProxyUrl(song.coverUrl);
    return {
        id: song.id,
        title: song.title,
        artists: song.artists.map(artist => ({ id: artist.id, name: artist.name })),
        ...(song.album
            ? {
                  album: {
                      id: song.album.id,
                      name: song.album.name,
                      ...(albumCover ? { coverUrl: albumCover } : {}),
                  },
              }
            : {}),
        ...(song.durationMs ? { durationMs: song.durationMs } : {}),
        ...(coverUrl ? { coverUrl } : {}),
        lyricIds: { netease: song.id },
        data: { id: song.id, ...(song.data ?? {}) } as never,
    };
};

const toSourceCollection = (collection: NeteaseCollection) => {
    const coverUrl = onlineCoverProxyUrl(collection.coverUrl);
    return {
        id: collection.id,
        type: collection.kind || 'playlist',
        name: collection.name,
        ...(coverUrl ? { coverUrl } : {}),
        ...(collection.description ? { description: collection.description } : {}),
        ...(collection.trackCount !== undefined ? { trackCount: collection.trackCount } : {}),
        ...(collection.isOwned !== undefined ? { isOwned: collection.isOwned } : {}),
        ...(collection.isLiked !== undefined ? { isLiked: collection.isLiked } : {}),
        ...(collection.data ? { data: collection.data as never } : {}),
    };
};

const toSourcePage = <T, U>(page: { items: T[]; total?: number; hasMore: boolean; nextOffset: number }, map: (item: T) => U): FoliumSourcePage<U> => ({
    items: page.items.map(map),
    ...(page.total !== undefined ? { total: page.total } : {}),
    hasMore: page.hasMore,
    nextOffset: page.nextOffset,
});

export const createNeteaseSource = (adapter: NeteaseAdapter): FoliumSourceDef => ({
    id: SOURCE_ID,
    displayName: '网易云音乐',
    shortName: '网易云',
    mark: { letter: '易', color: '#c20c0c' },
    capabilities: {
        'auth@1': {
            getLoginTexts: () => ({ title: '网易云音乐', note: '打开网易云音乐 App 扫描二维码登录' }),
            getLoginStatus: async (): Promise<FoliumSourceUser | null> => {
                const user = await adapter.loginStatus();
                if (!user) return null;
                const avatarUrl = onlineCoverProxyUrl(user.avatarUrl);
                return { id: user.id, nickname: user.nickname, ...(avatarUrl ? { avatarUrl } : {}) };
            },
            logout: () => adapter.logout(),
            startLogin: () => adapter.loginQrKey(),
            createQr: (key: string) => adapter.loginQrUrl(key),
            checkLogin: async (key: string) => {
                const result = await adapter.loginQrCheck(key);
                if (result.state === 'confirmed') return { state: 'confirmed' as const };
                if (result.state === 'scanned') return { state: 'scanned' as const };
                if (result.state === 'waiting') return { state: 'waiting' as const };
                return { state: 'expired' as const };
            },
            cancelLogin: (key: string) => adapter.loginQrCancel(key),
            getLoginTtlMs: () => 5 * 60 * 1000,
        },
        'songs@1': {
            access: 'anonymous',
            async getSong(id: string) {
                const song = await adapter.songDetail(id);
                return toSourceSong(song);
            },
        },
        'lyrics@1': {
            access: 'anonymous',
            async getLyrics(song) {
                try {
                    const lyric = await adapter.lyric(song.id);
                    const mainText = lyric.mainText ?? '';
                    const hasMain = mainText.length > 0;
                    if (!hasMain && !lyric.pureMusic) return null;
                    return {
                        ...(hasMain
                            ? {
                                  main: {
                                      format: 'lrc' as const,
                                      text: mainText,
                                      ...(lyric.translationText
                                          ? { translationText: lyric.translationText, translationFormat: 'lrc' as const }
                                          : {}),
                                      ...(lyric.romanizationText
                                          ? { romanizationText: lyric.romanizationText, romanizationFormat: 'lrc' as const }
                                          : {}),
                                  },
                              }
                            : {}),
                        ...(lyric.pureMusic ? { isPureMusic: true } : {}),
                    };
                } catch {
                    return null;
                }
            },
        },
        'search@1': {
            access: 'anonymous',
            async searchSongs(query, limit, offset) {
                const page = await adapter.search(query, limit, offset);
                return toSourcePage(page, toSourceSong);
            },
        },
        'playback.audio@1': {
            async getAudioSource(song, quality) {
                const audio = await adapter.audioSource(song.id, quality);
                return {
                    url: audio.url,
                    quality: audio.quality as never,
                    ...(audio.preview ? { preview: true } : {}),
                    ...(audio.clipStartMs !== undefined ? { clipStartMs: audio.clipStartMs } : {}),
                };
            },
        },
        'library@1': {
            async getUserPlaylists(_userId, limit, offset) {
                const page = await adapter.userPlaylists(limit, offset);
                return toSourcePage(page, toSourceCollection);
            },
            async getLikedSongIds(_userId) {
                const page = await adapter.userPlaylists(50, 0);
                const liked = page.items.find(item => item.isLiked);
                if (!liked) return { ids: [], whole: true };
                const tracks = await adapter.playlistTracks(liked.id, 100, 0);
                return { ids: tracks.items.map(song => song.id), whole: !tracks.hasMore };
            },
        },
        'catalog@1': {
            async getPlaylistTracks(id, limit, offset) {
                const page = await adapter.playlistTracks(id, limit, offset);
                return toSourcePage(page, toSourceSong);
            },
            async getPlaylistDetail(id) {
                const page = await adapter.userPlaylists(100, 0);
                const found = page.items.find(item => item.id === id);
                return found ? toSourceCollection(found) : null;
            },
        },
    },
});

/** Registers the Lyrion-backed NetEase Cloud source on Folia's registry (Tauri mode). */
export const registerNeteaseSource = (adapter: NeteaseAdapter = createNeteaseAdapter(ipc)): string[] =>
    registerFoliumWebSource({
        package: { manifest, locales },
        create: () => createNeteaseSource(adapter),
    });

export type { NeteaseAdapter };
