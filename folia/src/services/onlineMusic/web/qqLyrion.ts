/**
 * Lyrion QQ Music (QQ 音乐) source for Tauri mode.
 *
 * Registers the `qq` online source on Folia's source registry using the Rust
 * `lyrion-providers::qq` client (via the single IPC boundary), the same
 * A-direction implementation as the Bodian / KuGou / NetEase sources: QR
 * login (QQ Connect ptlogin), account playlists, playlist tracks, search, song
 * detail and audio source lookup all execute in Rust; Folia's login window,
 * source switcher and library UI consume the source through the same Folium
 * 2.0 source contract.
 *
 * The song id is the QQ song mid; the vkey filename's second segment
 * (`file.media_mid`) travels in `data.mediaMid` so `playback.audio@1` can ask
 * Rust for the right URL. Scope: auth@1, library@1, catalog@1, songs@1,
 * playback.audio@1, search@1, lyrics@1.
 */
import { createQqAdapter, type QqAdapter } from '../../../../../src/adapters/lyrion/qqAdapter';
import { onlineCoverProxyUrl } from '../../../../../src/adapters/lyrion/coverProxy';
import { ipc } from '../../../../../src/lib/ipc';
import type { QqCollection, QqSong } from '../../../../../src/lib/types';
import type {
    FoliumSourceDef,
    FoliumSourcePage,
    FoliumSourceSong,
    FoliumSourceUser,
} from '../../../mods/folium/sources/contract';
import { registerFoliumWebSource } from './foliumWebSource';

const MOD_ID = 'qq';
const SOURCE_ID = 'qq';

const manifest = {
    id: MOD_ID,
    name: 'QQ音乐',
    version: '1.0.0',
    sources: [
        {
            id: SOURCE_ID,
            name: 'QQ音乐',
            requires: ['search@1', 'songs@1', 'auth@1', 'library@1', 'catalog@1', 'lyrics@1', 'playback.audio@1'],
        },
    ],
};

const locales = {
    'zh-CN': { login: { title: 'QQ音乐', note: '使用 QQ 或 QQ音乐 App 扫描二维码登录' } },
    en: { login: { title: 'QQ Music', note: 'Scan the QR code with the QQ or QQ Music app to sign in' } },
};

const toSourceSong = (song: QqSong): FoliumSourceSong => {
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
        lyricIds: { qq: song.id },
        data: {
            songmid: song.id,
            mediaMid: song.mediaMid ?? '',
            ...(song.data ?? {}),
        } as never,
    };
};

const toSourceCollection = (collection: QqCollection) => {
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

export const createQqSource = (adapter: QqAdapter): FoliumSourceDef => ({
    id: SOURCE_ID,
    displayName: 'QQ音乐',
    shortName: 'QQ',
    mark: { letter: 'Q', color: '#1ecb75' },
    capabilities: {
        'auth@1': {
            getLoginTexts: () => ({ title: 'QQ音乐', note: '使用 QQ 或 QQ音乐 App 扫描二维码登录' }),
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
            getLoginTtlMs: () => 2 * 60 * 1000,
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
                    if (!lyric.text) return null;
                    const track = {
                        format: (lyric.format === 'qrc' ? 'qrc' : 'lrc') as 'qrc' | 'lrc',
                        text: lyric.text,
                        ...(lyric.translationText
                            ? { translationText: lyric.translationText, translationFormat: 'lrc' as const }
                            : {}),
                        ...(lyric.romanizationText
                            ? { romanizationText: lyric.romanizationText, romanizationFormat: 'lrc' as const }
                            : {}),
                    };
                    return lyric.format === 'qrc' ? { wordByWord: track } : { main: track };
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
                const mediaMid = typeof song.data?.mediaMid === 'string' ? song.data.mediaMid : '';
                const audio = await adapter.audioSource(song.id, mediaMid, quality);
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
            async getLikedSongIds(_userId) {
                const page = await adapter.userPlaylists(50, 0);
                const liked = page.items.find(item => /喜欢/.test(item.name));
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

/** Registers the Lyrion-backed QQ Music source on Folia's registry (Tauri mode). */
export const registerQqSource = (adapter: QqAdapter = createQqAdapter(ipc)): string[] =>
    registerFoliumWebSource({
        package: { manifest, locales },
        create: () => createQqSource(adapter),
    });

export type { QqAdapter };
