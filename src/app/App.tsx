import type { ReactElement } from "react";

/**
 * M0 shell only.
 *
 * The production app shell, routing, stores, and player UI are M2/M3 work.
 * This page intentionally contains no playback or IPC behavior yet.
 */
export function App(): ReactElement {
  return (
    <main className="m0-shell">
      <h1>Lyrion</h1>
      <p>M0 engineering skeleton — local-first, offline by default.</p>
      <p className="m0-note">
        Playback, library scanning, lyrics, Navidrome, and settings are not
        implemented in M0.
      </p>
    </main>
  );
}
