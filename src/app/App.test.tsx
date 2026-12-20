import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "./App";
import { resetIpcBridge, setIpcBridge } from "../lib/ipc";
import { makeBootstrapData, makeMockIpc } from "../test/mockIpc";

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

    render(<App />);
    expect(screen.getByTestId("bootstrap-status")).toHaveTextContent("正在连接后端");

    expect(await screen.findByTestId("root-count")).toHaveTextContent("曲库根：3");
    expect(screen.getByTestId("track-count")).toHaveTextContent("可播放曲目：12");
    expect(screen.getByTestId("provider-count")).toHaveTextContent("Provider：0");
    expect(mock.calls).toEqual(["app_bootstrap"]);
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
});
