# Folia frontend third-party notices (F1-A)

This file records the third-party components and licenses relevant to the
vendored Folia frontend in `folia/`. It is not a replacement for the upstream
license files; keep `folia/LICENSE` and all upstream copyright headers.

## Folia upstream

- Folia Major 0.8.4, commit `20381e2ad5faa65f5effd6419c918ab10c8d1761`
- License: GNU Affero General Public License v3.0 (`AGPL-3.0`)
- Copyright: `chthollyphile` and Folia contributors (see upstream `LICENSE`,
  `package.json`, `CONTRIBUTORS.md`, and source headers such as
  `src/components/visualizer/hanabi/mg/*.ts`).
- Source: https://github.com/chthollyphile/folia-major

## Direct npm dependencies added for the Folia frontend

License values below are taken from Folia's `package-lock.json`
(lockfileVersion 3) / package metadata. Exact resolved versions are recorded in
the Lyrion root `package-lock.json` after installation.

| Package | Declared range | License | Notes |
| --- | --- | --- | --- |
| `@applemusic-like-lyrics/ttml` | `^1.0.1` | **AGPL-3.0-only** | TTML lyric parsing (`src/utils/lyrics/parserCore.ts`) |
| `@chenglou/pretext` | `^0.0.9` | MIT | Text layout |
| `@paper-design/shaders-react` | `^0.0.80` | Apache-2.0 | Shader backgrounds |
| `@react-three/fiber` | `^9.8.1` | MIT | Diorama visualizer |
| `@xmldom/xmldom` | `^0.9.12` | MIT | XML parsing for TTML |
| `animejs` | `^4.5.0` | MIT | Animation |
| `blueimp-md5` | `^2.19.0` | MIT | Hashing |
| `budoux` | `^0.9.3` | Apache-2.0 | Line breaking |
| `buffer` | `^6.0.3` | MIT | Buffer polyfill |
| `dexie` | `^4.4.6` | Apache-2.0 | IndexedDB wrapper (legacy local data layer; not an authority in Lyrion) |
| `fflate` | `^0.8.3` | MIT | Compression |
| `file-type` | `^21.3.4` | MIT | File type detection |
| `framer-motion` | `^13.4.3` | MIT | Animation |
| `i18next` | `^26.4.2` | MIT | i18n |
| `lucide-react` | `^1.48.0` | ISC | Icons |
| `music-metadata` | `^13.3.0` | MIT | Metadata/embedded lyrics parsing in worker |
| `opencc-js` | `^1.4.2` | MIT AND Apache-2.0 | Traditional/Simplified conversion |
| `pixi.js` | `^8.21.0` | MIT | Visualizer rendering |
| `react-colorful` | `^5.8.1` | MIT | Color picker |
| `react-i18next` | `^17.0.15` | MIT | i18n React bindings |
| `react-window` | `^2.3.3` | MIT | Virtualized lists |
| `three` | `^0.185.1` | MIT | 3D visualizer |
| `twgl.js` | `^7.0.0` | MIT | WebGL helpers |
| `wanakana` | `^5.3.1` | MIT | Kana conversion |
| `zustand` | `^5.0.15` | MIT | Store |

Build-only additions: `@tailwindcss/postcss`, `tailwindcss`, `postcss`,
`autoprefixer` (MIT), `pinyin-pro` (MIT), `@types/blueimp-md5`,
`@types/three`, `@webgpu/types` (type packages).

## Upstream assets and third-party code included in `folia/`

- Font license texts: `public/licenses/tune/ark-pixel-OFL.txt`,
  `boutique-bitmap-9x9-OFL.txt`, `fusion-pixel-OFL.txt`, `galmuri-OFL.txt`
  (SIL Open Font License texts, preserved).
- F1-C.1 vendored web fonts (replacing the upstream runtime CDN reference):
  - `public/fonts/noto-serif-sc-chinese-simplified-400-normal.woff2`
  - `public/fonts/noto-serif-sc-chinese-simplified-500-normal.woff2`
  - `public/fonts/noto-serif-sc-LICENSE.txt`
  Source: the exact URLs the upstream `src/index.css` referenced,
  `@fontsource/noto-serif-sc@5.2.9` (`chinese-simplified` subset, 400/500),
  distributed via `cdn.jsdmirror.cn`. License: SIL Open Font License 1.1
  (Google Inc.), text kept in `public/fonts/noto-serif-sc-LICENSE.txt`.
  No other weights/subsets are vendored because Folia only declares 400/500.
  SHA-256:
  `7dd5aea2df4644e916c2eb558bc8ed6ad6d8925c2c8e251fe68f7206da211696` (400),
  `9d33cebe088055160f26452f32e80c7dfce67c160310fdbd8a1b16e547e0811e` (500).
- `src/components/visualizer/backgrounds/nomand/ascii/livingAscii.LICENSE.txt`
  (MIT, Copyright (c) 2026 Yusen) and related source comments in
  `asciiGlyphAtlas.ts`, `asciiImageMaps.ts`, `asciiShaders.ts`.
- `src/components/visualizer/nebbia/nebbiaRaindrop.LICENSE.txt` (MIT,
  raindrop-fx).
- `src/components/app/overlays/now-playing-toast/pulsingBorderProgressShader.ts`
  header notes Paper shaders (Apache-2.0).
- `mods/folium.d.ts` type declarations from upstream.
- `sources/` built-in source modules may include their own license/notice files;
  they are copied as part of the upstream subset and retain their original
  headers.

## Build-time generated/optional data

- `dev/nebbia/nebbiaStrokesPlugin.mjs` may download AnimCJK graphics data and
  emits `licenses/nebbia-strokes/*` (Arphic Public License) when network is
  available. If unavailable, the plugin warns and the runtime falls back to
  font strokes; no third-party data is embedded in the repository by F1-A.
- `dev/icuFolia/jieba/LICENSE` is retained in `folia/dev/icuFolia/jieba/`.

## Compliance status in F1-A

- `folia/LICENSE` is retained; Folia is **not** relicensed as MIT.
- Lyrion's root `LICENSE` / `package.json` license field are not changed in F1-A.
- Lyrion's license gate (`scripts/check-licenses.mjs`) still denies AGPL by
  default. A minimal auditable registration entry for the exact AGPL package(s)
  required by the Folia frontend is required before `npm run license:check` can
  pass; see `docs/F1A_FOLIA_FRONTEND_IMPORT_REPORT.md` for the proposed/recorded
  approach.
