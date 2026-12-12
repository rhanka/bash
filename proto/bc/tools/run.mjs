// The BC-1 replay runner: one corpus case on today's core (`cur`) or on a feature build with `sh2`
// selected, capturing both parts of the result of spec 3.7. Streams: standard output, its kind,
// standard error, exit status, limit name. Side effects: the final tree of the host-mount fixture
// (path, kind, bytes), the ordered mutating host requests with their complete operands and payloads,
// the paths read through the host, and the final tree of the in-kernel VFS read back through
// `vfs.op` `all-paths`, `lstat`, `read-link` and `read-file` (point PT14). Both trees are captured
// whole, before and after the exec: what is recorded is the case's own effect, so an entry the case
// changes still shows up and no path is excluded by name. The selector of 4.2 is the reserved
// `SENTROPIC_INTERP` entry of the exec environment: the runner adds it alone and never records it.
import { readFileSync } from "node:fs";
import { readdirSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import { join } from "node:path";
import { Bash, InMemoryFs } from "../../../host/index.js";
import { inputOf, loadDir, loadSet, STAGES, writeSet } from "./case.mjs";

export const INTERNAL = Symbol.for("@sentropic/bash.internal");
const HAND = fileURLToPath(new URL("../corpus/hand/", import.meta.url));
const dec = new TextDecoder();
const enc = new TextEncoder();
/** Limits of 3.5 with the message the kernel writes for each; some messages carry no limit name. */
const LIMITS = [
  ["maxWorkUnits", /aggregate work limit exceeded/],
  ["maxCommandCount", /too many commands executed/],
  ["maxLoopIterations", /loop: too many iterations/],
  ["maxOutputSize", /total output size exceeded/],
  ["maxStringLength", /length limit exceeded/],
  ["maxLiveBytes", /live byte limit exceeded/],
];
const MUTATING = new Set(["write-file", "mkdir", "remove", "copy", "rename", "symlink", "hard-link", "chmod", "utimes", "create-exclusive", "write-lazy"]);
/** Stage selectors of 3.1: A inside B inside C inside D, and P built on C. */
export const CUMULATIVE = { A: ["A"], B: ["A", "B"], C: ["A", "B", "C"], D: ["A", "B", "C", "D"], P: ["A", "B", "C", "P"] };
/** The rejection contract of 3.6: status 2 and one line `sh2: unsupported` on standard error. */
export const rejects = (r) => r.exit === 2 && /^sh2: unsupported\n?$/.test(r.err);

/**
 * The expectation of one case on a build of `stages` (3.6, 3.7): `reject` while the build does not
 * implement the stage that holds the construct, `equal` once it does, `none` when the case is out of the
 * build's stages altogether. Stage-relative, so a stage B build runs the command substitution that a
 * stage A build rejects.
 */
export function expectation(c, stages) {
  if (c.class !== "unsupported") return stages.includes(c.stage) ? "equal" : "none";
  return stages.includes(c.from) ? "equal" : "reject";
}

/** A rejection of 3.6 ends the exec before any command runs, so it leaves no effect at all. */
const clean = (r) =>
  r.out === "" && r.hreq === undefined && r.hread === undefined && Object.keys(r.host ?? {}).length === 0 && (r.vfs.mount !== undefined || Object.keys(r.vfs).length === 0);

/** File bytes as text when they round-trip UTF-8, as base64 otherwise: lossless either way. */
function content(v) {
  const bytes = typeof v === "string" ? Buffer.from(v, "utf8") : Buffer.from(v);
  const text = bytes.toString("utf8");
  return Buffer.from(text, "utf8").equals(bytes) ? text : { base64: bytes.toString("base64") };
}

/** The complete operand of one mutating op: every field, bytes as content, numbers as JSON numbers. */
function operands(val) {
  const out = {};
  for (const [k, v] of Object.entries(val ?? {})) {
    if (v === undefined) continue;
    const name = k === "data" ? "b" : k === "mtime-ms" ? "mtimeMs" : k === "atime-ms" ? "atimeMs" : k;
    out[name] = typeof v === "bigint" ? Number(v) : v instanceof Uint8Array ? content(v) : v;
  }
  return out;
}

/** Mutating requests in order, with their operands, and the set of paths whose bytes were read. */
function requests(reqs) {
  const mutating = [];
  const read = new Set();
  for (const req of reqs) {
    for (const op of req.val?.ops ?? []) {
      if (MUTATING.has(op.tag)) mutating.push({ k: op.tag, ...operands(op.val) });
      else if (op.tag === "read-file") read.add(dec.decode(op.val.path));
    }
  }
  return { mutating, read: [...read].sort() };
}

/** The complete tree of the host-mount fixture, through its public methods; a failed read fails the capture. */
async function hostTree(fs) {
  const out = {};
  for (const path of fs.getAllPaths().sort()) {
    const st = await fs.lstat(path);
    if (st.isFile) out[path] = { k: "file", b: content(await fs.readFileBuffer(path)) };
    else if (st.isDirectory) out[path] = { k: "directory" };
    else if (st.isSymbolicLink) out[path] = { k: "symlink", t: await fs.readlink(path) };
    else throw new Error(`${path}: unknown node kind`);
  }
  return out;
}

/**
 * The complete tree of the in-kernel VFS through the ops of PT14: `all-paths`, then `lstat` for the kind
 * and `read-file` for the bytes. `read-file` clamps `len` to the remaining bytes, so `u32::MAX` reads a
 * file whole. A root that is the host mount has no in-kernel tree: the kernel answers `unsupported` to
 * `all-paths` and the mount is recorded.
 */
function kernelTree(vfs) {
  if (!vfs) throw new Error("the case ran no shell on a kernel VFS");
  const all = vfs.op({ tag: "all-paths" });
  if (all.tag === "err") {
    if (all.val.code === "unsupported") return { mount: "host" };
    throw new Error(`all-paths: ${all.val.code}`);
  }
  const out = {};
  for (const path of all.val.val.map((p) => dec.decode(p)).sort()) {
    const p = enc.encode(path);
    const info = vfs.op({ tag: "lstat", val: p });
    if (info.tag === "err") throw new Error(`lstat ${path}: ${info.val.code}`);
    const kind = info.val.val.kind;
    if (kind === "directory") out[path] = { k: "directory" };
    else if (kind === "file") {
      const r = vfs.op({ tag: "read-file", val: { path: p, offset: 0n, len: 0xffff_ffff } });
      if (r.tag === "err") throw new Error(`read-file ${path}: ${r.val.code}`);
      out[path] = { k: "file", b: content(r.val.val) };
    } else if (kind === "symlink") {
      const r = vfs.op({ tag: "read-link", val: p });
      if (r.tag === "err") throw new Error(`read-link ${path}: ${r.val.code}`);
      out[path] = { k: "symlink", t: dec.decode(r.val.val) };
    } else throw new Error(`${path}: unknown node kind ${kind}`);
  }
  return out;
}

/**
 * The final tree of one side of 3.7: the entries the case added or changed and the paths it removed, the
 * setup every build shares being excluded only when its kind and bytes are the ones captured before the
 * exec. A path the case deleted is recorded as `deleted`, so a removal is an effect of its own and never
 * reads as an untouched tree.
 */
function effectOf(before, after) {
  if (after.mount) return after;
  const out = {};
  for (const [path, entry] of Object.entries(after)) {
    if (before?.[path] !== undefined && JSON.stringify(before[path]) === JSON.stringify(entry)) continue;
    out[path] = entry;
  }
  for (const path of Object.keys(before ?? {})) if (after[path] === undefined) out[path] = { k: "deleted" };
  return out;
}

/**
 * The setup trees of one core, by the options of a case. The fixture's seeded layout and the starting VFS
 * are a deterministic function of those options and of the loaded core — the host layout is seeded by the
 * facade, the VFS by `Shell.create` — so two cases with the same setup start from the same entries, and
 * those are the only entries `effectOf` may drop. `cur` and each feature build get their own map.
 */
const CUR = {};
const setups = new WeakMap();
function setupTrees(kernel) {
  const id = kernel ? kernel.module : CUR;
  let map = setups.get(id);
  if (!map) setups.set(id, (map = new Map()));
  return map;
}

/** The limit of 3.5 that ended an exec, from the message of the refused effect. */
function limitOf(r) {
  if (r.exitCode !== 126) return undefined;
  return LIMITS.find(([, re]) => re.test(r.stderr))?.[0] ?? "unknown";
}

/**
 * Runs one case and returns its recorded result. `engine` selects the interpreter: `cur` (default)
 * or `sh2`, which only adds the reserved environment entry of 4.2. `kernel` is a feature build as
 * `test/kt.mjs` loads it (`{instantiate, module}`), through the facade's internal kernel option.
 */
export async function runCase(c, { engine = "cur", kernel, capture = true, memory } = {}) {
  const reqs = [];
  let vfs = null;
  let instance = null;
  const fixture = c.host ? new InMemoryFs(c.files ?? {}) : null;
  // `snapshotCapture` is the documented way for a capture tool to take the ordinary setup path: the
  // restored default shell keeps its VFS out of the harness, and PT14 reads that VFS. `memory` sets
  // the ceiling of the instance and reads its high-water mark, the reading of 4.9.
  const hooks = {
    snapshotCapture: true,
    ...(memory === undefined ? {} : { ceilingBytes: memory }),
    onHostCall: (r) => reqs.push(r),
    onEngine(e) {
      if (memory !== undefined) instance = e;
      const create = e.Shell.create;
      e.Shell.create = function (v, config) {
        vfs = v;
        return create.call(e.Shell, v, config);
      };
    },
  };
  const options = { env: c.env, cwd: c.cwd, executionLimits: c.limits, [INTERNAL]: { ...hooks, ...(kernel ? { kernel } : {}) } };
  if (fixture) options.fs = fixture;
  else if (c.files) options.files = c.files;
  const bash = new Bash(options);
  // The tree the case inherits, captured once per setup: `effectOf` excludes those entries only by
  // comparing kind and bytes, so a path the case changes still shows up.
  const cache = capture ? setupTrees(kernel) : null;
  const setupKey = capture ? JSON.stringify([engine, c.cwd, c.host, c.files, c.env, c.limits]) : null;
  let before = cache?.get(setupKey);
  if (cache && before === undefined) {
    before = { host: fixture ? await hostTree(fixture) : {}, vfs: kernelTree(vfs) };
    cache.set(setupKey, before);
  }
  const env = engine === "cur" ? undefined : { SENTROPIC_INTERP: engine };
  const r = await bash.exec(c.script, { stdin: c.stdin, stdinKind: c.stdinKind, args: c.args, env });
  const result = { out: r.stdout, err: r.stderr, exit: r.exitCode };
  if (r.stdoutKind === "bytes") result.outKind = "bytes";
  const limit = limitOf(r);
  if (limit) result.limit = limit;
  const { mutating, read } = requests(reqs);
  if (mutating.length) result.hreq = mutating;
  if (read.length) result.hread = read;
  if (capture) result.host = fixture ? effectOf(before.host, await hostTree(fixture)) : null;
  if (capture) result.vfs = effectOf(before.vfs, kernelTree(vfs));
  // After the exec: the peak of the instance, against the ceiling the case configured.
  if (memory !== undefined) {
    const u = instance.usage();
    result.mem = { ceiling: Number(u.ceiling), highWater: Number(u.highWater) };
  }
  return JSON.parse(JSON.stringify(result));
}

/** A feature build loaded through the internal kernel option: the module and its binding. */
export async function kernelOf(core, js = core.replace(/\.core\.wasm$/, ".js")) {
  return { module: new WebAssembly.Module(readFileSync(core)), instantiate: (await import(pathToFileURL(js).href)).instantiate };
}

/** Records every case of the hand-written sets, in place, and reports the outcome distribution. */
export async function record({ engine = "cur", kernel, dir = HAND } = {}) {
  const seen = new Map();
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".jsonl")).sort().map((f) => join(dir, f))) {
    const cases = loadSet(file);
    for (const c of cases) {
      c.expect = await runCase(inputOf(c), { engine, kernel });
      const key = `${c.class}/${c.expect.exit}`;
      seen.set(key, (seen.get(key) ?? 0) + 1);
    }
    writeSet(file, cases);
  }
  return seen;
}

/**
 * Replays the cumulative stage corpus of a build: `times` runs must agree with each other and, for
 * `cur`, with the recorded expectation. On a feature build a case the build does not hold answers to
 * the rejection contract of 3.6 instead, and every other class to the expectation of today's core.
 */
export async function replay({ engine = "cur", kernel, dir = HAND, stage, times = 2 } = {}) {
  const stages = stage ? CUMULATIVE[stage] ?? [stage] : STAGES;
  const cases = loadDir(dir).filter((c) => c.class === "unsupported" || stages.includes(c.stage));
  const contract = engine !== "cur";
  const failures = [];
  for (const c of cases) {
    const runs = [];
    for (let i = 0; i < times; i++) runs.push(await runCase(inputOf(c), { engine, kernel }));
    const actual = JSON.stringify(runs[0]);
    if (new Set(runs.map((r) => JSON.stringify(r))).size !== 1) failures.push({ id: c.id, why: "the runs differ" });
    else if (contract && expectation(c, stages) === "reject") {
      if (!rejects(runs[0]) || !clean(runs[0])) failures.push({ id: c.id, why: `no rejection of 3.6: ${actual}` });
    } else if (c.expect === undefined) failures.push({ id: c.id, why: "no recorded expectation" });
    else if (JSON.stringify(c.expect) !== actual) failures.push({ id: c.id, why: `expected ${JSON.stringify(c.expect)} got ${actual}` });
  }
  return { cases, failures };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [command = "replay", engine = "cur", stage] = process.argv.slice(2);
  if (command === "record") {
    for (const [key, n] of await record({ engine })) console.log(`recorded ${key}: ${n}`);
  } else {
    const { cases, failures } = await replay({ engine, stage });
    for (const f of failures) console.error(`FAIL ${f.id}: ${f.why}`);
    console.log(`replay: ${cases.length} cases, ${cases.length - failures.length} passed, ${failures.length} failed`);
    process.exitCode = failures.length === 0 ? 0 : 1;
  }
}
