// The replay set of spec 3.7 and its classification: the 120 ids frozen by spike C0 (committed by
// lot BC-0) replayed on `cur` and on a feature build of 4.2, each case read against the expectation
// committed with it (3.7, Expected results) — the snapshot the parity oracle recorded, never a fresh
// run of today's core. A build that reproduces `cur` reproduces `cur`'s divergences from bash, and
// those show up as `fail`: the divergence rows of `test/parity` are what makes them expected. A
// rejection of 3.6 counts as one only when it is the whole observable of its statement: the status and
// the single line, nothing on standard output beyond what the statements before it print, and no entry
// of the tree the case does not touch (`breachOf`); the steps that completed before it answer to their
// committed expectation like any other, so their streams and their effects cannot be hidden behind the
// rejection. Otherwise the build is at fault and the case is a `fail`, never an `unsupported` that hides it.
// Two gaps of the parity suites are mirrored here so that the reading is not polluted by them (see
// `engineOf` and `create`).
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { defineCommand } from "../../../host/index.js";
import sentropic from "../../../harness/parity/sentropic-adapter.mjs";
import { compare, formatDiffs } from "../../../harness/parity/compare.mjs";
import { canonicalize } from "../../../harness/parity/canonical.mjs";
import { diffFs, runCase } from "../../../harness/parity/run.mjs";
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
 * the single line on standard error, nothing more on standard output, and no entry of the tree the case
 * does not touch. The statements before it do run, so their output is a prefix of the committed step and
 * their effects are the entries the committed expectation holds; anything beyond is the build's own and
 * the case is no `unsupported`. The steps that completed before the rejected one are read against their
 * committed expectation first: a wrong stream or status there is the build's, never the contract's.
 * @param {{reject: {at: number, stdout: string, diff: object}, done: object[]}} ad what the build did.
 * @param {{steps?: object[], fs?: object}} snap the committed expectation of the case.
 * @returns {string | undefined} why the rejection is not the contract's own, `undefined` when it is.
 */
export function breachOf(ad, snap) {
  const { at, stdout, diff } = ad.reject;
  const want = snap.steps ?? [];
  const bad = [];
  if (at >= want.length) return `the rejection of 3.6 ends step ${at} of a case of ${want.length} step(s)`;
  const done = compare({ steps: want.slice(0, at) }, { steps: ad.done });
  if (done.length) bad.push(formatDiffs(done));
  if (!want[at].stdout.startsWith(stdout)) bad.push(`standard output ${JSON.stringify(stdout)}`);
  // A snapshot that declares no tree leaves nothing to read a change against; every other one holds the
  // entries the case ends with, and the step of a rejection adds none of its own.
  if (snap.fs !== undefined) {
    const untold = Object.entries(diff)
      .filter(([path, entry]) => snap.fs[path] === undefined || canonicalize(snap.fs[path]) !== canonicalize(entry))
      .map(([path]) => path);
    if (untold.length) bad.push(`files ${untold.join(", ")}`);
  }
  return bad.length ? `the rejection of 3.6 came with ${bad.join(" and ")}` : undefined;
}

/** The words that open a construct holding statements of their own: a `;` inside them is no boundary. */
const COMPOUND = /\b(if|then|elif|else|fi|for|while|until|do|done|case|esac|select|function)\b/;

/** The offset of the `q` that closes the quote opened at `i`, or `-1` when it is not closed. */
function closeOf(script, i, q) {
  for (let j = i + 1; j < script.length; j++) {
    if (script[j] === "\\" && q !== "'") j++;
    else if (script[j] === q) return j;
  }
  return -1;
}

/**
 * The statements of one script, as `{start, end}` offsets into it, or `null` when its top-level boundaries
 * are not established. Quotes, comments, `$( ... )`, `( ... )`, `{ ... }` and `${ ... }` are skipped; a
 * here-document, a `;;` alternation or a compound word hold statements of their own, so a script that
 * carries one reads as a single statement and its boundary is taken as a whole.
 */
export function statements(script) {
  if (/<<|;;/.test(script) || COMPOUND.test(script)) return null;
  const out = [];
  const open = [];
  let start = 0;
  for (let i = 0; i < script.length; i++) {
    const c = script[i];
    if (c === "\\") i++;
    else if (c === "'" || c === '"' || c === "`") {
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
    async create(init) {
      build.rejected = false;
      build.reject = null;
      build.done = [];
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
      return {
        ...session,
        readFs: capped,
        async exec(step) {
          if (engine === "cur") return session.exec(step);
          // The tree this step starts from: what the statements before the rejected one leave is theirs.
          const before = await capped();
          const r = await session.exec({ ...step, env: { ...step.env, SENTROPIC_INTERP: engine } });
          // A build that does not implement the construct ends the exec with the contract of 3.6: the
          // step is recorded before it throws, so the run stays a classification and never a defect.
          if (!rejects({ exit: r.exitCode, err: r.stderr })) {
            const res = { stdout: r.stdout, stderr: r.stderr, exitCode: r.exitCode, env: { ...r.env } };
            if (r.stdoutKind !== undefined) res.stdoutKind = r.stdoutKind;
            build.done.push(res);
            return r;
          }
          build.reject = { at: build.done.length, stdout: r.stdout, diff: diffFs(before, await capped()) };
          build.rejected = true;
          throw Object.assign(new Error("unsupported"), { code: "UNSUPPORTED" });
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
async function outcomeOf(ad, obj, snap) {
  const r = await runCase(ad, obj);
  if (ad.rejected) {
    const breach = breachOf(ad, snap);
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
  if (act.kind === "unsupported") return { status: "unsupported" };
  if (act.kind === "defect") {
    return act.reason.startsWith("step -1: ") ? { status: "defect", reason: act.reason } : { status: "fail", reason: act.reason };
  }
  if (snap.status === "engine-defect") return { status: "defect", reason: `engine-defect at step ${snap.defect.step}` };
  const parts = PARTS.filter((k) => Object.hasOwn(snap, k) && Object.hasOwn(act.result, k));
  const diffs = compare(Object.fromEntries(parts.map((k) => [k, snap[k]])), Object.fromEntries(parts.map((k) => [k, act.result[k]])));
  return diffs.length ? { status: "fail", reason: formatDiffs(diffs) } : { status: "pass" };
}

/**
 * Classifies the committed cases of `l2` to `l5`, or the given ids, on one build, against the
 * expectations committed with them (3.7).
 * @returns {Promise<{id: string, status: string, reason?: string}[]>}
 */
export async function classify({ engine = "cur", kernel, ids, lots = LOTS } = {}) {
  const picked = ids ? new Set(ids) : null;
  const build = adapter({ engine, kernel });
  const out = [];
  for (const entry of loadCases(CASES).cases) {
    if (picked ? !picked.has(entry.id) : !lots.includes(entry.lot)) continue;
    const snap = expectationOf(entry);
    out.push({ id: entry.id, ...statusOf(snap, await outcomeOf(build, entry.obj, snap)) });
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
