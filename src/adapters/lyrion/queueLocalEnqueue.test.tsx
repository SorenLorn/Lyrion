import React from "react";
import { act, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  sayStatusResult: vi.fn(),
  setStatusMessage: vi.fn(),
  refresh: vi.fn(async () => {}),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock("../../../folia/src/i18n/config", () => ({
  default: { t: (key: string, options?: { defaultValue?: string }) => options?.defaultValue ?? key },
}));

vi.mock("../../../folia/src/stores/useStatusMessageStore", () => ({
  setStatusMessage: mocks.setStatusMessage,
  beginStatusLoading: vi.fn(),
  cancelStatusLoading: vi.fn(),
  sayStatusResult: mocks.sayStatusResult,
}));

vi.mock("../../../folia/src/components/app/playback/createLyricsSetter", () => ({
  supplyLyricsAfterEmptyLoad: vi.fn(),
}));

vi.mock("../../../folia/src/services/onlineMusic/omni", () => ({
  omni: {},
}));

vi.mock("../../../folia/src/services/lyrionLibraryBridge", () => ({
  isLyrionTrackUnavailable: () => false,
  isLyrionLibraryActive: () => false,
  getLyrionLibrarySnapshot: () => ({ status: "idle", error: null }),
  loadLyrionLibrarySongs: async () => [],
}));

vi.mock("../../../folia/src/services/localMusicService", () => ({
  ensureLocalSongCoverAsset: async (song: unknown) => song,
}));

vi.mock("../../../folia/src/services/db", () => ({
  getLocalSongs: async () => [],
  getLocalSong: async () => null,
  getFromCacheWithMigration: async () => null,
  removeFromCache: async () => {},
  saveLocalSong: async () => {},
  saveToCache: async () => {},
}));

vi.mock("../../../folia/src/services/localCoverAssetUrl", () => ({
  getLocalCoverAssetUrl: () => null,
}));

vi.mock("../../../folia/src/services/localLibraryEntityRepository", () => ({
  getLocalLibraryCatalogSnapshot: async () => ({ entities: [], assignments: [] }),
}));

vi.mock("../../../folia/src/library/core/collection/cover/localAlbumCovers.service", () => ({
  withLocalAlbumCovers: (catalog: unknown) => catalog,
}));

vi.mock("../../../folia/src/utils/lyrics/localSongLyrics", () => ({
  resolveLocalSongLyrics: async () => ({ lyrics: null, source: null }),
}));

vi.mock("../../../folia/src/services/playbackAdapters", () => ({
  applyLocalLibraryEntityDisplay: (song: unknown) => song,
  buildLocalQueue: () => ({ queue: [], write: null }),
  buildNavidromeQueue: () => ({ queue: [], write: null }),
  buildUnifiedLocalSong: ({ localSong }: { localSong: { id: string; title?: string; name?: string } }) => ({
    id: `local-${localSong.id}`,
    name: localSong.name ?? localSong.title ?? localSong.id,
    artist: "Artist",
    isLocal: true,
    localRef: { songId: localSong.id },
    sourceRef: { kind: "local", mediaId: localSong.id },
  }),
  buildUnifiedNavidromeSong: () => null,
  resolveLocalSongMetadata: () => ({}),
}));

// Runtime-computed paths keep root `tsc --noEmit` from pulling Folia sources
// into the root program (Folia is typechecked with its own tsconfig).
const hookPath = ["../../../folia/src/components/app/playback/start/useLibraryPlaybackController.ts"].join("");
const bridgePath = ["../../../folia/src/services/lyrionPlaybackBridge.ts"].join("");
const storePath = ["../../../folia/src/stores/usePlaybackStore.ts"].join("");

const { useLibraryPlaybackController } = (await import(hookPath)) as {
  useLibraryPlaybackController: (params: Record<string, unknown>) => {
    handleLocalQueueAdd: (song: unknown) => Promise<void>;
  };
};
const bridge = (await import(bridgePath)) as {
  registerLyrionPlaybackRuntime: (runtime: Record<string, unknown>) => () => void;
};
const { usePlaybackStore } = (await import(storePath)) as {
  usePlaybackStore: {
    getState: () => {
      playQueue: unknown[];
      currentSong: unknown;
      queueCurrentItem: unknown;
      queueIdentityStatus: string;
      setPlayQueue: (next: unknown[]) => void;
    };
    setState: (partial: Record<string, unknown>) => void;
  };
};

const localSong = {
  id: "local-1",
  name: "Local 1",
  title: "Local 1",
  artist: "Artist",
  isLocal: true,
  sourceRef: { kind: "local", mediaId: "local-1" },
  localRef: { songId: "local-1" },
};

function makeParams() {
  return {
    userId: undefined,
    setLyrics: () => {},
    setIsLyricsLoading: () => {},
    lyricsLoadingWritesRef: { current: 0 },
    navigateToPlaybackView: () => {},
    persistLastPlaybackCache: async () => {},
    restoreCachedThemeForSong: async () => undefined,
    interruptStagePlaybackForMainTransition: () => null,
    blobUrlRef: { current: null },
    shouldAutoPlayRef: { current: false },
    currentOnlineAudioUrlFetchedAtRef: { current: null },
    pendingResumeTimeRef: { current: null },
    lastAudioRecoverySourceRef: { current: null },
  };
}

function LocalEnqueueHarness({
  controllerRef,
}: {
  controllerRef: { current: ReturnType<typeof useLibraryPlaybackController> | null };
}) {
  const controller = useLibraryPlaybackController(makeParams());
  controllerRef.current = controller;
  return null;
}

describe("local queue enqueue Lyrion protection", () => {
  let unregister: (() => void) | null = null;

  beforeEach(() => {
    vi.clearAllMocks();
    usePlaybackStore.setState({
      playQueue: [],
      currentSong: null,
      queueCurrentItem: null,
      queueIdentityStatus: "web",
    });
  });

  afterEach(() => {
    unregister?.();
    unregister = null;
    usePlaybackStore.setState({
      playQueue: [],
      currentSong: null,
      queueCurrentItem: null,
      queueIdentityStatus: "web",
    });
  });

  it("refuses a local enqueue under Lyrion without writing the store", async () => {
    unregister = bridge.registerLyrionPlaybackRuntime({ refresh: mocks.refresh });
    const existing = {
      id: "local-existing",
      name: "Existing",
      artist: "Artist",
      sourceRef: { kind: "local", mediaId: "local-existing" },
    };
    usePlaybackStore.setState({ playQueue: [existing], currentSong: existing });
    const before = usePlaybackStore.getState().playQueue;
    const controllerRef: { current: ReturnType<typeof useLibraryPlaybackController> | null } = {
      current: null,
    };
    render(<LocalEnqueueHarness controllerRef={controllerRef} />);

    await act(async () => {
      await controllerRef.current?.handleLocalQueueAdd(localSong);
    });

    expect(usePlaybackStore.getState().playQueue).toBe(before);
    expect(mocks.sayStatusResult).toHaveBeenCalledWith(
      expect.objectContaining({ type: "info", channel: "queue-edit" }),
    );
    expect(mocks.refresh).toHaveBeenCalledTimes(1);
  });

  it("keeps Web-mode local enqueue writing the store as before", async () => {
    const existing = {
      id: "local-existing",
      name: "Existing",
      artist: "Artist",
      sourceRef: { kind: "local", mediaId: "local-existing" },
    };
    usePlaybackStore.setState({ playQueue: [existing], currentSong: existing });
    const controllerRef: { current: ReturnType<typeof useLibraryPlaybackController> | null } = {
      current: null,
    };
    render(<LocalEnqueueHarness controllerRef={controllerRef} />);

    await act(async () => {
      await controllerRef.current?.handleLocalQueueAdd(localSong);
    });

    const queue = usePlaybackStore.getState().playQueue as Array<{ id?: string }>;
    expect(queue).toHaveLength(2);
    expect(queue[1]?.id).toBe("local-local-1");
    expect(mocks.sayStatusResult).not.toHaveBeenCalled();
  });
});
