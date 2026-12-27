# Lyrion

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo/lyrion-logo-white.svg">
  <img src="assets/logo/lyrion-lockup.png" alt="Lyrion" width="320">
</picture>

Lyrion is a lightweight, local-first desktop music player written in Rust with a
Tauri 2 + React + TypeScript frontend, CPAL/Symphonia audio, and SQLite storage.

> **Status: core engine and playback integration implemented.** The Rust workspace
> provides the audio engine, playback control layer, local library scanning,
> lyrics parsing, and SQLite storage. The React/TypeScript frontend drives
> playback and library management through a single Tauri IPC boundary. Some
> capabilities (online providers, full player UI, queue persistence) are still
> in progress. Architecture and stage reports live under [`docs/`](docs/README.md).

## Implemented

- **Rust workspace**: `lyrion-core` (domain DTO/errors/paths), `lyrion-db`
  (SQLite, migrations, repositories), `lyrion-audio` (CPAL/Symphonia engine,
  R1 dual-ring, callback-safe realtime path), `lyrion-lyrics` (LRC/plain
  parsing), `lyrion-providers` (local scan/metadata/fingerprint), and the Tauri
  host `lyrion` (`src-tauri`).
- **Audio engine**: `AudioEngine` control thread, Symphonia local decoding,
  rubato resampling, volume/mute, output-device switching, seek/epoch, and
  diagnostics.
- **Playback integration**: `PlayerService` event loop, queue model
  (repeat/shuffle/revision), `player_*` IPC commands, and `player:*` events.
- **Queue editing**: `player_remove_queue_item` / `player_move_queue_item`
  with expected-revision concurrency control.
- **Local library**: folder scan, metadata, fingerprint, root-level integrity,
  and SQLite persistence.
- **Frontend**: React + TypeScript + Vite shell with a single IPC boundary
  (`src/lib/ipc.ts`), adapters and stores, Vitest + Testing Library tests.
- **CI**: Rust format, Clippy, tests, TypeScript typecheck, frontend build,
  and dependency license gates.
- **MIT license** (`Copyright (c) 2026 SorenLorn`).

## Not yet implemented

- **Online providers** (Navidrome/HTTP streaming) — local-library only for now.
- **Full player UI and theme system** — the Folia frontend is reused through an
  adapter layer, not a from-scratch UI.
- **Queue/session persistence, playback-history writes, playlist writes** —
  schema exists, writers not yet wired.
- **Opus decoding** — `symphonia-opus` remains a candidate (pending POC).
- **Plugin system, AI, telemetry, auto-update.**

## Architecture boundaries (must remain true)

- Rust is the single authoritative state source.
- Frontend communicates with Rust only through Tauri IPC (`src/lib/ipc.ts`).
- Frontend never accesses SQLite, filesystem, network, or credentials directly.
- Default fully offline; no telemetry; no auto-update.
- Audio device is not opened at startup; Navidrome is not connected at startup.
- Audio callbacks never decode, do file/network I/O, or touch the database.
- No Folia AGPL code, assets, or implementation are copied.

## Prerequisites

- Windows 11 x64
- Rust 1.94.0 (`rust-toolchain.toml`) with rustfmt + clippy + `x86_64-pc-windows-msvc`
- Visual Studio 2022 Build Tools (MSVC C/C++ toolchain)
- Node.js / npm (lockfile generated with npm)
- WebView2 Runtime (included with Windows 11)

## Local verification

```powershell
npm ci
npm run typecheck
npm run build
npm run test
npm run license:check
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo check --workspace
node scripts/check-rust-licenses.mjs
```

## License

MIT © 2026 SorenLorn. Third-party license obligations (including Symphonia
MPL-2.0 notice/source-availability obligations) are tracked by the license
gate; full transitive compliance remains a release gate.
