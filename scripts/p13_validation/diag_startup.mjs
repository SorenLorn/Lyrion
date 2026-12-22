// Startup diagnostic for the dev-mode production shell (validation facility).
import { execFileSync } from "node:child_process";

const port = 9222;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function getTarget() {
  for (let i = 0; i < 240; i++) {
    try {
      const r = await fetch(`http://127.0.0.1:${port}/json/list`);
      if (r.ok) {
        const ts = await r.json();
        const p = ts.find((t) => t.type === "page" && /localhost:5173|tauri/.test(t.url || "")) || ts.find((t) => t.type === "page");
        if (p) return p;
      }
    } catch {}
    await sleep(500);
  }
  throw new Error("no target");
}
const target = await getTarget();
console.log("target:", target.url, target.title);
const ws = new WebSocket(target.webSocketDebuggerUrl);
let nextId = 1;
const pending = new Map();
const events = [];
ws.addEventListener("message", (ev) => {
  const msg = JSON.parse(String(ev.data));
  if (msg.id && pending.has(msg.id)) {
    const { res, rej } = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.error) rej(new Error(JSON.stringify(msg.error)));
    else res(msg.result);
  } else if (msg.method) {
    if (["Runtime.consoleAPICalled", "Runtime.exceptionThrown", "Log.entryAdded"].includes(msg.method)) events.push(msg);
  }
});
await new Promise((r) => ws.addEventListener("open", r));
function send(method, params = {}) {
  return new Promise((res, rej) => {
    const id = nextId++;
    pending.set(id, { res, rej });
    ws.send(JSON.stringify({ id, method, params }));
  });
}
async function evalV(expr, awaitPromise = false) {
  const r = await send("Runtime.evaluate", { expression: expr, returnByValue: true, awaitPromise });
  return r;
}
await send("Page.enable");
await send("Runtime.enable");
await send("Log.enable");
await send("Page.reload", { ignoreCache: true });
await sleep(5000);
const r = await evalV(`(() => ({
  href: location.href, title: document.title, ready: document.readyState,
  bodyText: document.body ? document.body.innerText : null,
  bodyHtml: document.body ? document.body.innerHTML.slice(0, 1200) : null,
  scripts: Array.from(document.querySelectorAll("script")).map(s => ({type: s.type, src: s.src, inline: !s.src, len: (s.textContent||"").length})),
}))()`, false);
console.log("DOM:", JSON.stringify(r.result?.value, null, 2));
console.log("CONSOLE/EXCEPTIONS:", JSON.stringify(events.map(e => ({method: e.method, params: e.params})).slice(0, 20), null, 2));
// Test JS window close permission/behavior directly.
function procCount() {
  try {
    const out = execFileSync("tasklist.exe", ["/FI", "IMAGENAME eq lyrion.exe", "/NH", "/FO", "CSV"], { encoding: "utf8" });
    return out.toLowerCase().includes("lyrion.exe") ? 1 : 0;
  } catch { return 0; }
}
const before = procCount();
const t0 = Date.now();
const closePromise = send("Runtime.evaluate", {
  expression: `window.__TAURI_INTERNALS__.invoke("plugin:window|close", { label: "main" }).then(() => "ok").catch(e => "err:" + JSON.stringify(e))`,
  returnByValue: true,
  awaitPromise: true,
});
const closeRes = await Promise.race([closePromise.catch((e) => ({ error: String(e) })), sleep(2500).then(() => ({ timeout: true }))]);
console.log("CLOSE_INVOKE_RESULT:", JSON.stringify(closeRes));
let exitedAt = null;
while (Date.now() - t0 < 15000) {
  if (procCount() === 0) { exitedAt = Date.now(); break; }
  await sleep(100);
}
console.log("CLOSE_TIMING:", JSON.stringify({ before, exited: exitedAt !== null, durationMs: exitedAt ? exitedAt - t0 : null }));
process.exit(0);
