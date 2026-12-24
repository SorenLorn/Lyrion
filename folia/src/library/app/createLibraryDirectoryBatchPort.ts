import type { LibraryDirectoryBatchPort } from '../core/directory/directory.contract';
import type { HomeSurfaceProps } from '../../components/app/home/homeSurfaceTypes';
import { buildLocalQueue } from '../../services/playbackAdapters';
import { createFoliaPlaylistFromLocalSongs } from '../../services/foliaPlaylist/foliaPlaylistService';
import { clearFolderIgnore, deleteFolderSongs, deleteSongsByIds, removeImportedRoot, resyncFolder } from '../../services/localMusicService';
import {
    getLyrionLibraryRoots,
    isLyrionLibraryActive,
    refreshLyrionRoots,
    removeLyrionRoot,
    startLyrionScan,
} from '../../services/lyrionLibraryBridge';

// F4-D: match a Folia folder path against a Rust-managed library root.
function matchLyrionRoot(folderPath: string) {
    const base = folderPath.split(/[\\/]/).filter(Boolean).pop() ?? folderPath;
    return getLyrionLibraryRoots().find(root =>
        root.path === folderPath || root.displayName === folderPath ||
        root.path.split(/[\\/]/).filter(Boolean).pop() === base
    );
}

// src/library/app/createLibraryDirectoryBatchPort.ts
// 把首页 surface 的播放回调与本地曲库服务装配成目录批量动作的端口（照 createLibraryPlaybackPort 的做法）。
// core 的 localDirectoryActions 只说「播这些歌、删这个文件夹、刷新曲库」；队列怎么建（带曲库实体的显示信息）、
// 走哪个服务，都在这里。surface 按调用现读：宿主每次渲染都可能换新的曲库与回调。

type DirectoryBatchSurface = Pick<
    HomeSurfaceProps,
    'localSongs' | 'localLibraryCatalog' | 'onPlayAll' | 'onAddAllToQueue' | 'onRefreshLocalSongs'
>;

export const createLibraryDirectoryBatchPort = (getSurface: () => DirectoryBatchSurface): LibraryDirectoryBatchPort => {
    // 队列带上曲库实体（专辑 / 歌手改名、合并）的显示信息；实体还没读好时按原始标签。
    const queueOf = (songs: Parameters<LibraryDirectoryBatchPort['playLocalSongs']>[0]) => {
        const { localLibraryCatalog } = getSurface();
        return buildLocalQueue(songs, undefined, localLibraryCatalog.ready ? localLibraryCatalog : undefined);
    };

    return {
        getLocalSongs: () => getSurface().localSongs,
        playLocalSongs: songs => {
            const queue = queueOf(songs);
            if (queue.length > 0) getSurface().onPlayAll?.(queue);
        },
        enqueueLocalSongs: songs => {
            const queue = queueOf(songs);
            if (queue.length > 0) getSurface().onAddAllToQueue?.(queue);
        },
        createLocalPlaylist: async (name, songs) => {
            await createFoliaPlaylistFromLocalSongs(name, songs);
        },
        deleteFolderSongs: async folderPath => {
            if (isLyrionLibraryActive()) {
                // F4-D: deleting a folder removes the managed root, never user files.
                await refreshLyrionRoots();
                const root = matchLyrionRoot(folderPath);
                if (root) await removeLyrionRoot(root.id);
                return;
            }
            await deleteFolderSongs(folderPath);
        },
        deleteSongsByIds: async songIds => {
            if (isLyrionLibraryActive()) return;
            await deleteSongsByIds(songIds);
        },
        clearFolderIgnore: async folderPath => {
            if (isLyrionLibraryActive()) return;
            await clearFolderIgnore(folderPath);
        },
        resyncFolder: async rootPath => {
            if (isLyrionLibraryActive()) {
                await refreshLyrionRoots();
                const root = matchLyrionRoot(rootPath);
                if (root) await startLyrionScan([root.id]);
                return;
            }
            await resyncFolder(rootPath);
        },
        removeImportedRoot: async rootPath => {
            if (isLyrionLibraryActive()) {
                await refreshLyrionRoots();
                const root = matchLyrionRoot(rootPath);
                if (root) await removeLyrionRoot(root.id);
                return;
            }
            await removeImportedRoot(rootPath);
        },
        refreshLibrary: () => getSurface().onRefreshLocalSongs(),
    };
};
