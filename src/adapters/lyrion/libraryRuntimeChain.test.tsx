import { useEffect, useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { IpcBridge } from "../../lib/ipc";
import type { Page, PlayerStateView, TrackSummary } from "../../lib/types";
import { makeMockIpc, makePlaybackSnapshot, makeQueueSnapshot } from "../../test/mockIpc";
import { createPlayerAdapter, type PlayerAdapter } from "./playerAdapter";
import {
  LYRION_LOCAL_TRACK_QUERY,
  createLibraryAdapter,
  mapTracksToFoliaLocalSongs,
  type FoliaLocalSong,
} from "./libraryAdapter";

const baseTrack: TrackSummary = {
  id: "lyr-track-1",
  providerId: "local",
  title: "Song One",
  artistDisplay: "Artist One",
  artists: ["Artist One"],
  albumId: "album-1",
  albumTitle: "Album One",
  trackNo: 1,
  discNo: 1,
  durationMs: 6000,
  year: 2026,
  format: "wav",
  coverKey: null,
  availability: "playable",
  availabilityReason: null,
  isLocal: true,
};

const secondTrack: TrackSummary = {
  ...baseTrack,
  id: "lyr-track-2",
  title: "Song Two",
  trackNo: 2,
};

/**
 * Minimal local-library list that mirrors Folia's click path on this repo's
 * own boundary types: adapter tracks → Folia LocalSong projection → click →
 * F3 adapter queue replacement (the call `lyrionPlaySong` makes inside Folia).
 */
function LocalTracksHarness({
  bridge,
  player,
  onQueueCall,
}: {
  bridge: IpcBridge;
  player: PlayerAdapter;
  onQueueCall: (ids: string[], startIndex: number, autoplay: boolean) => void;
}) {
  const [songs, setSongs] = useState<FoliaLocalSong[]>([]);
  useEffect(() => {
    const adapter = createLibraryAdapter(bridge);
    void adapter.listAllTracks(LYRION_LOCAL_TRACK_QUERY).then((result) => {
      setSongs(mapTracksToFoliaLocalSongs(result.items));
    });
  }, [bridge]);

  const playAt = async (index: number) => {
    const song = songs[index];
    if (!song) return;
    // Same queue ids / start index the Folia local click resolves to.
    const ids = songs.map((item) => item.id);
    await player.setQueue(ids, null, index, true);
    onQueueCall(ids, index, true);
  };

  return (
    <ul>
      {songs.map((song, index) => (
        <li key={song.id}>
          <button type="button" onClick={() => void playAt(index)}>
            {`${song.title} — ${song.importedMetadata.artistNames.join(", ")}`}
          </button>
        </li>
      ))}
    </ul>
  );
}

describe("F4-A library chain (IPC → adapter → Folia local songs → F3 play)", () => {
  it("lists Rust tracks through the adapter and keeps their ids", async () => {
    const bridge = {
      ...makeMockIpc(),
      libraryListTracks: async (query: { offset?: number; providerId?: string; availability?: string }) => {
        expect(query.providerId).toBe("local");
        expect(query.availability).toBe("playable");
        const page: Page<TrackSummary> = {
          items: query.offset ? [secondTrack] : [baseTrack],
          offset: query.offset ?? 0,
          limit: 1,
          hasMore: !query.offset,
          total: 2,
        };
        return page;
      },
    };
    const adapter = createLibraryAdapter(bridge);
    const collected = await adapter.listAllTracks(LYRION_LOCAL_TRACK_QUERY);
    expect(collected.items.map((track) => track.id)).toEqual(["lyr-track-1", "lyr-track-2"]);
    expect(collected.pagesLoaded).toBe(2);

    const foliaSongs = mapTracksToFoliaLocalSongs(collected.items);
    expect(foliaSongs.map((song) => song.id)).toEqual(["lyr-track-1", "lyr-track-2"]);
    expect(foliaSongs[0]).toMatchObject({
      title: "Song One",
      importedMetadata: { artistNames: ["Artist One"], albumName: "Album One" },
      duration: 6000,
      trackNumber: 1,
    });
  });

  it("clicking a local track triggers the F3 player_set_queue call with Rust ids", async () => {
    const base = makeMockIpc();
    const queueCalls: Array<{
      ids: string[];
      context: unknown;
      startIndex: number;
      autoplay: boolean;
    }> = [];
    const view: PlayerStateView = {
      playback: makePlaybackSnapshot({
        status: "playing",
        trackId: secondTrack.id,
        positionMs: 0,
        durationMs: 4000,
        epoch: 1,
        revision: 1,
        atUnixMs: 1000,
        requestId: 1,
      }),
      queue: makeQueueSnapshot({
        revision: 1,
        currentIndex: 1,
        items: [baseTrack, secondTrack],
      }),
    };
    const bridge: IpcBridge = {
      ...base,
      libraryListTracks: async () => ({
        items: [baseTrack, secondTrack],
        offset: 0,
        limit: 200,
        hasMore: false,
        total: 2,
      }),
      playerGetState: async () => view,
      playerGetQueue: async () => view.queue,
      playerSetQueue: async (ids, context, startIndex, autoplay) => {
        queueCalls.push({
          ids,
          context: context ?? null,
          startIndex: startIndex ?? 0,
          autoplay: autoplay ?? true,
        });
        return view;
      },
    };
    const player = createPlayerAdapter(bridge);
    const onQueueCall: Array<{ ids: string[]; index: number; autoplay: boolean }> = [];

    render(
      <LocalTracksHarness
        bridge={bridge}
        player={player}
        onQueueCall={(ids, index, autoplay) => onQueueCall.push({ ids, index, autoplay })}
      />,
    );

    const secondRow = await screen.findByRole("button", { name: "Song Two — Artist One" });
    fireEvent.click(secondRow);

    await waitFor(() => expect(queueCalls).toHaveLength(1));
    expect(queueCalls[0]).toEqual({
      ids: ["lyr-track-1", "lyr-track-2"],
      context: null,
      startIndex: 1,
      autoplay: true,
    });
    expect(onQueueCall).toEqual([
      { ids: ["lyr-track-1", "lyr-track-2"], index: 1, autoplay: true },
    ]);
    // The adapter projection after the command keeps the F3 state in sync.
    await waitFor(() => expect(player.getSnapshot().trackId).toBe("lyr-track-2"));
  });
});
