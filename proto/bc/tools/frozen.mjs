// The replay set of spec 3.7 and its classification: the 120 ids frozen by spike C0 (committed by
// lot BC-0) replayed on `cur` and on a feature build of 4.2, each case read against the expectation
// committed with it (3.7, Expected results) — the snapshot the parity oracle recorded, never a fresh
// run of today's core. A build that reproduces `cur` reproduces `cur`'s divergences from bash, and
// those show up as `fail`: the divergence rows of `test/parity` are what makes them expected. A
// rejection of 3.6 counts as one only when it is the whole observable of its stage: the status and the
// single line, nothing on standard output or in the tree beyond what the statements before the rejected
// one print and leave, and nothing of the statements after it, which never ran (`breachOf`). That
// boundary is the first statement of the script the stage of the build does not hold, and what the
// statements before it answer to is the committed expectation for the steps that completed and today's
// core on the truncated step for the rejected one (3.7, Expected results). A rejection whose boundary
// cannot be established is a `fail`, never an `unsupported` that would hide the build.
// Two gaps of the parity suites are mirrored here so that the reading is not polluted by them (see
// `engineOf` and `create`).
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { defineCommand } from "../../../host/index.js";
import sentropic from "../../../harness/parity/sentropic-adapter.mjs";
import { compare, formatDiffs } from "../../../harness/parity/compare.mjs";
import { diffFs, filterTraceEvent, runCase } from "../../../harness/parity/run.mjs";
import { loadCases, validateSnapshot } from "../../../harness/parity/validate.mjs";
import { check } from "./generate.mjs";
import { INTERNAL, rejects } from "./run.mjs";

const ROOT = fileURLToPath(new URL("../../../", import.meta.url));
const CASES = join(ROOT, "test/cases");
const REPLAY = join(ROOT, "proto/bc/corpus/replay.txt");
/** The lots that the classification of 3.7 covers. */
export const LOTS = ["l2", "l3", "l4", "l5"];

/** The 120 ids frozen by spike C0, or `null` while lot BC-0 has not committed them. */
export function replayIds(file = REPLAY) {
  return existsSync(file) ? readFileSync(file, "utf8").split("\n").map((l) => l.trim()).filter(Boolean) : null;
}

/**
 * The engine options of one run: the kernel build of 4.2 (the facade's internal option, the mechanism
 * of `test/kt.mjs`) and the command shims that the parity suites of l3 and l5 install.
 */
function engineOf(engine, kernel) {
  const options = { ...engine, ...(kernel ? { [INTERNAL]: { ...engine?.[INTERNAL], kernel } } : {}) };
  // `test/parity/l5.test.mjs` builds `customCommands` from `customExecCommands`; cases of l5 use them.
  const { customExecCommands: scripts, ...rest } = options;
  if (!scripts) return options;
  const shims = Object.entries(scripts).map(([name, script]) => defineCommand(name, (_args, ctx) => ctx.exec(script)));
  return { ...rest, customCommands: [...(rest.customCommands ?? []), ...shims] };
}

/**
 * The rejection contract of 3.6 is the whole observable of the statement that ends the exec: status 2 and
 * the single line on standard error, and nothing of the statements that never ran. The statements before
 * it do run, so their output and their effects are legitimate; the boundary between the two is placed by
 * `boundaryOf` from the stage of the build, and the steps that completed before the rejected one answer
 * to their committed expectation like any other case — a wrong stream, status or effect there is the
 * build's, never the contract's.
 *
 * Nothing of the committed step itself is accepted as a prefix: a prefix of a complete step does not
 * prove that its statements were reached, and a snapshot that declares no tree would say nothing about
 * the filesystem at all. What the statements before the boundary answer to is today's core on the
 * truncated case instead (`truncated`), so both parts of the result are established at the boundary.
 *
 * @param {{reject: {at: number, stdout: string, diff: object}, done: object[],
 *          trace: object[], coverage: object[]}} ad what the build did before and at the rejection.
 * @param {object} obj the case, in the shape the parity harness takes.
 * @param {{steps?: object[], trace?: object[], coverage?: object[]}} snap its committed expectation.
 * @param {string | undefined} stage the stage of the build of 4.2, when the caller declares one.
 * @returns {Promise<string | undefined>} why it is not the contract's own, `undefined` when it is.
 */
export async function breachOf(ad, obj, snap, stage) {
  const { at, stdout, kind, diff } = ad.reject;
  const want = snap.steps ?? [];
  if (at >= want.length) return `the rejection of 3.6 ends step ${at} of a case of ${want.length} step(s)`;
  const done = compare({ steps: want.slice(0, at) }, { steps: ad.done });
  if (done.length) return `the rejection of 3.6 came with ${formatDiffs(done)}`;
  if (stage === undefined) return "the build of 4.2 declares no stage, so the boundary of its rejection is not established";
  const script = obj.steps?.[at]?.script;
  if (typeof script !== "string") return `the script of step ${at} is not text, so the boundary of its rejection is not established`;
  const bound = boundaryOf(script, stage);
  if (bound === null) return `the script of step ${at} stays inside stage ${stage}, so its rejection is no rejection of 3.6`;
  const exp = await truncated(obj, at, bound.prefix);
  if (exp === null) return `the case of step ${at} truncated at its boundary does not run on today's core`;
  const bad = [];
  const prior = exp.steps[at];
  // The single line of 3.6 is the whole of standard error, so the statements before the boundary write
  // nothing there; the output of the rejected step is theirs and none of it comes from further on.
  if (prior.stderr !== "") bad.push(`standard error ${JSON.stringify(prior.stderr)} from the statements before the boundary`);
  if (prior.stdout !== stdout) bad.push(`standard output ${JSON.stringify(stdout)} where the statements before the boundary print ${JSON.stringify(prior.stdout)}`);
  const parts = ["fs", ...["trace", "coverage"].filter((k) => Object.hasOwn(snap, k))].filter((k) => Object.hasOwn(exp, k));
  // The build's buffer holds the events as the kernel emitted them and the expectation holds them masked,
  // so the comparison masks them here, once. An event the harness refuses is the build's own: a reading of
  // the build never throws out of a classification.
  let trace;
  try {
    trace = (ad.trace ?? []).map(filterTraceEvent);
  } catch (e) {
    return `the rejection of 3.6 came with a trace the harness refuses: ${e.message}`;
  }
  const act = { fs: diff, trace, coverage: ad.coverage };
  const diffs = compare(Object.fromEntries(parts.map((k) => [k, exp[k]])), Object.fromEntries(parts.map((k) => [k, act[k]])));
  if ((prior.stdoutKind ?? "text") !== (kind ?? "text")) bad.push(`standard output kind ${kind ?? "text"} where the statements before the boundary write ${prior.stdoutKind ?? "text"}`);
  if (diffs.length) bad.push(formatDiffs(diffs));
  return bad.length ? `the rejection of 3.6 came with ${bad.join(" and ")}` : undefined;
}

/** The words that open a construct holding statements of their own: a `;` inside them is no boundary. */
const COMPOUND = /\b(if|then|elif|else|fi|for|while|until|do|done|case|esac|select|function)\b/;

/**
 * The offset of the `q` that closes the quote opened at `i`, or `-1` when it is not closed. Inside a double
 * quote and a backtick the expansions nest with their own quotes, so their `q` does not close it; a plain
 * `'...'` reads no escape and `$'...'` reads its own (`esc`).
 */
function closeOf(script, i, q, esc = q !== "'") {
  for (let j = i + 1; j < script.length; j++) {
    const c = script[j];
    if (c === "\\" && esc) j++;
    else if (c === q) return j;
    else if (q !== "'" && c === "$" && (script[j + 1] === "(" || script[j + 1] === "{")) {
      j = endOf(script, j + 2, script[j + 1] === "(" ? ")" : "}");
      if (j < 0) return -1;
    } else if (q !== "'" && c === "`") {
      j = closeOf(script, j, "`");
      if (j < 0) return -1;
    } else if (q === "`" && (c === "'" || c === '"')) {
      j = closeOf(script, j, c);
      if (j < 0) return -1;
    }
  }
  return -1;
}

/**
 * The offset of the `close` that ends the expansion or the group opened one or two bytes before `from`, or
 * `-1` when it is not closed: the quotes inside are skipped whole and the same bracket nests, so `$((1+2))`
 * and `$(echo ")")` each read as one construct.
 */
function endOf(script, from, close) {
  let depth = 1;
  for (let j = from; j < script.length; j++) {
    const c = script[j];
    if (c === "\\") j++;
    else if (c === "$" && script[j + 1] === "'") {
      j = closeOf(script, j + 1, "'", true);
      if (j < 0) return -1;
    } else if (c === "'" || c === '"' || c === "`") {
      j = closeOf(script, j, c);
      if (j < 0) return -1;
    } else if (c === close) depth--;
    else if (c === (close === ")" ? "(" : "{")) depth++;
    if (depth === 0) return j;
  }
  return -1;
}

/**
 * The statements of one script, as `{start, end}` offsets into it, or `null` when its top-level boundaries
 * are not established. Quotes, comments, `$( ... )`, `( ... )`, `{ ... }` and `${ ... }` are skipped, with
 * the quotes an expansion holds inside a double quote or a backtick; a here-document, a `;;` alternation or
 * a compound word hold statements of their own, so a script that carries one reads as a single statement
 * and its boundary is taken as a whole. An `&&` or `||` list stays inside its statement: 4.4 compiles a
 * top-level statement before it runs it, so a rejection of the list runs no command of it.
 */
export function statements(script) {
  if (/<<|;;/.test(script) || COMPOUND.test(script)) return null;
  const out = [];
  const open = [];
  let start = 0;
  for (let i = 0; i < script.length; i++) {
    const c = script[i];
    if (c === "\\") i++;
    else if (c === "$" && script[i + 1] === "'") {
      const j = closeOf(script, i + 1, "'", true);
      if (j < 0) return null;
      i = j;
    } else if (c === "'" || c === '"' || c === "`") {
      const j = closeOf(script, i, c);
      if (j < 0) return null;
      i = j;
    } else if (c === "#" && (i === 0 || /[\s;&|(]/.test(script[i - 1]))) {
      const j = script.indexOf("\n", i);
      if (j < 0) break;
      i = j - 1;
    } else if (c === "$" && script[i + 1] === "{") {
      open.push("}");
      i++;
    } else if (c === "(" || c === "{") open.push(c === "(" ? ")" : "}");
    else if (c === ")" || c === "}") {
      if (open.pop() !== c) return null;
    } else if (open.length === 0 && (c === ";" || c === "\n")) {
      out.push({ start, end: i });
      start = i + 1;
    }
  }
  if (open.length) return null;
  if (start < script.length) out.push({ start, end: script.length });
  // Trimmed, so that a statement the separator indented still reads as itself to the stage scan.
  const body = [];
  for (const { start: s, end: e } of out) {
    const text = script.slice(s, e);
    const from = s + text.length - text.trimStart().length;
    const to = s + text.trimEnd().length;
    if (to > from) body.push({ start: from, end: to });
  }
  return body.length ? body : null;
}

/**
 * Where the build of `stage` stops, as `{at, prefix}`: the first statement the stage does not hold — the
 * one 3.6 rejects before any command of it runs — and the script of the statements before it, which do
 * run. `null` when every statement stays inside the stage: the build then rejected input it holds, which
 * is no rejection of 3.6 at all.
 */
export function boundaryOf(script, stage) {
  const stmts = statements(script) ?? [{ start: 0, end: script.length }];
  const at = stmts.findIndex((s) => check(stage, script.slice(s.start, s.end)).length > 0);
  if (at < 0) return null;
  return { at, prefix: at === 0 ? "" : script.slice(0, stmts[at - 1].end) };
}

/**
 * Today's core on the truncated case: the steps that completed, then the statements before the boundary of
 * the rejected step, run through the facade as the parity harness runs a case. It is 3.7's expectation for
 * a script that has no committed snapshot of its own (Expected results: today's core at the base commit).
 * @returns {Promise<{steps: object[], fs?: object[], trace?: object[], coverage?: object[]} | null>}
 */
async function truncated(obj, at, prefix) {
  const steps = [...obj.steps.slice(0, at), { ...obj.steps[at], script: prefix }];
  const r = await runCase(adapter({ engine: "cur" }), { ...obj, capture: { ...obj.capture, fs: true }, steps });
  return r.outcome === "ok" ? r.result : null;
}

/** An adapter on the case protocol of `harness/parity`: `cur`, or a feature build with `sh2`. */
export function adapter({ engine = "cur", kernel } = {}) {
  const build = {
    name: sentropic.name,
    version: sentropic.version,
    /** Set by the exec of a build that ended with the contract of 3.6: the case is `unsupported`. */
    rejected: false,
    /** What that rejection emitted and left behind, read against the committed expectation. */
    reject: null,
    /** The steps that did complete, as `runCase` records them: their observable is not the rejection's. */
    done: [],
    /**
     * Their trace, raw as the kernel emits it, and their coverage, with what the reached statements of the
     * rejected step produced: `runCase` masks the events it drains and `breachOf` the ones it compares.
     */
    trace: [],
    coverage: [],
    async create(init) {
      build.rejected = false;
      build.reject = null;
      build.done = [];
      build.trace = [];
      build.coverage = [];
      const lim = init.engine?.executionLimits ?? {};
      const session = await sentropic.create({ ...init, engine: engineOf(init.engine, kernel) });
      // `test/parity/l4.test.mjs`: the host fs API caps a path at `maxStringLength` (EFBIG), so listing
      // the VFS of `cap-string-and-array` (`maxStringLength: 8`) throws; that run writes no file, so
      // its listing counts as empty.
      const readFs = session.readFs.bind(session);
      const capped =
        lim.maxStringLength === 8 && lim.maxArrayElements === 3
          ? () =>
              readFs().catch((e) => {
                if (String(e?.message).startsWith("EFBIG")) return new Map();
                throw e;
              })
          : readFs;
      // The tree the case inherits: the rejection is read against the effects of the whole exec, which are
      // the ones the statements before its boundary leave.
      const start = engine === "cur" ? null : await capped();
      const run = {
        ...session,
        readFs: capped,
        async exec(step) {
          if (engine === "cur") return session.exec(step);
          const r = await session.exec({ ...step, env: { ...step.env, SENTROPIC_INTERP: engine } });
          // The events of this step belong to whatever it reached, before a rejection as after it, and
          // they stay raw: an event masked here would fail the masking `runCase` applies in turn.
          if (init.capture?.trace) build.trace.push(...session.takeTrace());
          if (init.capture?.coverage) build.coverage.push(...session.takeCoverage());
          // A build that does not implement the construct ends the exec with the contract of 3.6: the
          // step is recorded before it throws, so the run stays a classification and never a defect.
          if (!rejects({ exit: r.exitCode, err: r.stderr })) {
            const res = { stdout: r.stdout, stderr: r.stderr, exitCode: r.exitCode, env: { ...r.env } };
            if (r.stdoutKind !== undefined) res.stdoutKind = r.stdoutKind;
            build.done.push(res);
            return r;
          }
          build.reject = { at: build.done.length, stdout: r.stdout, kind: r.stdoutKind, diff: diffFs(start, await capped()) };
          build.rejected = true;
          throw Object.assign(new Error("unsupported"), { code: "UNSUPPORTED" });
        },
      };
      if (engine === "cur") return run;
      // The wrapper drains the session after each step and `runCase` drains the case after each step
      // (`harness/parity/run.mjs`): the build deals what it has not dealt yet, so the events of a step
      // reach the result once and those of a rejected step stay for the reading of its boundary.
      let traced = 0;
      let covered = 0;
      return {
        ...run,
        takeTrace() {
          const out = build.trace.slice(traced);
          traced = build.trace.length;
          return out;
        },
        takeCoverage() {
          const out = build.coverage.slice(covered);
          covered = build.coverage.length;
          return out;
        },
      };
    },
  };
  return build;
}

/** The committed expectation of one case of `test/cases`: the snapshot recorded with it (3.7). */
function expectationOf(entry) {
  const file = join(CASES, `${entry.snapRel}.snap.json`);
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  if (snap.case !== entry.id || snap.caseHash !== entry.hash) throw new Error(`${file}: not the snapshot of ${entry.id}`);
  return snap;
}

/** What one case did on one build: its result, the rejection of 3.6, or the reason the harness stopped. */
async function outcomeOf(ad, obj, snap, stage) {
  const r = await runCase(ad, obj);
  if (ad.rejected) {
    const breach = await breachOf(ad, obj, snap, stage);
    return breach === undefined ? { kind: "unsupported" } : { kind: "defect", reason: breach };
  }
  if (r.outcome === "ok") return { kind: "ok", result: r.result };
  return { kind: "defect", reason: `step ${r.defect.step}: ${r.defect.message}` };
}

/** The parts of a result that 3.7 compares, as both the snapshot and the run spell them. */
const PARTS = ["steps", "fs", "trace", "coverage"];

/**
 * The reading of 3.7 for one case on one build: `pass` and `fail` against the committed expectation,
 * `unsupported` when the build rejects the construct (3.6), and `defect` when the harness cannot create
 * the case at all — a limitation of the corpus, not a reading of the build.
 */
function statusOf(snap, act) {
  if (snap.status === "engine-defect") return { status: "defect", reason: `engine-defect at step ${snap.defect.step}` };
  if (act.kind === "unsupported") return { status: "unsupported" };
  if (act.kind === "defect") {
    return act.reason.startsWith("step -1: ") ? { status: "defect", reason: act.reason } : { status: "fail", reason: act.reason };
  }
  const parts = PARTS.filter((k) => Object.hasOwn(snap, k) && Object.hasOwn(act.result, k));
  const diffs = compare(Object.fromEntries(parts.map((k) => [k, snap[k]])), Object.fromEntries(parts.map((k) => [k, act.result[k]])));
  return diffs.length ? { status: "fail", reason: formatDiffs(diffs) } : { status: "pass" };
}

/**
 * Classifies the committed cases of `l2` to `l5`, or the given ids, on one build, against the
 * expectations committed with them (3.7). `stage` is the stage of a build of 4.2: it places the boundary
 * of a rejection of 3.6, and a rejection it cannot be read at is a `fail`.
 * @returns {Promise<{id: string, status: string, reason?: string}[]>}
 */
export async function classify({ engine = "cur", kernel, ids, lots = LOTS, stage } = {}) {
  const picked = ids ? new Set(ids) : null;
  const build = adapter({ engine, kernel });
  const out = [];
  for (const entry of loadCases(CASES).cases) {
    if (picked ? !picked.has(entry.id) : !lots.includes(entry.lot)) continue;
    const snap = expectationOf(entry);
    out.push({ id: entry.id, ...statusOf(snap, await outcomeOf(build, entry.obj, snap, stage)) });
  }
  return out;
}

/** The frozen replay set of 3.7 on one build; `null` while lot BC-0 has not committed the ids. */
export async function frozen(options = {}) {
  const ids = replayIds();
  if (ids === null) return null;
  const results = await classify({ ...options, ids });
  const seen = new Set(results.map((r) => r.id));
  return { ids, results, missing: ids.filter((id) => !seen.has(id)) };
}

/** Counters by status, for a report line or an assertion. */
export function tally(results) {
  const counts = {};
  for (const r of results) counts[r.status] = (counts[r.status] ?? 0) + 1;
  return counts;
}
