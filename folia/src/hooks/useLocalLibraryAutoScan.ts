import { useEffect, useSyncExternalStore } from 'react';
import {
    getLocalLibraryAutoScanState,
    startLocalLibraryAutoScan,
    stopLocalLibraryAutoScan,
    subscribeLocalLibraryAutoScan,
} from '../services/localLibraryAutoScan';
import type { LocalLibraryAutoScanState } from '../types/localLibraryWatch';
import { isLyrionPlaybackActive } from '../services/lyrionPlaybackBridge';
import { isLyrionLibraryActive } from '../services/lyrionLibraryBridge';

// src/hooks/useLocalLibraryAutoScan.ts
// Mounts the local-library folder watcher for the app's lifetime, and exposes its state to the
// settings panel. The runtime itself is reference counted, so both hooks are safe under StrictMode.

/** Call once, from the app root. */
export const useLocalLibraryAutoScan = (): void => {
    useEffect(() => {
        if (isLyrionPlaybackActive() || isLyrionLibraryActive()) {
            // F4-D: Rust owns scanning; the FileSystemObserver watcher is browser-only.
            return;
        }
        startLocalLibraryAutoScan();
        return () => stopLocalLibraryAutoScan();
    }, []);
};

export const useLocalLibraryAutoScanState = (): LocalLibraryAutoScanState => (
    useSyncExternalStore(subscribeLocalLibraryAutoScan, getLocalLibraryAutoScanState, getLocalLibraryAutoScanState)
);
