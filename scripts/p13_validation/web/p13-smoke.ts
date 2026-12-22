// P1-3 real Tauri desktop validation page (not part of the product).
// Runs inside the real Tauri WebView2 window via Vite dev server and uses the
// real frontend IPC boundary (src/lib/ipc.ts) to drive PlayerService commands.

import { ipc } from "/src/lib/ipc";
import { getCurrentWindow } from "@tauri-apps/api/window";

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
const r2 = (v: number) => Math.round(v * 100) / 100;
const r3 = (v: number) => Math.round(v * 1000) / 1000;

function percentile(sorted: number[], p: number): number {
  const idx = Math.min(sorted.length - 1, Math.max(0, Math.ceil((p / 100) * sorted.length) - 1));
  return sorted[idx];
}

function stats(values: number[]) {
  if (!values.length) {
    return { count: 0, min: null, max: null, mean: null, p50: null, p95: null, p99: null };
  }
  const s = [...values].sort((a, b) => a - b);
  const sum = s.reduce((a, b) => a + b, 0);
  return {
    count: s.length,
    min: r3(s[0]),
    max: r3(s[s.length - 1]),
    mean: r3(sum / s.length),
    p50: r3(percentile(s, 50)),
    p95: r3(percentile(s, 95)),
    p99: r3(percentile(s, 99)),
  };
}

function thresholdCounts(values: number[], thresholds: number[]) {
  const out: Record<string, number> = {};
  for (const th of thresholds) out[`>${th}ms`] = values.filter((v) => v > th).length;
  return out;
}

const results: any = {
  meta: {
    startedAt: new Date().toISOString(),
    pageUrl: location.href,
    userAgent: navigator.userAgent,
    hardwareConcurrency: navigator.hardwareConcurrency,
    devicePixelRatio: window.devicePixelRatio,
    viewport: { width: window.innerWidth, height: window.innerHeight },
    screen: { width: screen.width, height: screen.height },
  },
  environment: {} as any,
  tests: {} as any,
  events: [] as any[],
  ipcSamples: [] as any[],
  errorCalls: [] as any[],
  checks: [] as any[],
  issues: [] as any[],
  heartbeat: {
    raw: {
      rafByPhase: {} as Record<string, number[]>,
      timerByPhase: {} as Record<string, number[]>,
      phaseWindows: [] as any[],
      longRaf: [] as any[],
    },
    summary: {} as any,
  },
  interaction: { clicks: [] as any[] },
};

let currentPhase = "boot";
let phaseStart = performance.now();
let heartbeatActive = true;
let seq = 0;
const events = results.events;

const api: any = {
  phase: "boot",
  controlState: "starting",
  done: false,
  error: null,
  interactionDone: false,
  buttonClicks: 0,
  finishInteraction() {
    api.interactionDone = true;
  },
  closeWindow() {
    return getCurrentWindow().close();
  },
  buildResults() {
    return buildResults();
  },
};
(window as any).__P13 = api;

const elStatus = document.getElementById("p13-status");
const elSummary = document.getElementById("p13-summary");
const elClickCount = document.getElementById("p13-click-count");

function updateDom() {
  if (elClickCount) elClickCount.textContent = String(api.buttonClicks);
  if (!elStatus || !elSummary) return;
  const passed = results.checks.filter((c: any) => c.pass).length;
  elStatus.textContent = `phase=${currentPhase} control=${api.controlState} checks=${passed}/${results.checks.length} events=${events.length} ipc=${results.ipcSamples.length} clicks=${api.buttonClicks}`;
  if (api.controlState !== "await_close") {
    elSummary.textContent = JSON.stringify(
      {
        phase: currentPhase,
        controlState: api.controlState,
        error: api.error,
        checks: results.checks,
        lastEvents: events.slice(-4).map((e) => ({
          name: e.name,
          key: e.payload?.status ?? e.payload?.code ?? e.payload?.trackId,
          epoch: e.payload?.epoch,
          requestId: e.payload?.requestId,
        })),
      },
      null,
      2,
    );
  }
}

function setPhase(name: string) {
  const now = performance.now();
  results.heartbeat.raw.phaseWindows.push({
    phase: currentPhase,
    startT: r3(phaseStart),
    endT: r3(now),
    durationMs: r3(now - phaseStart),
    endWall: Date.now(),
  });
  currentPhase = name;
  phaseStart = now;
  api.phase = name;
  updateDom();
}

// ---------- heartbeat: rAF + 20 ms timer ----------
let lastRaf = performance.now();
function rafTick() {
  const now = performance.now();
  const dt = now - lastRaf;
  lastRaf = now;
  if (heartbeatActive && dt > 0 && dt < 10000) {
    const arr = (results.heartbeat.raw.rafByPhase[currentPhase] ||= []) as number[];
    arr.push(r2(dt));
    if (dt > 50) {
      results.heartbeat.raw.longRaf.push({ phase: currentPhase, t: r2(now), dt: r2(dt) });
    }
  }
  requestAnimationFrame(rafTick);
}
requestAnimationFrame(rafTick);

let lastTimer = performance.now();
setInterval(() => {
  const now = performance.now();
  const dt = now - lastTimer;
  lastTimer = now;
  if (heartbeatActive && dt > 0 && dt < 10000) {
    const arr = (results.heartbeat.raw.timerByPhase[currentPhase] ||= []) as number[];
    arr.push(r2(dt));
  }
}, 20);

function heartbeatFor(phase: string) {
  const raw = results.heartbeat.raw;
  const raf = (raw.rafByPhase[phase] || []) as number[];
  const timer = (raw.timerByPhase[phase] || []) as number[];
  const dropped = timer.reduce((acc, dt) => acc + Math.max(0, Math.round(dt / 20) - 1), 0);
  return {
    raf: { ...stats(raf), threshold: thresholdCounts(raf, [50, 100, 200]) },
    timer: {
      ...stats(timer),
      threshold: thresholdCounts(timer, [40, 100, 200]),
      droppedTicks: dropped,
    },
  };
}

function finalizeSummary() {
  const phaseNames = results.heartbeat.raw.phaseWindows.map((w: any) => w.phase);
  const hbPhases: any = {};
  for (const p of phaseNames) hbPhases[p] = heartbeatFor(p);
  const allRaf: number[] = [];
  const allTimer: number[] = [];
  for (const arr of Object.values(results.heartbeat.raw.rafByPhase) as number[][]) allRaf.push(...arr);
  for (const arr of Object.values(results.heartbeat.raw.timerByPhase) as number[][]) allTimer.push(...arr);
  const heartbeatSummary = {
    phases: hbPhases,
    phaseWindows: results.heartbeat.raw.phaseWindows,
    overall: {
      raf: { ...stats(allRaf), threshold: thresholdCounts(allRaf, [50, 100, 200]) },
      timer: {
        ...stats(allTimer),
        threshold: thresholdCounts(allTimer, [40, 100, 200]),
        droppedTicks: allTimer.reduce((acc, dt) => acc + Math.max(0, Math.round(dt / 20) - 1), 0),
      },
    },
  };
  const ipcByPhase: any = {};
  const phaseNamesIpc = Array.from(new Set(results.ipcSamples.map((s: any) => s.phase)));
  for (const p of phaseNamesIpc) {
    const samples = results.ipcSamples.filter((s: any) => s.phase === p);
    const all = samples.map((s: any) => s.durationMs);
    const ok = samples.filter((s: any) => s.ok).map((s: any) => s.durationMs);
    const bad = samples.filter((s: any) => !s.ok).map((s: any) => s.durationMs);
    ipcByPhase[p] = {
      count: samples.length,
      ok: samples.filter((s: any) => s.ok).length,
      failed: samples.filter((s: any) => !s.ok).length,
      timeouts: samples.filter((s: any) => !s.ok && s.error?.code === "P13_TIMEOUT").length,
      latencyMs: stats(all),
      okLatencyMs: stats(ok),
      failedLatencyMs: stats(bad),
    };
  }
  return { heartbeat: heartbeatSummary, ipcByPhase };
}

function buildResults() {
  results.meta.finishedAt = new Date().toISOString();
  results.summary = finalizeSummary();
  return results;
}

// ---------- IPC and event helpers ----------
async function call<T = any>(
  label: string,
  fn: () => Promise<T>,
  timeoutMs = 10000,
): Promise<{ ok: boolean; value?: T; error?: any; label: string; phase: string; tStart: number; tEnd: number; durationMs: number }> {
  const tStart = performance.now();
  const phase = currentPhase;
  let ok = false;
  let value: T | undefined;
  let error: any = null;
  let timedOut = false;
  try {
    let timer: any;
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        timedOut = true;
        reject({ code: "P13_TIMEOUT", message: `timeout after ${timeoutMs}ms`, retryable: false });
      }, timeoutMs);
    });
    try {
      value = await Promise.race([fn(), timeout]);
      ok = true;
    } finally {
      clearTimeout(timer);
    }
  } catch (e: any) {
    error = {
      code: e?.code ?? "UNKNOWN",
      message: String(e?.message ?? e),
      retryable: !!e?.retryable,
    };
    if (timedOut) error.code = "P13_TIMEOUT";
  }
  const tEnd = performance.now();
  const rec = {
    label,
    phase,
    tStart: r3(tStart),
    tEnd: r3(tEnd),
    durationMs: r3(tEnd - tStart),
    ok,
    error,
  };
  results.ipcSamples.push(rec);
  if (!ok) results.errorCalls.push(rec);
  return { ...rec, value };
}

function pushEvent(name: string, payload: any) {
  events.push({
    seq: ++seq,
    name,
    tPerf: r3(performance.now()),
    tUnix: Date.now(),
    phase: currentPhase,
    payload,
  });
  updateDom();
}

async function subscribe() {
  return await ipc.subscribePlayerEvents({
    state: (p) => pushEvent("player:state", p),
    progress: (p) => pushEvent("player:progress", p),
    trackEnded: (p) => pushEvent("player:track-ended", p),
    error: (p) => pushEvent("player:error", p),
    device: (p) => pushEvent("player:device", p),
    underrun: (p) => pushEvent("player:underrun", p),
  });
}

async function waitEvent(name: string, pred: (p: any) => boolean, afterSeq: number, timeoutMs = 10000) {
  const t0 = performance.now();
  while (performance.now() - t0 < timeoutMs) {
    const found = events.find((e) => e.seq > afterSeq && e.name === name && pred(e.payload));
    if (found) return { ok: true, event: found };
    await sleep(25);
  }
  return { ok: false, event: null as any };
}

function check(id: string, pass: boolean, detail: any) {
  results.checks.push({ id, pass: !!pass, detail });
  updateDom();
}

async function runPool<T>(tasks: Array<() => Promise<T>>, concurrency: number): Promise<T[]> {
  const out: T[] = new Array(tasks.length);
  let next = 0;
  async function worker() {
    while (true) {
      const idx = next++;
      if (idx >= tasks.length) return;
      out[idx] = await tasks[idx]();
    }
  }
  await Promise.all(Array.from({ length: Math.min(concurrency, tasks.length) }, () => worker()));
  return out;
}

async function phase(name: string, fn: () => Promise<void>) {
  setPhase(name);
  const t0 = performance.now();
  try {
    await fn();
    results.tests[name] = { ...(results.tests[name] || {}), ok: true, wallMs: r3(performance.now() - t0) };
  } catch (e: any) {
    const msg = String(e?.stack || e);
    results.tests[name] = { ...(results.tests[name] || {}), ok: false, error: msg, wallMs: r3(performance.now() - t0) };
    results.issues.push({ phase: name, error: msg });
  }
  updateDom();
}

// Interaction probe button (real input is dispatched via CDP by the driver).
const probeBtn = document.getElementById("p13-probe") as HTMLButtonElement | null;
if (probeBtn) {
  for (const type of ["pointerdown", "click"]) {
    probeBtn.addEventListener(type, (ev: Event) => {
      const now = performance.now();
      const ts = (ev as any).timeStamp;
      results.interaction.clicks.push({
        type,
        t: r3(now),
        timeStamp: r3(ts),
        delayMs: r3(now - ts),
        phase: currentPhase,
      });
      if (type === "click") {
        api.buttonClicks += 1;
      }
      updateDom();
    });
  }
}

// ---------- validation suite ----------
async function runSuite() {
  await sleep(400);

  // boot / environment
  let unsubscribe: any = null;
  await phase("boot", async () => {
    unsubscribe = await subscribe();
    const bootstrap = await call("app_bootstrap", () => ipc.appBootstrap(), 20000);
    const devices = await call("player_list_output_devices", () => ipc.playerListOutputDevices(), 10000);
    const diagnostics = await call("diagnostics_get", () => ipc.diagnosticsGet(), 10000);
    const settings = await call("settings_get", () => ipc.settingsGet(), 10000);
    results.environment = {
      bootstrap: bootstrap.value ?? null,
      bootstrapError: bootstrap.error,
      devices: devices.value ?? null,
      devicesError: devices.error,
      diagnostics: diagnostics.value ?? null,
      diagnosticsError: diagnostics.error,
      settings: settings.value ?? null,
      settingsError: settings.error,
    };
    results.tests.boot = { bootstrapOk: bootstrap.ok, devicesOk: devices.ok, diagnosticsOk: diagnostics.ok, settingsOk: settings.ok };
    check("startup.bootstrap", bootstrap.ok && bootstrap.value?.apiVersion === 1, { apiVersion: bootstrap.value?.apiVersion, app: bootstrap.value?.app });
    check("startup.output_devices", devices.ok, devices.value ?? devices.error);
  });

  // baseline heartbeat (idle, no IPC)
  await phase("baseline_idle", async () => {
    await sleep(3000);
  });

  // P1-3-C: Load -> Play -> Pause -> Resume, Seek, Volume/Mute
  await phase("playback_lifecycle", async () => {
    const t: any = { steps: {} };
    results.tests.playback_lifecycle = t;

    const seq0 = seq;
    const setq = await call("set_queue_long", () => ipc.playerSetQueue(["p13-long", "p13-short-a"], { type: "album", id: "p13" }, 0, true), 15000);
    t.steps.set_queue = {
      ok: setq.ok,
      error: setq.error,
      playbackStatus: setq.value?.playback?.status,
      trackId: setq.value?.playback?.trackId,
      queueLen: setq.value?.queue?.items?.length,
      currentIndex: setq.value?.queue?.currentIndex,
    };
    check("playback.set_queue", setq.ok && setq.value?.queue?.items?.length === 2, t.steps.set_queue);

    const playEv = await waitEvent("player:state", (p) => p.trackId === "p13-long" && p.status === "playing", seq0, 8000);
    t.steps.wait_playing = playEv.ok ? { epoch: playEv.event.payload.epoch, requestId: playEv.event.payload.requestId, revision: playEv.event.payload.revision } : null;
    check("playback.playing", playEv.ok, t.steps.wait_playing);

    const progEv = await waitEvent("player:progress", (p) => p.trackId === "p13-long", seq0, 4000);
    t.steps.first_progress = progEv.ok ? progEv.event.payload : null;
    check("playback.progress", progEv.ok, t.steps.first_progress);

    const seqPause = seq;
    const pauseCall = await call("player_pause", () => ipc.playerPause(), 8000);
    const pauseEv = await waitEvent("player:state", (p) => p.status === "paused", seqPause, 5000);
    t.steps.pause = { callOk: pauseCall.ok, status: pauseCall.value?.status, event: pauseEv.ok ? pauseEv.event.payload : null };
    check("playback.pause", pauseCall.ok && pauseEv.ok, { status: pauseCall.value?.status ?? null });
    await sleep(350);
    const progBefore = events.filter((e) => e.name === "player:progress").length;
    await sleep(1300);
    const progAfter = events.filter((e) => e.name === "player:progress").length;
    t.steps.pause_progress_stopped = { before: progBefore, after: progAfter };
    check("playback.pause_progress_stopped", progAfter === progBefore, t.steps.pause_progress_stopped);

    const seqResume = seq;
    const playCall = await call("player_play_resume", () => ipc.playerPlay(), 8000);
    const playEv2 = await waitEvent("player:state", (p) => p.status === "playing", seqResume, 5000);
    const progResume = await waitEvent("player:progress", (p) => p.trackId === "p13-long", seqResume, 4000);
    t.steps.resume = { callOk: playCall.ok, status: playCall.value?.status, stateEvent: playEv2.ok, progressEvent: progResume.ok };
    check("playback.resume", playCall.ok && playEv2.ok && progResume.ok, { status: playCall.value?.status ?? null });

    const seqSeek = seq;
    const seekCall = await call("player_seek_5000", () => ipc.playerSeek(5000), 8000);
    const seekPlaying = await waitEvent("player:state", (p) => p.status === "playing", seqSeek, 6000);
    await sleep(300);
    const afterSeek = await call("get_state_after_seek", () => ipc.playerGetState(), 8000);
    t.steps.seek = {
      callOk: seekCall.ok,
      returned: seekCall.value,
      playingEvent: seekPlaying.ok ? seekPlaying.event.payload : null,
      stateAfter: afterSeek.value?.playback ?? null,
    };
    check("playback.seek", seekCall.ok && !!seekCall.value && Math.abs((seekCall.value.positionMs ?? -1) - 5000) <= 500, {
      returnedPositionMs: seekCall.value?.positionMs,
      returnedStatus: seekCall.value?.status,
      stateAfterPositionMs: afterSeek.value?.playback?.positionMs,
    });

    const seqRapid = seq;
    const s1 = await call("player_seek_2000", () => ipc.playerSeek(2000), 8000);
    const s2 = await call("player_seek_10000", () => ipc.playerSeek(10000), 8000);
    const rapidPlaying = await waitEvent("player:state", (p) => p.status === "playing" && p.requestId === s2.value?.requestId, seqRapid, 6000);
    t.steps.rapid_seek = {
      s1: s1.ok ? { epoch: s1.value.epoch, requestId: s1.value.requestId, positionMs: s1.value.positionMs } : null,
      s2: s2.ok ? { epoch: s2.value.epoch, requestId: s2.value.requestId, positionMs: s2.value.positionMs } : null,
      finalPlayingEvent: rapidPlaying.ok ? rapidPlaying.event.payload : null,
    };
    check("playback.rapid_seek", s1.ok && s2.ok && rapidPlaying.ok, { s1RequestId: s1.value?.requestId, s2RequestId: s2.value?.requestId });

    const vol = await call("player_set_volume_0.35", () => ipc.playerSetVolume(0.35), 8000);
    const set1 = await call("settings_get_after_volume", () => ipc.settingsGet(), 8000);
    const mute = await call("player_set_muted_true", () => ipc.playerSetMuted(true), 8000);
    const set2 = await call("settings_get_after_mute", () => ipc.settingsGet(), 8000);
    const unmute = await call("player_set_muted_false", () => ipc.playerSetMuted(false), 8000);
    const volRestore = await call("player_set_volume_0.5", () => ipc.playerSetVolume(0.5), 8000);
    t.steps.volume_mute = {
      volume: { ok: vol.ok, returned: vol.value?.volume, settings: set1.value?.audio },
      mute: { ok: mute.ok, returned: mute.value?.muted, settings: set2.value?.audio },
      unmuteOk: unmute.ok,
      restoreVolumeOk: volRestore.ok,
    };
    check("playback.volume_persist", vol.ok && Math.abs((vol.value?.volume ?? -1) - 0.35) < 0.01 && set1.ok && Math.abs((set1.value?.audio?.volume ?? -1) - 0.35) < 0.01, t.steps.volume_mute.volume);
    check("playback.mute_persist", mute.ok && mute.value?.muted === true && set2.ok && set2.value?.audio?.muted === true, t.steps.volume_mute.mute);
  });

  // P1-3-C: TrackEnded auto advance
  await phase("track_ended_auto_advance", async () => {
    const t: any = { steps: {} };
    results.tests.track_ended_auto_advance = t;
    const seq0 = seq;
    const setq = await call("set_queue_shorts", () => ipc.playerSetQueue(["p13-short-a", "p13-short-b", "p13-short-c"], { type: "album", id: "p13-short" }, 0, true), 15000);
    const startPlaying = await waitEvent("player:state", (p) => p.trackId === "p13-short-a" && p.status === "playing", seq0, 6000);
    t.steps.start = { setQueueOk: setq.ok, startPlaying: startPlaying.ok ? startPlaying.event.payload : null };
    check("track_ended.start_short_a", setq.ok && startPlaying.ok, t.steps.start);

    const ended = await waitEvent("player:track-ended", (p) => p.trackId === "p13-short-a", seq0, 10000);
    t.steps.ended_a = ended.ok ? ended.event : null;
    check("track_ended.event_a", ended.ok, ended.ok ? ended.event.payload : null);

    const advanced = await waitEvent("player:state", (p) => p.trackId === "p13-short-b" && p.status === "playing", seq0, 10000);
    t.steps.advanced_b = advanced.ok ? advanced.event : null;
    check("track_ended.auto_advance_b", advanced.ok, advanced.ok ? advanced.event.payload : null);

    const q = await call("get_queue_after_advance", () => ipc.playerGetQueue(), 8000);
    t.steps.queue = q.value ? { len: q.value.items.length, currentIndex: q.value.currentIndex } : null;
    check("track_ended.current_index", q.ok && q.value?.currentIndex === 1, t.steps.queue);

    const stop = await call("player_stop_after_advance", () => ipc.playerStop(), 8000);
    t.steps.stopOk = stop.ok;
  });

  // P1-3-C: error states
  await phase("error_missing_file", async () => {
    const t: any = {};
    results.tests.error_missing_file = t;
    const seq0 = seq;
    const load = await call("player_load_missing", () => ipc.playerLoad("p13-missing", 0, true), 8000);
    t.load = { ok: load.ok, error: load.error, valueStatus: load.value?.status, trackId: load.value?.trackId };
    check("error.missing_command_err", !load.ok && load.error?.code === "AUDIO_SOURCE_NOT_FOUND", load.error);
    const errEv = await waitEvent("player:error", (p) => p.trackId === "p13-missing", seq0, 6000);
    t.error_event = errEv.ok ? errEv.event : null;
    check("error.missing_event", errEv.ok, errEv.ok ? errEv.event.payload : null);
    const st = await call("get_state_after_missing", () => ipc.playerGetState(), 8000);
    t.state = st.value?.playback
      ? {
          status: st.value.playback.status,
          trackId: st.value.playback.trackId,
          error: st.value.playback.error,
          epoch: st.value.playback.epoch,
          revision: st.value.playback.revision,
          errorRevision: st.value.playback.errorRevision,
        }
      : null;
    check("error.missing_state", st.ok && st.value?.playback?.status === "error" && st.value?.playback?.trackId === "p13-missing" && !!st.value?.playback?.error, t.state);
    const q = await call("get_queue_after_missing", () => ipc.playerGetQueue(), 8000);
    t.queueReadable = q.ok;
  });

  await phase("error_corrupt_file", async () => {
    const t: any = {};
    results.tests.error_corrupt_file = t;
    const seq0 = seq;
    const load = await call("player_load_corrupt", () => ipc.playerLoad("p13-corrupt", 0, true), 8000);
    t.load = { ok: load.ok, error: load.error, valueStatus: load.value?.status, trackId: load.value?.trackId };
    const errEv = await waitEvent("player:error", (p) => p.trackId === "p13-corrupt", seq0, 8000);
    t.error_event = errEv.ok ? errEv.event : null;
    check("error.corrupt_event", errEv.ok, errEv.ok ? errEv.event.payload : null);

    const errStateEv = await waitEvent("player:state", (p) => p.trackId === "p13-corrupt" && p.status === "error", seq0, 6000);
    const st = await call("get_state_after_corrupt", () => ipc.playerGetState(), 8000);
    t.errorStateEvent = errStateEv.ok ? errStateEv.event.payload : null;
    t.state = st.value?.playback
      ? {
          status: st.value.playback.status,
          trackId: st.value.playback.trackId,
          error: st.value.playback.error,
          epoch: st.value.playback.epoch,
          revision: st.value.playback.revision,
          errorRevision: st.value.playback.errorRevision,
        }
      : null;
    check("error.corrupt_state", st.ok && st.value?.playback?.status === "error" && st.value?.playback?.trackId === "p13-corrupt" && !!st.value?.playback?.error, t.state);
    const q = await call("get_queue_after_corrupt", () => ipc.playerGetQueue(), 8000);
    t.queueReadable = q.ok;
  });

  await phase("playback_recovery", async () => {
    const seq0 = seq;
    const load = await call("player_load_long_recovery", () => ipc.playerLoad("p13-long", 0, true), 8000);
    const playing = await waitEvent("player:state", (p) => p.trackId === "p13-long" && p.status === "playing", seq0, 8000);
    results.tests.playback_recovery = {
      loadOk: load.ok,
      returnedStatus: load.value?.status,
      error: load.error,
      playingEvent: playing.ok ? playing.event.payload : null,
    };
    check("recovery.playing_again", load.ok && playing.ok && !load.value?.error, results.tests.playback_recovery);
  });

  // Final gate closure (§8.4.3 / §8.4.6): IPC coverage for the previously
  // omitted repeat/shuffle/previous/list commands plus real Tauri listen ->
  // unlisten verification.
  await phase("ipc_command_coverage", async () => {
    const t: any = { steps: {} };
    results.tests.ipc_command_coverage = t;

    const roots = await call("coverage.library_list_roots", () => ipc.libraryListRoots(), 8000);
    const providers = await call("coverage.providers_list", () => ipc.providersList(), 8000);
    t.roots = {
      ok: roots.ok,
      error: roots.error,
      count: Array.isArray(roots.value) ? roots.value.length : null,
      first: roots.value?.[0] ?? null,
    };
    t.providers = {
      ok: providers.ok,
      error: providers.error,
      count: Array.isArray(providers.value) ? providers.value.length : null,
      items: providers.value ?? null,
    };
    check(
      "coverage.library_list_roots",
      roots.ok &&
        Array.isArray(roots.value) &&
        roots.value.length >= 1 &&
        typeof roots.value[0]?.id === "string" &&
        typeof roots.value[0]?.path === "string" &&
        (roots.value[0]?.trackCount ?? 0) >= 1,
      t.roots,
    );
    check(
      "coverage.providers_list",
      providers.ok &&
        Array.isArray(providers.value) &&
        providers.value.some((p) => p.id === "local" && p.enabled === true && p.removed === false),
      t.providers,
    );

    // Boundary: Repeat::Off at index 0 -> player_previous returns NOT_FOUND.
    const q0 = await call(
      "coverage.set_queue_ready",
      () => ipc.playerSetQueue(["p13-long", "p13-short-a", "p13-short-b"], null, 0, false),
      10000,
    );
    const prevBoundary = await call("coverage.previous_at_boundary", () => ipc.playerPrevious(), 8000);
    const afterBoundary = await call("coverage.get_state_after_boundary", () => ipc.playerGetState(), 8000);
    t.previous_boundary = {
      setQueueOk: q0.ok,
      setQueue: q0.value
        ? {
            currentIndex: q0.value.queue?.currentIndex,
            trackId: q0.value.playback?.trackId,
            status: q0.value.playback?.status,
          }
        : null,
      ok: prevBoundary.ok,
      error: prevBoundary.error,
    };
    t.after_boundary = afterBoundary.value?.playback
      ? {
          trackId: afterBoundary.value.playback.trackId,
          status: afterBoundary.value.playback.status,
          currentIndex: afterBoundary.value.queue?.currentIndex,
        }
      : null;
    check(
      "coverage.previous_boundary_error",
      q0.ok && !prevBoundary.ok && prevBoundary.error?.code === "NOT_FOUND",
      t.previous_boundary,
    );
    check(
      "coverage.previous_boundary_state_unchanged",
      afterBoundary.ok &&
        afterBoundary.value?.playback?.trackId === "p13-long" &&
        afterBoundary.value?.queue?.currentIndex === 0,
      t.after_boundary,
    );

    // Valid player_previous: index 1 -> index 0 (loads p13-long).
    const q1 = await call(
      "coverage.set_queue_index1",
      () => ipc.playerSetQueue(["p13-long", "p13-short-a", "p13-short-b"], { type: "album", id: "p13" }, 1, true),
      10000,
    );
    const seqBeforePrev = seq;
    const prevValid = await call("coverage.player_previous", () => ipc.playerPrevious(), 8000);
    t.previous_valid = {
      setQueueOk: q1.ok,
      ok: prevValid.ok,
      error: prevValid.error,
      playback: prevValid.value?.playback
        ? { trackId: prevValid.value.playback.trackId, status: prevValid.value.playback.status }
        : null,
      queue: prevValid.value?.queue
        ? { currentIndex: prevValid.value.queue.currentIndex, items: prevValid.value.queue.items.length }
        : null,
    };
    check(
      "coverage.player_previous_valid",
      q1.ok &&
        prevValid.ok &&
        prevValid.value?.playback?.trackId === "p13-long" &&
        prevValid.value?.queue?.currentIndex === 0,
      t.previous_valid,
    );
    const prevPlaying = await waitEvent(
      "player:state",
      (p) => p.trackId === "p13-long" && p.status === "playing",
      seqBeforePrev,
      8000,
    );
    t.previous_playing_event = prevPlaying.ok
      ? {
          trackId: prevPlaying.event.payload.trackId,
          epoch: prevPlaying.event.payload.epoch,
          requestId: prevPlaying.event.payload.requestId,
        }
      : null;
    check("coverage.player_previous_loading", prevPlaying.ok, t.previous_playing_event);

    // player_set_repeat: valid transition, serialized return value, invalid
    // enum value rejected without changing state, and restore to off.
    const repAll = await call("coverage.set_repeat_all", () => ipc.playerSetRepeat("all"), 8000);
    const qAfterRepeat = await call("coverage.get_queue_after_repeat", () => ipc.playerGetQueue(), 8000);
    t.repeat_all = {
      ok: repAll.ok,
      error: repAll.error,
      repeat: repAll.value?.repeat ?? null,
      revision: repAll.value?.revision ?? null,
      queueRepeat: qAfterRepeat.value?.repeat ?? null,
    };
    check(
      "coverage.set_repeat_all",
      repAll.ok &&
        repAll.value?.repeat === "all" &&
        qAfterRepeat.ok &&
        qAfterRepeat.value?.repeat === "all",
      t.repeat_all,
    );

    const repInvalid = await call(
      "coverage.set_repeat_invalid",
      () => ipc.playerSetRepeat("bogus" as any),
      8000,
    );
    const qAfterInvalidRepeat = await call(
      "coverage.get_queue_after_invalid_repeat",
      () => ipc.playerGetQueue(),
      8000,
    );
    t.repeat_invalid = {
      ok: repInvalid.ok,
      error: repInvalid.error,
      queueRepeat: qAfterInvalidRepeat.value?.repeat ?? null,
    };
    check(
      "coverage.set_repeat_invalid_rejected",
      !repInvalid.ok &&
        repInvalid.error?.code !== "P13_TIMEOUT" &&
        qAfterInvalidRepeat.ok &&
        qAfterInvalidRepeat.value?.repeat === "all",
      t.repeat_invalid,
    );

    const repOff = await call("coverage.set_repeat_off", () => ipc.playerSetRepeat("off"), 8000);
    t.repeat_off = { ok: repOff.ok, error: repOff.error, repeat: repOff.value?.repeat ?? null };
    check("coverage.set_repeat_off", repOff.ok && repOff.value?.repeat === "off", t.repeat_off);

    // player_set_shuffle: identity of the current track is preserved while
    // shuffling; disabling restores the original order; invalid type rejected.
    const beforeShuffle = await call("coverage.get_state_before_shuffle", () => ipc.playerGetState(), 8000);
    const shOn = await call("coverage.set_shuffle_true", () => ipc.playerSetShuffle(true), 8000);
    const afterShuffleOn = await call("coverage.get_state_after_shuffle_on", () => ipc.playerGetState(), 8000);
    const shOff = await call("coverage.set_shuffle_false", () => ipc.playerSetShuffle(false), 8000);
    const shInvalid = await call(
      "coverage.set_shuffle_invalid",
      () => ipc.playerSetShuffle("yes" as any),
      8000,
    );
    const qAfterShuffle = await call("coverage.get_queue_after_shuffle", () => ipc.playerGetQueue(), 8000);
    t.shuffle = {
      beforeTrackId: beforeShuffle.value?.playback?.trackId ?? null,
      beforeCurrentIndex: beforeShuffle.value?.queue?.currentIndex ?? null,
      on: shOn.ok ? { shuffle: shOn.value?.shuffle, currentIndex: shOn.value?.currentIndex } : { error: shOn.error },
      afterOnTrackId: afterShuffleOn.value?.playback?.trackId ?? null,
      afterOnCurrentIndex: afterShuffleOn.value?.queue?.currentIndex ?? null,
      off: shOff.ok ? { shuffle: shOff.value?.shuffle, currentIndex: shOff.value?.currentIndex } : { error: shOff.error },
      invalidOk: shInvalid.ok,
      invalidError: shInvalid.error,
      finalShuffle: qAfterShuffle.value?.shuffle ?? null,
    };
    check(
      "coverage.set_shuffle_true_preserves_track",
      beforeShuffle.ok &&
        shOn.ok &&
        shOn.value?.shuffle === true &&
        afterShuffleOn.ok &&
        afterShuffleOn.value?.playback?.trackId === beforeShuffle.value?.playback?.trackId &&
        afterShuffleOn.value?.queue?.currentIndex === beforeShuffle.value?.queue?.currentIndex,
      t.shuffle,
    );
    check(
      "coverage.set_shuffle_false_and_invalid",
      shOff.ok &&
        shOff.value?.shuffle === false &&
        !shInvalid.ok &&
        shInvalid.error?.code !== "P13_TIMEOUT" &&
        qAfterShuffle.ok &&
        qAfterShuffle.value?.shuffle === false,
      {
        off: shOff.value?.shuffle ?? null,
        invalidOk: shInvalid.ok,
        finalShuffle: qAfterShuffle.value?.shuffle ?? null,
      },
    );

    // Real Tauri listen -> unlisten: after unsubscribing the extra listener it
    // must receive no further player:state events.
    const extraDelivered: number[] = [];
    const unsubExtra = await ipc.subscribePlayerEvents({
      state: (p) => extraDelivered.push(p.revision),
    });
    await call("coverage.unsub.trigger_state_1", () => ipc.playerSetVolume(0.45), 8000);
    let gotBeforeUnsub = false;
    const waitStart = performance.now();
    while (performance.now() - waitStart < 4000) {
      if (extraDelivered.length > 0) {
        gotBeforeUnsub = true;
        break;
      }
      await sleep(25);
    }
    unsubExtra();
    const countAfterUnsub = extraDelivered.length;
    await sleep(100);
    await call("coverage.unsub.trigger_state_2", () => ipc.playerSetVolume(0.55), 8000);
    await sleep(400);
    const countAfterSecond = extraDelivered.length;
    t.unsubscribe = { gotBeforeUnsub, countAfterUnsub, countAfterSecond };
    check(
      "coverage.event_unsubscribe",
      gotBeforeUnsub && countAfterUnsub >= 1 && countAfterSecond === countAfterUnsub,
      t.unsubscribe,
    );
    await call("coverage.restore_volume", () => ipc.playerSetVolume(0.5), 8000);

    const phaseSamples = results.ipcSamples.filter((s: any) => s.phase === "ipc_command_coverage");
    const timeouts = phaseSamples.filter((s: any) => s.error?.code === "P13_TIMEOUT").length;
    t.samples = {
      count: phaseSamples.length,
      ok: phaseSamples.filter((s: any) => s.ok).length,
      failed: phaseSamples.filter((s: any) => !s.ok).length,
      timeouts,
    };
    check(
      "coverage.no_deadlock_or_timeout",
      timeouts === 0 && phaseSamples.length >= 15,
      t.samples,
    );
  });

  // P1-3-C: continuous IPC during playback commands
  await phase("continuous_ipc_playback", async () => {
    const t: any = { rounds: [] };
    results.tests.continuous_ipc_playback = t;
    for (let i = 0; i < 10; i++) {
      const tasks: Array<() => Promise<any>> = [
        () => call(`continuous.seek_${i}`, () => ipc.playerSeek(1000 + i * 200), 8000),
        ...Array.from({ length: 6 }, (_, k) => () => call(`continuous.get_state_${i}_${k}`, () => ipc.playerGetState(), 8000)),
      ];
      const outs = await Promise.all(tasks.map((fn) => fn()));
      t.rounds.push({
        round: i,
        concurrency: tasks.length,
        ok: outs.filter((o: any) => o.ok).length,
        failed: outs.filter((o: any) => !o.ok).length,
        maxDurationMs: r3(Math.max(...outs.map((o: any) => o.durationMs))),
      });
      await sleep(80);
    }
    const phaseSamples = results.ipcSamples.filter((s: any) => s.phase === "continuous_ipc_playback");
    check("continuous.all_ok", phaseSamples.every((s: any) => s.ok), {
      count: phaseSamples.length,
      failed: phaseSamples.filter((s: any) => !s.ok).length,
    });
    const st = await call("continuous.final_get_state", () => ipc.playerGetState(), 8000);
    t.finalState = st.value?.playback ? { status: st.value.playback.status, trackId: st.value.playback.trackId } : null;
    check("continuous.final_readable", st.ok, t.finalState);
  });

  // P1-3-B: concurrent IPC stress
  await phase("stress_concurrent_reads", async () => {
    const t: any = { rounds: [] };
    results.tests.stress_concurrent_reads = t;
    for (let r = 0; r < 3; r++) {
      const tasks: Array<() => Promise<any>> = [];
      for (let i = 0; i < 16; i++) tasks.push(() => call(`reads.r${r}.get_state_${i}`, () => ipc.playerGetState(), 8000));
      for (let i = 0; i < 8; i++) tasks.push(() => call(`reads.r${r}.get_queue_${i}`, () => ipc.playerGetQueue(), 8000));
      const outs = await Promise.all(tasks.map((fn) => fn()));
      t.rounds.push({
        round: r,
        concurrency: tasks.length,
        ok: outs.filter((o: any) => o.ok).length,
        failed: outs.filter((o: any) => !o.ok).length,
        maxDurationMs: r3(Math.max(...outs.map((o: any) => o.durationMs))),
      });
    }
  });

  await phase("stress_concurrent_controls", async () => {
    const t: any = { rounds: [] };
    results.tests.stress_concurrent_controls = t;
    await call("controls.ensure_play", () => ipc.playerPlay(), 8000);
    for (let r = 0; r < 3; r++) {
      const seeks = [500, 1500, 2500, 3500];
      const vols = [0.2, 0.4, 0.6, 0.8];
      const tasks: Array<() => Promise<any>> = [
        ...seeks.map((ms) => () => call(`controls.r${r}.seek_${ms}`, () => ipc.playerSeek(ms), 8000)),
        ...vols.map((v) => () => call(`controls.r${r}.volume_${v}`, () => ipc.playerSetVolume(v), 8000)),
      ];
      const outs = await Promise.all(tasks.map((fn) => fn()));
      t.rounds.push({
        round: r,
        concurrency: tasks.length,
        ok: outs.filter((o: any) => o.ok).length,
        failed: outs.filter((o: any) => !o.ok).length,
        maxDurationMs: r3(Math.max(...outs.map((o: any) => o.durationMs))),
      });
      await sleep(80);
    }
    const resume = await call("controls.resume_play", () => ipc.playerPlay(), 8000);
    t.resumeOk = resume.ok;
    await call("controls.restore_volume", () => ipc.playerSetVolume(0.5), 8000);
    const st = await call("controls.final_state", () => ipc.playerGetState(), 8000);
    t.finalState = st.value?.playback
      ? { status: st.value.playback.status, trackId: st.value.playback.trackId, volume: st.value.playback.volume }
      : null;
  });

  await phase("stress_mixed", async () => {
    const t: any = { rounds: [] };
    results.tests.stress_mixed = t;
    for (let r = 0; r < 3; r++) {
      const tasks: Array<() => Promise<any>> = [];
      for (let i = 0; i < 4; i++) tasks.push(() => call(`mixed.r${r}.get_state_${i}`, () => ipc.playerGetState(), 8000));
      for (let i = 0; i < 2; i++) tasks.push(() => call(`mixed.r${r}.get_queue_${i}`, () => ipc.playerGetQueue(), 8000));
      tasks.push(() => call(`mixed.r${r}.seek_a`, () => ipc.playerSeek(800 + r * 300), 8000));
      tasks.push(() => call(`mixed.r${r}.seek_b`, () => ipc.playerSeek(1800 + r * 300), 8000));
      tasks.push(() => call(`mixed.r${r}.vol_a`, () => ipc.playerSetVolume(0.3 + r * 0.1), 8000));
      tasks.push(() => call(`mixed.r${r}.vol_b`, () => ipc.playerSetVolume(0.45 + r * 0.05), 8000));
      tasks.push(() => call(`mixed.r${r}.mute`, () => ipc.playerSetMuted(r % 2 === 0), 8000));
      tasks.push(() => call(`mixed.r${r}.play`, () => ipc.playerPlay(), 8000));
      const outs = await Promise.all(tasks.map((fn) => fn()));
      t.rounds.push({
        round: r,
        concurrency: tasks.length,
        ok: outs.filter((o: any) => o.ok).length,
        failed: outs.filter((o: any) => !o.ok).length,
        maxDurationMs: r3(Math.max(...outs.map((o: any) => o.durationMs))),
      });
      await sleep(80);
    }
    await call(
      "mixed.restore",
      async () => {
        await ipc.playerSetMuted(false);
        await ipc.playerSetVolume(0.5);
        return await ipc.playerPlay();
      },
      8000,
    );
    const st = await call("mixed.final_state", () => ipc.playerGetState(), 8000);
    t.finalState = st.value?.playback ? { status: st.value.playback.status, trackId: st.value.playback.trackId } : null;
  });

  await phase("stress_error_paths", async () => {
    const t: any = {};
    results.tests.stress_error_paths = t;
    const tasks: Array<() => Promise<any>> = [
      ...Array.from({ length: 6 }, (_, i) => () => call(`errors.load.get_state_${i}`, () => ipc.playerGetState(), 8000)),
      () => call("errors.load.playerLoad_missing_1", () => ipc.playerLoad("p13-missing", 0, true), 8000),
      () => call("errors.load.playerLoad_missing_2", () => ipc.playerLoad("p13-missing", 0, true), 8000),
      () => call("errors.load.set_volume_invalid_1", () => ipc.playerSetVolume(1.5), 8000),
      () => call("errors.load.set_volume_invalid_2", () => ipc.playerSetVolume(-0.1), 8000),
      () => call("errors.load.next_at_boundary", () => ipc.playerNext(), 8000),
    ];
    const outs = await Promise.all(tasks.map((fn) => fn()));
    t.results = outs.map((o: any) => ({
      label: o.label,
      ok: o.ok,
      durationMs: o.durationMs,
      errorCode: o.error?.code ?? null,
    }));
    const fails = outs.filter((o: any) => !o.ok);
    t.failedCount = fails.length;
    t.normalReadsOk = outs.slice(0, 6).every((o: any) => o.ok);
    t.expectedErrorsReturned = fails.length > 0 && fails.every((o: any) => o.error?.code && o.error?.code !== "P13_TIMEOUT");
    check("errors_under_load.normal_reads", t.normalReadsOk, { ok: outs.slice(0, 6).filter((o: any) => o.ok).length });
    check("errors_under_load.errors_returned", t.expectedErrorsReturned, fails.map((o: any) => ({ label: o.label, code: o.error?.code })));
    const seqRec = seq;
    const rec = await call("errors.recover_load_long", () => ipc.playerLoad("p13-long", 0, true), 10000);
    const playing = await waitEvent("player:state", (p) => p.trackId === "p13-long" && p.status === "playing", seqRec, 8000);
    t.recovery = { loadOk: rec.ok, playingEvent: playing.ok };
    check("errors_under_load.recovery", rec.ok && playing.ok, { status: rec.value?.status });
  });

  // P1-3-D: mass queries
  await phase("stress_mass_queries", async () => {
    const t: any = {};
    results.tests.stress_mass_queries = t;
    const specs: Array<[string, () => Promise<any>]> = [];
    for (let i = 0; i < 180; i++) specs.push([`mass.get_state_${i}`, () => ipc.playerGetState()]);
    for (let i = 0; i < 60; i++) specs.push([`mass.get_queue_${i}`, () => ipc.playerGetQueue()]);
    for (let i = 0; i < 30; i++) specs.push([`mass.settings_get_${i}`, () => ipc.settingsGet()]);
    for (let i = 0; i < 15; i++) specs.push([`mass.diagnostics_get_${i}`, () => ipc.diagnosticsGet()]);
    for (let i = 0; i < 15; i++) specs.push([`mass.app_bootstrap_${i}`, () => ipc.appBootstrap()]);
    const tasks = specs.map(([label, fn]) => () => call(label, fn, 10000));
    const concurrency = 8;
    const t0 = performance.now();
    const outs = await runPool(tasks, concurrency);
    t.count = specs.length;
    t.concurrency = concurrency;
    t.wallMs = r3(performance.now() - t0);
    t.ok = outs.filter((o: any) => o.ok).length;
    t.failed = outs.filter((o: any) => !o.ok).length;
    t.timeouts = outs.filter((o: any) => !o.ok && o.error?.code === "P13_TIMEOUT").length;
    const samples = results.ipcSamples.filter((s: any) => s.phase === "stress_mass_queries");
    t.latencyMs = stats(samples.map((s: any) => s.durationMs));
    check("mass_queries.all_ok", t.failed === 0, {
      count: t.count,
      ok: t.ok,
      failed: t.failed,
      timeouts: t.timeouts,
      p95: t.latencyMs.p95,
      p99: t.latencyMs.p99,
      max: t.latencyMs.max,
    });
  });

  // P1-3-D: slow set_queue (1000 repeated valid track ids) + concurrent reads
  await phase("stress_slow_set_queue", async () => {
    const t: any = {};
    results.tests.stress_slow_set_queue = t;
    const bigIds = Array.from({ length: 1000 }, () => "p13-long");
    const t0 = performance.now();
    const slowPromise = call("slow.set_queue_1000", () => ipc.playerSetQueue(bigIds, null, 0, true), 30000);
    await sleep(20);
    const probesStart = performance.now();
    const probes = await Promise.all([
      ...Array.from({ length: 8 }, (_, i) => call(`slow.probe_get_state_${i}`, () => ipc.playerGetState(), 10000)),
      ...Array.from({ length: 4 }, (_, i) => call(`slow.probe_get_queue_${i}`, () => ipc.playerGetQueue(), 10000)),
    ]);
    const probesEnd = performance.now();
    const slow = await slowPromise;
    const slowEnd = performance.now();
    t.slow = {
      ok: slow.ok,
      durationMs: slow.durationMs,
      error: slow.error,
      queueItems: slow.value?.queue?.items?.length,
      currentIndex: slow.value?.queue?.currentIndex,
      startOffsetMs: r3(slow.tStart - t0),
      endOffsetMs: r3(slowEnd - t0),
    };
    t.probes = {
      count: probes.length,
      ok: probes.filter((p: any) => p.ok).length,
      failed: probes.filter((p: any) => !p.ok).length,
      latencyMs: stats(probes.map((p: any) => p.durationMs)),
      spanStartOffsetMs: r3(probesStart - t0),
      spanEndOffsetMs: r3(probesEnd - t0),
      allCompletedBeforeSlow: probes.every((p: any) => p.tEnd <= slow.tEnd),
    };
    t.overlap = slow.tEnd > probes[0]?.tStart && probesEnd > slow.tStart;
    check("slow_set_queue.ok", slow.ok && slow.value?.queue?.items?.length === 1000, {
      ok: slow.ok,
      items: slow.value?.queue?.items?.length,
      durationMs: slow.durationMs,
    });
    check("slow_set_queue.probes_ok", probes.every((p: any) => p.ok), {
      count: probes.length,
      ok: probes.filter((p: any) => p.ok).length,
      maxProbeMs: stats(probes.map((p: any) => p.durationMs)).max,
    });
    const seqRec = seq;
    const restore = await call("slow.restore_queue_long", () => ipc.playerSetQueue(["p13-long"], null, 0, true), 10000);
    const playing = await waitEvent("player:state", (p) => p.trackId === "p13-long" && p.status === "playing", seqRec, 8000);
    t.restore = { ok: restore.ok, playing: playing.ok, items: restore.value?.queue?.items?.length };
    check("slow_set_queue.restore", restore.ok && playing.ok, t.restore);
  });

  // P1-3-D: UI interaction responsiveness during playback + IPC load
  await phase("stress_interaction", async () => {
    const t: any = { clicks: results.interaction.clicks };
    results.tests.stress_interaction = t;
    api.interactionDone = false;
    let bgStop = false;
    const bg = (async () => {
      let n = 0;
      while (!bgStop) {
        await call(`interaction.bg_get_state_${n++}`, () => ipc.playerGetState(), 8000);
        await sleep(15);
      }
    })();
    await call("interaction.ensure_play", () => ipc.playerPlay(), 8000);
    await sleep(200);
    api.controlState = "await_interaction";
    updateDom();
    const t0 = performance.now();
    while (!api.interactionDone && performance.now() - t0 < 20000) {
      await sleep(50);
    }
    api.controlState = "interaction_done";
    bgStop = true;
    await bg;
    const clicks = results.interaction.clicks as any[];
    const clickEvents = clicks.filter((c) => c.type === "click");
    t.clickCount = clickEvents.length;
    t.clickHandlerDelayMs = stats(clickEvents.map((c) => c.delayMs));
    t.allEventCount = clicks.length;
    t.probeFinished = api.interactionDone;
    check("interaction.clicks_received", clickEvents.length > 0, {
      clicks: clickEvents.length,
      delay: t.clickHandlerDelayMs,
    });
    const st = await call("interaction.final_state", () => ipc.playerGetState(), 8000);
    t.finalState = st.value?.playback ? { status: st.value.playback.status, trackId: st.value.playback.trackId } : null;
    t.stillPlaying = st.ok && st.value?.playback?.status === "playing" && st.value?.playback?.trackId === "p13-long";
    check("interaction.still_playing", t.stillPlaying, t.finalState);
  });

  // Final playing state before external close (P1-3-C shutdown contract).
  await phase("before_close", async () => {
    const t: any = {};
    results.tests.before_close = t;
    await call(
      "close.ensure_muted_off",
      async () => {
        await ipc.playerSetMuted(false);
        await ipc.playerSetVolume(0.5);
        return true;
      },
      8000,
    );
    const seq0 = seq;
    const load = await call("close.load_long", () => ipc.playerLoad("p13-long", 0, true), 10000);
    const playing = await waitEvent("player:state", (p) => p.trackId === "p13-long" && p.status === "playing", seq0, 8000);
    const prog = await waitEvent("player:progress", (p) => p.trackId === "p13-long", seq0, 4000);
    t.loadOk = load.ok;
    t.playingEvent = playing.ok ? playing.event.payload : null;
    t.progressEvent = prog.ok ? prog.event.payload : null;
    const st = await call("close.final_get_state", () => ipc.playerGetState(), 8000);
    const q = await call("close.final_get_queue", () => ipc.playerGetQueue(), 8000);
    t.finalState = st.value?.playback ?? null;
    t.finalQueue = q.value ? { len: q.value.items.length, currentIndex: q.value.currentIndex, repeat: q.value.repeat, shuffle: q.value.shuffle } : null;
    check(
      "before_close.playing",
      load.ok && playing.ok && prog.ok && st.value?.playback?.status === "playing",
      { status: st.value?.playback?.status, trackId: st.value?.playback?.trackId },
    );
    // Close final heartbeat window and stop sampling so results are stable.
    const now = performance.now();
    results.heartbeat.raw.phaseWindows.push({
      phase: currentPhase,
      startT: r3(phaseStart),
      endT: r3(now),
      durationMs: r3(now - phaseStart),
      endWall: Date.now(),
    });
    phaseStart = now;
    heartbeatActive = false;
    results.finalizedAt = new Date().toISOString();
    results.summary = finalizeSummary();
    api.controlState = "await_close";
    api.done = true;
    updateDom();
  });
}

(async () => {
  try {
    await runSuite();
  } catch (e: any) {
    api.error = String(e?.stack || e);
    results.issues.push({ fatal: api.error });
    results.meta.finishedAt = new Date().toISOString();
    results.summary = finalizeSummary();
    api.controlState = "fatal";
    api.done = true;
    updateDom();
  }
})();
