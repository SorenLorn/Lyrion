import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "./App";
import { resetIpcBridge, setIpcBridge } from "../lib/ipc";
import { makeBootstrapData, makeMockIpc, makePlaybackSnapshot } from "../test/mockIpc";

afterEach(() => {
  resetIpcBridge();
});

describe("App M1 bootstrap shell", () => {
  it("loads bootstrap data through the IPC boundary and renders status", async () => {
    const data = makeBootstrapData({
      librarySummary: {
        trackCount: 12,
        albumCount: 2,
        artistCount: 2,
        playlistCount: 0,
        missingCount: 1,
        rootCount: 3,
        lastScan: null,
        revision: 0,
      },
      providers: [],
    });
    const mock = makeMockIpc({ bootstrap: data });
    setIpcBridge(mock);

    const { unmount } = render(<App />);
    expect(screen.getByTestId("bootstrap-status")).toHaveTextContent("正在连接后端");

    expect(await screen.findByTestId("root-count")).toHaveTextContent("曲库根：3");
    expect(screen.getByTestId("track-count")).toHaveTextContent("可播放曲目：12");
    expect(screen.getByTestId("provider-count")).toHaveTextContent("Provider：0");
    expect(mock.calls).toEqual(["app_bootstrap", "player:subscribe", "player_get_state"]);
    expect(mock.subscriberCount()).toBe(1);
    unmount();
    expect(mock.subscriberCount()).toBe(0);
  });

  it("shows a structured error when bootstrap fails", async () => {
    const mock = makeMockIpc();
    mock.appBootstrap = () => Promise.reject({ code: "DB_ERROR", message: "Database operation failed", retryable: false });
    setIpcBridge(mock);

    render(<App />);
    expect(await screen.findByTestId("bootstrap-status")).toHaveTextContent("正在连接后端");
    await waitFor(() => {
      expect(screen.getByTestId("bootstrap-status")).toHaveTextContent("DB_ERROR");
    });
    expect(screen.getByTestId("bootstrap-status")).toHaveTextContent("Database operation failed");
  });

  it("reflects live player state events and unsubscribes on unmount", async () => {
    const mock = makeMockIpc({
      player: {
        playback: makePlaybackSnapshot({ epoch: 1, revision: 1, status: "idle" }),
        queue: {
          revision: 0,
          currentIndex: null,
          itemIds: [],
          items: [],
          context: null,
          repeat: "off",
          shuffle: false,
        },
      },
    });
    setIpcBridge(mock);

    const { unmount } = render(<App />);
    await waitFor(() => {
      expect(mock.subscriberCount()).toBe(1);
    });
    await waitFor(() => {
      expect(screen.getByTestId("playback-status")).toHaveTextContent("播放状态：idle");
    });

    mock.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({ epoch: 1, revision: 2, status: "playing", trackId: "t1" }),
    );
    await waitFor(() => {
      expect(screen.getByTestId("playback-status")).toHaveTextContent("播放状态：playing");
    });

    // Older revision must be ignored by the state layer.
    mock.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({ epoch: 1, revision: 1, status: "paused", trackId: "t1" }),
    );
    expect(screen.getByTestId("playback-status")).toHaveTextContent("播放状态：playing");

    unmount();
    expect(mock.subscriberCount()).toBe(0);
    mock.emitPlayerEvent(
      "state",
      makePlaybackSnapshot({ epoch: 1, revision: 3, status: "stopped" }),
    );
  });
});
