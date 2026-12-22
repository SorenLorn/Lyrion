// P1-3 CDP driver for the real Tauri WebView2 window (validation facility only).
// Usage: node cdp_driver.mjs <port> <validationUrl> <outDir> <screenshotDir>

import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";

const [portArg, validationUrl, outDir, screenshotDir] = process.argv.slice(2);
const port = Number(portArg || 9222);
if (!validationUrl || !outDir || !screenshotDir) {
  console.error("usage: node cdp_driver.mjs <port> <validationUrl> <outDir> <screenshotDir>");
  process.exit(2);
}
fs.mkdirSync(outDir, { recursive: true });
fs.mkdirSync(screenshotDir, { recursive: true });

const logLines = [];
function log(msg) {
  const line = `[${new Date().toISOString()}] ${msg}`;
  console.log(line);
  logLines.push(line);
  try {
    fs.writeFileSync(path.join(outDir, "cdp_driver.log"), logLines.join("\n") + "\n");
  } catch {}
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitForTarget(timeoutMs) {
  const t0 = Date.now();
  let lastLog = 0;
  while (Date.now() - t0 < timeoutMs) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/json/list`);
      if (res.ok) {
        const targets = await res.json();
        if (targets.length && Date.now() - lastLog > 5000) {
          log(`targets: ${targets.map((t) => `${t.type}:${t.url}`).join(" | ")}`);
          lastLog = Date.now();
        }
        const pages = targets.filter((t) => t.type === "page");
        const preferred =
          pages.find((t) => /localhost:5173|127\.0\.0\.1:5173|tauri:\/\//.test(t.url || "")) || pages[0];
        if (preferred && preferred.webSocketDebuggerUrl) {
          return { target: preferred, allTargets: targets };
        }
      }
    } catch {
      if (Date.now() - lastLog > 5000) {
        log(`waiting for CDP at 127.0.0.1:${port} ...`);
        lastLog = Date.now();
      }
    }
    await sleep(500);
  }
  throw new Error(`CDP target not available after ${timeoutMs}ms`);
}

function connect(wsUrl) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl);
    let nextId = 1;
    const pending = new Map();
    const eventCounts = {};
    let opened = false;
    ws.addEventListener("open", () => {
      opened = true;
      resolve({
        ws,
        eventCounts,
        send(method, params = {}) {
          return new Promise((res, rej) => {
            const id = nextId++;
            pending.set(id, { res, rej });
            ws.send(JSON.stringify({ id, method, params }));
          });
        },
      });
    });
    ws.addEventListener("error", (ev) => {
      if (!opened) reject(new Error(`WebSocket error: ${ev?.message || "unknown"}`));
    });
    ws.addEventListener("close", () => {
      for (const { rej } of pending.values()) rej(new Error("CDP websocket closed"));
      pending.clear();
    });
    ws.addEventListener("message", (ev) => {
      let msg;
      try {
        msg = JSON.parse(String(ev.data));
      } catch {
        return;
      }
      if (msg.id && pending.has(msg.id)) {
        const { res, rej } = pending.get(msg.id);
        pending.delete(msg.id);
        if (msg.error) rej(new Error(JSON.stringify(msg.error)));
        else res(msg.result);
      } else if (msg.method) {
        eventCounts[msg.method] = (eventCounts[msg.method] || 0) + 1;
      }
    });
  });
}

async function evalValue(cdp, expression, awaitPromise = false) {
  const res = await cdp.send("Runtime.evaluate", {
    expression,
    returnByValue: true,
    awaitPromise,
  });
  if (res.exceptionDetails) {
    throw new Error(`eval exception: ${JSON.stringify(res.exceptionDetails).slice(0, 500)}`);
  }
  return res.result?.value;
}

async function screenshot(cdp, name) {
  try {
    const res = await cdp.send("Page.captureScreenshot", { format: "png" });
    const file = path.join(screenshotDir, name);
    fs.writeFileSync(file, Buffer.from(res.data, "base64"));
    log(`screenshot saved: ${file}`);
    return file;
  } catch (e) {
    log(`screenshot failed (${name}): ${e?.message || e}`);
    return null;
  }
}

function lyrionProcessCount() {
  try {
    const out = execFileSync("tasklist.exe", ["/FI", "IMAGENAME eq lyrion.exe", "/NH", "/FO", "CSV"], {
      encoding: "utf8",
    });
    return out.toLowerCase().includes("lyrion.exe") ? 1 : 0;
  } catch {
    return 0;
  }
}

function closeMainWindowFallback() {
  try {
    execFileSync(
      "powershell.exe",
      [
        "-NoProfile",
        "-Command",
        "$p = Get-Process -Name lyrion -ErrorAction SilentlyContinue; if ($p) { $p | ForEach-Object { $_.CloseMainWindow() | Out-Null } }",
      ],
      { encoding: "utf8", timeout: 5000 },
    );
    return true;
  } catch {
    return false;
  }
}

const RESULT = {
  startedAt: new Date().toISOString(),
  port,
  validationUrl,
  phasesObserved: [],
  screenshots: [],
  interaction: { dispatched: false, clicks: 0, error: null },
  resultsSaved: false,
  close: null,
  error: null,
};

try {
  const { target, allTargets } = await waitForTarget(240000);
  log(`connected target: ${target.type} ${target.url} title=${target.title}`);
  fs.writeFileSync(path.join(outDir, "cdp_targets.json"), JSON.stringify(allTargets, null, 2));
  const cdp = await connect(target.webSocketDebuggerUrl);
  await cdp.send("Page.enable");
  await cdp.send("Runtime.enable");

  // 1) Production M1 shell startup evidence (before navigating to validation page).
  let startup = null;
  for (let i = 0; i < 80; i++) {
    try {
      startup = await evalValue(
        cdp,
        `(() => ({ ready: document.readyState, href: location.href, title: document.title, text: document.body ? document.body.innerText : "", hasTauriInternals: typeof window.__TAURI_INTERNALS__ !== "undefined" }))()`,
      );
      if (startup && startup.text && (startup.text.includes("后端已就绪") || startup.text.includes("后端初始化失败"))) {
        break;
      }
    } catch (e) {
      startup = { error: String(e?.message || e) };
    }
    await sleep(250);
  }
  fs.writeFileSync(path.join(outDir, "startup_page.json"), JSON.stringify(startup, null, 2));
  RESULT.screenshots.push(await screenshot(cdp, "01_startup_production_shell.png"));
  log(`startup page captured: ${JSON.stringify(startup).slice(0, 400)}`);

  // 2) Navigate to the P1-3 validation page served by Vite dev server.
  log(`navigating to ${validationUrl}`);
  await cdp.send("Page.navigate", { url: validationUrl });
  let pageReady = false;
  for (let i = 0; i < 150; i++) {
    try {
      const hasP13 = await evalValue(cdp, `typeof window.__P13 !== "undefined"`);
      if (hasP13 === true) {
        pageReady = true;
        break;
      }
    } catch {}
    await sleep(200);
  }
  if (!pageReady) throw new Error("validation page did not expose window.__P13");

  // 3) Poll until await_close / fatal; drive interaction; capture screenshots.
  const shotPhases = new Set([
    "baseline_idle",
    "playback_lifecycle",
    "track_ended_auto_advance",
    "error_missing_file",
    "error_corrupt_file",
    "stress_concurrent_reads",
    "stress_mass_queries",
    "stress_slow_set_queue",
    "stress_interaction",
  ]);
  const shotTaken = new Set();
  const t0 = Date.now();
  let interactionHandled = false;
  let closedTriggered = false;
  let lastStatusLog = 0;
  let lastPhase = "";

  while (Date.now() - t0 < 180000) {
    let st;
    try {
      st = await evalValue(
        cdp,
        `(() => { const p = window.__P13; if (!p) return null; return { phase: p.phase, controlState: p.controlState, done: p.done, error: p.error, buttonClicks: p.buttonClicks }; })()`,
      );
    } catch (e) {
      await sleep(150);
      continue;
    }
    if (!st) {
      await sleep(150);
      continue;
    }
    if (st.phase !== lastPhase) {
      lastPhase = st.phase;
      RESULT.phasesObserved.push({ phase: st.phase, at: Date.now() });
      log(`phase -> ${st.phase} (controlState=${st.controlState})`);
    }
    if (Date.now() - lastStatusLog > 3000) {
      log(`status: phase=${st.phase} controlState=${st.controlState} done=${st.done} clicks=${st.buttonClicks}`);
      lastStatusLog = Date.now();
    }
    if (st.error) {
      log(`page error: ${st.error}`);
    }

    if (shotPhases.has(st.phase) && !shotTaken.has(st.phase)) {
      shotTaken.add(st.phase);
      RESULT.screenshots.push(await screenshot(cdp, `${String(RESULT.screenshots.length + 1).padStart(2, "0")}_phase_${st.phase}.png`));
    }

    if (st.controlState === "await_interaction" && !interactionHandled) {
      interactionHandled = true;
      try {
        const rect = await evalValue(
          cdp,
          `(() => { const b = document.getElementById("p13-probe"); const r = b.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, w: r.width, h: r.height }; })()`,
        );
        log(`interaction button rect: ${JSON.stringify(rect)}`);
        const clickCount = 10;
        for (let n = 0; n < clickCount; n++) {
          await cdp.send("Input.dispatchMouseEvent", {
            type: "mousePressed",
            x: rect.x,
            y: rect.y,
            button: "left",
            clickCount: 1,
          });
          await cdp.send("Input.dispatchMouseEvent", {
            type: "mouseReleased",
            x: rect.x,
            y: rect.y,
            button: "left",
            clickCount: 1,
          });
          await sleep(60);
        }
        const clickResult = await evalValue(cdp, `window.__P13.finishInteraction(); "ok"`);
        RESULT.interaction = { dispatched: true, clicks: clickCount, finishResult: clickResult, error: null };
        RESULT.screenshots.push(await screenshot(cdp, "xx_interaction_probe.png"));
        log(`dispatched ${clickCount} real CDP mouse clicks; finishInteraction=${clickResult}`);
      } catch (e) {
        RESULT.interaction = { dispatched: false, clicks: 0, error: String(e?.message || e) };
        log(`interaction dispatch failed: ${RESULT.interaction.error}`);
        try {
          await evalValue(cdp, `window.__P13.finishInteraction(); "ok"`);
        } catch {}
      }
    }

    if (st.controlState === "await_close" && !closedTriggered) {
      closedTriggered = true;
      log("controlState=await_close; collecting results and closing window");
      try {
        const resultsJson = await evalValue(cdp, `JSON.stringify(window.__P13.buildResults())`);
        fs.writeFileSync(path.join(outDir, "page_results.json"), resultsJson);
        RESULT.resultsSaved = true;
        log(`page_results.json saved (${resultsJson.length} chars)`);
        RESULT.screenshots.push(await screenshot(cdp, "99_before_close_playing.png"));
      } catch (e) {
        log(`failed to collect results: ${e?.message || e}`);
        RESULT.error = `collect results: ${e?.message || e}`;
      }

      // Close window while playing via WM_CLOSE (equivalent to the user clicking
      // the window close button) and measure process exit time. JS
      // getCurrentWindow().close() is denied by the default capability ACL
      // (core:window:allow-close not granted), so the real window close path is
      // used instead.
      const pBefore = lyrionProcessCount();
      log(`lyrion.exe present before close: ${pBefore}`);
      const closeTriggeredAt = Date.now();
      const fallbackUsed = closeMainWindowFallback();
      log(`WM_CLOSE (CloseMainWindow) sent: ${fallbackUsed}`);
      let exited = false;
      let exitDetectedAt = null;
      const closeStart = Date.now();
      while (Date.now() - closeStart < 20000) {
        const count = lyrionProcessCount();
        if (count === 0) {
          exited = true;
          exitDetectedAt = Date.now();
          break;
        }
        await sleep(50);
      }
      RESULT.close = {
        method: "WM_CLOSE via Process.CloseMainWindow (user window close path)",
        closeTriggeredAt,
        closeTriggeredAtIso: new Date(closeTriggeredAt).toISOString(),
        exitDetectedAt,
        exitDetectedAtIso: exitDetectedAt ? new Date(exitDetectedAt).toISOString() : null,
        exitDurationMs: exitDetectedAt ? exitDetectedAt - closeTriggeredAt : null,
        exited,
        closeSent: fallbackUsed,
        lyrionProcessCountBeforeClose: pBefore,
      };
      log(`close result: ${JSON.stringify(RESULT.close)}`);
      break;
    }

    if (st.controlState === "fatal") {
      RESULT.error = `page fatal: ${st.error}`;
      try {
        const resultsJson = await evalValue(cdp, `JSON.stringify(window.__P13.buildResults())`);
        fs.writeFileSync(path.join(outDir, "page_results_fatal.json"), resultsJson);
      } catch {}
      log(`fatal page state: ${st.error}`);
      break;
    }
    await sleep(120);
  }

  if (!closedTriggered && !RESULT.error) {
    RESULT.error = "timeout waiting for await_close";
    try {
      const resultsJson = await evalValue(cdp, `JSON.stringify(window.__P13.buildResults())`);
      fs.writeFileSync(path.join(outDir, "page_results_timeout.json"), resultsJson);
      RESULT.screenshots.push(await screenshot(cdp, "zz_timeout.png"));
    } catch {}
  }
  RESULT.finishedAt = new Date().toISOString();
  fs.writeFileSync(path.join(outDir, "driver_result.json"), JSON.stringify(RESULT, null, 2));
  log(`driver finished; error=${RESULT.error}`);
  process.exit(RESULT.error ? 1 : 0);
} catch (e) {
  RESULT.error = String(e?.stack || e);
  RESULT.finishedAt = new Date().toISOString();
  fs.writeFileSync(path.join(outDir, "driver_result.json"), JSON.stringify(RESULT, null, 2));
  log(`driver fatal: ${RESULT.error}`);
  process.exit(1);
}
