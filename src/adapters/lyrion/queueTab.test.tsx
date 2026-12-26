import React from "react";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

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

vi.mock("../../../folia/src/services/onlineMusic/songAvailability", () => ({
  getSongTag: () => null,
  isSongShownUnplayable: () => false,
}));

vi.mock("../../../folia/src/services/onlineMusic/songMetadata", () => ({
  getSongArtistLabel: (song: { artist?: string }) => song.artist ?? "Artist",
}));

vi.mock("../../../folia/src/utils/appPlaybackGuards", () => ({
  getPlaybackSongKey: (song: {
    sourceRef?: { kind?: string; mediaId?: string };
    id?: string;
  } | null) =>
    song?.sourceRef?.kind && song.sourceRef.mediaId
      ? `${song.sourceRef.kind}:${song.sourceRef.mediaId}`
      : String(song?.id ?? ""),
}));

type TestSong = {
  id: string;
  name: string;
  artist: string;
  sourceRef: { kind: string; mediaId: string };
};

type QueueCurrentItemIdentity = {
  index: number | null;
  itemId: string | null;
};

type QueueTabProps = {
  playQueue: TestSong[];
  currentSong: TestSong | null;
  currentQueueItem?: QueueCurrentItemIdentity | null;
  queueIdentityStatus: string;
  queueItemIds: readonly string[] | null;
  onPlaySong: (song: TestSong, queue: TestSong[]) => void;
  queueScrollRef: React.RefObject<HTMLDivElement | null>;
  shouldScrollToCurrent?: boolean;
  onShuffle?: () => void;
  onRemoveSong: (index: number) => void;
  onMoveSongToEnd: (index: number) => void;
  onMoveSongToNext: (index: number) => void;
  canSavePlaylist?: boolean;
  onOpenLattice?: () => void;
  onOpenScratchpadQueue?: () => void;
  onSaveCurrentQueueAsPlaylist?: (name: string) => Promise<void>;
  isDaylight?: boolean;
};

// Runtime-computed path keeps root `tsc --noEmit` from pulling Folia
// component sources into the root program; Folia has its own tsconfig.
const queueTabPath = ["../../../folia/src/components/panelTab/QueueTab.tsx"].join("");
const QueueTab = ((await import(queueTabPath)) as {
  default: React.ComponentType<QueueTabProps>;
}).default;

function makeSong(mediaId: string, name: string): TestSong {
  return {
    id: `song-${mediaId}`,
    name,
    artist: "Artist",
    sourceRef: { kind: "local", mediaId },
  };
}

function makeQueueTabProps(overrides: Partial<QueueTabProps> = {}): QueueTabProps {
  return {
    playQueue: [],
    currentSong: null,
    currentQueueItem: null,
    queueIdentityStatus: "web",
    queueItemIds: null,
    onPlaySong: vi.fn(),
    queueScrollRef: { current: null },
    onRemoveSong: vi.fn(),
    onMoveSongToEnd: vi.fn(),
    onMoveSongToNext: vi.fn(),
    ...overrides,
  };
}

function renderQueueTab(overrides: Partial<QueueTabProps> = {}) {
  const props = makeQueueTabProps(overrides);
  const result = render(React.createElement(QueueTab, props));
  return { ...result, props };
}

function getRows(container: HTMLElement): HTMLElement[] {
  return Array.from(container.querySelectorAll("[data-active]")) as HTMLElement[];
}

const song1 = makeSong("track-1", "Song 1");
const song2 = makeSong("track-2", "Song 2");
const song3 = makeSong("track-3", "Song 3");

describe("QueueTab queue-edit UI protection", () => {
  it("disables delete only for the authoritative current row and explains why", () => {
    const onRemoveSong = vi.fn();
    const onPlaySong = vi.fn();
    const onMoveSongToNext = vi.fn();
    const { container } = renderQueueTab({
      playQueue: [song1, song2, song3],
      currentSong: song2,
      currentQueueItem: { index: 1, itemId: "qi-2" },
      queueIdentityStatus: "lyrion-valid",
      queueItemIds: ["qi-1", "qi-2", "qi-3"],
      onRemoveSong,
      onPlaySong,
      onMoveSongToNext,
    });

    const rows = getRows(container);
    expect(rows).toHaveLength(3);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(rows[1]).toHaveAttribute("data-active", "true");
    expect(rows[2]).toHaveAttribute("data-active", "false");

    const currentRemove = within(rows[1]!).getByRole("button", {
      name: "cannotRemoveCurrent",
    });
    expect(currentRemove).toHaveAttribute("aria-disabled", "true");
    expect(within(rows[1]!).getByTitle("cannotRemoveCurrent")).toBeInTheDocument();

    fireEvent.click(currentRemove);
    expect(onRemoveSong).not.toHaveBeenCalled();
    expect(onPlaySong).not.toHaveBeenCalled();

    const currentPlayNext = within(rows[1]!).getByRole("button", { name: "playNext" });
    expect(currentPlayNext).not.toHaveAttribute("aria-disabled");
    fireEvent.click(currentPlayNext);
    expect(onMoveSongToNext).toHaveBeenCalledWith(1);

    const otherRemove = within(rows[0]!).getByRole("button", { name: "remove" });
    expect(otherRemove).not.toHaveAttribute("aria-disabled");
    fireEvent.click(otherRemove);
    expect(onRemoveSong).toHaveBeenCalledWith(0);
    expect(onPlaySong).not.toHaveBeenCalled();
  });

  it("distinguishes duplicate track ids by currentIndex and QueueItemId, including after a move", () => {
    const firstA = makeSong("track-a", "Track A");
    const secondA = makeSong("track-a", "Track A");
    const trackB = makeSong("track-b", "Track B");
    const onRemoveSong = vi.fn();
    const props = makeQueueTabProps({
      playQueue: [firstA, trackB, secondA],
      currentSong: secondA,
      currentQueueItem: { index: 2, itemId: "qi-a2" },
      queueIdentityStatus: "lyrion-valid",
      queueItemIds: ["qi-a1", "qi-b", "qi-a2"],
      onRemoveSong,
    });
    const { container, rerender } = render(React.createElement(QueueTab, props));

    let rows = getRows(container);
    expect(rows).toHaveLength(3);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(rows[1]).toHaveAttribute("data-active", "false");
    expect(rows[2]).toHaveAttribute("data-active", "true");

    const firstRemove = within(rows[0]!).getByRole("button", { name: "remove" });
    expect(firstRemove).not.toHaveAttribute("aria-disabled");
    fireEvent.click(firstRemove);
    expect(onRemoveSong).toHaveBeenCalledWith(0);

    const secondRemove = within(rows[2]!).getByRole("button", {
      name: "cannotRemoveCurrent",
    });
    expect(secondRemove).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(secondRemove);
    expect(onRemoveSong).toHaveBeenCalledTimes(1);

    // The current item moved to index 0; its QueueItemId stays qi-a2 while
    // the other entry with the same track id moves to index 1.
    rerender(
      React.createElement(QueueTab, {
        ...props,
        playQueue: [secondA, firstA, trackB],
        currentQueueItem: { index: 0, itemId: "qi-a2" },
        queueItemIds: ["qi-a2", "qi-a1", "qi-b"],
      }),
    );
    rows = getRows(container);
    expect(rows[0]).toHaveAttribute("data-active", "true");
    expect(rows[1]).toHaveAttribute("data-active", "false");
    expect(rows[2]).toHaveAttribute("data-active", "false");
    expect(within(rows[0]!).getByRole("button", { name: "cannotRemoveCurrent" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    const movedOtherRemove = within(rows[1]!).getByRole("button", { name: "remove" });
    expect(movedOtherRemove).not.toHaveAttribute("aria-disabled");
    fireEvent.click(movedOtherRemove);
    expect(onRemoveSong).toHaveBeenLastCalledWith(1);
  });

  it("does not lock a different row when the queue was reordered while the old index is still in range", () => {
    const firstA = makeSong("track-a", "Track A");
    const secondA = makeSong("track-a", "Track A");
    const trackB = makeSong("track-b", "Track B");
    const onRemoveSong = vi.fn();
    // The current item (qi-a2) moved to index 1; the stale identity still says
    // index 2, where the unrelated track B now sits.
    const { container } = renderQueueTab({
      playQueue: [firstA, secondA, trackB],
      currentSong: secondA,
      currentQueueItem: { index: 2, itemId: "qi-a2" },
      queueIdentityStatus: "lyrion-valid",
      queueItemIds: ["qi-a1", "qi-a2", "qi-b"],
      onRemoveSong,
    });

    const rows = getRows(container);
    // Neither row satisfies both currentIndex and QueueItemId, so none is active.
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(rows[1]).toHaveAttribute("data-active", "false");
    expect(rows[2]).toHaveAttribute("data-active", "false");

    // The old index row (track B, qi-b) is NOT the current item and must not be locked.
    const wrongRowRemove = within(rows[2]!).getByRole("button", { name: "remove" });
    expect(wrongRowRemove).not.toHaveAttribute("aria-disabled");
    fireEvent.click(wrongRowRemove);
    expect(onRemoveSong).toHaveBeenCalledWith(2);

    // The true current item (qi-a2, now at index 1) stays protected.
    const trueCurrentRemove = within(rows[1]!).getByRole("button", {
      name: "cannotRemoveCurrent",
    });
    expect(trueCurrentRemove).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(trueCurrentRemove);
    expect(onRemoveSong).toHaveBeenCalledTimes(1);

    // The unrelated first row is also unlocked.
    expect(within(rows[0]!).getByRole("button", { name: "remove" })).not.toHaveAttribute(
      "aria-disabled",
    );
  });

  it("fails closed when Lyrion identity is invalid or pending sync and never falls back to Web logic", () => {
    const onRemoveSong = vi.fn();
    const { container } = renderQueueTab({
      playQueue: [song1, song2],
      currentSong: song1,
      currentQueueItem: null,
      queueIdentityStatus: "lyrion-invalid",
      queueItemIds: null,
      onRemoveSong,
    });

    const rows = getRows(container);
    // No Web fallback: currentSong matches song1, but no row is highlighted.
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(rows[1]).toHaveAttribute("data-active", "false");

    for (const row of rows) {
      const locked = within(row).getByRole("button", { name: "cannotRemovePendingSync" });
      expect(locked).toHaveAttribute("aria-disabled", "true");
      fireEvent.click(locked);
    }
    expect(onRemoveSong).not.toHaveBeenCalled();
  });

  it("fails closed when a valid identity cannot be matched to per-row QueueItemIds", () => {
    const onRemoveSong = vi.fn();
    const missingIds = renderQueueTab({
      playQueue: [song1, song2],
      currentSong: song1,
      currentQueueItem: { index: 0, itemId: "qi-1" },
      queueIdentityStatus: "lyrion-valid",
      queueItemIds: null,
      onRemoveSong,
    });
    let rows = getRows(missingIds.container);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(within(rows[0]!).getByRole("button", { name: "cannotRemovePendingSync" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    missingIds.unmount();

    // The current item id is absent from the rendered queue's item ids.
    const absentCurrent = renderQueueTab({
      playQueue: [song1, song2],
      currentSong: song1,
      currentQueueItem: { index: 0, itemId: "qi-gone" },
      queueIdentityStatus: "lyrion-valid",
      queueItemIds: ["qi-1", "qi-2"],
      onRemoveSong,
    });
    rows = getRows(absentCurrent.container);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(within(rows[0]!).getByRole("button", { name: "cannotRemovePendingSync" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    expect(onRemoveSong).not.toHaveBeenCalled();
  });

  it("handles Lyrion authoritative no-current-item without Web fallback", () => {
    const onRemoveSong = vi.fn();
    const { container } = renderQueueTab({
      playQueue: [song1, song2],
      currentSong: song1,
      currentQueueItem: { index: null, itemId: null },
      queueIdentityStatus: "lyrion-none",
      queueItemIds: ["qi-1", "qi-2"],
      onRemoveSong,
    });

    const rows = getRows(container);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(rows[1]).toHaveAttribute("data-active", "false");
    const remove = within(rows[0]!).getByRole("button", { name: "remove" });
    expect(remove).not.toHaveAttribute("aria-disabled");
    fireEvent.click(remove);
    expect(onRemoveSong).toHaveBeenCalledWith(0);
  });

  it("restores the accurate row identity after a rerender from invalid to valid", () => {
    const props = makeQueueTabProps({
      playQueue: [song1, song2],
      currentSong: song2,
      currentQueueItem: null,
      queueIdentityStatus: "lyrion-invalid",
      queueItemIds: null,
    });
    const { container, rerender } = render(React.createElement(QueueTab, props));

    let rows = getRows(container);
    expect(rows[1]).toHaveAttribute("data-active", "false");
    expect(within(rows[1]!).getByRole("button", { name: "cannotRemovePendingSync" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );

    rerender(
      React.createElement(QueueTab, {
        ...props,
        currentQueueItem: { index: 1, itemId: "qi-2" },
        queueIdentityStatus: "lyrion-valid",
        queueItemIds: ["qi-1", "qi-2"],
      }),
    );
    rows = getRows(container);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    expect(rows[1]).toHaveAttribute("data-active", "true");
    expect(within(rows[1]!).getByRole("button", { name: "cannotRemoveCurrent" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    expect(within(rows[0]!).getByRole("button", { name: "remove" })).not.toHaveAttribute(
      "aria-disabled",
    );
  });

  it("keeps Web-mode highlighting and deletion behavior keyed by song identity", () => {
    const onRemoveSong = vi.fn();
    const { container } = renderQueueTab({
      playQueue: [song1, song2],
      currentSong: song1,
      currentQueueItem: null,
      queueIdentityStatus: "web",
      queueItemIds: null,
      onRemoveSong,
    });

    const rows = getRows(container);
    expect(rows).toHaveLength(2);
    expect(rows[0]).toHaveAttribute("data-active", "true");
    expect(rows[1]).toHaveAttribute("data-active", "false");
    expect(within(rows[0]!).queryByRole("button", { name: "cannotRemoveCurrent" })).toBeNull();

    const webRemove = within(rows[0]!).getByRole("button", { name: "remove" });
    expect(webRemove).not.toHaveAttribute("aria-disabled");
    fireEvent.click(webRemove);
    expect(onRemoveSong).toHaveBeenCalledWith(0);
  });

  it("handles empty, missing-current and single-item queue boundaries", () => {
    const empty = renderQueueTab({
      playQueue: [],
      currentSong: null,
      currentQueueItem: { index: null, itemId: null },
      queueIdentityStatus: "lyrion-none",
      queueItemIds: [],
    });
    expect(screen.getByText("empty")).toBeInTheDocument();
    expect(getRows(empty.container)).toHaveLength(0);
    empty.unmount();

    const singleCurrent = renderQueueTab({
      playQueue: [song1],
      currentSong: song1,
      currentQueueItem: { index: 0, itemId: "qi-1" },
      queueIdentityStatus: "lyrion-valid",
      queueItemIds: ["qi-1"],
    });
    let rows = getRows(singleCurrent.container);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toHaveAttribute("data-active", "true");
    expect(within(rows[0]!).getByRole("button", { name: "cannotRemoveCurrent" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    singleCurrent.unmount();

    const singleNoCurrent = renderQueueTab({
      playQueue: [song1],
      currentSong: song1,
      currentQueueItem: { index: null, itemId: null },
      queueIdentityStatus: "lyrion-none",
      queueItemIds: ["qi-1"],
    });
    rows = getRows(singleNoCurrent.container);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toHaveAttribute("data-active", "false");
    const noCurrentRemove = within(rows[0]!).getByRole("button", { name: "remove" });
    expect(noCurrentRemove).not.toHaveAttribute("aria-disabled");
  });

  it("does not remove a row locally when the delete handler rejects", async () => {
    const failingRemove = vi.fn(async (_index: number): Promise<void> => {
      throw { code: "CONFLICT", message: "cannot remove the currently playing queue item" };
    });
    const props = makeQueueTabProps({
      playQueue: [song1, song2],
      currentSong: song1,
      currentQueueItem: { index: 0, itemId: "qi-1" },
      queueIdentityStatus: "lyrion-valid",
      queueItemIds: ["qi-1", "qi-2"],
    });
    const { container } = render(
      React.createElement(QueueTab, {
        ...props,
        onRemoveSong: (index: number) => {
          void failingRemove(index);
        },
      }),
    );

    const rows = getRows(container);
    fireEvent.click(within(rows[1]!).getByRole("button", { name: "remove" }));
    await Promise.resolve();
    await Promise.resolve();

    expect(failingRemove).toHaveBeenCalledWith(1);
    expect(getRows(container)).toHaveLength(2);
    expect(screen.getByText("Song 1")).toBeInTheDocument();
    expect(screen.getByText("Song 2")).toBeInTheDocument();
  });
});
