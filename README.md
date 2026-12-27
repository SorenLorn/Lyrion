# Lyrion

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo/lyrion-logo-white.svg">
  <img src="assets/logo/lyrion-lockup.png" alt="Lyrion" width="320">
</picture>

Lyrion is a lightweight, local-first desktop music player written in Rust with a
Tauri 2 + React + TypeScript frontend, CPAL/Symphonia audio, and SQLite storage.

> **Status: M0 engineering skeleton.** This repository currently contains only
> the compilable project skeleton and CI/license gates. No player features are
> implemented yet. Architecture documentation lives outside this repository in
> the research workspace (`Folia-Research/architecture/`).

## M0 scope

- Rust workspace: `lyrion-core`, `lyrion-db`, `lyrion-audio`, `lyrion-lyrics`,
  `lyrion-providers`, and the Tauri host `lyrion` (`src-tauri`).
- Minimal React + TypeScript + Vite frontend shell.
- GitHub Actions CI: Rust format, Clippy, compile check, TypeScript typecheck,
  frontend build, dependency license gates.
- MIT license (`Copyright (c) 2026 SorenLorn`).

## Not in M0

Audio playback engine, CPAL callbacks, Symphonia decoding, SQLite business
schema/data layer, Navidrome client, lyrics parsing/UI, player UI, theme system,
plugin system, AI, telemetry, auto-update, third-party online sources.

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
