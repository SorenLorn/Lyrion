import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  replacePlayQueue: vi.fn(),
  reportLyrionQueueWriteUnsupported: vi.fn(),
  isLyrionQueueWriteBlocked: vi.fn(() => true),
  setStatusMessage: vi.fn(),
  noteWholeQueueWrite: vi.fn(),
  setYieldedQueueListener: vi.fn(),
  dropFoliumQueueWriter: vi.fn(),
  readFoliumQueueVersion: vi.fn(() => "v1"),
  resolveFoliumQueueKind: vi.fn(() => "queue"),
  getPlaybackSongKey: vi.fn((song: { id?: string } | null) => song?.id ?? ""),
  state: {
    playQueue: [{ id: "old-1" }] as unknown[],
    isFmMode: false,
    currentSong: null as unknown,
  },
}));

vi.mock("lucide-react", () => ({ Undo2: () => null }));
vi.mock("@/i18n/config", () => ({ default: { t: (key: string) => key } }));
vi.mock("@/stores/usePlaybackStore", () => ({
  replacePlayQueue: mocks.replacePlayQueue,
  selectDisplaySong: (state: { currentSong?: unknown }) => state.currentSong ?? null,
  usePlaybackStore: {
    getState: () => mocks.state,
    subscribe: () => () => {},
  },
}));
vi.mock("@/stores/useStatusMessageStore", () => ({
  setStatusMessage: mocks.setStatusMessage,
}));
vi.mock("@/services/wholeQueueWrites", () => ({
  noteWholeQueueWrite: mocks.noteWholeQueueWrite,
  setYieldedQueueListener: mocks.setYieldedQueueListener,
}));
vi.mock("@/services/lyrionPlaybackBridge", () => ({
  isLyrionQueueWriteBlocked: mocks.isLyrionQueueWriteBlocked,
  reportLyrionQueueWriteUnsupported: mocks.reportLyrionQueueWriteUnsupported,
}));
vi.mock("@/utils/appPlaybackGuards", () => ({
  getPlaybackSongKey: mocks.getPlaybackSongKey,
}));
vi.mock("../../../folia/src/mods/runtime/clientLoader", () => ({
  foliumModName: (id: string) => id,
}));
vi.mock("../../../folia/src/mods/runtime/hostQueue", () => ({
  resolveFoliumQueueKind: mocks.resolveFoliumQueueKind,
}));
vi.mock("../../../folia/src/mods/runtime/queue/queueVersion", () => ({
  dropFoliumQueueWriter: mocks.dropFoliumQueueWriter,
  readFoliumQueueVersion: mocks.readFoliumQueueVersion,
}));

const undoPath = ["../../../folia/src/mods/runtime/queue/queueReplaceUndo.ts"].join("");
const undoModule = (await import(undoPath)) as {
  holdFoliumQueueUndo: (
    state: unknown,
    versionBefore: string,
    afterVersion: string,
    modId: string,
  ) => boolean;
  undoFoliumQueueReplace: () => boolean;
  resetFoliumQueueUndoForTest: () => void;
};

describe("undoFoliumQueueReplace Lyrion protection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    undoModule.resetFoliumQueueUndoForTest();
    mocks.readFoliumQueueVersion.mockReturnValue("v1");
    mocks.resolveFoliumQueueKind.mockReturnValue("queue");
    mocks.state.playQueue = [{ id: "old-1" }];
    mocks.state.isFmMode = false;
    mocks.state.currentSong = null;
  });

  it("refuses the undo under Lyrion without writing the store", () => {
    mocks.isLyrionQueueWriteBlocked.mockReturnValue(true);
    undoModule.holdFoliumQueueUndo(mocks.state, "v0", "v1", "mod-1");

    const undone = undoModule.undoFoliumQueueReplace();

    expect(undone).toBe(false);
    expect(mocks.replacePlayQueue).not.toHaveBeenCalled();
    expect(mocks.reportLyrionQueueWriteUnsupported).toHaveBeenCalledTimes(1);
    expect(mocks.noteWholeQueueWrite).not.toHaveBeenCalled();
  });

  it("keeps the Web undo restoring the held queue", () => {
    mocks.isLyrionQueueWriteBlocked.mockReturnValue(false);
    undoModule.holdFoliumQueueUndo(mocks.state, "v0", "v1", "mod-1");

    const undone = undoModule.undoFoliumQueueReplace();

    expect(undone).toBe(true);
    expect(mocks.replacePlayQueue).toHaveBeenCalledWith([{ id: "old-1" }], false);
    expect(mocks.reportLyrionQueueWriteUnsupported).not.toHaveBeenCalled();
  });
});
