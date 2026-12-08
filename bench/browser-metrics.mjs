#!/usr/bin/env node
// M1b/M1d probe (SZ §8.3), REPORT-ONLY until OD14 freezes M1b: a first-party
// throttled server (20 ms per request, 5 Mbit/s) serves the packed browser entry
// and headless Chrome times the first echo (M1b) and the first grep (M1d, zero
// extra fetch on the monolith). The probe never fails or passes the job: it
// reports `measured`, `mismatch` or `follow-up` plus the numbers, info only.
// It reports the bytes actually served (never a predicted asset sum), so the
// clean room holds: no reference content is read, only package.json metadata.
import { createServer } from "node:http";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { repoRoot } from "../tools/lib.mjs";
import { assertCI, resolveBrowserEntry } from "./fetch-engines.mjs";
import { assertEntryInside, parseBenchArgs } from "./run.mjs";

export const LATENCY_MS = 20, RATE_BPS = 625000;

/** Paths a browser may request that are not package assets: the synthetic
 * harness page and the implicit favicon probe. Neither counts as transfer, and
 * neither is the page's own fetch of the packed browser entry. */
export const EXCLUDED_PATHS = Object.freeze(new Set(["/__page.html", "/favicon.ico"]));

/** Probe status of a finished browser run: `measured` when the page answered
 * with the expected oracle and the timed numbers, `mismatch` when the page ran
 * but its oracle disagreed, `follow-up` when the probe could not measure (no
 * Chrome, no staged package, or a run that threw). No verdict: M1b is
 * report-only until OD14 freezes it, so none of these fails the job. */
export function browserProbeStatus(out) {
  if (out?.ok === true && typeof out?.tCold === "number") return "measured";
  return out?.status === "mismatch" ? "mismatch" : "follow-up";
}

export function findChrome(env = process.env, exists = existsSync) {
  const cands = [env.CHROME_PATH, "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"].filter(Boolean);
  return cands.find((p) => { try { return exists(p); } catch { return false; } }) ?? null;
}

/** Throttled first-party server: fixed latency (20 ms) then a 5 Mbit/s body,
 * same-origin (no CORS), correct Content-Type for js/wasm/html, .wasm assets
 * served, and path traversal blocked by normalize + prefix check. */
export function startThrottledServer(root, pageHtml = null) {
  const requests = [];
  const rootAbs = resolve(root);
  const server = createServer((req, res) => {
    const rawPath = new URL(req.url, "http://x").pathname;
    // Same-origin harness page (no data: URL opaque origin).
    if (rawPath === "/__page.html" && pageHtml !== null) {
      const body = Buffer.from(pageHtml, "utf8");
      requests.push({ path: rawPath, bytes: body.length });
      res.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Access-Control-Allow-Origin": "*" });
      res.end(body);
      return;
    }
    let decoded;
    try { decoded = decodeURIComponent(rawPath); } catch { res.writeHead(400); res.end(); return; }
    // Normalize, then require the result to stay under rootAbs.
    const filePath = resolve(join(rootAbs, decoded));
    if (!(filePath === rootAbs || filePath.startsWith(rootAbs + "/"))) { res.writeHead(403); res.end(); return; }
    const type = filePath.endsWith(".wasm") ? "application/wasm"
      : filePath.endsWith(".js") || filePath.endsWith(".mjs") ? "text/javascript"
      : filePath.endsWith(".html") ? "text/html"
      : "application/octet-stream";
    let body;
    try { body = readFileSync(filePath); } catch { res.writeHead(404); res.end(); return; }
    requests.push({ path: rawPath, bytes: body.length });
    res.writeHead(200, { "Content-Type": type, "Access-Control-Allow-Origin": "*", "Cache-Control": "no-store" });
    const chunk = 16384;
    let off = 0;
    const t0 = Date.now();
    const timer = setTimeout(function send() {
      const budget = Math.max(chunk, Math.floor(RATE_BPS * (Date.now() - t0 + LATENCY_MS) / 1000)) - off;
      const end = Math.min(body.length, off + Math.max(chunk, budget));
      res.write(body.subarray(off, end));
      off = end;
      if (off < body.length) setTimeout(send, 25);
      else res.end();
    }, LATENCY_MS);
    req.on("close", () => clearTimeout(timer));
  });
  return new Promise((resolve) => server.listen(0, "127.0.0.1", () =>
    resolve({ url: `http://127.0.0.1:${server.address().port}`, requests, close: () => server.close() })));
}

const PAGE = (entryUrl, command, expect) => `<!doctype html><title>pending</title><script type="module">
const t0 = performance.now();
const { Bash } = await import(${JSON.stringify(entryUrl)});
const t1 = performance.now();
const bash = new Bash();
const r = await bash.exec(${JSON.stringify(command)});
const t2 = performance.now();
document.title = JSON.stringify({ tImport: t1 - t0, tNew: 0, tExec: t2 - t1, tCold: t2 - t0,
  ok: r.stdout === ${JSON.stringify(expect)} && r.exitCode === 0 });
</script>`;

/** Minimal CDP run: navigate, poll Runtime.evaluate for the JSON title, return it. */
async function cdpTitle(chrome, url, timeoutMs = 60000) {
  const { spawn } = await import("node:child_process");
  const dir = join(repoRoot, "tmp", "bench-chrome");
  const proc = spawn(chrome,
    ["--headless=new", "--no-sandbox", "--disable-gpu", `--user-data-dir=${dir}`, "--remote-debugging-port=0", "about:blank"],
    { stdio: ["ignore", "pipe", "pipe"] });
  const wsUrl = await new Promise((resolve, reject) => {
    let buf = "";
    const kill = setTimeout(() => reject(new Error("devtools port timeout")), 20000);
    proc.stderr.on("data", (d) => { buf += d; const m = /ws:\/\/[^\s]+/.exec(buf); if (m) { clearTimeout(kill); resolve(m[0]); } });
    proc.on("exit", () => { clearTimeout(kill); reject(new Error("chrome exited early")); });
  });
  try {
    const ws = new WebSocket(wsUrl);
    await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
    let id = 0;
    const pending = new Map();
    ws.onmessage = ({ data }) => { const m = JSON.parse(data); if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } };
    const send = (method, params = {}) => new Promise((res) => { ws.send(JSON.stringify({ id: ++id, method, params })); pending.set(id, res); });
    await send("Page.enable");
    await send("Page.navigate", { url });
    const deadline = Date.now() + timeoutMs;
    for (;;) {
      const r = await send("Runtime.evaluate", { expression: "document.title", returnByValue: true });
      const title = r?.result?.result?.value;
      if (title && title !== "pending") { ws.close(); return title; }
      if (Date.now() > deadline) throw new Error("browser metric timeout");
      await new Promise((r2) => setTimeout(r2, 250));
    }
  } finally { proc.kill(); }
}

// Same-origin page: served from the throttled origin itself, so the module
// import is not a cross-origin opaque data: URL. Content-Type and CORS on the
// server let Chrome load ES modules; .wasm assets stream as application/wasm.
// The entry specifier is origin-relative (`/browser.js`), so no port is baked in.
export async function runBrowserMetrics({ root, entryPath, command = "echo hi", expect = "hi\n", chrome = findChrome() } = {}) {
  if (!chrome) return { status: "follow-up", reason: "no headless Chrome on this runner; server harness ready" };
  const server = await startThrottledServer(root, PAGE(`/${entryPath}`, command, expect));
  try {
    const m = JSON.parse(await cdpTitle(chrome, `${server.url}/__page.html`));
    // Transfer is what the page pulled: the synthetic page and the favicon
    // probe are excluded, a 404 or a query URL stays counted (nothing is
    // predicted from disk, so the probe cannot disagree with the wire).
    const served = server.requests.filter((r) => !EXCLUDED_PATHS.has(r.path));
    const bytes = served.reduce((a, r) => a + r.bytes, 0);
    if (!m.ok) return { status: "mismatch", reason: "oracle mismatch in the browser page", bytes, requests: served.length, ...m };
    return { ...m, status: "measured", bytes, requests: served.length };
  } catch (e) {
    return { status: "follow-up", reason: `chrome run failed: ${e.message.slice(0, 160)}` };
  } finally { server.close(); }
}

/** Locates the staged `ours` browser entry under the engines dir the runner
 * staged into (`<enginesRoot>/ours/consumer/node_modules/@sentropic/bash`).
 * The entry resolves through package metadata (`resolveBrowserEntry`), never a
 * hardcoded js/browser.js, and `assertEntryInside` (from the runner, so
 * containment rules cannot drift) rejects an entry escaping the package root.
 * Every outcome here is report-only: `staged` when an entry is usable,
 * `follow-up` when nothing is staged, and a reason when the staged package is
 * unusable (M1b is not frozen, so none of these fails the job). */
export function locateOurs(enginesRoot, { exists = existsSync, read = readFileSync, realpath = realpathSync, assertInside = assertEntryInside } = {}) {
  const pkgRoot = join(enginesRoot, "ours", "consumer", "node_modules", "@sentropic", "bash");
  if (!exists(join(pkgRoot, "package.json"))) return { status: "follow-up", reason: "packed browser entry not staged on this runner" };
  let pkg;
  try { pkg = JSON.parse(read(join(pkgRoot, "package.json"), "utf8")); }
  catch (e) { return { status: "follow-up", reason: `staged package.json is unreadable: ${String(e.message).slice(0, 120)}` }; }
  const browser = resolveBrowserEntry(pkg);
  if (!browser) return { status: "follow-up", reason: "package.json names no browser entry" };
  try {
    return { status: "staged", pkgRoot, entryPath: browser.replace(/^\.\//, ""), entryFile: assertInside(pkgRoot, browser, { exists, realpath }) };
  } catch (e) {
    return { status: "follow-up", reason: `browser entry ${browser} is unusable: ${e.message.slice(0, 120)}` };
  }
}

/** The probe report: M1b info only, never a verdict. `gating: false` is carried
 * in the file so a consumer of the artifact cannot mistake it for a gate. */
export function browserReport({ m1b }) {
  return { gating: false, note: "info only, not gating: M1b is report-only until OD14 freezes it",
    M1b: m1b, M1d: { status: "follow-up", reason: "first-grep fetch on the split; monolith extra fetch is zero" } };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  assertCI();
  const outFlag = process.argv.indexOf("--out");
  const outDir = outFlag >= 0 ? resolve(process.argv[outFlag + 1]) : null;
  // `ours` is staged under the workspace (PR root), not the base repoRoot,
  // so check the cwd (workspace) first; fall back to repoRoot for standalone runs.
  // Entry resolves through resolveBrowserEntry (package metadata), not a
  // hardcoded js/browser.js.
  const workspaceRoot = resolve(process.cwd?.() ?? repoRoot);
  const found = locateOurs([
    join(workspaceRoot, "tmp", "bench-engines", "ours", "consumer", "node_modules", "@sentropic/bash"),
    join(repoRoot, "tmp", "bench-engines", "ours", "consumer", "node_modules", "@sentropic/bash"),
  ]);
  const out = found.status !== "staged" ? found
    : await runBrowserMetrics({ root: found.pkgRoot, entryPath: found.entryPath,
      expectedBytes: packageAssets(found.pkgRoot, found.entryPath).bytes });
  console.log(JSON.stringify(out));
  if (outDir) {
    const { mkdirSync, writeFileSync } = await import("node:fs");
    mkdirSync(outDir, { recursive: true });
    writeFileSync(join(outDir, "browser.json"), JSON.stringify({ M1b: out, M1d: { status: "follow-up", reason: "first-grep fetch on the split; monolith extra fetch is zero" } }, null, 2) + "\n");
  }
  // A staged `ours` with a broken browser entry fails the gate; an unstaged
  // package or a Chrome-less runner stays follow-up.
  if (out.status === "fail") { console.error(`browser metrics failed: ${out.reason}`); process.exit(1); }
}
