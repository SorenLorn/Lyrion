import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useLocalLibraryAutoScanState } from '../../../../../hooks/useLocalLibraryAutoScan';
import { refreshLocalLibraryAutoScanRoots } from '../../../../../services/localLibraryAutoScan';
import {
    addLyrionRoot,
    cancelLyrionScan,
    isLyrionLibraryActive,
    refreshLyrionRoots,
    removeLyrionRoot,
    startLyrionScan,
    useLyrionLibraryRoots,
    useLyrionScanState,
} from '../../../../../services/lyrionLibraryBridge';
import { useLocalLibrarySettingsStore } from '../../../../../stores/useLocalLibrarySettingsStore';
import type { LocalLibraryAutoScanRootState } from '../../../../../types/localLibraryWatch';
import type { LibraryRoot } from '../../../../../../../src/lib/types';
import { Button, Group, Progress, Reveal, Row, Status, Toggle } from '../../kit';
import { O, WATCH } from './options';

// src/components/modal/settings/pages/localLibrary/FolderWatchGroup.tsx
// The folder watch group of the 本地曲库 page: the switch, and under it one row for each
// imported folder with whether it is being watched, so a folder that is silently not watched says
// so, then a row with what the watcher last did and a button that looks at the folders again.
// In Tauri (F4-D) the same group manages the Rust-owned local roots and the scan task instead.
// The group is not drawn where the browser cannot watch a folder.

type WatchState = { tone?: 'ok' | 'warn' | 'error'; text: string };

const PHASE_KEYS = {
    traverse: 'options.localLibraryWatchPhaseTraverse',
    parse: 'options.localLibraryWatchPhaseParse',
    persist: 'options.localLibraryWatchPhasePersist',
    finalize: 'options.localLibraryWatchPhaseFinalize',
} as const;

const errorText = (error: unknown): string => {
    if (error && typeof error === 'object' && 'message' in error) {
        const message = (error as { message?: unknown }).message;
        if (typeof message === 'string' && message.trim()) return message;
    }
    return error instanceof Error ? error.message : String(error);
};

async function pickLocalFolder(): Promise<string | null> {
    const { open } = await import('@tauri-apps/plugin-dialog');
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === 'string') return selected;
    if (Array.isArray(selected)) return selected[0] ?? null;
    return null;
}

export const FolderWatchGroup: React.FC = () => {
    const { t } = useTranslation();
    const enabled = useLocalLibrarySettingsStore(state => state.autoScanEnabled);
    const setEnabled = useLocalLibrarySettingsStore(state => state.setAutoScanEnabled);
    const autoScan = useLocalLibraryAutoScanState();
    const lyrionActive = isLyrionLibraryActive();
    const lyrionRoots = useLyrionLibraryRoots();
    const scanState = useLyrionScanState();
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    if (!lyrionActive && !autoScan.supported) {
        return null;
    }

    if (lyrionActive) {
        const scan = scanState.scan;
        const progress = scanState.scanProgress;
        const scanning = scanState.scanning;
        const discovered = progress?.discovered ?? scan?.discovered ?? 0;
        const processed = progress?.processed ?? scan?.processed ?? 0;
        const phase = progress?.phase ?? scan?.phase ?? null;
        const pathHint = progress?.currentPathHint ?? scan?.currentPathHint ?? null;

        const run = (action: () => Promise<void>) => {
            setBusy(true);
            setError(null);
            void action()
                .catch((cause: unknown) => setError(errorText(cause)))
                .finally(() => setBusy(false));
        };

        const handleAdd = () => run(async () => {
            const path = await pickLocalFolder();
            if (!path) return;
            const root = await addLyrionRoot(path);
            await startLyrionScan([root.id]);
        });

        const handleRecheck = () => run(async () => {
            const roots = await refreshLyrionRoots();
            if (roots.length > 0) await startLyrionScan(null);
        });

        const handleRemove = (rootId: string) => run(async () => {
            await removeLyrionRoot(rootId);
        });

        const handleCancel = () => run(async () => {
            if (scan) await cancelLyrionScan(scan.id);
        });

        const lyrionRootState = (root: LibraryRoot): WatchState => {
            if (root.status === 'unavailable') {
                return { tone: 'warn', text: t('options.localLibraryWatchRootUnavailable') };
            }
            if (root.lastScanStatus === 'running') {
                return { text: t('options.localLibraryWatchScanning') };
            }
            if (root.lastScanStatus === 'failed') {
                return { tone: 'error', text: `${t('options.localLibraryWatchFailed')}: ${root.lastScanError ?? ''}` };
            }
            if (root.lastScanStatus === 'cancelled') {
                return { tone: 'warn', text: t('options.localLibraryWatchCancelled') };
            }
            if (root.lastScanStatus === 'completed') {
                return { tone: 'ok', text: t('options.localLibraryWatchTrackCount', { count: root.trackCount }) };
            }
            return { text: t('options.localLibraryWatchNeverScanned') };
        };

        const activity = scanning
            ? t('options.localLibraryWatchScanning')
            : !scan
                ? t('options.localLibraryWatchNeverScanned')
                : scan.status === 'failed'
                    ? `${t('options.localLibraryWatchScanFailed')}${scan.errorMessage ? `: ${scan.errorMessage}` : ''}`
                    : scan.status === 'cancelled'
                        ? t('options.localLibraryWatchCancelled')
                        : scan.finishedAt
                            ? `${t('options.localLibraryWatchLastScan')}: ${new Date(scan.finishedAt).toLocaleString()}`
                            : t('options.localLibraryWatchNeverScanned');

        return (
            <Group def={WATCH}>
                <Row label={t('options.localLibraryWatchDesktopTitle')} hint={t('options.localLibraryWatchDesktopDesc')}>
                    <Button onClick={handleAdd} disabled={busy || scanning}>
                        {t('options.localLibraryWatchAddFolder')}
                    </Button>
                </Row>
                {lyrionRoots.length === 0 ? (
                    <Row sub label={<Status>{t('options.localLibraryWatchNoFolders')}</Status>} />
                ) : lyrionRoots.map(root => {
                    const state = lyrionRootState(root);
                    return (
                        <Row key={root.id} sub label={root.displayName || root.path} hint={root.path}>
                            <Status tone={state.tone}>{state.text}</Status>
                            <Button
                                variant="quiet"
                                onClick={() => handleRemove(root.id)}
                                disabled={busy || scanning}
                            >
                                {t('options.localLibraryWatchRemoveFolder')}
                            </Button>
                        </Row>
                    );
                })}
                {scanning && scan && (
                    <Row
                        sub
                        label={<Status>{t('options.localLibraryWatchScanning')}</Status>}
                        below={
                            <div className="flex min-w-0 flex-col gap-1.5">
                                <Progress value={discovered > 0 ? processed / discovered : 0}>
                                    {`${processed} / ${discovered}`}
                                </Progress>
                                <span className="truncate text-xs text-[color:var(--st-t2)]">
                                    {phase ? t(PHASE_KEYS[phase]) : ''}
                                    {pathHint ? `${phase ? ' · ' : ''}${pathHint}` : ''}
                                </span>
                            </div>
                        }
                    >
                        <Button variant="quiet" onClick={handleCancel} disabled={busy}>
                            {t('options.localLibraryWatchCancelScan')}
                        </Button>
                    </Row>
                )}
                <Row sub label={<Status>{activity}</Status>}>
                    <Button variant="quiet" onClick={handleRecheck} disabled={busy || scanning}>
                        {t('options.localLibraryWatchRecheck')}
                    </Button>
                </Row>
                {error && <Row sub label={<Status tone="error">{error}</Status>} />}
            </Group>
        );
    }

    const rootState = (root: LocalLibraryAutoScanRootState): WatchState => {
        if (root.skipReason === 'permission') {
            return { tone: 'warn', text: t('options.localLibraryWatchNoPermission') };
        }
        if (root.error) {
            return { tone: 'error', text: `${t('options.localLibraryWatchFailed')}: ${root.error}` };
        }
        if (!root.watching) {
            return { text: t('options.localLibraryWatchStarting') };
        }
        if (!root.recursive) {
            return { tone: 'warn', text: t('options.localLibraryWatchRootOnly') };
        }
        return { tone: 'ok', text: t('options.localLibraryWatchActive') };
    };

    // One line for what the watcher is doing or last did; with no folder imported it says that instead.
    const activity = autoScan.attaching
        ? t('options.localLibraryWatchAttaching')
        : autoScan.roots.length === 0
            ? t('options.localLibraryWatchNoFolders')
            : autoScan.scanning
                ? t('options.localLibraryWatchScanning')
                : autoScan.lastScanAt
                    ? `${t('options.localLibraryWatchLastScan')}: ${new Date(autoScan.lastScanAt).toLocaleString()}`
                    : t('options.localLibraryWatchNeverScanned');

    return (
        <Group def={WATCH}>
            <Row option={O.autoScan} hint={t('options.localLibraryAutoScanDesc')}>
                <Toggle checked={enabled} onChange={setEnabled} />
            </Row>
            <Reveal when={enabled}>
                {autoScan.roots.map((root) => {
                    const state = rootState(root);
                    return (
                        <Row key={root.rootFolderName} sub label={root.rootFolderName}>
                            <Status tone={state.tone}>{state.text}</Status>
                        </Row>
                    );
                })}
                <Row sub label={<Status>{activity}</Status>}>
                    <Button onClick={() => void refreshLocalLibraryAutoScanRoots()} disabled={autoScan.attaching}>
                        {t('options.localLibraryWatchRecheck')}
                    </Button>
                </Row>
                <Reveal when={Boolean(autoScan.lastError)}>
                    <Row sub label={<Status tone="error">{autoScan.lastError}</Status>} />
                </Reveal>
            </Reveal>
        </Group>
    );
};

export default FolderWatchGroup;
