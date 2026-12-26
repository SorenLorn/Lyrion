import { describe, expect, it, vi } from "vitest";

// The store's only runtime dependency beyond zustand is the cover resolver; the
// backstop logic under test is the setPlayQueue/replacePlayQueue actions themselves.
vi.mock("../../../folia/src/components/app/playback/createCoverUrlResolver", () => ({
  createCoverUrlResolver: () => () => null,
}));

type StoreState = {
  queueCurrentItem: { index: number | null; itemId: string | null } | null;
  queueIdentityStatus: string;
  playQueue: unknown[];
  setPlayQueue: (next: unknown[]) => void;
  replacePlayQueue: (queue: unknown[], isFmMode: boolean) => void;
};

const storeModulePath = ["../../../folia/src/stores/usePlaybackStore"].join("");
const storeModule = (await import(storeModulePath)) as {
  usePlaybackStore: {
    getState: () => StoreState;
    setState: (partial: Partial<StoreState>) => void;
  };
};

describe("usePlaybackStore queue-write backstop", () => {
  it("keeps Web mode as 'web' while clearing the stale identity", () => {
    const { usePlaybackStore } = storeModule;
    usePlaybackStore.setState({
      queueCurrentItem: { index: 2, itemId: "qi-web" },
      queueIdentityStatus: "web",
      playQueue: [],
    });

    usePlaybackStore.getState().setPlayQueue([]);
    expect(usePlaybackStore.getState().queueCurrentItem).toBeNull();
    expect(usePlaybackStore.getState().queueIdentityStatus).toBe("web");
  });

  it("marks Lyrion identity invalid on a direct setPlayQueue/replacePlayQueue write", () => {
    const { usePlaybackStore } = storeModule;

    usePlaybackStore.setState({
      queueCurrentItem: { index: 2, itemId: "qi-valid" },
      queueIdentityStatus: "lyrion-valid",
      playQueue: [],
    });
    usePlaybackStore.getState().setPlayQueue([]);
    expect(usePlaybackStore.getState().queueCurrentItem).toBeNull();
    expect(usePlaybackStore.getState().queueIdentityStatus).toBe("lyrion-invalid");

    // An authoritative "no current item" identity is also invalidated by a
    // non-runtime write so the UI fails closed until the runtime re-syncs.
    usePlaybackStore.setState({
      queueCurrentItem: { index: null, itemId: null },
      queueIdentityStatus: "lyrion-none",
      playQueue: [],
    });
    usePlaybackStore.getState().replacePlayQueue([], false);
    expect(usePlaybackStore.getState().queueCurrentItem).toBeNull();
    expect(usePlaybackStore.getState().queueIdentityStatus).toBe("lyrion-invalid");
  });

  it("keeps identity and status on the runtime's direct setState path", () => {
    const { usePlaybackStore } = storeModule;
    usePlaybackStore.setState({
      queueCurrentItem: { index: 1, itemId: "qi-runtime" },
      queueIdentityStatus: "lyrion-valid",
      playQueue: [],
    });

    expect(usePlaybackStore.getState().queueCurrentItem).toEqual({
      index: 1,
      itemId: "qi-runtime",
    });
    expect(usePlaybackStore.getState().queueIdentityStatus).toBe("lyrion-valid");
  });
});
