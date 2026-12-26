import React from "react";
import { act, render, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IpcBridge } from "../../lib/ipc";
import type { PlayerStateView, QueueSnapshot, TrackSummary } from "../../lib/types";
import { makeMockIpc, makePlaybackSnapshot, makeQueueSnapshot } from "../../test/mockIpc";
import { createPlayerAdapter } from "./playerAdapter";

const mocks = vi.hoisted(() => ({
  audioState: {
    volume: 1,
    isMuted: false,
    loopMode: "off",
    audioOutputDeviceId: "",
  } as Record<string, unknown>,
  sayStatusResult: vi.fn(),
  setStatusMessage: vi.fn(),
  getSongArtistLabel: vi.fn((song: { artist?: string }) => song.artist ?? "Artist"),
  getSongCoverUrl: vi.fn(() => null),
}));

vi.mock("react-window", async () => {
  const ReactModule = await import("react");
  return {
    List: (props: {
      rowCount: number;
      rowComponent: React.ComponentType<Record<string, unknown>>;
      rowProps: Record<string, unknown>;
    }) => {
      const { rowCount, rowComponent: Row, rowProps } = props;
      return ReactModule.createElement(
        "div",
        { "data-testid": "queue-list" },
        Array.from({ length: rowCount }, (_, index) =>
          ReactModule.createElement(Row, {
            ...rowProps,
            key: index,
            index,
            style: {},
            ariaAttributes: {},
          }),
        ),
      );
    },
    useListRef: () => ReactModule.useRef(null),
  };
});

vi.mock("react-i18next", () => {
  const translations: Record<string, string> = {
    "queue.title": "Queue",
    "queue.empty": "empty",
    "queue.remove": "remove",
    "queue.cannotRemoveCurrent": "cannotRemoveCurrent",
    "queue.cannotRemovePendingSync": "cannotRemovePendingSync",
    "queue.playNext": "playNext",
    "queue.moveToEnd": "moveToEnd",
    "queue.shuffle": "shuffle",
    "status.songUnavailableTag": "unavailable",
    "status.songVideoTag": "video",
    "localMusic.saveQueueAsPlaylist": "save",
    "localMusic.enterPlaylistName": "name",
    "localMusic.save": "save",
    "scratchpad.openQueueCanvas": "openQueueCanvas",
    "home.lattice": "lattice",
  };
  return {
    useTranslation: () => ({
      t: (key: string) => translations[key] ?? key,
    }),
  };
});

vi.mock("lucide-react", async () => {
  const ReactModule = await import("react");
  const Icon = () => ReactModule.createElement("span", null, "icon");
  return {
    ListEnd: Icon,
    ListMusic: Icon,
    ListPlus: Icon,
    NotebookPen: Icon,
    PanelsTopLeft: Icon,
    Shuffle: Icon,
    Trash2: Icon,
  };
});

vi.mock("../../../folia/src/components/modal/settings/kit/motion", () => ({
  useKitReducedMotion: () => false,
}));

vi.mock("../../../folia/src/components/modal/settings/kit/Tooltip", async () => {
  const ReactModule = await import("react");
  return {
    Tooltip: (props: { text?: string; className?: string; children?: React.ReactNode }) =>
      ReactModule.createElement(
        "span",
        { className: props.className, title: props.text },
        props.children,
      ),
  };
});

vi.mock("../../../folia/src/components/modal/settings/kit", async () => {
  const ReactModule = await import("react");
  return {
    Button: (props: { children?: React.ReactNode }) =>
      ReactModule.createElement("button", { type: "button" }, props.children),
  };
});

vi.mock("../../../folia/src/components/shared/TextInputDialog", () => ({
  default: () => null,
}));

vi.mock("../../../folia/src/i18n/config", () => ({
  default: { t: (key: string, options?: { defaultValue?: string }) => options?.defaultValue ?? key },
}));

vi.mock("../../../folia/src/stores/useAudioSettingsStore", () => ({
  useAudioSettingsStore: {
    getState: () => mocks.audioState,
    setState: (partial: Record<string, unknown>) => Object.assign(mocks.audioState, partial),
  },
}));

vi.mock("../../../folia/src/stores/useStatusMessageStore", () => ({
  sayStatusResult: mocks.sayStatusResult,
  setStatusMessage: mocks.setStatusMessage,
}));

vi.mock("../../../folia/src/services/playbackAdapters", () => ({
  getLocalSongId: (song: { id: string }) => `local-${song.id}`,
}));

vi.mock("../../../folia/src/services/lyrionLibraryBridge", () => ({
  isLyrionTrackUnavailable: () => false,
}));

vi.mock("../../../folia/src/components/app/playback/createCoverUrlResolver", () => ({
  createCoverUrlResolver: () => () => null,
}));

vi.mock("../../../folia/src/services/onlineMusic/songAvailability", () => ({
  getSongTag: () => null,
  isSongShownUnplayable: () => false,
}));

vi.mock("../../../folia/src/services/onlineMusic/songMetadata", () => ({
  getSongArtistLabel: mocks.getSongArtistLabel,
  getSongCoverUrl: mocks.getSongCoverUrl,
}));

vi.mock("../../../folia/src/types", () => ({
  PlayerState: { PLAYING: "PLAYING", PAUSED: "PAUSED", IDLE: "IDLE" },
}));

// Runtime-computed paths keep root `tsc --noEmit` from pulling Folia sources
// into the root program (Folia is typechecked with its own tsconfig).
const storePath = ["../../../folia/src/stores/usePlaybackStore"].join("");
const bridgePath = ["../../../folia/src/services/lyrionPlaybackBridge"].join("");
const runtimePath = ["../../../folia/src/services/lyrionPlaybackRuntime"].join("");
const queueTabPath = ["../../../folia/src/components/panelTab/QueueTab.tsx"].join("");

type PlaybackSlice = {
  playQueue: Array<{ id: string; name: string }>;
  currentSong: unknown;
  queueCurrentItem: { index: number | null; itemId: string | null } | null;
  queueIdentityStatus: string;
};

const { usePlaybackStore } = (await import(storePath)) as {
  usePlaybackStore: {
    <T>(selector: (state: PlaybackSlice) => T): T;
    getState: () => PlaybackSlice & { setPlayQueue: (next: unknown[]) => void };
    setState: (partial: Record<string, unknown>) => void;
  };
};
const { lyrionResolveQueueItemIds } = (await import(bridgePath)) as {
  lyrionResolveQueueItemIds: (queue: unknown[]) => readonly string[] | null;
};
const { installLyrionPlaybackRuntime } = (await import(runtimePath)) as {
  installLyrionPlaybackRuntime: (bridge: { playerAdapter: unknown }) => () => void;
};
const QueueTab = ((await import(queueTabPath)) as {
  default: React.ComponentType<Record<string, unknown>>;
}).default;

function makeTrack(id: string, title: string): TrackSummary {
  return {
    id,
    providerId: "local",
    title,
    artistDisplay: "Artist",
    artists: ["Artist"],
    albumId: "album-1",
    albumTitle: "Album",
    trackNo: 1,
    discNo: 1,
    durationMs: 5000,
    year: 2026,
    format: "wav",
    coverKey: null,
    availability: "playable",
    availabilityReason: null,
    isLocal: true,
  };
}

const trackAFirst = makeTrack("track-a", "First A");
const trackB = makeTrack("track-b", "Track B");
const trackASecond = makeTrack("track-a", "Second A");

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

function makeView(queue: QueueSnapshot, trackId: string | null): PlayerStateView {
  return {
    playback: makePlaybackSnapshot({
      status: "playing",
      trackId,
      positionMs: 0,
      durationMs: 5000,
      epoch: 2,
      revision: 1,
      atUnixMs: 1000,
    }),
    queue,
  };
}

/**
 * Mirrors App.tsx: the store's queue is mapped 1:1 into a separate display array
 * (playerDisplayQueue), while QueueItemIds are resolved from the authoritative
 * store array. The QueueTab must keep the row correspondence through that map.
 */
function QueuePanelHarness({ onRemoveSong }: { onRemoveSong: (index: number) => void }) {
  const playQueue = usePlaybackStore((state) => state.playQueue);
  const currentSong = usePlaybackStore((state) => state.currentSong);
  const currentQueueItem = usePlaybackStore((state) => state.queueCurrentItem);
  const queueIdentityStatus = usePlaybackStore((state) => state.queueIdentityStatus);
  const queueItemIds = lyrionResolveQueueItemIds(playQueue);
  const displayQueue = React.useMemo(
    () => playQueue.map((song) => ({ ...song, name: `display:${song.name}` })),
    [playQueue],
  );
  return (
    <QueueTab
      playQueue={displayQueue}
      currentSong={currentSong}
      currentQueueItem={currentQueueItem}
      queueIdentityStatus={queueIdentityStatus}
      queueItemIds={queueItemIds}
      onPlaySong={() => {}}
      queueScrollRef={{ current: null }}
      onRemoveSong={onRemoveSong}
      onMoveSongToEnd={() => {}}
      onMoveSongToNext={() => {}}
    />
  );
}

function getRows(container: HTMLElement): HTMLElement[] {
  return Array.from(container.querySelectorAll("[data-active]")) as HTMLElement[];
}

describe("queue identity integration (Rust snapshot → adapter → runtime → store → display → QueueTab)", () => {
  let stopAdapter: (() => void) | null = null;
  let uninstallRuntime: (() => void) | null = null;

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
    uninstallRuntime?.();
    uninstallRuntime = null;
    stopAdapter?.();
    stopAdapter = null;
    usePlaybackStore.setState({
      playQueue: [],
      currentSong: null,
      queueCurrentItem: null,
      queueIdentityStatus: "web",
    });
  });

  async function mount(view: PlayerStateView) {
    const bridge: IpcBridge = makeMockIpc({ player: view });
    const adapter = createPlayerAdapter(bridge);
    stopAdapter = adapter.start();
    await flush();
    uninstallRuntime = installLyrionPlaybackRuntime({ playerAdapter: adapter });
    return adapter;
  }

  it("keeps per-row QueueItemId identity through duplicate tracks, a move, and a non-runtime write", async () => {
    const view = makeView(
      makeQueueSnapshot({
        revision: 5,
        currentIndex: 2,
        items: [trackAFirst, trackB, trackASecond],
        itemIds: ["qi-a1", "qi-b", "qi-a2"],
      }),
      "track-a",
    );
    const adapter = await mount(view);
    const onRemoveSong = vi.fn();
    const { container } = render(<QueuePanelHarness onRemoveSong={onRemoveSong} />);

    await waitFor(() => expect(getRows(container)).toHaveLength(3));
    expect(usePlaybackStore.getState().queueIdentityStatus).toBe("lyrion-valid");
    expect(usePlaybackStore.getState().queueCurrentItem).toEqual({ index: 2, itemId: "qi-a2" });

    // Scenario 1: duplicate track id; only the true current row is active and locked.
    let rows = getRows(container);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(rows[1]).toHaveAttribute("data-active", "false");
    expect(rows[2]).toHaveAttribute("data-active", "true");
    expect(within(rows[0]!).getByRole("button", { name: "remove" })).not.toHaveAttribute(
      "aria-disabled",
    );
    expect(within(rows[2]!).getByRole("button", { name: "cannotRemoveCurrent" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );

    // Scenario 2: the current item moves to index 0; its QueueItemId stays qi-a2,
    // while the other entry with the same track id moves to index 1 and is unlocked.
    view.queue = makeQueueSnapshot({
      revision: 6,
      currentIndex: 0,
      items: [trackASecond, trackAFirst, trackB],
      itemIds: ["qi-a2", "qi-a1", "qi-b"],
    });
    await adapter.refresh();
    await waitFor(() => {
      rows = getRows(container);
      expect(rows[0]).toHaveAttribute("data-active", "true");
    });
    expect(usePlaybackStore.getState().queueCurrentItem).toEqual({ index: 0, itemId: "qi-a2" });
    expect(rows[1]).toHaveAttribute("data-active", "false");
    expect(within(rows[1]!).getByRole("button", { name: "remove" })).not.toHaveAttribute(
      "aria-disabled",
    );
    expect(within(rows[0]!).getByRole("button", { name: "cannotRemoveCurrent" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );

    // Scenario 4: a non-runtime write invalidates the identity; the UI fails closed
    // and never falls back to the Web song-key highlight.
    usePlaybackStore.getState().setPlayQueue([...usePlaybackStore.getState().playQueue]);
    await waitFor(() => {
      expect(usePlaybackStore.getState().queueIdentityStatus).toBe("lyrion-invalid");
    });
    rows = getRows(container);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    for (const row of rows) {
      expect(within(row).getByRole("button", { name: "cannotRemovePendingSync" })).toHaveAttribute(
        "aria-disabled",
        "true",
      );
    }

    // Scenario 6: the runtime's next authoritative snapshot restores the accurate
    // per-row identity (and re-associates the rendered array's item ids).
    await adapter.refresh();
    await waitFor(() => {
      expect(usePlaybackStore.getState().queueIdentityStatus).toBe("lyrion-valid");
    });
    rows = getRows(container);
    expect(rows[0]).toHaveAttribute("data-active", "true");
    expect(within(rows[0]!).getByRole("button", { name: "cannotRemoveCurrent" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    expect(within(rows[1]!).getByRole("button", { name: "remove" })).not.toHaveAttribute(
      "aria-disabled",
    );
  });

  it("handles the authoritative no-current-item snapshot and a direct setState queue swap", async () => {
    const view = makeView(
      makeQueueSnapshot({
        revision: 3,
        currentIndex: 1,
        items: [trackAFirst, trackB],
        itemIds: ["qi-a1", "qi-b"],
      }),
      "track-b",
    );
    const adapter = await mount(view);
    const { container } = render(<QueuePanelHarness onRemoveSong={vi.fn()} />);
    await waitFor(() => expect(getRows(container)).toHaveLength(2));

    // Scenario 5: the authoritative snapshot explicitly has no current item.
    view.playback = makePlaybackSnapshot({
      status: "paused",
      trackId: null,
      epoch: 2,
      revision: 2,
      atUnixMs: 1000,
    });
    view.queue = makeQueueSnapshot({
      revision: 4,
      currentIndex: null,
      items: [trackAFirst, trackB],
      itemIds: ["qi-a1", "qi-b"],
    });
    await adapter.refresh();
    await waitFor(() => {
      expect(usePlaybackStore.getState().queueIdentityStatus).toBe("lyrion-none");
    });
    let rows = getRows(container);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(rows[1]).toHaveAttribute("data-active", "false");
    expect(within(rows[0]!).getByRole("button", { name: "remove" })).not.toHaveAttribute(
      "aria-disabled",
    );

    // Scenario 11: a direct setState replaces playQueue without touching identity;
    // the new array has no QueueItemId metadata, so the UI fails closed instead of
    // locking or unlocking a guessed row.
    const validView = makeView(
      makeQueueSnapshot({
        revision: 5,
        currentIndex: 1,
        items: [trackAFirst, trackB],
        itemIds: ["qi-a1", "qi-b"],
      }),
      "track-b",
    );
    view.playback = validView.playback;
    view.queue = validView.queue;
    await adapter.refresh();
    await waitFor(() => {
      expect(usePlaybackStore.getState().queueIdentityStatus).toBe("lyrion-valid");
    });

    act(() => {
      usePlaybackStore.setState({ playQueue: [...usePlaybackStore.getState().playQueue] });
    });
    rows = getRows(container);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(rows[1]).toHaveAttribute("data-active", "false");
    for (const row of rows) {
      expect(within(row).getByRole("button", { name: "cannotRemovePendingSync" })).toHaveAttribute(
        "aria-disabled",
        "true",
      );
    }
  });
});
