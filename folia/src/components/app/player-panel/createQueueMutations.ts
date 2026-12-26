import type { Dispatch, SetStateAction } from 'react';
import { buildNavidromeQueue } from '../../../services/playbackAdapters';
import { applyQueueAddBehavior } from '../../../utils/queueAddBehavior';
import type { NavidromeSong } from '../../../types/navidrome';
import type { QueueAddBehavior, SongResult, StatusMessage } from '../../../types';
import { queueIndexOf } from '../../../utils/playbackNeighbors';
import { applyQueueBatchOperation as transformQueueBatch } from '../../../utils/queueBatchOperations';
import { moveQueueItem, moveQueueItemToNext } from '../../../utils/queueReorder';
import { refreshPrefetchAfterQueueEdit } from '../../../services/prefetchService';
import type { AudioQualityPreference, MediaId } from '../../../types/onlineMusic';
import {
    isLyrionPlaybackActive,
    isLyrionQueueWriteBlocked,
    lyrionMoveQueueItem,
    lyrionRefreshPlayback,
    lyrionRemoveQueueItem,
    lyrionResolveQueueEditTarget,
    reportLyrionQueueWriteUnsupported,
} from '../../../services/lyrionPlaybackBridge';
import type { QueueBatchAction } from '../../command-palette/queueQuery';
import { setStatusMessage as setStatusMsg } from '../../../stores/useStatusMessageStore';
import { setPlayQueue, usePlaybackStore } from '../../../stores/usePlaybackStore';

// src/components/app/player-panel/createQueueMutations.ts

type CreateQueueMutationsParams = {
    currentSong: SongResult | null;
    playQueue: SongResult[];
    persistLastPlaybackCache: (song: SongResult | null, queue: SongResult[]) => Promise<void>;
    t: (key: string) => string;
    queueAddBehavior: QueueAddBehavior;
    /** 就地编辑后重新预取用（与切歌预取同一份音质与账号）。 */
    audioQuality: AudioQualityPreference;
    userId?: MediaId | null;
};

// Creates queue mutations that are triggered from app-level panel and home surfaces.
export const createQueueMutations = ({
    currentSong,
    playQueue,
    persistLastPlaybackCache,
    t,
    queueAddBehavior,
    audioQuality,
    userId,
}: CreateQueueMutationsParams) => {
    const addNavidromeSongsToQueue = (songs: NavidromeSong[]) => {
        if (songs.length === 0) {
            return;
        }
        if (isLyrionQueueWriteBlocked()) {
            reportLyrionQueueWriteUnsupported();
            return;
        }

        const unifiedSongs = buildNavidromeQueue(songs);
        const baseQueue = playQueue.length > 0 ? playQueue : (currentSong ? [currentSong] : []);
        const { nextQueue, affectedSongs, changed } = applyQueueAddBehavior({
            queue: baseQueue,
            songs: unifiedSongs,
            currentSong,
            behavior: queueAddBehavior,
        });

        setPlayQueue(nextQueue);
        void persistLastPlaybackCache(currentSong, nextQueue);

        if (changed && affectedSongs.length > 0) {
            setStatusMsg({
                type: 'success',
                text: queueAddBehavior === 'next' ? t('status.insertedToNext') : t('status.queueUpdated'),
                channel: 'queue-edit',
                durationMs: 1200,
            });
        }
    };

    const showQueueEditUnsupported = () => {
        setStatusMsg({
            type: 'info',
            text: 'Queue editing is not available with Lyrion yet',
            channel: 'queue-edit',
            durationMs: 1600,
        });
    };

    const showQueueChangedAndRefresh = () => {
        setStatusMsg({
            type: 'info',
            text: 'Queue has changed; refreshing',
            channel: 'queue-edit',
            durationMs: 1600,
        });
        void lyrionRefreshPlayback().catch(() => {});
    };

    // 所有就地编辑（播放页队列页、命令面板、墙面工具的队列浮岛）都经这里：写 store、持久化，正在播放那首前后的
    // 预取窗口变了就重新预取（prefetchService.refreshPrefetchAfterQueueEdit；编辑前的队列就是这一份 playQueue）。
    const updateQueueOrder = (nextQueue: SongResult[]) => {
        if (isLyrionPlaybackActive()) {
            showQueueEditUnsupported();
            return;
        }
        setPlayQueue(nextQueue);
        void persistLastPlaybackCache(currentSong, nextQueue);
        refreshPrefetchAfterQueueEdit(currentSong, playQueue, nextQueue, audioQuality, userId);
    };

    const removeQueueSong = (index: number) => {
        if (isLyrionPlaybackActive()) {
            const target = lyrionResolveQueueEditTarget(playQueue, index);
            if (!target) {
                showQueueChangedAndRefresh();
                return;
            }
            void lyrionRemoveQueueItem(target.queueItemId, target.expectedRevision).catch(() => {});
            return;
        }
        updateQueueOrder(playQueue.filter((_, songIndex) => songIndex !== index));
    };

    const moveQueueSongToEnd = (index: number) => {
        if (index < 0 || index >= playQueue.length - 1) return;
        if (isLyrionPlaybackActive()) {
            const target = lyrionResolveQueueEditTarget(playQueue, index);
            if (!target) {
                showQueueChangedAndRefresh();
                return;
            }
            void lyrionMoveQueueItem(target.queueItemId, playQueue.length - 1, target.expectedRevision).catch(() => {});
            return;
        }
        const nextQueue = [...playQueue];
        const [song] = nextQueue.splice(index, 1);
        nextQueue.push(song);
        updateQueueOrder(nextQueue);
    };

    const moveQueueSongToNext = (index: number) => {
        if (isLyrionPlaybackActive()) {
            if (!Number.isInteger(index) || index < 0 || index >= playQueue.length) {
                return;
            }
            // Lyrion queues may hold duplicate track ids, so the current entry and the
            // clicked row are resolved only from the authoritative QueueItemIds, never
            // from track keys or first-match lookups.
            const { queueCurrentItem, queueIdentityStatus } = usePlaybackStore.getState();
            const currentIndex = queueCurrentItem?.index;
            const currentItemId = queueCurrentItem?.itemId;
            if (
                queueIdentityStatus !== 'lyrion-valid' ||
                typeof currentIndex !== 'number' ||
                !Number.isInteger(currentIndex) ||
                typeof currentItemId !== 'string' ||
                currentItemId.length === 0
            ) {
                showQueueChangedAndRefresh();
                return;
            }
            const currentTarget = lyrionResolveQueueEditTarget(playQueue, currentIndex);
            if (!currentTarget || currentTarget.queueItemId !== currentItemId) {
                showQueueChangedAndRefresh();
                return;
            }
            const target = lyrionResolveQueueEditTarget(playQueue, index);
            if (!target || target.expectedRevision !== currentTarget.expectedRevision) {
                showQueueChangedAndRefresh();
                return;
            }
            // The clicked row is the current entry itself: nothing to move.
            if (target.queueItemId === currentTarget.queueItemId) return;
            const targetIndex = currentIndex + 1;
            if (index === currentIndex || index === targetIndex) return;
            const to = index < targetIndex ? targetIndex - 1 : targetIndex;
            if (to < 0 || to >= playQueue.length || to === index) return;
            void lyrionMoveQueueItem(target.queueItemId, to, target.expectedRevision).catch(() => {});
            return;
        }
        const nextQueue = moveQueueItemToNext(playQueue, index, queueIndexOf(playQueue, currentSong));
        if (nextQueue === playQueue) return;
        updateQueueOrder(nextQueue);
    };

    // 把 from 的那首移到 to（拖拽排序）；没变或越界时什么都不做。
    const moveQueueSong = (from: number, to: number) => {
        if (isLyrionPlaybackActive()) {
            if (
                from === to ||
                !Number.isInteger(from) ||
                !Number.isInteger(to) ||
                from < 0 ||
                from >= playQueue.length ||
                to < 0 ||
                to >= playQueue.length
            ) {
                return;
            }
            const target = lyrionResolveQueueEditTarget(playQueue, from);
            if (!target) {
                showQueueChangedAndRefresh();
                return;
            }
            void lyrionMoveQueueItem(target.queueItemId, to, target.expectedRevision).catch(() => {});
            return;
        }
        const nextQueue = moveQueueItem(playQueue, from, to);
        if (nextQueue === playQueue) return;
        updateQueueOrder(nextQueue);
    };

    const applyQueueBatchOperation = (action: QueueBatchAction, targetIndices: number[]) => {
        if (isLyrionPlaybackActive()) {
            showQueueEditUnsupported();
            return false;
        }
        const result = transformQueueBatch({
            queue: playQueue,
            targetIndices,
            currentSong,
            action,
        });
        if (result.affectedCount === 0) {
            return false;
        }

        if (result.changed) {
            updateQueueOrder(result.nextQueue);
        }
        const statusKey = action === 'remove'
            ? 'status.queueBatchRemoved'
            : action === 'next'
                ? 'status.queueBatchMovedNext'
                : 'status.queueBatchMovedEnd';
        setStatusMsg({
            type: 'success',
            text: t(statusKey).replace('{{count}}', String(result.affectedCount)),
            channel: 'queue-edit',
            durationMs: 1600,
        });
        return true;
    };

    return {
        /** 整个换成这个顺序（速记簿「播放队列」页的拖动排序与批量操作）：和其余就地编辑同一条路。 */
        setQueueOrder: updateQueueOrder,
        addNavidromeSongsToQueue,
        applyQueueBatchOperation,
        removeQueueSong,
        moveQueueSongToEnd,
        moveQueueSongToNext,
        moveQueueSong,
    };
};
