/**
 * Lyrion Bodian (波点) source for Tauri mode.
 *
 * Registers the `bodian` online source on Folia's source registry using the
 * Rust `lyrion-providers::bodian` client (via the single IPC boundary). This
 * is the A-direction implementation: QR login, account playlists, playlist
 * tracks, search, song detail and audio source lookup all execute in Rust;
 * Folia's login window, source switcher and library UI consume the source
 * through the same Folium 2.0 source contract as the Electron sources.
 *
 * Scope: focused capability subset (auth@1, library@1, catalog@1, songs@1,
 * playback.audio@1, search@1, lyrics@1). Mutations, recommendations and
 * explore remain out of scope for this milestone.
 */
import { createBodianAdapter, type BodianAdapter } from '../../../../../src/adapters/lyrion/bodianAdapter';
import { onlineCoverProxyUrl } from '../../../../../src/adapters/lyrion/coverProxy';
import { ipc } from '../../../../../src/lib/ipc';
import type { BodianCollection, BodianSong } from '../../../../../src/lib/types';
import type {
    FoliumSourceDef,
    FoliumSourcePage,
    FoliumSourceSong,
    FoliumSourceUser,
} from '../../../mods/folium/sources/contract';
import { registerFoliumWebSource } from './foliumWebSource';

const MOD_ID = 'bodian';
const SOURCE_ID = 'bodian';

const manifest = {
    id: MOD_ID,
    name: '波点音乐',
    version: '1.0.0',
    sources: [
        {
            id: SOURCE_ID,
            name: '波点音乐',
            requires: ['search@1', 'songs@1', 'auth@1', 'library@1', 'catalog@1', 'lyrics@1', 'playback.audio@1'],
        },
    ],
};

const locales = {
    'zh-CN': { login: { title: '波点音乐', note: '使用手机 App 扫码登录波点音乐' } },
    en: { login: { title: 'Bodian Music', note: 'Scan the QR code with the Bodian app to sign in' } },
};

const toSourceSong = (song: BodianSong): FoliumSourceSong => {
    const albumCover = onlineCoverProxyUrl(song.album?.coverUrl);
    const coverUrl = onlineCoverProxyUrl(song.coverUrl);
    return {
        id: song.id,
        title: song.title,
        artists: song.artists.map(artist => ({
            id: artist.id,
            name: artist.name,
            ...(artist.ref === false ? { ref: false } : {}),
        })),
        ...(song.album
            ? {
                  album: {
                      id: song.album.id,
                      name: song.album.name,
                      ...(albumCover ? { coverUrl: albumCover } : {}),
                      ...(song.album.ref === false ? { ref: false } : {}),
                  },
              }
            : {}),
        ...(song.durationMs ? { durationMs: song.durationMs } : {}),
        ...(coverUrl ? { coverUrl } : {}),
        ...(song.data ? { data: song.data as never } : {}),
    };
};

const toSourceCollection = (collection: BodianCollection) => {
    const coverUrl = onlineCoverProxyUrl(collection.coverUrl);
    return {
        id: collection.id,
        type: collection.type,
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

const sourceOfCollection = (collection: { data?: Record<string, unknown> } | undefined): number => {
    const raw = collection?.data?.source;
    return typeof raw === 'number' && Number.isFinite(raw) ? raw : 4;
};

export const createBodianSource = (adapter: BodianAdapter): FoliumSourceDef => ({
    id: SOURCE_ID,
    displayName: '波点音乐',
    shortName: '波点',
    mark: { letter: '波', color: '#ff5a36' },
    capabilities: {
        'auth@1': {
            getLoginTexts: () => ({ title: '波点音乐', note: '使用手机 App 扫码登录波点音乐' }),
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
                    if (!lyric.mainText && !lyric.wordByWordText) return null;
                    return {
                        ...(lyric.mainText ? { main: { format: 'lrc' as const, text: lyric.mainText } } : {}),
                        ...(lyric.wordByWordText
                            ? { wordByWord: { format: 'awlrc' as const, text: lyric.wordByWordText } }
                            : {}),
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
                const freeSign = typeof song.data?.freeSign === 'string' ? song.data.freeSign : '';
                const audio = await adapter.audioSource(song.id, freeSign, quality);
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
            async getLikedSongIds(userId) {
                const page = await adapter.userPlaylists(50, 0);
                const liked = page.items.find(item => item.isLiked);
                if (!liked) return { ids: [], whole: true };
                const tracks = await adapter.playlistTracks(liked.id, sourceOfCollection(liked), 100, 0);
                return { ids: tracks.items.map(song => song.id), whole: !tracks.hasMore };
            },
        },
        'catalog@1': {
            async getPlaylistTracks(id, limit, offset, collection) {
                const page = await adapter.playlistTracks(id, sourceOfCollection(collection), limit, offset);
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

/** Registers the Lyrion-backed Bodian source on Folia's registry (Tauri mode). */
export const registerBodianSource = (adapter: BodianAdapter = createBodianAdapter(ipc)): string[] =>
    registerFoliumWebSource({
        package: { manifest, locales },
        create: () => createBodianSource(adapter),
    });

export type { BodianAdapter };
