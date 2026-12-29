// The driver loop (spec 7.3): runs one fiber to its result, serving host calls through the membrane.
// The loop is a generator so that the asynchronous form (`exec`) and the synchronous form (`execSync`)
// share one body: the generator yields a promise to await, or a tick to give the event loop a turn.
import { concat, decodeKernelText, decodeUtf8, latin1FromBytes, unsafeBytesFromLatin1, utf8, utf8Length } from "./bytes.js";
import { now as clockNow } from "./clock.js";
import { AsyncCapabilityError, KernelPoisonedError } from "./errors.js";
import { serveFetch } from "./serve-fetch.js";
import { fsState } from "./fs.js";
import { resolvePath } from "./paths.js";
import { stringLimit } from "./limits.js";
import { SPLIT_LOADER } from "./split-support.js";
// `ext.js` (`serve-custom`, `fs-batch`, `membrane`) stays off the cold path:
// extension scopes, custom commands, and the L7b host-call batcher load only
// when actually used (never for `new Bash()` plus the first `echo` with no
// options). A static relative `import()` keeps the specifier G2-clean; yielding
// its promise preserves the sync/async contract (`execSync` with host I/O or
// custom commands already rejects with `AsyncCapabilityError`).

export const loadExt = () => import("./ext.js");

export const CHUNK = 1 << 20;
const FUEL = 2_048n;
const YIELD_MS = 10;
const SCRIPT_MAX_BYTES = 3 << 20;
const FATAL_STDERR = "bash: internal error: sandbox instance failed\n";

/** Internal filesystem limit reported by mounted filesystems and the batch bridge. */
export class FsLimit extends RangeError {}

export const now = clockNow;

/** Driver-private tag for a mount entry backed by a kernel `InMemoryFs` volume (L7c D27). */
const KERNEL_VOLUME = Symbol("kernel-volume");

/** Marks mount id 1 as a kernel-backed volume; the facade holds the entry, the driver serves it. */
export function markKernelVolume(fs) {
  return Object.freeze({ [KERNEL_VOLUME]: true, fs });
}

/** Returns the branded volume of a mount entry, or null for host-adapter entries. */
export function kernelVolumeOf(entry) {
  return entry?.[KERNEL_VOLUME] ? entry.fs : null;
}

/** An object keyed by sandbox data: null prototype (EVOL S10). */
export function nullObject(entries) {
  const o = Object.create(null);
  if (entries) for (const [k, v] of entries) o[k] = v;
  return o;
}

export function envToObject(list) {
  const o = Object.create(null);
  for (const e of list) o[decodeKernelText(e.name)] = decodeKernelText(e.value);
  return o;
}

export function fatalResult(B, meter) {
  const r = { stdout: "", stderr: FATAL_STDERR, exitCode: 1, env: earlyEnv(B, []) };
  Object.defineProperty(r, "fatal", { value: true, enumerable: false });
  if (meter) Object.assign(meter, { status: "failed", stderrBytes: r.stderr.length });
  return r;
}

export function earlyEnv(B, overlay) {
  const env = nullObject(Object.entries(B.initialEnv));
  for (const [key, value] of overlay) env[key] = value;
  return env;
}

export function limitResult(B, name, { env: overlay, meter }, stderr = `bash: ${name} exceeded\n`) {
  if (meter) Object.assign(meter, { status: "limit-exceeded", limitReason: name, stderrBytes: stderr.length });
  return { stdout: "", stderr, exitCode: 126, env: earlyEnv(B, overlay) };
}

export function cancelledResult(B, reason, { env: overlay, meter }) {
  const stderr = "bash: execution aborted\n";
  if (meter) Object.assign(meter, { status: reason, limitReason: reason, stderrBytes: stderr.length });
  return { stdout: "", stderr, exitCode: 124, env: earlyEnv(B, overlay) };
}

/** Awaits the end of an asynchronous generator-driven loop. */
export async function runAsync(gen) {
  let r = gen.next();
  while (!r.done) {
    try {
      const { promise } = r.value;
      r = gen.next(await (promise || new Promise((res) => setTimeout(res, 0))));
    } catch (e) {
      r = gen.throw(e);
    }
  }
  return r.value;
}

/** Runs the loop without yielding; an awaitable request is an error. */
export function runSync(gen) {
  let r = gen.next();
  while (!r.done) {
    if (SPLIT_LOADER && r.value.sync) {
      let value;
      try {
        value = r.value.sync();
      } catch (error) {
        r = gen.throw(error);
        continue;
      }
      r = gen.next(value);
      continue;
    }
    if (r.value.promise) {
      gen.return(undefined);
      throw new AsyncCapabilityError();
    }
    r = gen.next();
  }
  return r.value;
}

/**
 * The exec generator.
 * @param {object} B internal state of the Bash
 * @param {string} script
 * @param {object} o normalized options: { env: [name, value][], envGiven, replaceEnv, cwd, rawScript, stdin: Uint8Array, args: string[], signal, bypass, parent }
 */
export function* execLoop(B, script, o) {
  // Only a lazy holder reaches this point unattached (a first `exec`); the setup has already run.
  const inst = B.holder.attachNow();
  inst.check();
  const L = B.limits;
  // Pre-checks (7.3 step 1): nothing is lowered, no kernel call is made.
  let cwd = o.cwd;
  if (cwd && !cwd.startsWith("/")) cwd = `${B.initialCwd === "/" ? "" : B.initialCwd}/${cwd}`;
  const strings = [...o.env.flat(), ...o.args, cwd ?? "", o.bypass ?? ""];
  const limit = stringLimit(strings, L.maxStringLength, B.headroom, o.env.length * 20 + o.args.length * 8);
  if (limit) return limitResult(B, limit, o);

  const utf16 = script.length;
  let scriptBytes;
  let overflow;
  let bytes;
  let authorizedReads;
  let stdin = o.stdin;
  let transferWork;
  if (o.preflight) {
    // The agent entry's pilot preflight (owner decision 04/12): bounded transfers and admission.
    const pre = yield* o.preflight(B, script, o);
    if (pre.result) return pre.result;
    ({ bytes, authorizedReads, transferWork, stdin } = pre);
  } else {
    bytes = utf8Length(script);
  }
  if (bytes > SCRIPT_MAX_BYTES || (o.meter && utf16 > 1_000_000)) {
    overflow = { utf16Units: BigInt(utf16), utf8Bytes: BigInt(bytes) };
    scriptBytes = new Uint8Array(0);
  } else scriptBytes = utf8(script);

  const x = {
    B,
    inst,
    fiber: null,
    out: [],
    err: [],
    scopes: new Set(),
    signal: o.signal,
    meter: o.meter,
    authorizedReads,
    deadline: o.deadline ?? clockNow() + L.maxExecutionTimeMs,
  };
  const engine = inst.engine;
  try {
    let reason = cancelReason(x);
    if (!reason && cwd && o.envGiven && !o.env.some(([name]) => name === "PWD")) {
      const candidate = resolvePath("/", cwd);
      if (B.userFs) {
        // Extension scope loads only on a host-backed cwd lookup (never on the
        // cold path). A static relative `import()` keeps the specifier G2-clean.
        const { ext } = yield { promise: loadExt() };
        const resolved = yield* ext.resolveHostCwd(x, cwd, candidate);
        reason = resolved.cancel;
        const path = resolved.outcome;
        if (typeof path === "string" && path.startsWith("/") &&
            !stringLimit([path], L.maxStringLength, B.headroom)) cwd = path;
      } else {
        // A kernel volume resolves the working directory physically, like a host `realpath`
        // (spec L7a 7.23). A missing directory or a lost separate volume keeps the request.
        const st = fsState(B.volumeFs ?? B.rootFs);
        try {
          // The fiber's store is attached by now; a lazy holder is taken as it is, never attached here.
          const target = st.holder.instance;
          if (!target) throw new KernelPoisonedError();
          const r = target.call(() => st.vfs.op({ tag: "real-path", val: utf8(candidate) }));
          const path = r.tag === "ok" && decodeUtf8(r.val.val);
          if (path && !stringLimit([path], L.maxStringLength, B.headroom)) cwd = path;
        } catch {
          /* keep the requested cwd */
        }
      }
    }
    x.fiber = inst.call(() =>
      engine.Fiber.spawn(B.shell, o.parent?.fiber, {
        script: scriptBytes,
        scriptOverflow: overflow,
        args: o.args.map(utf8),
        env: o.env.map(([n, v]) => ({ name: utf8(n), value: utf8(v), exported: /^[A-Za-z_][A-Za-z_0-9]*$/.test(n) })),
        replaceEnv: !!o.replaceEnv,
        cwd: cwd === undefined ? undefined : utf8(cwd),
        rawScript: !!o.rawScript,
        bypassCustom: o.bypass,
      }, transferWork),
    );
    if (o.deadline !== undefined) reason = cancelReason(x) ?? reason;
    reason ??= o.signal?.aborted ? "aborted" : undefined;
    if (reason) return finish(x, cancel(x, reason));
    // stdin in chunks of at most 1 MiB, the last with `last = true`.
    let pos = 0;
    do {
      if (o.deadline !== undefined) {
        reason = cancelReason(x);
        if (reason) return finish(x, cancel(x, reason));
      }
      const end = Math.min(stdin.length, pos + CHUNK);
      const last = end >= stdin.length;
      const chunk = stdin.subarray(pos, end);
      inst.call(() => x.fiber.writeStdin(chunk, last));
      pos = end;
    } while (pos < stdin.length);

    let lastYield = clockNow();
    let step = inst.call(() => x.fiber.run(FUEL));
    for (;;) {
      if (step.tag === "done") return finish(x, step.val);
      drain(x);
      let reason = cancelReason(x);
      if (reason) return finish(x, cancel(x, reason));
      if (clockNow() - lastYield >= YIELD_MS) {
        yield { tick: true };
        lastYield = clockNow();
        reason = cancelReason(x);
        if (reason) return finish(x, cancel(x, reason));
      }
      if (SPLIT_LOADER && step.tag === "load-module") {
        x.fsReadSnapshot = undefined;
        const installer = inst.installer;
        if (!installer) {
          inst.poison();
          throw new KernelPoisonedError();
        }
        const { epoch, mask } = step.val;
        const wait = { signal: x.signal, deadline: x.deadline };
        // runSync uses the compiled-module path without starting asynchronous preparation.
        const installed = yield {
          get promise() { return installer.ensure(mask, wait); },
          sync: () => installer.ensureSync(mask, wait),
        };
        inst.check();
        reason = !installed.ok && installed.kind !== "unavailable" ? installed.kind : cancelReason(x);
        if (reason) return finish(x, cancel(x, reason));
        const outcome = installed.ok ? { tag: "completed" } : { tag: "failed", val: new Uint8Array(0) };
        step = inst.call(() => x.fiber.resume(epoch, outcome, 0n));
        continue;
      }
      if (step.tag === "out-of-fuel") {
        step = inst.call(() => x.fiber.run(FUEL));
        continue;
      }
      // host-call
      const served = yield* serve(x, step.val);
      reason = served.cancel ?? (o.deadline === undefined ? undefined : cancelReason(x));
      if (reason) return finish(x, cancel(x, reason));
      step = inst.call(() => x.fiber.resume(step.val.epoch, served.outcome, served.work));
    }
  } catch (e) {
    if (e instanceof KernelPoisonedError) return fatalResult(B, o.meter);
    if (!x.fiber && e?.code === "ceiling") return limitResult(B, e.detail || "memory-ceiling", o);
    throw e;
  } finally {
    x.fsReadSnapshot = undefined;
    for (const s of x.scopes) s.revoke();
    if (x.fiber && !inst.poisoned) {
      try {
        x.fiber[Symbol.dispose]();
      } catch {
        /* disposal of a handle never fails an exec */
      }
    }
  }
}

export function cancelReason(x) {
  if (x.signal?.aborted) return "aborted";
  if (x.deadline !== undefined && clockNow() >= x.deadline) return "deadline";
}

function cancel(x, reason) {
  for (const s of x.scopes) s.revoke();
  return x.inst.call(() => x.fiber.cancel(reason));
}

function drain(x) {
  const { B, inst, fiber } = x;
  const take = (fn, cb) => {
    for (let v; (v = inst.call(fn)).length; ) cb(v);
  };
  take(() => fiber.takeStdout(CHUNK), (b) => x.out.push(b));
  take(() => fiber.takeStderr(CHUNK), (b) => x.err.push(b));
  if (B.coverage) {
    const features = (inst.coverageFeatures ??= inst.call(() => inst.engine.coverageFeatures()));
    take(() => fiber.takeCoverage(4096), (ids) => {
      for (const id of ids) {
        const f = features[id];
        if (f !== undefined && !(B.browser && f.startsWith("cmd:flag:"))) B.coverage.hit(f);
      }
    });
  }
  if (B.trace) {
    take(() => fiber.takeTrace(256), (evs) => {
      for (const e of evs) {
        const out = { category: e.category, name: e.name, durationMs: e.durationMs };
        if (e.details.length) {
          out.details = nullObject();
          for (const d of e.details) out.details[d.key] = d.value.tag === "number" ? d.value.val : decodeUtf8(d.value.val);
        }
        B.trace(out);
      }
    });
  }
}

function finish(x, er) {
  drain(x);
  const env = envToObject(er.env);
  const { meter } = x;
  let stderr = decodeKernelText(concat(x.err), meter && ((bytes) => { meter.stderrBytes = bytes; }));
  const aborted = er.status === "aborted" || er.status === "deadline";
  if (!x.err.length) {
    if (er.status === "limit-exceeded" && er.limitName) {
      stderr = `bash: ${er.limitName} exceeded\n`;
    }
    if (aborted) stderr = "bash: execution aborted\n";
    if (meter) meter.stderrBytes = stderr.length;
  }
  const bytes = concat(x.out);
  const stdout = er.stdoutKind === "bytes" ? latin1FromBytes(bytes) :
    decodeKernelText(bytes, meter && ((size) => { meter.stdoutBytes = size; }));
  const r = {
    stdout,
    stderr,
    exitCode: er.exitCode,
    env,
  };
  if (er.stdoutKind === "bytes") r.stdoutKind = "bytes";
  if (meter) {
    meter.status = er.status;
    meter.limitReason = aborted ? er.status : er.limitName;
    if (er.stdoutKind === "bytes") meter.stdoutBytes = bytes.length;
  }
  return r;
}

// ---------------------------------------------------------------------------------------- host calls

/**
 * Serves one `fs-batch` against a kernel-backed volume (L7c D27), synchronously.
 * Every op runs in order through the volume owner's `Instance.call(() => vfs.op(op))`,
 * so the result records keep the existing WIT forms; ops the volume does not
 * implement (L7a: links, chmod, lazy, ...) come back `unsupported` from the volume itself.
 * The serialized request and the aggregate response are each bounded by
 * `min(1 MiB, floor(requesting shell headroom / 2))`, counting the encoded records
 * and their variable-length payloads. An oversized request reaches zero volume ops;
 * on response overflow the batch stops with its completed mutations visible and no
 * partial listing is delivered. Either overflow resumes the execution fiber once at
 * the same epoch with `limit-exceeded("headroom")` (the fiber ends that exec with 126).
 * A lost volume yields an ordinary `io` error per op and zero guest calls to its owner.
 */
/** Served outcome of one synchronous volume batch; exported for the L7c bound tests. */
export function serveKernelVolume(x, pc, volFs) {
  const ops = pc.req.val.ops;
  const bound = Math.min(1 << 20, x.B.headroom / 2);
  const st = fsState(volFs);
  // A lazy holder behind a mount is never attached from here: an unattached one gives `io` per op, as a
  // lost one does.
  const target = st.holder.instance;
  const io = (op) => ({ tag: "err", val: { code: "io",
    path: op.tag === "symlink" ? op.val.target : op.val instanceof Uint8Array ? op.val
      : op.val?.path ?? op.val?.root ?? op.val?.source ?? utf8("/") } });
  if (!target || target.poisoned) return { outcome: { tag: "fs", val: ops.map(io) } };
  let request = 0;
  for (const op of ops) request += REQ_FIXED + payloadBytes(op.val);
  if (request > bound) return { outcome: { tag: "limit-exceeded", val: "headroom" } };
  const results = [];
  let response = 0;
  let spent = 0n;
  for (const op of ops) {
    const traversal = op.tag === "read-dir" ? x.B.limits?.maxTraversalWork : undefined;
    const remaining = pc.workRemaining === undefined ? undefined : pc.workRemaining - spent;
    const aggregateFirst = remaining !== undefined && traversal !== undefined && remaining < BigInt(traversal);
    const work = aggregateFirst ? remaining : traversal === undefined ? undefined : BigInt(traversal);
    let r;
    try {
      if (work === undefined) r = target.call(() => st.vfs.op(op));
      else {
        const entries = BigInt(x.B.limits?.maxTraversalEntries ?? -1);
        const scan = target.call(() => st.vfs.op(op, work, entries));
        const entriesExceeded = scan.visited < 0n;
        const visited = entriesExceeded ? ~scan.visited : scan.visited;
        r = scan.result;
        if (remaining !== undefined) spent += aggregateFirst || visited <= work ? visited : work;
        if (entriesExceeded) return { outcome: { tag: "limit-exceeded", val: "maxTraversalEntries" }, work: spent };
      }
    } catch {
      // The volume was lost mid-batch: the remaining ops report `io` without
      // touching the failed owner again.
      return { outcome: { tag: "fs", val: [...results, ...ops.slice(results.length).map(io)] }, work: spent };
    }
    if (work !== undefined && r.tag === "err" && r.val.code === "too-large") {
      if (aggregateFirst) return { outcome: { tag: "fs", val: [] }, work: spent };
      return { outcome: { tag: "limit-exceeded", val: "maxTraversalWork" }, work: spent };
    }
    response += resultSize(r);
    if (response > bound) return { outcome: { tag: "limit-exceeded", val: "headroom" }, work: spent };
    results.push(r);
  }
  return { outcome: { tag: "fs", val: results }, work: spent };
}

/** Fixed per-record sizes for the synchronous mount bounds (the kernel batch gate uses 72 per op). */
const REQ_FIXED = 72;
const RES_FIXED = 16;

function payloadBytes(v) {
  if (v instanceof Uint8Array) return v.length;
  if (!v || typeof v !== "object") return 0;
  let n = 0;
  for (const e of Array.isArray(v) ? v : Object.values(v)) {
    if (e && typeof e === "object") n += payloadBytes(e);
  }
  return n;
}

function resultSize(r) {
  if (r.tag === "err") return RES_FIXED + r.val.path.length;
  const { tag, val } = r.val;
  if (tag === "path" || tag === "data") return RES_FIXED + val.length;
  if (tag === "paths") return RES_FIXED + val.reduce((n, p) => n + 8 + p.length, 0);
  if (tag === "entries") return RES_FIXED + val.reduce((n, e) => n + 12 + e.name.length, 0);
  if (tag === "entries-plus") return RES_FIXED + val.reduce((n, e) => n + 56 + e.path.length, 0);
  return RES_FIXED + 32;
}

function* serve(x, pc) {
  const B = x.B;
  const req = pc.req;
  if (req.tag !== "fs-batch" && req.tag !== "trace-clock") x.fsReadSnapshot = undefined;
  if (req.tag === "trace-clock") {
    const ns = B.hooks?.traceClockNs ? BigInt(B.hooks.traceClockNs()) : BigInt(Math.round(clockNow() * 1e6));
    return { outcome: { tag: "clock", val: { wallMs: 0n, monotonicNs: ns } } };
  }
  B.hooks?.onHostCall?.(req);
  switch (req.tag) {
    case "lazy-file":
    case "custom-command": {
      if (B.authorizeAgentRead && !B.authorizeAgentRead(x.authorizedReads, req.val)) {
        return { outcome: { tag: "denied" } };
      }
      const { ext } = yield { promise: loadExt() };
      return yield* ext.serveCustom(x, pc.epoch, req.val);
    }
    case "fetch": {
      if (!Object.hasOwn(B, "fetchHandler") || typeof B.fetchHandler !== "function") return { outcome: { tag: "denied" } };
      const { ext } = yield { promise: loadExt() };
      return yield* serveFetch(x, pc, ext, CHUNK, cancelReason);
    }
    case "sleep": {
      if (!B.sleep) return { outcome: { tag: "denied" } };
      const { ext } = yield { promise: loadExt() };
      return yield* ext.serveExtension(x, (scope) => scope.guard(B.sleep)(Number(req.val)).then(() => ({ tag: "completed" })), { tag: "failed", val: utf8("sleep failed") });
    }
    case "fs-batch": {
      // A kernel-backed volume is served synchronously against the owning Vfs:
      // no promises, no public FS callbacks, no yields for FS I/O.
      const volFs = kernelVolumeOf(B.mounts.get(req.val.mountId));
      if (volFs) return serveKernelVolume(x, pc, volFs);
      const { ext } = yield { promise: loadExt() };
      return yield* ext.serveFsBatch(x, req.val, ext.serveExtension);
    }
    default:
      return { outcome: { tag: "denied" } };
  }
}

export const hostPathHints = new Set();

/** Registers host path prefixes that must never appear in the stderr of a failed command (node loader). */
export function addHostPathHints(...paths) {
  for (const p of paths) {
    if (p && p !== "/") hostPathHints.add(p);
  }
}
