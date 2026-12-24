#!/usr/bin/env node
// Offline Gate L2 benchmark (spec/lots/L2.md, section 9).
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { cpus, release, type } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";
import { components, pins, repoRoot, sha256File, toolBin } from "./lib.mjs";
import { scanImports } from "./gates.mjs";
import { transpileComponent } from "./transpile.mjs";

const HOST_SETUP =
  'const host = new Bash({ customCommands: [defineCommand("noop", () => ({ stdout: "", stderr: "", exitCode: 0 }))] });';

export function measureWarm(entry, node, seed) {
  const workloads = {
    M2: ["", "new Bash()"],
    M_paired: ["", 'const r = await new Bash().exec("echo hi"); if (r.stdout !== "hi\\n" || r.stderr !== "" || r.exitCode !== 0) throw new Error("paired echo failed")'],
    M3a: ["const bash = new Bash();", 'await bash.exec("echo hi")'],
    M3aSync: ["const bash = new Bash();", 'bash.execSync("echo hi")'],
    M_host: [HOST_SETUP, 'await host.exec("noop")'],
  };
  const names = seed === undefined ? Object.keys(workloads) : shuffled(Object.keys(workloads), { seed });
  return Object.fromEntries(names.map((name) => {
    const [setup, op] = workloads[name];
    const source = [
      'const { Bash, defineCommand } = await import(' + entry + ');',
      setup,
      'await (async function warmup() {',
      '  for (let i = 0; i < 20; i++) { ' + op + '; }',
      '})();',
      'globalThis.gc();',
      // Let V8 run the finalizers queued by the warmup collection before timing.
      'await new Promise(setImmediate);',
      'const samples = [];',
      'const start = performance.now();',
      'while (samples.length < 1000 || performance.now() - start < 2000) {',
      '  const from = performance.now();',
      '  ' + op + ';',
      '  samples.push(performance.now() - from);',
      '}',
      'console.log(JSON.stringify(samples));',
    ].join("\n");
    return [name, JSON.parse(node(source, ["--expose-gc"]))];
  }));
}

function shuffled(kinds, state) {
  for (let i = kinds.length - 1; i > 0; i--) {
    state.seed = (Math.imul(1664525, state.seed) + 1013904223) >>> 0;
    const j = state.seed % (i + 1);
    [kinds[i], kinds[j]] = [kinds[j], kinds[i]];
  }
  return kinds;
}

function distribution(values) {
  const sorted = values.slice().sort((a, b) => a - b);
  const mid = (sorted.length - 1) / 2;
  return {
    median: (sorted[Math.floor(mid)] + sorted[Math.ceil(mid)]) / 2,
    p95: sorted[Math.ceil(sorted.length * 0.95) - 1],
    min: sorted[0],
    count: values.length,
  };
}

function runSeries(seed, coldCode, entry, node) {
  const random = { seed };
  const cold = [];
  for (let i = 0; i < 30; i++) {
    const order = shuffled(Object.keys(coldCode), random);
    const samples = Object.fromEntries(order.map((kind) => [kind, JSON.parse(node(coldCode[kind]))]));
    cold.push({ order, samples });
  }
  const warm = measureWarm(entry, node, seed);
  const full = (field) => distribution(cold.map(({ samples }) => samples["cold-full"][field]));
  const rss = {
    full: full("rss").median,
    baseline: distribution(cold.map(({ samples }) => samples.baseline.rss)).median,
  };
  const metrics = {
    M1: full("tCold"), tImport: full("tImport"), tNew: full("tNew"), tExec: full("tExec"),
    coldImport: distribution(cold.map(({ samples }) => samples["cold-import"].tImport)),
    M5: rss.full - rss.baseline,
    ...Object.fromEntries(Object.entries(warm).map(([name, samples]) => [name, distribution(samples)])),
  };
  return { seed, cold, warm, rss, metrics };
}

function browserImports(tree, entry, { dynamic = true } = {}) {
  const reached = new Set();
  const visit = (file) => {
    const path = relative(tree, file);
    if (reached.has(path)) return;
    reached.add(path);
    const { specifiers } = scanImports(readFileSync(file, "utf8"), { dynamic });
    for (const spec of specifiers) {
      if (!spec.startsWith("./") && !spec.startsWith("../")) continue;
      visit(resolve(dirname(file), spec));
    }
  };
  visit(entry);
  return reached;
}

function size(tree, path) {
  const bytes = readFileSync(join(tree, path));
  return { raw: bytes.length, gzip: gzipSync(bytes, { level: 9 }).length };
}

function packageFiles(tree, env) {
  const pack = execFileSync("npm", ["pack", "--offline", "--dry-run", "--json", "--ignore-scripts"], {
    cwd: tree, env, encoding: "utf8",
  });
  return JSON.parse(pack)[0].files.map(({ path }) => path);
}

export function packedJsFiles(tree, env) {
  return packageFiles(tree, env).filter((path) => path.endsWith(".js"));
}

export function stagePackage(source, tree, env) {
  for (const path of packageFiles(source, env)) {
    cpSync(join(source, path), join(tree, path));
  }
}

function sizes(tree, env) {
  const files = packedJsFiles(tree, env);
  const entry = existsSync(join(tree, "dist", "js", "browser.js"))
    ? join(tree, "dist", "js", "browser.js")
    : join(tree, "host", "browser.js");
  const browser = browserImports(tree, entry);
  const groups = Object.fromEntries(["glue", "registry", "coreEntry", "nodeOnly"].map((name) => [name, {}]));
  for (const path of files) {
    const name = /^dist\/js\/kernel\/kernel(?:\.shims)?\.js$/.test(path) ? "glue" :
      path === "dist/js/kernel/commands.js" ? "registry" : browser.has(path) ? "coreEntry" : "nodeOnly";
    groups[name][path] = size(tree, path);
  }
  const sum = (values) => values.reduce((total, item) => ({
    raw: total.raw + item.raw, gzip: total.gzip + item.gzip,
  }), { raw: 0, gzip: 0 });
  const groupSizes = Object.fromEntries(Object.entries(groups).map(([name, files]) =>
    [name, { files, ...sum(Object.values(files)) }]));
  // The linked core ships only in the repository tree; installed trees carry the same
  // bytes as their loader core.
  const corePath = existsSync(join(tree, "dist", "kernel.core.wasm"))
    ? "dist/kernel.core.wasm"
    : "dist/js/kernel/kernel.core.wasm";
  // Only @sentropic/bash-jco ships the component; the installed default tree has none.
  const componentPath = "dist/kernel.component.wasm";
  return {
    wasm: {
      loader: size(tree, "dist/js/kernel/kernel.core.wasm"),
      core: size(tree, corePath),
      component: existsSync(join(tree, componentPath)) ? size(tree, componentPath) : null,
    },
    js: {
      groups: groupSizes,
      ...sum(Object.values(groupSizes)),
    },
  };
}

/**
 * The L2c package split (spec Annex H, 22/11 owner decision):
 * - B_cold: raw bytes of the browser static import closure;
 * - Z_cold: gzip level-9 sum of the eagerly loaded cold path (browser static closure + index/node loader);
 * - B_total: raw bytes of the browser-reachable shipped JS graph including dynamic literal chunks;
 * - N: raw bytes of all remaining shipped JS;
 * - T = B_total + N (total raw shipped JS);
 * - Z_total: per-file gzip level-9 sum of all shipped JS.
 * The agent entry (owner decision 04/12) is measured on its own: files reachable only from
 * `dist/js/agent.js` or `dist/js/agent-browser.js` leave the default-entry measures above and form
 * `agent`: A_cold (raw bytes the browser agent entry adds to the browser static closure), Z_agent
 * (their gzip level-9 sum) and A_total (raw bytes of all agent-only shipped JS). T_package and
 * Z_package keep the whole-package totals for the record. The owner validated this scope of N, T and
 * Z_total (default-entry files only) and the agent budgets in `decideAgentL2` on 04/12. Decimal bytes.
 */
export function packageSplit(tree, env) {
  const files = packedJsFiles(tree, env);
  // The browser-reachable graph is the built entry: prefer the packed layout, which is also
  // what the installed trees carry.
  const built = existsSync(join(tree, "dist", "js", "browser.js"));
  const browserEntry = built ? join(tree, "dist", "js", "browser.js") : join(tree, "host", "browser.js");
  const indexEntry = built ? join(tree, "dist", "js", "index.js") : join(tree, "host", "index.js");
  const loadEntry = built ? join(tree, "dist", "js", "node", "load.js") : join(tree, "host", "node", "load.js");
  const browserCold = browserImports(tree, browserEntry, { dynamic: false });
  const browserAll = browserImports(tree, browserEntry, { dynamic: true });
  const coldSet = new Set(browserCold);
  if (existsSync(loadEntry)) {
    for (const p of browserImports(tree, loadEntry, { dynamic: false })) coldSet.add(p);
  }
  const indexRel = relative(tree, indexEntry);
  if (files.includes(indexRel)) coldSet.add(indexRel);
  const defaultAll = new Set(browserAll);
  for (const entry of [indexEntry, loadEntry]) {
    if (existsSync(entry)) for (const p of browserImports(tree, entry, { dynamic: true })) defaultAll.add(p);
  }
  const agentBrowser = join(tree, "dist", "js", "agent-browser.js");
  const agentAll = new Set();
  for (const entry of [agentBrowser, join(tree, "dist", "js", "agent.js")]) {
    if (built && existsSync(entry)) for (const p of browserImports(tree, entry, { dynamic: true })) agentAll.add(p);
  }
  const agentCold = built && existsSync(agentBrowser) ? browserImports(tree, agentBrowser, { dynamic: false }) : new Set();
  const agent = { A_cold: 0, Z_agent: 0, A_total: 0, coldFiles: [], files: [] };
  const perFile = {};
  let B_cold = 0, Z_cold = 0, B_total = 0, N = 0, Z_total = 0;
  const browserColdFiles = [];
  const coldFiles = [];
  const browserFiles = [];
  const nodeFiles = [];
  for (const path of files.sort()) {
    const s = perFile[path] = size(tree, path);
    if (agentAll.has(path) && !defaultAll.has(path)) {
      agent.A_total += s.raw;
      agent.Z_agent += s.gzip;
      agent.files.push(path);
      if (agentCold.has(path)) {
        agent.A_cold += s.raw;
        agent.coldFiles.push(path);
      }
      continue;
    }
    Z_total += s.gzip;
    if (browserCold.has(path)) {
      B_cold += s.raw;
      browserColdFiles.push(path);
    }
    if (coldSet.has(path)) {
      Z_cold += s.gzip;
      coldFiles.push(path);
    }
    if (browserAll.has(path)) {
      B_total += s.raw;
      browserFiles.push(path);
    } else {
      N += s.raw;
      nodeFiles.push(path);
    }
  }
  return {
    B_cold, Z_cold, B_total, Z_total, N, T: B_total + N,
    T_package: B_total + N + agent.A_total, Z_package: Z_total + agent.Z_agent, agent,
    perFile, browserColdFiles, coldFiles, browserFiles, nodeFiles,
  };
}

/** SHA-256 of every packed JS file and the loader core: ties a results file to one build. */
export function buildFingerprint(tree, env) {
  const paths = [...packedJsFiles(tree, env), "dist/js/kernel/kernel.core.wasm"].sort();
  return Object.fromEntries(paths.map((path) => [path, sha256File(join(tree, path))]));
}

/**
 * The agent entry budgets, validated by the owner on 04/12 (measured value plus about 10%):
 * A_cold <= 14,200 B, Z_agent <= 6,100 B, A_total <= 14,400 B and the cold first `forAgent` exec
 * MA1 <= 48.3 ms. Inclusive bounds; returns `{ pass, checks }`.
 */
export function decideAgentL2({ aCold, zAgent, aTotal, ma1 }) {
  const checks = { aCold: aCold <= 14200, zAgent: zAgent <= 6100, aTotal: aTotal <= 14400, ma1: ma1 <= 48.3 };
  return { pass: Object.values(checks).every(Boolean), checks };
}

/**
 * The default-entry JS byte budgets (raw and gzip bytes), keyed by their `packageSplit` names.
 * Owner decision 04/12: B_total 75,000 -> 82,000 for L7a lazy MountableFs/memfs; startup budgets unchanged.
 * Owner decision 05/12: T 110,000 -> 113,000 for L7a part 3 journal/compact; startup budgets unchanged.
 * Owner decision 05/12: B_total 82,000 -> 83,000 for the L7a part 3 compact lock; startup budgets unchanged.
 * Owner decision 17/12: B_total 83,000 -> 86,000 and T 113,000 -> 116,000 for L16b curl N7 (temporary, clawed back by the size-reduction lot).
 * Owner decision 17/12: temporarily raise B_cold from 59,000 to 61,000 B for L16b curl N7 fetch metadata.
 * The size-reduction lot will recover the 2,000 B increase.
 */
export const JS_BUDGETS = Object.freeze({ B_cold: 61000, Z_cold: 30000, B_total: 86000, Z_total: 50000, T: 116000 });

/**
 * The Gate L2 verdict function (spec Annex H, 22/11 owner decision). Compares unrounded
 * median-of-run medians against the inclusive kernel thresholds and the five JS gates
 * (cold path: B_cold <= 61,000 B, Z_cold <= 30,000 B; total shipped: B_total <= 86,000 B,
 * Z_total <= 50,000 B, T <= 116,000 B). Returns `{ verdict, kernel, js, reason }` where
 * verdict is one of "go", "go-kernel-only" or "no-go". A red correctness suite forces "no-go".
 */
export function decideGateL2({
  m1, m2, m3a, m5, wasmRaw, wasmGzip,
  bCold, zCold, bTotal, zTotal, t,
  suitesPass,
}) {
  const kernel = {
    m1: m1 <= 25.0,
    m2: m2 <= 0.20,
    m3a: m3a <= 0.07,
    m5: m5 <= 10000000,
    wasm: wasmRaw <= 1500000 && wasmGzip <= 700000,
  };
  const js = {
    bCold: bCold <= JS_BUDGETS.B_cold,
    zCold: zCold <= JS_BUDGETS.Z_cold,
    bTotal: bTotal <= JS_BUDGETS.B_total,
    zTotal: zTotal <= JS_BUDGETS.Z_total,
    t: t <= JS_BUDGETS.T,
  };
  if (!suitesPass) return { verdict: "no-go", kernel, js, reason: "correctness suite is red" };
  if (!Object.values(kernel).every(Boolean)) return { verdict: "no-go", kernel, js, reason: "kernel miss" };
  if (!Object.values(js).every(Boolean)) {
    return { verdict: "go-kernel-only", kernel, js, reason: "JS-only miss" };
  }
  return { verdict: "go", kernel, js, reason: "all thresholds pass" };
}

function packPackage(source, destDir, env) {
  const out = execFileSync("npm", ["pack", "--offline", "--json", "--ignore-scripts", "--pack-destination", destDir],
    { cwd: source, env, encoding: "utf8" });
  const info = JSON.parse(out)[0];
  return join(destDir, info.filename);
}

function installTarball(tarball, consumer, env) {
  mkdirSync(consumer, { recursive: true });
  writeFileSync(join(consumer, "package.json"),
    JSON.stringify({ name: "bench-consumer", version: "0.0.0", private: true, type: "module" }));
  execFileSync("npm", ["install", "--offline", "--ignore-scripts", "--no-audit", "--no-fund", tarball],
    { cwd: consumer, env, stdio: "pipe" });
}

/** Packs and installs one deliverable offline; returns the installed package root. */
function stageInstalled(source, dest, name, env) {
  rmSync(dest, { recursive: true, force: true });
  mkdirSync(dest, { recursive: true });
  const tarball = packPackage(source, dest, env);
  const consumer = join(dest, "consumer");
  installTarball(tarball, consumer, env);
  return join(consumer, "node_modules", name);
}

function summarizeRuns(runs) {
  return Object.fromEntries(Object.entries(runs[0].metrics).map(([name, metric]) => {
    const median = (key) => distribution(runs.map(({ metrics }) => key ? metrics[name][key] : metrics[name])).median;
    return [name, typeof metric === "number" ? median() : { median: median("median"), p95: median("p95"), min: median("min"), count: median("count") }];
  }));
}

function seriesFor(label, entry, node) {
  const coldCode = {
    baseline: 'console.log(JSON.stringify({ rss: process.memoryUsage().rss }));',
    "cold-import": [
      'const start = performance.now();',
      'await import(' + entry + ');',
      'console.log(JSON.stringify({ tImport: performance.now() - start }));',
    ].join("\n"),
    "cold-full": [
      'const start = performance.now();',
      'const { Bash } = await import(' + entry + ');',
      'const imported = performance.now();',
      'const bash = new Bash();',
      'const constructed = performance.now();',
      'await bash.exec("echo hi");',
      'const executed = performance.now();',
      'console.log(JSON.stringify({ tImport: imported - start, tNew: constructed - imported,',
      '  tExec: executed - constructed, tCold: executed - start, rss: process.memoryUsage().rss }));',
    ].join("\n"),
  };
  const assertion = [
    'const { Bash, defineCommand } = await import(' + entry + ');',
    'const { exitCode, stdout, stderr } = await new Bash().exec("echo hi");',
    'if (exitCode !== 0 || stdout !== "hi\\n" || stderr !== "") throw new Error("echo smoke test failed");',
    HOST_SETUP,
    'const result = await host.exec("noop");',
    'if (result.exitCode !== 0 || result.stdout !== "" || result.stderr !== "") throw new Error("noop smoke test failed");',
  ].join("\n");
  node(assertion);
  const runs = [];
  for (const seed of [0x6c320001, 0x6c320002, 0x6c320003]) {
    console.error(label + " repetition " + (runs.length + 1));
    runs.push(runSeries(seed, coldCode, entry, node));
  }
  return { summary: summarizeRuns(runs), runs };
}

/**
 * The agent entry's first exec (owner decision 04/12): per seed, 30 fresh processes each time the
 * import of `@sentropic/bash/agent`, `forAgent` and the first `exec("pwd")`. Reported like M1.
 */
export function agentSeriesFor(label, entry, node) {
  const code = [
    'const start = performance.now();',
    'const { forAgent } = await import(' + entry + ');',
    'const imported = performance.now();',
    'const bash = forAgent({ files: { "/input/a": "hi\\n" }, read: async () => null });',
    'const constructed = performance.now();',
    'const r = await bash.exec("pwd");',
    'const executed = performance.now();',
    'if (r.stdout !== "/input\\n" || r.exitCode !== 0 || r.metrics.status !== "completed") throw new Error("agent smoke test failed");',
    'console.log(JSON.stringify({ tImport: imported - start, tNew: constructed - imported,',
    '  tExec: executed - constructed, tCold: executed - start }));',
  ].join("\n");
  const runs = [];
  for (const seed of [0x6c320001, 0x6c320002, 0x6c320003]) {
    console.error(label + " agent repetition " + (runs.length + 1));
    const samples = [];
    for (let i = 0; i < 30; i++) samples.push(JSON.parse(node(code)));
    const field = (name) => distribution(samples.map((sample) => sample[name]));
    runs.push({ seed, samples, metrics: { MA1: field("tCold"), tImport: field("tImport"), tNew: field("tNew"), tExec: field("tExec") } });
  }
  return { summary: summarizeRuns(runs), runs };
}

async function main(args) {
  const [flag, value, ...extra] = args;
  const variant = value ?? "committed";
  if (extra.length || (flag !== undefined && (flag !== "--variant" || !value)) ||
      !["committed", "minified", "unminified", "wasm-opt", "jco"].includes(variant)) {
    throw new Error("usage: node tools/measure-l2.mjs [--variant committed|minified|unminified|wasm-opt|jco]");
  }

  const root = join(repoRoot, "tmp", "bench-l2");
  const dest = join(root, variant);
  const scratch = join(root, "tmp");
  mkdirSync(scratch, { recursive: true });
  mkdirSync(dest, { recursive: true });
  const env = {
    ...process.env, LC_ALL: "C", TZ: "UTC", TMPDIR: scratch,
    npm_config_cache: join(repoRoot, "tmp", "npmcache"), npm_config_offline: "true",
  };
  // The release build runs the pinned wasm-opt on the kernel core (tools/components.json). The
  // unoptimized baseline of a before/after pair is built with `node tools/build.mjs --no-wasm-opt`.
  const wasmOpt = {
    status: "applied by the release build",
    tool: "binaryen " + pins().find((pin) => pin.name === "binaryen").version,
    args: components().kernel.wasmOpt?.args ?? [],
  };
  if (variant === "wasm-opt") {
    const result = { variant, ...wasmOpt, reason: "measure the committed variant; build the baseline with --no-wasm-opt" };
    writeFileSync(join(dest, "results.json"), JSON.stringify(result) + "\n");
    console.log(JSON.stringify(result, null, 2));
    return;
  }
  // jco's child processes inherit the same environment as the benchmark children.
  Object.assign(process.env, env);

  const run = (bin, args) => execFileSync(bin, args, { cwd: repoRoot, env, encoding: "utf8", maxBuffer: 64 << 20 }).trim();
  const node = (source, flags = []) => run(process.execPath, [...flags, "--input-type=module", "--eval", source]);
  const version = (bin) => run(bin, ["--version"]);
  const environment = {
    os: type(), kernel: release(), cpu: cpus()[0]?.model, node: process.version, rustc: version("rustc"),
    wasmTools: version(toolBin("wasm-tools")),
    binaryen: version(toolBin("binaryen")),
    commit: run("git", ["rev-parse", "HEAD"]),
    dirty: run("git", ["--no-optional-locks", "status", "--porcelain"]).length !== 0,
  };

  if (variant === "committed" || variant === "jco") {
    // The packed default release, installed offline, with the matching Option D control.
    const packages = variant === "committed"
      ? [["default", repoRoot, "@sentropic/bash"], ["jco", join(repoRoot, "packages", "bash-jco"), "@sentropic/bash-jco"]]
      : [["jco", join(repoRoot, "packages", "bash-jco"), "@sentropic/bash-jco"]];
    const measured = {};
    for (const [label, source, name] of packages) {
      const tree = stageInstalled(source, join(dest, "install-" + label), name, env);
      const entry = JSON.stringify(pathToFileURL(join(tree, "dist", "js", "index.js")).href);
      measured[label] = { tree, ...seriesFor(variant + "/" + label, entry, node) };
      measured[label].sizes = sizes(tree, env);
      measured[label].split = packageSplit(tree, env);
      const agentEntry = join(tree, "dist", "js", "agent.js");
      if (existsSync(agentEntry)) {
        measured[label].agent = agentSeriesFor(variant + "/" + label, JSON.stringify(pathToFileURL(agentEntry).href), node);
      }
    }
    const result = { variant, environment, wasmOpt, measured };
    // Backwards-compatible top-level aliases for the default package.
    if (measured.default) {
      result.summary = measured.default.summary;
      result.sizes = measured.default.sizes;
      result.split = measured.default.split;
      result.runs = measured.default.runs;
      result.agent = measured.default.agent;
      result.build = buildFingerprint(measured.default.tree, env);
      result.control = { summary: measured.jco.summary, sizes: measured.jco.sizes, split: measured.jco.split };
    } else {
      result.summary = measured.jco.summary;
      result.sizes = measured.jco.sizes;
      result.split = measured.jco.split;
      result.runs = measured.jco.runs;
    }
    writeFileSync(join(dest, "results.json"), JSON.stringify(result) + "\n");
    console.log(JSON.stringify({ variant, wasmOpt, summary: result.summary, split: result.split,
      agent: result.agent?.summary, control: result.control?.summary }, null, 2));
    return;
  }

  let tree = repoRoot;
  if (variant !== "committed") {
    tree = join(dest, "tree");
    const generated = join(dest, "generated");
    rmSync(tree, { recursive: true, force: true });
    stagePackage(repoRoot, tree, env);
    cpSync(join(repoRoot, "dist", "kernel.core.wasm"), join(tree, "dist", "kernel.core.wasm"));
    cpSync(join(repoRoot, "dist", "kernel.component.wasm"), join(tree, "dist", "kernel.component.wasm"));
    await transpileComponent(join(tree, "dist", "kernel.component.wasm"), generated, { minify: variant === "minified" });
    cpSync(generated, join(tree, "dist", "js", "kernel"), { recursive: true });
  }
  const entry = JSON.stringify(pathToFileURL(join(tree, "host", "index.js")).href);
  const { summary, runs } = seriesFor(variant, entry, node);
  const result = { variant, environment, wasmOpt, summary, sizes: sizes(tree, env), runs };
  writeFileSync(join(dest, "results.json"), JSON.stringify(result) + "\n");
  console.log(JSON.stringify({ variant, wasmOpt, summary, sizes: result.sizes }, null, 2));
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) await main(process.argv.slice(2));
