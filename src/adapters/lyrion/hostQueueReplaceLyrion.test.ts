import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  replacePlayQueue: vi.fn(),
  usePlaybackStore: {
    getState: () => ({
      playQueue: [] as unknown[],
      isFmMode: false,
      currentSong: null,
    }),
  },
  usePersonalFmModeStore: {
    getState: () => ({ resetStationSelections: vi.fn() }),
  },
  noteWholeQueueWrite: vi.fn(),
  isStagePlaybackSong: vi.fn(() => false),
  samePlaybackKeySequence: vi.fn(() => false),
  selectIsShowingTail: vi.fn(() => false),
  resolveFoliumSongRef: vi.fn(),
  findFoliumQueueCurrentIndex: vi.fn(() => 0),
  resolveFoliumQueueKind: vi.fn(() => "queue"),
  holdFoliumQueueUndo: vi.fn(() => false),
  promptFoliumQueueReplaced: vi.fn(),
  resetFoliumQueueUndoForTest: vi.fn(),
  setFoliumQueueUndoWriter: vi.fn(),
  dropFoliumQueueWriter: vi.fn(),
  readFoliumQueueVersion: vi.fn(() => "v1"),
  recordFoliumQueueReplace: vi.fn(() => "v2"),
  isLyrionQueueWriteBlocked: vi.fn(() => true),
}));

vi.mock("@/stores/usePersonalFmModeStore", () => ({
  usePersonalFmModeStore: mocks.usePersonalFmModeStore,
}));
vi.mock("@/stores/usePlaybackStore", () => ({
  replacePlayQueue: mocks.replacePlayQueue,
  selectIsShowingTail: mocks.selectIsShowingTail,
  usePlaybackStore: mocks.usePlaybackStore,
}));
vi.mock("@/services/wholeQueueWrites", () => ({
  noteWholeQueueWrite: mocks.noteWholeQueueWrite,
}));
vi.mock("@/utils/appPlaybackGuards", () => ({
  isStagePlaybackSong: mocks.isStagePlaybackSong,
  samePlaybackKeySequence: mocks.samePlaybackKeySequence,
}));
vi.mock("@/services/lyrionPlaybackBridge", () => ({
  isLyrionQueueWriteBlocked: mocks.isLyrionQueueWriteBlocked,
}));
vi.mock("../../../folia/src/mods/folium/dto", () => ({
  resolveFoliumSongRef: mocks.resolveFoliumSongRef,
}));
vi.mock("../../../folia/src/mods/runtime/hostQueue", () => ({
  findFoliumQueueCurrentIndex: mocks.findFoliumQueueCurrentIndex,
  resolveFoliumQueueKind: mocks.resolveFoliumQueueKind,
}));
vi.mock("../../../folia/src/mods/runtime/queue/queueReplaceUndo", () => ({
  holdFoliumQueueUndo: mocks.holdFoliumQueueUndo,
  promptFoliumQueueReplaced: mocks.promptFoliumQueueReplaced,
  resetFoliumQueueUndoForTest: mocks.resetFoliumQueueUndoForTest,
  setFoliumQueueUndoWriter: mocks.setFoliumQueueUndoWriter,
}));
vi.mock("../../../folia/src/mods/runtime/queue/queueVersion", () => ({
  dropFoliumQueueWriter: mocks.dropFoliumQueueWriter,
  readFoliumQueueVersion: mocks.readFoliumQueueVersion,
  recordFoliumQueueReplace: mocks.recordFoliumQueueReplace,
}));

const modulePath = ["../../../folia/src/mods/runtime/queue/hostQueueReplace.ts"].join("");
const hostModule = (await import(modulePath)) as {
  replaceFoliumQueue: (
    modId: string,
    refs: readonly string[],
    expectedVersion: string,
  ) => { status: string; reason?: string; version: string };
  resetFoliumQueueReplaceForTest: () => void;
};

describe("replaceFoliumQueue Lyrion refusal", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.resolveFoliumQueueKind.mockReturnValue("queue");
    mocks.readFoliumQueueVersion.mockReturnValue("v1");
    mocks.isLyrionQueueWriteBlocked.mockReturnValue(true);
  });

  it("refuses with reason 'lyrion' and never writes the store while Lyrion owns the queue", () => {
    const result = hostModule.replaceFoliumQueue("mod-1", ["ref-1"], "v1");
    expect(result).toEqual({
      status: "refused",
      reason: "lyrion",
      version: "v1",
      index: null,
      retryAfterMs: null,
    });
    expect(mocks.replacePlayQueue).not.toHaveBeenCalled();
    expect(mocks.resolveFoliumSongRef).not.toHaveBeenCalled();
    expect(mocks.recordFoliumQueueReplace).not.toHaveBeenCalled();
  });

  it("keeps the Web replace path when Lyrion does not own the queue", () => {
    mocks.isLyrionQueueWriteBlocked.mockReturnValue(false);
    mocks.resolveFoliumSongRef.mockReturnValue({ id: "s1" });
    mocks.recordFoliumQueueReplace.mockReturnValue("v2");

    const result = hostModule.replaceFoliumQueue("mod-1", ["ref-1"], "v1");
    expect(result.status).toBe("replaced");
    expect(mocks.replacePlayQueue).toHaveBeenCalledWith([{ id: "s1" }], false);
  });
});
