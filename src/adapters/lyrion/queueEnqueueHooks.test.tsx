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
  completeStatusLoading: vi.fn(),
  failStatusLoading: vi.fn(),
  cancelStatusLoading: vi.fn(),
  reviseStatusLoading: vi.fn(),
  withStatusLoadingResult: (message: unknown) => message,
  dismissStatusChannel: vi.fn(),
  updateStatusChannel: vi.fn(),
  sayStatusResult: mocks.sayStatusResult,
  settleWaitingStatusLoaders: vi.fn(),
  keepOwnLoadedCard: vi.fn(),
}));

vi.mock("../../../folia/src/components/app/playback/createLyricsSetter", () => ({
  supplyLyricsAfterEmptyLoad: vi.fn(),
}));

vi.mock("../../../folia/src/services/onlineMusic/omni", () => ({
  omni: {},
}));

vi.mock("../../../folia/src/services/lyrionLibraryBridge", () => ({
  isLyrionTrackUnavailable: () => false,
}));

vi.mock("../../../folia/src/components/app/search/localSearchCollections", () => ({
  createLocalSearchCollectionsReader: () => ({}),
}));

vi.mock("../../../folia/src/components/app/search/searchTrackActions", () => ({
  dispatchSearchTrackAction: vi.fn(),
}));

// Runtime-computed paths keep root `tsc --noEmit` from pulling Folia sources
// into the root program (Folia is typechecked with its own tsconfig).
const hookPath = ["../../../folia/src/components/app/playback/start/usePlaybackQueueController.ts"].join("");
const bridgePath = ["../../../folia/src/services/lyrionPlaybackBridge.ts"].join("");
const storePath = ["../../../folia/src/stores/usePlaybackStore.ts"].join("");

const { usePlaybackQueueController } = (await import(hookPath)) as {
  usePlaybackQueueController: (params: Record<string, unknown>) => {
    addOnlineSongToQueue: (song: unknown) => void;
    addOnlineSongsToQueue: (songs: unknown[]) => number;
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
      activePlaybackContext: string;
      queueCurrentItem: unknown;
      queueIdentityStatus: string;
      isFmMode: boolean;
      setPlayQueue: (next: unknown[]) => void;
    };
    setState: (partial: Record<string, unknown>) => void;
  };
};

type Song = {
  id: string;
  name: string;
  artist: string;
  sourceRef: { kind: string; providerId?: string; mediaId: string };
};

function makeLocalSong(id: string, name: string): Song {
  return {
    id: `local-${id}`,
    name,
    artist: "Artist",
    sourceRef: { kind: "local", mediaId: id },
  };
}

function makeOnlineSong(id: string, name: string): Song {
  return {
    id: `online-${id}`,
    name,
    artist: "Artist",
    sourceRef: { kind: "online", providerId: "netease", mediaId: id },
  };
}

const localSong = makeLocalSong("local-1", "Local 1");
const onlineSong = makeOnlineSong("online-1", "Online 1");

function makeParams(mainPlaybackSnapshotRef: { current: Record<string, unknown> | null }) {
  return {
    isNowPlayingStageActive: false,
    shouldNavigateToPlayerOnTrackChange: false,
    localSongs: [],
    localPlaylists: [],
    localLibraryCatalog: { ready: false },
    userId: undefined,
    setLyrics: () => {},
    setIsLyricsLoading: () => {},
    navigateToPlaybackView: () => {},
    navigateToSearch: () => {},
    persistLastPlaybackCache: async () => {},
    restoreCachedThemeForSong: async () => undefined,
    interruptStagePlaybackForMainTransition: () => null,
    onPlayLocalSong: async () => {},
    onPlayNavidromeSong: async () => {},
    onAddLocalSongToQueue: () => {},
    onAddNavidromeSongsToQueue: () => {},
    searchDeps: {
      submitSearch: async () => false,
      loadMoreSearchResults: async () => {},
    },
    audioRef: { current: null },
    blobUrlRef: { current: null },
    shouldAutoPlayRef: { current: false },
    mainPlaybackSnapshotRef,
    playbackAutoSkipCountRef: { current: 0 },
    pendingResumeTimeRef: { current: null },
    currentOnlineAudioUrlFetchedAtRef: { current: null },
    lastAudioRecoverySourceRef: { current: null },
  };
}

function EnqueueHarness({
  params,
  controllerRef,
}: {
  params: Record<string, unknown>;
  controllerRef: { current: ReturnType<typeof usePlaybackQueueController> | null };
}) {
  const controller = usePlaybackQueueController(params);
  controllerRef.current = controller;
  return null;
}

describe("online queue enqueue Lyrion protection", () => {
  let unregister: (() => void) | null = null;

  beforeEach(() => {
    vi.clearAllMocks();
    usePlaybackStore.setState({
      playQueue: [],
      currentSong: null,
      activePlaybackContext: "main",
      isFmMode: false,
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
      activePlaybackContext: "main",
      isFmMode: false,
      queueCurrentItem: null,
      queueIdentityStatus: "web",
    });
  });

  it("refuses main-context enqueue under Lyrion without writing the store", () => {
    unregister = bridge.registerLyrionPlaybackRuntime({ refresh: mocks.refresh });
    const mainSnapshotRef: { current: Record<string, unknown> | null } = { current: null };
    usePlaybackStore.setState({
      activePlaybackContext: "main",
      playQueue: [localSong],
      currentSong: localSong,
    });
    const before = usePlaybackStore.getState().playQueue;
    const controllerRef: { current: ReturnType<typeof usePlaybackQueueController> | null } = {
      current: null,
    };
    render(<EnqueueHarness params={makeParams(mainSnapshotRef)} controllerRef={controllerRef} />);

    act(() => {
      controllerRef.current?.addOnlineSongToQueue(onlineSong);
    });

    expect(usePlaybackStore.getState().playQueue).toBe(before);
    expect(mocks.sayStatusResult).toHaveBeenCalledWith(
      expect.objectContaining({ type: "info", channel: "queue-edit" }),
    );
    expect(mocks.refresh).toHaveBeenCalledTimes(1);
  });

  it("keeps a stage-context enqueue off the store's main playQueue", () => {
    unregister = bridge.registerLyrionPlaybackRuntime({ refresh: mocks.refresh });
    const stageSnapshot = {
      currentSong: localSong,
      lyrics: null,
      cachedCoverUrl: null,
      audioSrc: null,
      playQueue: [localSong],
      isFmMode: false,
      playerState: "IDLE",
      currentTime: 0,
      duration: 0,
      currentLineIndex: -1,
    };
    const mainSnapshotRef: { current: Record<string, unknown> | null } = { current: stageSnapshot };
    usePlaybackStore.setState({
      activePlaybackContext: "stage",
      playQueue: [localSong],
      currentSong: localSong,
    });
    const before = usePlaybackStore.getState().playQueue;
    const controllerRef: { current: ReturnType<typeof usePlaybackQueueController> | null } = {
      current: null,
    };
    render(<EnqueueHarness params={makeParams(mainSnapshotRef)} controllerRef={controllerRef} />);

    act(() => {
      controllerRef.current?.addOnlineSongToQueue(onlineSong);
    });

    // The store queue QueueTab renders is untouched; only the stage's saved main
    // snapshot ref received the enqueue.
    expect(usePlaybackStore.getState().playQueue).toBe(before);
    const updatedQueue = mainSnapshotRef.current?.playQueue as unknown[];
    expect(updatedQueue).toHaveLength(2);
    expect(updatedQueue[1]).toBe(onlineSong);
  });

  it("keeps Web-mode enqueue writing the store as before", () => {
    const mainSnapshotRef: { current: Record<string, unknown> | null } = { current: null };
    usePlaybackStore.setState({
      activePlaybackContext: "main",
      playQueue: [localSong],
      currentSong: localSong,
    });
    const controllerRef: { current: ReturnType<typeof usePlaybackQueueController> | null } = {
      current: null,
    };
    render(<EnqueueHarness params={makeParams(mainSnapshotRef)} controllerRef={controllerRef} />);

    act(() => {
      controllerRef.current?.addOnlineSongToQueue(onlineSong);
    });

    const queue = usePlaybackStore.getState().playQueue;
    expect(queue).toHaveLength(2);
    expect(queue[1]).toBe(onlineSong);
    expect(mocks.sayStatusResult).not.toHaveBeenCalled();
  });
});
