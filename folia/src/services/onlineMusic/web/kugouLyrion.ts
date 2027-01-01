/**
 * Lyrion KuGou (酷狗) source for Tauri mode.
 *
 * Registers the `kugou` online source on Folia's source registry using the
 * Rust `lyrion-providers::kugou` client (via the single IPC boundary), the
 * same A-direction implementation as the Bodian source: QR login, account
 * playlists, playlist tracks, search, song detail and audio source lookup
 * all execute in Rust; Folia's login window, source switcher and library UI
 * consume the source through the same Folium 2.0 source contract as the
 * Electron sources.
 *
 * In Tauri mode this registration replaces the web build's kugou source
 * (which needs a separately deployed KuGou API upstream): here the Rust
 * client speaks the platform protocol directly, with the session in the OS
 * keyring. The song id is `album_audio_id`; the file hash travels in
 * `data.hash` so `playback.audio@1` can ask Rust for the URL.
 *
 * Scope: the focused capability subset (auth@1, library@1, catalog@1,
 * songs@1, playback.audio@1, search@1, lyrics@1). Mutations, recommendations
 * and explore remain out of scope for this milestone.
 */
import { createKugouAdapter, type KugouAdapter } from '../../../../../src/adapters/lyrion/kugouAdapter';
import { onlineCoverProxyUrl } from '../../../../../src/adapters/lyrion/coverProxy';
import { ipc } from '../../../../../src/lib/ipc';
import type { KugouCollection, KugouSong } from '../../../../../src/lib/types';
import type {
    FoliumSourceDef,
    FoliumSourcePage,
    FoliumSourceSong,
    FoliumSourceUser,
} from '../../../mods/folium/sources/contract';
import { registerFoliumWebSource } from './foliumWebSource';

const MOD_ID = 'kugou';
const SOURCE_ID = 'kugou';

const manifest = {
    id: MOD_ID,
    name: '酷狗音乐',
    version: '1.0.0',
    sources: [
        {
            id: SOURCE_ID,
            name: '酷狗音乐',
            requires: ['search@1', 'songs@1', 'auth@1', 'library@1', 'catalog@1', 'lyrics@1', 'playback.audio@1'],
        },
    ],
};

const locales = {
    'zh-CN': { login: { title: '酷狗音乐', note: '使用手机 App 扫码登录酷狗音乐' } },
    en: { login: { title: 'KuGou Music', note: 'Scan the QR code with the KuGou app to sign in' } },
};

const toSourceSong = (song: KugouSong): FoliumSourceSong => {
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
        ...(song.hash ? { lyricIds: { kugou: song.hash } } : {}),
        data: { hash: song.hash, albumAudioId: song.id } as never,
    };
};

const toSourceCollection = (collection: KugouCollection) => {
    const coverUrl = onlineCoverProxyUrl(collection.coverUrl);
    return {
        id: collection.id,
        type: collection.kind || 'playlist',
        name: collection.name,
        ...(coverUrl ? { coverUrl } : {}),
        ...(collection.description ? { description: collection.description } : {}),
        ...(collection.trackCount !== undefined ? { trackCount: collection.trackCount } : {}),
        ...(collection.isOwned !== undefined ? { isOwned: collection.isOwned } : {}),
        ...(collection.data ? { data: collection.data as never } : {}),
    };
};

const toSourcePage = <T, U>(page: { items: T[]; total?: number; hasMore: boolean; nextOffset: number }, map: (item: T) => U): FoliumSourcePage<U> => ({
    items: page.items.map(map),
    ...(page.total !== undefined ? { total: page.total } : {}),
    hasMore: page.hasMore,
    nextOffset: page.nextOffset,
});

export const createKugouSource = (adapter: KugouAdapter): FoliumSourceDef => ({
    id: SOURCE_ID,
    displayName: '酷狗音乐',
    shortName: '酷狗',
    mark: { letter: '狗', color: '#2aa5f0' },
    capabilities: {
        'auth@1': {
            getLoginTexts: () => ({ title: '酷狗音乐', note: '使用手机 App 扫码登录酷狗音乐' }),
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
                const hash =
                    (typeof song.lyricIds?.kugou === 'string' && song.lyricIds.kugou) ||
                    (typeof song.data?.hash === 'string' ? song.data.hash : song.id);
                const rawAlbumAudioId = song.data?.albumAudioId;
                const albumAudioId =
                    typeof rawAlbumAudioId === 'string' || typeof rawAlbumAudioId === 'number'
                        ? String(rawAlbumAudioId)
                        : song.id;
                try {
                    const lyric = await adapter.lyric(hash, albumAudioId, song.durationMs ?? 0, song.title);
                    if (!lyric.text) return null;
                    const track = {
                        format: (lyric.format === 'krc' ? 'krc' : 'lrc') as 'krc' | 'lrc',
                        text: lyric.text,
                    };
                    return lyric.format === 'krc' ? { main: track, wordByWord: track } : { main: track };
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
                const hash = typeof song.data?.hash === 'string' ? song.data.hash : '';
                const albumAudioId = song.id;
                const audio = await adapter.audioSource(hash, albumAudioId, quality);
                return {
                    url: audio.url,
                    quality: audio.quality as never,
                    ...(audio.preview ? { preview: true } : {}),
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
                const liked = page.items.find(item => item.isOwned === false && /喜欢/.test(item.name));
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

/** Registers the Lyrion-backed KuGou source on Folia's registry (Tauri mode). */
export const registerKugouSource = (adapter: KugouAdapter = createKugouAdapter(ipc)): string[] =>
    registerFoliumWebSource({
        package: { manifest, locales },
        create: () => createKugouSource(adapter),
    });

export type { KugouAdapter };
