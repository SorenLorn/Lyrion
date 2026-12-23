import { useEffect, useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { IpcBridge } from "../../lib/ipc";
import type { PlaybackStateSnapshot, PlayerStateView, QueueSnapshot, RepeatMode, TrackSummary } from "../../lib/types";
import { makeMockIpc, makePlaybackSnapshot, makeQueueSnapshot } from "../../test/mockIpc";
import { createPlayerAdapter, type PlayerAdapter } from "./playerAdapter";

const track1: TrackSummary = {
  id: "track-1",
  providerId: "local",
  title: "First Track",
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

const track2: TrackSummary = { ...track1, id: "track-2", title: "Second Track", trackNo: 2 };

/** Adapter-driven playback control surface used to exercise the F3 control wiring. */
function PlaybackControlsHarness({ adapter }: { adapter: PlayerAdapter }) {
  const [snapshot, setSnapshot] = useState(() => adapter.getSnapshot());
  useEffect(() => adapter.subscribe(() => setSnapshot(adapter.getSnapshot())), [adapter]);
  const currentTrack =
    snapshot.currentIndex !== null ? snapshot.queueItems[snapshot.currentIndex] ?? null : null;

  return (
    <div>
      <span data-testid="track">{currentTrack?.title ?? "none"}</span>
      <span data-testid="state">{snapshot.state}</span>
      <span data-testid="repeat">{snapshot.repeat}</span>
      <span data-testid="shuffle">{String(snapshot.shuffle)}</span>
      <span data-testid="volume">{snapshot.volume.toFixed(2)}</span>
      <span data-testid="muted">{String(snapshot.muted)}</span>
      <button type="button" onClick={() => void adapter.play()}>
        Play
      </button>
      <button type="button" onClick={() => void adapter.pause()}>
        Pause
      </button>
      <button type="button" onClick={() => void adapter.previous()}>
        Previous
      </button>
      <button type="button" onClick={() => void adapter.next()}>
        Next
      </button>
      <button type="button" onClick={() => void adapter.seek(2000)}>
        Seek
      </button>
      <button type="button" onClick={() => void adapter.setVolume(0.3)}>
        Volume
      </button>
      <button type="button" onClick={() => void adapter.setMuted(true)}>
        Mute
      </button>
      <button type="button" onClick={() => void adapter.setRepeat("one")}>
        Repeat
      </button>
      <button type="button" onClick={() => void adapter.setShuffle(true)}>
        Shuffle
      </button>
    </div>
  );
}

function makeStatefulBridge(): { bridge: IpcBridge; view: PlayerStateView; commands: string[] } {
  const view: PlayerStateView = {
    playback: makePlaybackSnapshot({
      status: "paused",
      trackId: track1.id,
      positionMs: 0,
      durationMs: 5000,
      epoch: 1,
      revision: 1,
      atUnixMs: 1000,
    }),
    queue: makeQueueSnapshot({
      revision: 1,
      currentIndex: 0,
      items: [track1, track2],
      repeat: "off",
      shuffle: false,
    }),
  };
  const commands: string[] = [];
  const base = makeMockIpc({ player: view });
  const bump = (status: PlaybackStateSnapshot["status"], patch: Partial<PlaybackStateSnapshot> = {}) => {
    view.playback = makePlaybackSnapshot({
      ...view.playback,
      status,
      revision: view.playback.revision + 1,
      ...patch,
    });
    return view.playback;
  };
  const bumpQueue = (patch: Partial<QueueSnapshot> = {}) => {
    view.queue = makeQueueSnapshot({
      ...view.queue,
      revision: view.queue.revision + 1,
      ...patch,
    });
    return view.queue;
  };
  const bridge: IpcBridge = {
    ...base,
    playerPlay: async () => {
      commands.push("player_play");
      return bump("playing");
    },
    playerPause: async () => {
      commands.push("player_pause");
      return bump("paused", { positionMs: 1200 });
    },
    playerSeek: async (positionMs) => {
      commands.push(`player_seek:${positionMs}`);
      return bump("playing", { positionMs });
    },
    playerNext: async () => {
      commands.push("player_next");
      view.queue = bumpQueue({ currentIndex: 1 });
      view.playback = bump("playing", { trackId: track2.id });
      return { playback: view.playback, queue: view.queue };
    },
    playerPrevious: async () => {
      commands.push("player_previous");
      view.queue = bumpQueue({ currentIndex: 0 });
      view.playback = bump("playing", { trackId: track1.id });
      return { playback: view.playback, queue: view.queue };
    },
    playerSetVolume: async (volume) => {
      commands.push(`player_set_volume:${volume}`);
      return bump(view.playback.status, { volume });
    },
    playerSetMuted: async (muted) => {
      commands.push(`player_set_muted:${muted}`);
      return bump(view.playback.status, { muted });
    },
    playerSetRepeat: async (mode: RepeatMode) => {
      commands.push(`player_set_repeat:${mode}`);
      return bumpQueue({ repeat: mode });
    },
    playerSetShuffle: async (shuffle) => {
      commands.push(`player_set_shuffle:${shuffle}`);
      return bumpQueue({ shuffle });
    },
  };
  return { bridge, view, commands };
}

describe("adapter-driven playback control surface", () => {
  it("wires play, pause, seek, next/previous, volume, mute, repeat and shuffle to Lyrion commands", async () => {
    const { bridge, commands } = makeStatefulBridge();
    const adapter = createPlayerAdapter(bridge);
    const stop = adapter.start();

    render(<PlaybackControlsHarness adapter={adapter} />);
    await waitFor(() => expect(screen.getByTestId("track")).toHaveTextContent("First Track"));
    expect(screen.getByTestId("state")).toHaveTextContent("PAUSED");

    fireEvent.click(screen.getByText("Play"));
    await waitFor(() => expect(screen.getByTestId("state")).toHaveTextContent("PLAYING"));

    fireEvent.click(screen.getByText("Pause"));
    await waitFor(() => expect(screen.getByTestId("state")).toHaveTextContent("PAUSED"));

    fireEvent.click(screen.getByText("Seek"));
    await waitFor(() => expect(screen.getByTestId("state")).toHaveTextContent("PAUSED"));
    expect(commands).toContain("player_seek:2000");

    fireEvent.click(screen.getByText("Next"));
    await waitFor(() => expect(screen.getByTestId("track")).toHaveTextContent("Second Track"));
    fireEvent.click(screen.getByText("Previous"));
    await waitFor(() => expect(screen.getByTestId("track")).toHaveTextContent("First Track"));

    fireEvent.click(screen.getByText("Volume"));
    await waitFor(() => expect(screen.getByTestId("volume")).toHaveTextContent("0.30"));
    fireEvent.click(screen.getByText("Mute"));
    await waitFor(() => expect(screen.getByTestId("muted")).toHaveTextContent("true"));
    fireEvent.click(screen.getByText("Repeat"));
    await waitFor(() => expect(screen.getByTestId("repeat")).toHaveTextContent("one"));
    fireEvent.click(screen.getByText("Shuffle"));
    await waitFor(() => expect(screen.getByTestId("shuffle")).toHaveTextContent("true"));

    expect(commands).toEqual([
      "player_play",
      "player_pause",
      "player_seek:2000",
      "player_next",
      "player_previous",
      "player_set_volume:0.3",
      "player_set_muted:true",
      "player_set_repeat:one",
      "player_set_shuffle:true",
    ]);
    stop();
  });
});
