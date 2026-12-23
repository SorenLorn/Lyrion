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
  mapAlbumToFoliaAlbum,
  mapArtistToFoliaArtist,
  mapTrackToFoliaSong,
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

function AlbumArtistTracksHarness({
  bridge,
  player,
  kind,
  id,
  onQueueCall,
}: {
  bridge: IpcBridge;
  player: PlayerAdapter;
  kind: "album" | "artist";
  id: string;
  onQueueCall: (ids: string[], startIndex: number) => void;
}) {
  const [songs, setSongs] = useState<FoliaLocalSong[]>([]);
  const [title, setTitle] = useState("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const adapter = createLibraryAdapter(bridge);
    const load = async () => {
      try {
        if (kind === "album") {
          const [detail, tracks] = await Promise.all([
            adapter.getAlbum(id),
            adapter.getAllAlbumTracks(id),
          ]);
          setTitle(mapAlbumToFoliaAlbum(detail).title);
          setSongs(mapTracksToFoliaLocalSongs(tracks.items));
        } else {
          const [detail, tracks] = await Promise.all([
            adapter.getArtist(id),
            adapter.getAllArtistTracks(id),
          ]);
          setTitle(mapArtistToFoliaArtist(detail).name);
          setSongs(mapTracksToFoliaLocalSongs(tracks.items));
        }
      } catch (failure: unknown) {
        setError(failure instanceof Error ? failure.message : "load failed");
      }
    };
    void load();
  }, [bridge, id, kind]);

  const playAt = async (index: number) => {
    const song = songs[index];
    if (!song) return;
    const ids = songs.map((item) => item.id);
    await player.setQueue(ids, null, index, true);
    onQueueCall(ids, index);
  };

  if (error) return <p role="alert">{error}</p>;
  return (
    <section>
      <h2>{title}</h2>
      <ul>
        {songs.map((song, index) => (
          <li key={song.id}>
            <button type="button" onClick={() => void playAt(index)}>
              {`${song.title} — ${song.importedMetadata.artistNames.join(", ")}`}
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

describe("F4-B album/artist chain (IPC → adapter → Folia tracks → F3 play)", () => {
  it("loads album detail and tracks, preserving real album and track ids, then plays through F3", async () => {
    const base = makeMockIpc();
    const calls: string[] = [];
    const queueCalls: Array<{ ids: string[]; startIndex: number }> = [];
    const bridge: IpcBridge = {
      ...base,
      libraryGetAlbum: async (albumId) => {
        calls.push(`library_get_album:${albumId}`);
        return {
          id: "album-real-1",
          providerId: "local",
          title: "Album Real One",
          artistDisplay: "Artist One",
          releaseYear: 2025,
          trackCount: 2,
          coverKey: null,
          isLocal: true,
          genres: ["Jazz"],
          durationMs: 11000,
        };
      },
      libraryGetAlbumTracks: async (albumId, offset) => {
        calls.push(`library_get_album_tracks:${albumId}:${offset ?? 0}`);
        return {
          items: offset ? [secondTrack] : [baseTrack],
          offset: offset ?? 0,
          limit: 1,
          hasMore: !offset,
          total: 2,
        };
      },
      playerGetState: async () => ({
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
        queue: makeQueueSnapshot({ revision: 1, currentIndex: 1, items: [baseTrack, secondTrack] }),
      }),
      playerGetQueue: async () => makeQueueSnapshot({ revision: 1, currentIndex: 1, items: [baseTrack, secondTrack] }),
      playerSetQueue: async (trackIds) => {
        queueCalls.push({ ids: [...trackIds], startIndex: 1 });
        return {
          playback: makePlaybackSnapshot({ status: "playing", trackId: secondTrack.id }),
          queue: makeQueueSnapshot({ revision: 1, currentIndex: 1, items: [baseTrack, secondTrack] }),
        };
      },
    };
    const player = createPlayerAdapter(bridge);
    const mapped = mapTrackToFoliaSong(baseTrack);
    expect(mapped.album.id).toBe("album-1");
    expect(mapped.id).toBe("lyr-track-1");

    render(
      <AlbumArtistTracksHarness
        bridge={bridge}
        player={player}
        kind="album"
        id="album-real-1"
        onQueueCall={(ids, index) => queueCalls.push({ ids, startIndex: index })}
      />,
    );

    const secondRow = await screen.findByRole("button", { name: "Song Two — Artist One" });
    fireEvent.click(secondRow);

    await waitFor(() => expect(queueCalls.length).toBeGreaterThan(0));
    expect(queueCalls[queueCalls.length - 1]).toEqual({
      ids: ["lyr-track-1", "lyr-track-2"],
      startIndex: 1,
    });
    expect(calls).toEqual([
      "library_get_album:album-real-1",
      "library_get_album_tracks:album-real-1:0",
      "library_get_album_tracks:album-real-1:1",
    ]);
  });

  it("loads artist detail and tracks, preserving real artist and track ids, then plays through F3", async () => {
    const base = makeMockIpc();
    const calls: string[] = [];
    const queueCalls: Array<{ ids: string[]; startIndex: number }> = [];
    const bridge: IpcBridge = {
      ...base,
      libraryGetArtist: async (artistId) => {
        calls.push(`library_get_artist:${artistId}`);
        return {
          id: "artist-real-1",
          providerId: "local",
          name: "Artist Real One",
          albumCount: 1,
          trackCount: 2,
          isLocal: true,
        };
      },
      libraryGetArtistTracks: async (artistId, offset) => {
        calls.push(`library_get_artist_tracks:${artistId}:${offset ?? 0}`);
        return {
          items: offset ? [secondTrack] : [baseTrack],
          offset: offset ?? 0,
          limit: 1,
          hasMore: !offset,
          total: 2,
        };
      },
      playerGetState: async () => ({
        playback: makePlaybackSnapshot({ status: "playing", trackId: baseTrack.id }),
        queue: makeQueueSnapshot({ revision: 1, currentIndex: 0, items: [baseTrack, secondTrack] }),
      }),
      playerGetQueue: async () => makeQueueSnapshot({ revision: 1, currentIndex: 0, items: [baseTrack, secondTrack] }),
      playerSetQueue: async (trackIds) => {
        queueCalls.push({ ids: [...trackIds], startIndex: 0 });
        return {
          playback: makePlaybackSnapshot({ status: "playing", trackId: baseTrack.id }),
          queue: makeQueueSnapshot({ revision: 1, currentIndex: 0, items: [baseTrack, secondTrack] }),
        };
      },
    };
    const player = createPlayerAdapter(bridge);

    render(
      <AlbumArtistTracksHarness
        bridge={bridge}
        player={player}
        kind="artist"
        id="artist-real-1"
        onQueueCall={(ids, index) => queueCalls.push({ ids, startIndex: index })}
      />,
    );

    const firstRow = await screen.findByRole("button", { name: "Song One — Artist One" });
    fireEvent.click(firstRow);

    await waitFor(() => expect(queueCalls.length).toBeGreaterThan(0));
    expect(queueCalls[queueCalls.length - 1]).toEqual({
      ids: ["lyr-track-1", "lyr-track-2"],
      startIndex: 0,
    });
    expect(calls).toEqual([
      "library_get_artist:artist-real-1",
      "library_get_artist_tracks:artist-real-1:0",
      "library_get_artist_tracks:artist-real-1:1",
    ]);
  });
});
