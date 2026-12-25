import { afterEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

import { ipc, resetIpcBridge } from "./ipc";
import { makeQueueSnapshot } from "../test/mockIpc";

afterEach(() => {
  resetIpcBridge();
  invoke.mockReset();
});

describe("real IPC bridge queue edit commands", () => {
  it("invokes player_remove_queue_item and player_move_queue_item with camelCase payloads", async () => {
    const queue = makeQueueSnapshot({ revision: 3 });
    invoke.mockResolvedValue(queue);

    await expect(ipc.playerRemoveQueueItem("qi-2", 2)).resolves.toEqual(queue);
    expect(invoke).toHaveBeenNthCalledWith(1, "player_remove_queue_item", {
      queueItemId: "qi-2",
      expectedRevision: 2,
    });

    await expect(ipc.playerMoveQueueItem("qi-1", 0, 3)).resolves.toEqual(queue);
    expect(invoke).toHaveBeenNthCalledWith(2, "player_move_queue_item", {
      queueItemId: "qi-1",
      toIndex: 0,
      expectedRevision: 3,
    });
  });
});
