# M0_REPORT.md — Lyrion M0 Engineering Startup Report

- Date: 2026-12-20 (Asia/Shanghai)
- Local repository: `G:\Github-Warehouse\Lyrion`
- Target remote: `https://github.com/SorenLorn/Lyrion`
- Status: **M0 local skeleton created, compiled, committed, pushed to GitHub; GitHub repository is Public with default branch `main`; GitHub Actions CI run `50626072597` passed (Rust 3m55s, Frontend 27s).**

---

## A. Environment Check

### Original environment state (before changes)

| Tool | State |
| --- | --- |
| Git | `2.56.1.windows.1` (already installed) |
| GitHub CLI (`gh`) | `2.106.1` installed, **not logged in**; `GH_TOKEN`/`GITHUB_TOKEN` absent |
| Node.js | `v26.13.1` (already installed) |
| npm | `11.20.0` (already installed) |
| rustup | `1.29.3` (already installed) |
| Rust toolchains | only `stable-x86_64-pc-windows-msvc` (`rustc 1.100.1`, `cargo 1.100.1`); **Rust 1.94.x absent** |
| Visual Studio Build Tools | Visual Studio 2022 Build Tools already installed at `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools`, including `VC.Tools.x86.x64`; CMake bundled under VS BuildTools; `cl`/`link` are not on PATH in a plain shell but Cargo/cc locate them via Build Tools |
| WebView2 Runtime | installed, client version `159.0.4402.72` |
| Workspace/Git | `G:\Github-Warehouse\Folia` was not a Git repository; no existing Lyrion repo/directory |

### What was installed / changed

1. **Rust 1.94.0 toolchain installed via rustup** (existing `stable` 1.100.1 was preserved, not removed/downgraded):
   - `rustc 1.94.0 (4a4ef493e 2026-03-02)`
   - `cargo 1.94.0 (85eff7c80 2026-01-15)`
   - `rustfmt 1.8.0-stable (4a4ef493e3 2026-03-02)`
   - `clippy 0.1.94 (4a4ef493e3 2026-03-02)`
   - components: `cargo`, `clippy`, `rust-docs`, `rust-std`, `rustc`, `rustfmt` for `x86_64-pc-windows-msvc`.
   - `rust-toolchain.toml` in the repo pins `1.94.0` (verified: rustup reports active toolchain overridden by the repo file).
   - Note: rustup attempted a self-update from 1.29.3 to 1.29.4 at the end and failed with `error: unable to run updater: 系统找不到指定的文件 (os error 2)`. This did not affect the installed 1.94.0 toolchain; rustup remains 1.29.3. Not retried.
2. **npm dependencies installed** with `npm install --no-audit --no-fund` (31 packages, ~56 s) using the local proxy for network access; generated `package-lock.json`.
3. **MSVC**: nothing installed; existing VS 2022 Build Tools + CMake were sufficient.
4. **No** MSVC/toolchain uninstalls, no changes to other projects' environment, no GNU toolchain used.

### Compiler / build verification

| Check | Result |
| --- | --- |
| `rustc/cargo/rustfmt/clippy` under repo toolchain | PASS (`1.94.0`) |
| `cargo check --workspace` | **PASS** (dev profile, 2m 27s; `libsqlite3-sys` bundled SQLite compiled with MSVC CL; `aws-lc-sys`/`cpal`/`symphonia`/`reqwest`/`keyring` compiled) |
| `cargo build --workspace` | **PASS** (dev profile, 2m 39s; produced `target\debug\lyrion.exe`, 14,147,072 bytes) |
| `cargo fmt --all -- --check` | **PASS** |
| `cargo clippy --workspace --all-targets -- -D warnings` | **PASS** (0 warnings) |
| `npm run typecheck` (`tsc --noEmit`) | **PASS** |
| `npm run build` (`tsc --noEmit && vite build`) | **PASS** (16 modules; `dist/assets/index-*.js` 219.43 kB, gzip 68.60 kB; CSS 0.61 kB, gzip 0.37 kB) |
| `npm run license:check` | **PASS** (87 packages checked; MPL-2.0 packages reported below) |
| `node scripts/check-rust-licenses.mjs` | **PASS** (353 registry packages for `x86_64-pc-windows-msvc`; MPL-2.0 packages reported below; `Unicode-3.0` reported separately as approved exception M0-D2) |

---

## B. GitHub Repository

| Item | Value |
| --- | --- |
| Target URL | `https://github.com/SorenLorn/Lyrion` |
| Visibility | **Public** (verified via GitHub API) |
| Default branch | **`main`** (verified: `defaultBranchRef.name = main`) |
| Remote | `origin` → `https://github.com/SorenLorn/Lyrion.git` |
| First local commit SHA | `db3d53dbba67f6713731a411644c796813ce13df` (`chore: initialize Lyrion M0 engineering skeleton`) |
| Report commit SHA | `7922e58` (`docs: add M0 engineering startup report`) |
| Remote check | Created via `gh repo create SorenLorn/Lyrion --public ...` using the GitHub credential already stored in Git Credential Manager (user `SorenLorn`); repository was confirmed empty before creation/first push; first push created `main` and set upstream tracking |
| Push | **PUSHED** (`main -> origin/main`, `git status -sb` shows `## main...origin/main`) |
| GitHub Actions CI | Run `50626072597` triggered by push: **SUCCESS** — Rust checks 3m55s (fmt/clippy/cargo check/license gate), Frontend checks 27s (typecheck/build/license gate); only annotation is Node.js 20 deprecation warning for `actions/checkout@v4`/`actions/setup-node@v4` (no failure) |

Initial committed files (M0 code commit, 44 files): `.github/workflows/ci.yml`, `.gitignore`, `Cargo.lock`, `Cargo.toml`, `LICENSE`, `README.md`, `crates/lyrion-{core,db,audio,lyrics,providers}/Cargo.toml` + `src/lib.rs`, `deny.toml`, `index.html`, `package-lock.json`, `package.json`, `rust-toolchain.toml`, `scripts/check-licenses.mjs`, `scripts/check-rust-licenses.mjs`, `src-tauri/Cargo.toml`, `src-tauri/build.rs`, `src-tauri/capabilities/default.json`, `src-tauri/icons/{32x32.png,128x128.png,icon.png,icon.ico}`, `src-tauri/src/{lib.rs,main.rs}`, `src-tauri/tauri.conf.json`, `src/app/App.tsx`, `src/components/.gitkeep`, `src/features/.gitkeep`, `src/lib/ipc.ts`, `src/main.tsx`, `src/pages/.gitkeep`, `src/stores/.gitkeep`, `src/styles/base.css`, `tsconfig.json`, `tsconfig.node.json`, `vite.config.ts`. (`M0_REPORT.md` is added in a follow-up docs commit.)

---

## C. Engineering Structure

### Actual directory tree (excluding `node_modules`, `target`, `.git`)

```text
Lyrion/
├── .github/workflows/ci.yml
├── .gitignore
├── Cargo.lock
├── Cargo.toml                       # workspace: 5 crates + src-tauri
├── LICENSE                          # MIT, Copyright (c) 2026 SorenLorn
├── README.md
├── M0_REPORT.md
├── deny.toml
├── index.html
├── package.json / package-lock.json # npm lockfile
├── rust-toolchain.toml              # 1.94.0 + rustfmt + clippy + msvc target
├── scripts/
│   ├── check-licenses.mjs           # npm license gate (package-lock)
│   └── check-rust-licenses.mjs      # Rust license gate (cargo metadata)
├── tsconfig.json / tsconfig.node.json
├── vite.config.ts
├── crates/
│   ├── lyrion-core/{Cargo.toml,src/lib.rs}      # placeholder only
│   ├── lyrion-db/{Cargo.toml,src/lib.rs}        # placeholder only
│   ├── lyrion-audio/{Cargo.toml,src/lib.rs}     # placeholder only
│   ├── lyrion-lyrics/{Cargo.toml,src/lib.rs}    # placeholder only
│   └── lyrion-providers/{Cargo.toml,src/lib.rs} # placeholder only
├── src-tauri/
│   ├── Cargo.toml, build.rs, tauri.conf.json
│   ├── capabilities/default.json    # core:default + dialog:allow-open
│   ├── icons/{32x32.png,128x128.png,icon.png,icon.ico}
│   └── src/{main.rs,lib.rs}         # minimal Tauri window/plugin shell
└── src/
    ├── main.tsx
    ├── app/App.tsx                  # M0 static shell only
    ├── components/.gitkeep
    ├── features/.gitkeep
    ├── lib/ipc.ts                   # IPC boundary placeholder (no commands)
    ├── pages/.gitkeep
    ├── stores/.gitkeep
    └── styles/base.css
```

### Differences vs architecture documents

1. **Frontend directories**: architecture uses `src/app`, `src/pages`, `src/components`, `src/stores`, `src/lib`, `src/styles`; M0 task also requested `src/features`. Both are present: architecture dirs plus `src/features/.gitkeep` (currently empty; no UI feature logic).
2. **Tauri window visibility**: `tauri.conf.json` sets `visible: true` and uses the system native title bar. Architecture target is `visible=false` until first-frame-ready/short-timeout show (O-24, M3). M0 has no bootstrap/show logic; this is an M0 simplification to be replaced in M3.
3. **Tauri plugins**: initialized `tauri-plugin-dialog` (capability `dialog:allow-open`) and `tauri-plugin-single-instance`; architecture allows these. `tauri-plugin-fs v2.8.0` appears as a transitive dependency of `tauri-plugin-dialog` (verified with `cargo tree`); no `fs` permission is enabled in `capabilities/default.json`. `tauri-plugin-opener` not included.
4. **Test dependencies**: architecture frontend lists `vitest`, `@testing-library/react`, `@testing-library/jest-dom`, `jsdom` as devDependencies; M0 omits them because no tests are written yet. Deferred to M1 when tests are introduced.
5. **Rust dependencies**: all direct crates come from `DEPENDENCY_LICENSE_AUDIT.md` / architecture workspace plan; no extra direct crate added. All five skeleton crates and `src-tauri` declare their planned dependencies so feature/toolchain compatibility is verified at M0 (no business logic implemented).
6. **Symphonia Opus gap → candidate dependency (M0-D1)**: `symphonia 0.6.1` feature map has **no `opus` feature** (`all-codecs` covers aac/adpcm/alac/flac/mp1/mp2/mp3/pcm/vorbis; no opus). Current M0 `Cargo.toml` enables `mp3, flac, wav, aac, alac, vorbis, ogg, isomp4`. Per owner decision, V0.1 keeps Ogg Opus and `symphonia-opus 0.1.3` is registered as a **candidate dependency only** (MPL-2.0; pure Rust `#![forbid(unsafe_code)]`; adapts Symphonia 0.6.1; deps `log 0.4.35`, `symphonia-core 0.6.1`, `thiserror 1.0.69`). **Not added to Lyrion `Cargo.toml`; must not be marked officially adopted until M2 POC passes (O-31).** Source audit copied to `Folia-Research/architecture/audit/symphonia-opus-0.1.3/`; isolated Rust 1.94 compile compatibility check PASS (not production validation). Opus fixtures prepared at `Folia-Research/benchmarks/fixtures/opus-poc/`; isolated pre-POC on those fixtures (temp project, not Lyrion) observed expected decode/errors/120s decode and Seek landing 960 samples (20 ms) before non-zero targets (engine must handle preroll/trimming; see `audit/opus-poc-isolated-run.txt`) — still candidate only, see `M1_READINESS_REPORT.md`.
7. **Tauri CSP**: `tauri.conf.json` copies the target CSP from `TAURI_API_CONTRACT.md`; exact Tauri 2 WebView2 behavior/`lyrion-cover` source remains POC-validated in M3 (O-23). M0 does not register the `lyrion-cover` protocol yet.
8. **`src-tauri` identifier**: `com.sorenlorn.lyrion`; app data path will resolve under `%APPDATA%\com.sorenlorn.lyrion` by default until M1 explicitly configures the architecture's `%APPDATA%\Lyrion` path (OPEN/M1 task; not changed in M0).
9. **Icons**: minimal generated placeholder icons (`L` glyph) for M0; final application icon design is not in M0 scope.
10. **`package.json` scripts**: includes `license:check`; no test script yet (no tests in M0).

### Direct dependencies and versions (locked)

**Rust (workspace, `Cargo.lock` generated, 559 packages locked; 353 registry packages checked for Windows target):**
- Tauri: `tauri 2.13.1`, `tauri-build 2.8.1`, `tauri-plugin-dialog 2.9.0`, `tauri-plugin-single-instance 2.5.5`
- Core/IPC/logging: `serde 1.0.230`, `serde_json 1.0.157`, `thiserror 2.0.21`, `uuid 1.29.3`, `tracing 0.1.45`, `tracing-subscriber 0.3.24`, `tracing-appender 0.2.6`, `tokio 1.54.2`
- Data: `rusqlite 0.44.0` (`bundled`, `backup`), `sha2 0.11.3`
- Audio: `cpal 0.18.2`, `symphonia 0.6.1` (`mp3, flac, wav, aac, alac, vorbis, ogg, isomp4`; no opus), `rubato 5.1.1`, `ringbuf 0.6.0`, `crossbeam-channel 0.5.17`
- Providers/network/credentials: `async-trait 0.1.92`, `reqwest 0.13.5` (`default-features = false`, features `rustls, http2, charset, stream`), `md-5 0.11.0`, `url 2.5.9`, `keyring 4.2.0`, `futures-util 0.3.34`, `bytes 1.12.2`, `lofty 0.26.0`, `walkdir 3.1.1`

**Resolved feature findings:**
- `reqwest 0.13.5`: feature is `rustls` (not `rustls-tls`); `default-tls` also maps to `rustls`. Dependency tree contains `rustls-platform-verifier` + `aws-lc-rs` + `aws-lc-sys`; **no `native-tls`, no `openssl`, no `webpki-roots`, no `ring`**. `aws-lc-sys` compiled successfully with MSVC Build Tools/CMake.
- `keyring 4.2.0`: default features (`v1`) resolve to `keyring-core 1.1.0` + `windows-native-keyring-store 1.1.0` on Windows (verified in tree).
- `symphonia 0.6.1`: no `opus` feature; see difference #6.
- `cpal 0.18.2`, `rubato 5.1.1`, `ringbuf 0.6.0`, `lofty 0.26.0`, `rusqlite 0.44.0` (`bundled` SQLite + `backup`), `sha2 0.11.3` compiled.

**npm (runtime + build only):**
- `react 19.3.1`, `react-dom 19.3.1`, `@tauri-apps/api 2.13.0`, `@tauri-apps/plugin-dialog 2.9.0`
- dev: `@tauri-apps/cli 2.13.1`, `vite 8.4.4`, `@vitejs/plugin-react 6.3.1`, `typescript 7.1.2`, `@types/react 19.3.4`, `@types/react-dom 19.3.0`, `@types/node 26.6.12`
- No state library, router, CSS framework, icon library, or animation library added.

---

## D. CI Verification

| Check | Local result | GitHub Actions |
| --- | --- | --- |
| Rust format (`cargo fmt --all -- --check`) | PASS | **PASS** (run 50626072597) |
| Rust Clippy (`cargo clippy --workspace --all-targets -- -D warnings`) | PASS | **PASS** |
| Rust compile (`cargo check --workspace`; also `cargo build --workspace`) | PASS | **PASS** (cargo check) |
| TypeScript (`npm run typecheck`) | PASS | **PASS** |
| Frontend build (`npm run build`) | PASS | **PASS** |
| npm license gate (`npm run license:check`) | PASS (87 packages) | **PASS** |
| Rust license gate (`node scripts/check-rust-licenses.mjs`) | PASS (353 packages) | **PASS** |
| GitHub Actions workflow | `.github/workflows/ci.yml` (backend + frontend jobs, Windows runners, Rust 1.94.0, Node 26, license gates) | **Run 50626072597: SUCCESS** (Rust 3m55s, Frontend 27s) |

### License gate details (M0)

- **Approved by policy**: MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unlicense, MPL-2.0.
- **Separate approved exception (M0-D2)**: `Unicode-3.0` (ICU crates via `url`/`idna`, including `unicode-ident` `(MIT OR Apache-2.0) AND Unicode-3.0`). It is **not merged into the MIT/Apache allowlist**; `deny.toml` lists per-crate `exceptions` and both license scripts use a separate `APPROVED_EXCEPTIONS` map and report every usage. Full copyright/license notices must be retained in `THIRD_PARTY_NOTICES`; other unapproved licenses still block release.
- **Rust MPL-2.0 packages found (not modified; notices/source-availability obligations apply):** `cssparser 0.38.0`, `cssparser-macros 0.7.1`, `dtoa-short 0.3.5`, `option-ext 0.2.0`, `selectors 0.41.0`, `symphonia 0.6.1` (+ `symphonia-bundle-flac`, `symphonia-bundle-mp3`, `symphonia-codec-aac`, `symphonia-codec-alac`, `symphonia-codec-vorbis`, `symphonia-common`, `symphonia-core`, `symphonia-format-isomp4`, `symphonia-format-ogg`, `symphonia-format-riff`, `symphonia-metadata`). Candidate `symphonia-opus 0.1.3` (not yet in `Cargo.lock`) is also MPL-2.0 and requires the same obligations if adopted.
- **npm MPL-2.0 packages found:** `lightningcss` + platform-specific `lightningcss-*` packages (transitive via Vite 8).
- **Tool validation**: `cargo-deny 0.22.3` is installed on the dev machine; `cargo deny check licenses` and `cargo deny check bans` both report OK with the updated `deny.toml` (standard allowlist + separate `Unicode-3.0` exceptions). The repository CI currently runs the Node license scripts; adding `cargo-deny` to CI remains an M1/O-20 item.
- **`THIRD_PARTY_NOTICES` plan**: generate before release with (1) standard dependency notices, (2) all MPL-2.0 packages + license text + source availability (unmodified crates.io/npm versions), (3) `Unicode-3.0` exception entries with full notices, (4) IETF RFC attribution if `symphonia-opus` source/README is distributed. Not yet generated. **This is a M0 scan result, not a completed release compliance conclusion.**

---

## E. Unfinished / NOT VERIFIED

All items below are **NOT VERIFIED** in M0:

1. **GitHub Actions** — run `50626072597` passed on first push (Rust checks 3m55s, Frontend 27s); note `actions/checkout@v4`/`actions/setup-node@v4` emit a Node.js 20 deprecation annotation (runner forces Node 24; no failure). Future CI should bump action versions when available; GitHub repository URL/visibility/default branch/push are verified.
2. **Symphonia Ogg Opus (candidate, NOT VERIFIED)** — `symphonia 0.6.1` has no Opus feature; owner decision keeps Ogg Opus and registers `symphonia-opus 0.1.3` as candidate (MPL-2.0, pure Rust). Source/dependency tree audited, isolated Rust 1.94 compile check passed, and an isolated temp-project pre-POC on the generated fixtures decoded stereo/mono/5.1/120s, returned errors on corrupt/empty files, and Seek worked with `actual_ts = required_ts - 960` (20 ms preroll to handle) / `OutOfRange` at 130 s; **not added to Lyrion `Cargo.toml` and NOT production-verified**; M2 POC must validate device/output real-time behavior, long playback/memory/CPU, seek/epoch concurrency, malformed payload robustness before official adoption (O-31).
3. **Tauri runtime launch** — `lyrion.exe` built and linked, but the Tauri window/WebView2 runtime was not launched/visually verified; startup zero-network/zero-audio-device behavior not measured in this M0 run (design requires it; no audio/network code exists yet).
4. **`lyrion-cover` custom protocol / CSP / capabilities runtime** — not implemented or runtime-verified (M3/POC O-23).
5. **Audio POC** — CPAL/WASAPI device behavior, R1 dual-ring/Seek/Epoch, callback real-time constraints, clock, downmix: NOT VERIFIED (O-10).
6. **Database POC** — migrations, composite FKs, Backup API, playlist two-phase reorder, LIKE 5000 performance: NOT VERIFIED (M1).
7. **Navidrome POC** — real instance, `stream?format=raw`, Range/206/Seek, TLS/redirect, keyring backend runtime: NOT VERIFIED (O-06/O-07).
8. **Performance targets** — all `TARGET / NOT VERIFIED`; no Release build, no WebView2 process-tree measurement, no `benchmarks/lyrion/` data.
9. **Windows packaging** — `tauri build` NSIS installer and clean-Win11 VC++/WebView2 verification: NOT VERIFIED (O-04/O-05).
10. **License compliance artifacts** — `Unicode-3.0` is now approved as a separate exception (M0-D2) and `cargo-deny` licenses/bans checks pass locally; **still NOT VERIFIED / not complete**: `THIRD_PARTY_NOTICES` not generated, MPL-2.0 source-availability mechanism not finalized, `cargo-audit` not run, clean-Win11 runtime dependency check not done. Do not claim full license compliance.
11. **GitHub Actions** — both CI runs passed; `actions/checkout@v4`/`actions/setup-node@v4` emit Node 20 deprecation annotations (runner forces Node 24; no failure). Future CI may bump action versions; adding `cargo-deny`/`cargo-audit` steps remains M1/O-20.
12. **App data directory** — architecture targets `%APPDATA%\Lyrion`; default Tauri identifier `com.sorenlorn.lyrion` path is not overridden yet (M1 task).
13. **Rustup self-update** — failed after toolchain install (`unable to run updater`); rustup remains 1.29.3. Toolchain itself verified working; not retried.

---

## F. Next Stage Recommendations (M1 preparation only — not started automatically)

1. **GitHub/CI** — repository and CI are verified (runs `50626072597` and `50626533433` both success); optional M1: bump action versions to remove Node 20 deprecation annotation and add `cargo-deny`/`cargo-audit` CI steps.
2. **Opus candidate (O-31)** — do not add `symphonia-opus 0.1.3` to `Cargo.toml` until M2 POC passes; prepare POC per `M1_READINESS_REPORT.md` §Opus POC plan and `Folia-Research/benchmarks/fixtures/opus-poc/`. If POC fails, remove Opus or return to owner decision.
3. **`Unicode-3.0` exception (M0-D2)** — approved and configured separately in `deny.toml`/license scripts; M1/release must generate `THIRD_PARTY_NOTICES` with full copyright/license text and keep MPL source-availability plan.
4. **M1 implementation prep** — see `M1_READINESS_REPORT.md`: core domain/IPC DTO skeleton; DB migration 0001/14-table schema + unified `Db::open_*` PRAGMA; Local scan skeleton with Root-level scan state; app data directory/identifier alignment (`%APPDATA%\Lyrion` vs Tauri identifier).
5. **Add frontend test deps** (`vitest`, Testing Library, jsdom) when M1 tests are introduced.
6. **Add `.gitattributes`** (line-ending normalization) if desired to remove CRLF warnings; not required for M0.
7. **Runtime smoke check** — launch `target\debug\lyrion.exe` manually (or in M1) to confirm window/WebView2 rendering; M0 did not start the GUI.

## G. M0 Post-Decision Update (2026-12-20)

- **M0-D1 (Opus)**: V0.1 Ogg Opus retained; `symphonia-opus 0.1.3` registered as candidate only (MPL-2.0, pure Rust, Symphonia 0.6.1; source/dep-tree audited, isolated compile PASS); not added to `Cargo.toml`; M2 POC gate O-31. Isolated temp-project pre-POC on fixtures passed decode/error/120s/Seek checks with caveats: non-zero Seek lands 20 ms before target (engine must preroll-discard), trailing padding (2020 ms decoded vs ~2006.5 ms container) must be trimmed; record in `Folia-Research/architecture/audit/opus-poc-isolated-run.txt`. Not production/M2 verification.
- **M0-D2 (Unicode-3.0)**: approved as a separate license exception; not merged with MIT/Apache allowlist; configured in `deny.toml` exceptions and license scripts; full notices required; other unapproved licenses remain blocked.
- **Fixtures**: `Folia-Research/benchmarks/fixtures/opus-poc/` contains stereo/mono/long 120s/5.1 surround/corrupt-header/corrupt-truncated/empty `.opus` files generated with ffmpeg libopus; manifest in that directory. These are test fixtures, not production validation.
- **Docs synchronized in Folia-Research/architecture**: `OPEN_DECISIONS.md` (O-01/02/03/19 closed; O-20 updated; O-31 added), `ARCHITECTURE_DECISIONS.md` (M0-D1/D2/D3), `DEPENDENCY_LICENSE_AUDIT.md` (candidate, precheck and exception sections), `V0.1_SCOPE.md` (Opus candidate note), `THIRD_PARTY_NOTICES_PLAN.md`, `M0_DECISIONS_CHANGELOG.md`, `M1_READINESS_REPORT.md` (Lyrion repo root), `audit/opus-poc-isolated-run.txt`. `PERFORMANCE_TARGETS.md` unchanged (no measurement/target change).
