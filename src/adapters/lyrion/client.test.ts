import { describe, expect, it } from "vitest";
import { makeMockIpc } from "../../test/mockIpc";
import { createLyrionClient, normalizeClientError } from "./client";
import { createLibraryAdapter } from "./libraryAdapter";
import { lyrionAdapterBoundary } from "./index";

describe("Lyrion IPC client", () => {
  it("delegates bootstrap, settings, player state and player events to the bridge", async () => {
    const bridge = makeMockIpc();
    const client = createLyrionClient(bridge);
    await client.getBootstrap();
    await client.getSettings();
    await client.getPlayerState();
    const unsubscribe = await client.subscribePlayer({});
    unsubscribe();
    expect(bridge.calls).toEqual([
      "app_bootstrap",
      "settings_get",
      "player_get_state",
      "player:subscribe",
    ]);
  });

  it("normalizes rejected values into the ApiError contract", () => {
    expect(normalizeClientError({ code: "NOT_FOUND", message: "missing", retryable: false })).toEqual({
      code: "NOT_FOUND",
      message: "missing",
      retryable: false,
    });
    expect(normalizeClientError("plain failure")).toEqual({
      code: "INTERNAL",
      message: "plain failure",
      retryable: false,
    });
  });

  it("marks F3 playback capabilities supported and keeps unwired writes unsupported", () => {
    expect(lyrionAdapterBoundary.getCapability("player.state")?.status).toBe("supported");
    expect(lyrionAdapterBoundary.getCapability("library.read")?.status).toBe("supported");
    expect(lyrionAdapterBoundary.getCapability("settings.read")?.status).toBe("supported");
    expect(lyrionAdapterBoundary.getCapability("window.controls")?.status).toBe("supported");
    expect(lyrionAdapterBoundary.getCapability("player.transport")?.status).toBe("supported");
    expect(lyrionAdapterBoundary.getCapability("player.queue")?.status).toBe("supported");
    expect(lyrionAdapterBoundary.getCapability("player.volume_device")?.status).toBe("supported");
    expect(lyrionAdapterBoundary.getCapability("player.errors")?.status).toBe("supported");
    expect(lyrionAdapterBoundary.getCapability("settings.write")?.status).toBe("unsupported");
    expect(lyrionAdapterBoundary.getCapability("library.queue_edit")?.status).toBe("unsupported");
    expect(() => lyrionAdapterBoundary.assertConnected("player.state")).not.toThrow();
    expect(() => lyrionAdapterBoundary.assertConnected("player.transport")).not.toThrow();
    expect(() => lyrionAdapterBoundary.assertConnected("settings.write")).toThrow(
      /does not support capability/,
    );
    expect(() => lyrionAdapterBoundary.assertConnected("library.queue_edit")).toThrow(
      /does not support capability/,
    );
  });
});

describe("library adapter capability", () => {
  it("has a read-only entry without exposing write helpers", () => {
    const adapter = createLibraryAdapter(makeMockIpc());
    expect(typeof adapter.listFoliaSongs).toBe("function");
    expect((adapter as unknown as Record<string, unknown>).scanDirectory).toBeUndefined();
    expect((adapter as unknown as Record<string, unknown>).createPlaylist).toBeUndefined();
  });
});
