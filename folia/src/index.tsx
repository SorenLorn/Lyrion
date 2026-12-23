import { Buffer } from 'buffer';
import { installLyrionFoliaBridge } from '../../src/adapters/lyrion/foliaBoot';
import { installLyrionPlaybackRuntime } from './services/lyrionPlaybackRuntime';
import { installLyrionLibraryRuntime } from './services/lyrionLibraryRuntime';
import { installGlobalVisualizerFrameRateLimiter } from './utils/frameRateLimiter';
import { installConsoleLogCapture } from './utils/consoleLogBuffer';
import { installDebugModule } from './services/debug/debugModule';
import { installMemorySampleFeed } from './services/debug/memorySamples';
import { isPerfCheckSurface } from './utils/appSurface';
// import { installCoverSizeAudit } from './services/debug/coverSizeSamples';
// @ts-ignore
globalThis.Buffer = Buffer;
// F1-B: install the Lyrion Tauri adapter/facade only inside a Tauri webview.
// In the plain static browser build this is a no-op.
const lyrionFoliaBridge = installLyrionFoliaBridge();
if (lyrionFoliaBridge) {
    // F3: drive Folia's playback view model and transport commands from the
    // Lyrion Rust player adapter instead of the browser <audio>/Web Audio path.
    installLyrionPlaybackRuntime(lyrionFoliaBridge);
    // F4-A: feed Folia's original local-library UI from the Lyrion library
    // adapter (Rust / SQLite authority) instead of Dexie's local_music table.
    installLyrionLibraryRuntime(lyrionFoliaBridge);
}
// First, so the debug overlay's console tab has the startup lines too - they are where a failure
// to reach a library or restore a session shows up.
installConsoleLogCapture();
// Right after it, so the startup lines reach the runtime log file too and not only the in-memory
// buffer. Both no-op off Electron. See services/debug/debugModule.ts.
// Not in the performance check's window: the log pipe is the first-party windows' (the main process
// refuses it there), and the check writes its result through its own channel (electron/perfCheck.cjs).
if (!isPerfCheckSurface) {
    installDebugModule();
    installMemorySampleFeed();
}
// Cover size audit, left wired but switched off: it answered whether the provider CDNs honour the
// size in a cover URL - they do - and that is not a question worth re-asking every session. The
// collector and its panel are still in the tree, and `?probe=coverSizeAudit` still reaches them.
// To bring the tab back, uncomment this line and the four sites in DevDebugOverlay.tsx. It was dev
// only even then: a packaged build has nothing to do with the answer, so it should not pay the
// observer or the rows it retains.
// if (import.meta.env.DEV) installCoverSizeAudit();
installGlobalVisualizerFrameRateLimiter();

void import('./bootstrap');
// window.__foliaDev and the ?skipStartup / ?mockSong launch flags (src/dev/devLaunchFlags.ts).
if (import.meta.env.DEV) void import('./dev/devTools');
