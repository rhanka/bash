// The BC-1 replay runner: one corpus case on today's core (`cur`) or on a feature build with `sh2`
// selected, capturing both parts of the result of spec 3.7. Streams: standard output, standard error,
// exit status, limit name. Side effects: the fixture tree (path, kind, bytes), the ordered mutating
// requests of the fiber-to-host boundary, the paths read through the host, and the kernel tree read
// back through `all-paths` and `read-file` (point PT14). The selector of 4.2 is the reserved
// `SENTROPIC_INTERP` entry of the exec environment: the runner adds it alone and never records it.
import { readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { Bash, InMemoryFs } from "../../../host/index.js";
import { inputOf, loadDir, loadSet, writeSet } from "./case.mjs";

export const INTERNAL = Symbol.for("@sentropic/bash.internal");
const HAND = fileURLToPath(new URL("../corpus/hand/", import.meta.url));
const dec = new TextDecoder();
/** Limits of 3.5, named in the message of a refused effect; the kernel names some of them only. */
const LIMITS = ["maxWorkUnits", "maxCommandCount", "maxLoopIterations", "maxStringLength", "maxOutputSize", "maxLiveBytes"];
const MUTATING = new Set(["write-file", "mkdir", "remove", "copy", "rename", "symlink", "hard-link", "chmod", "utimes", "create-exclusive", "write-lazy"]);

/** The path an operation names, whichever field carries it. */
function opPath(val) {
  const p = val?.path ?? val?.target ?? val?.source ?? val?.root;
  return p === undefined ? "" : dec.decode(p);
}

/** The tree of a filesystem as a map of path to `{k, b?, t?}`, through its public methods. */
async function tree(fs) {
  const out = new Map();
  for (const path of fs.getAllPaths()) {
    try {
      const st = await fs.lstat(path);
      if (st.isFile) out.set(path, { k: "file", b: content(await fs.readFileBuffer(path)) });
      else if (st.isSymbolicLink) out.set(path, { k: "symlink", t: await fs.readlink(path) });
      else if (st.isDirectory) out.set(path, { k: "directory" });
    } catch {
      // a path that cannot be read back holds no observable state
    }
  }
  return out;
}

/** File bytes as text when they round-trip UTF-8, as base64 otherwise. */
function content(bytes) {
  const text = dec.decode(bytes);
  return Buffer.from(text, "utf8").equals(Buffer.from(bytes)) ? text : { base64: Buffer.from(bytes).toString("base64") };
}

/** The entries whose form differs between two trees; `null` marks a removed path. */
function diff(before, after) {
  const out = {};
  for (const path of [...new Set([...before.keys(), ...after.keys()])].sort()) {
    const a = before.get(path) ?? null;
    const b = after.get(path) ?? null;
    if (JSON.stringify(a) !== JSON.stringify(b)) out[path] = b;
  }
  return out;
}

/** Mutating requests in order, and the set of paths whose bytes were read. */
function requests(reqs) {
  const mutating = [];
  const read = new Set();
  for (const req of reqs) {
    for (const op of req.val?.ops ?? []) {
      if (MUTATING.has(op.tag)) mutating.push({ k: op.tag, p: opPath(op.val), n: op.val?.data?.length ?? 0 });
      else if (op.tag === "read-file") read.add(opPath(op.val));
    }
  }
  return { mutating, read: [...read].sort() };
}

/**
 * Runs one case and returns its recorded result. `engine` selects the interpreter: `cur` (default)
 * or `sh2`, which only adds the reserved environment entry of 4.2.
 */
export async function runCase(c, { engine = "cur", capture = true } = {}) {
  const reqs = [];
  const fixture = c.host ? new InMemoryFs(c.files ?? {}) : null;
  const options = { env: c.env, cwd: c.cwd, executionLimits: c.limits, [INTERNAL]: { onHostCall: (r) => reqs.push(r) } };
  if (fixture) options.fs = fixture;
  else if (c.files) options.files = c.files;
  const bash = new Bash(options);
  const before = capture ? await tree(bash.fs) : null;
  const env = engine === "cur" ? undefined : { SENTROPIC_INTERP: engine };
  const r = await bash.exec(c.script, { stdin: c.stdin, stdinKind: c.stdinKind, args: c.args, env });
  const result = { out: r.stdout, err: r.stderr, exit: r.exitCode };
  const limit = r.exitCode === 126 ? LIMITS.find((name) => r.stderr.includes(name)) : undefined;
  if (limit) result.limit = limit;
  const { mutating, read } = requests(reqs);
  if (capture && fixture) result.host = diff(before, await tree(fixture));
  if (mutating.length) result.hreq = mutating;
  if (read.length) result.hread = read;
  if (capture) result.vfs = diff(before, await tree(bash.fs));
  return JSON.parse(JSON.stringify(result));
}

/** Records every case of the hand-written sets, in place, and reports the outcome distribution. */
export async function record({ engine = "cur", dir = HAND } = {}) {
  const seen = new Map();
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".jsonl")).sort().map((f) => join(dir, f))) {
    const cases = loadSet(file);
    for (const c of cases) {
      c.expect = await runCase(inputOf(c), { engine });
      const key = `${c.class}/${c.expect.exit}`;
      seen.set(key, (seen.get(key) ?? 0) + 1);
    }
    writeSet(file, cases);
  }
  return seen;
}

/** Replays every case: `times` runs must agree with each other and with the recorded expectation. */
export async function replay({ engine = "cur", dir = HAND, times = 2 } = {}) {
  const cases = loadDir(dir);
  const failures = [];
  for (const c of cases) {
    const runs = [];
    for (let i = 0; i < times; i++) runs.push(await runCase(inputOf(c), { engine }));
    const actual = JSON.stringify(runs[0]);
    if (new Set(runs.map((r) => JSON.stringify(r))).size !== 1) failures.push({ id: c.id, why: "the runs differ" });
    else if (c.expect === undefined) failures.push({ id: c.id, why: "no recorded expectation" });
    else if (JSON.stringify(c.expect) !== actual) failures.push({ id: c.id, why: `expected ${JSON.stringify(c.expect)} got ${actual}` });
  }
  return { cases, failures };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [command = "replay", engine = "cur"] = process.argv.slice(2);
  if (command === "record") {
    for (const [key, n] of await record({ engine })) console.log(`recorded ${key}: ${n}`);
  } else {
    const { cases, failures } = await replay({ engine });
    for (const f of failures) console.error(`FAIL ${f.id}: ${f.why}`);
    console.log(`replay: ${cases.length} cases, ${cases.length - failures.length} passed, ${failures.length} failed`);
    process.exitCode = failures.length === 0 ? 0 : 1;
  }
}
