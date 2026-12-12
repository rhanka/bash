// The replay set of spec 3.7 and its classification: the 120 ids frozen by spike C0 (committed by
// lot BC-0) replayed on `cur` and on a feature build of 4.2, compared part by part. A build is
// compared with today's core, not with the bash snapshots: the suites of `test/parity` own the
// snapshot protocol and the bash oracle, and a build that reproduces `cur` on the frozen set
// reproduces `cur`'s divergences from bash with it. Two gaps of the parity suites are mirrored here
// so that the reading is not polluted by them (see `engineOf` and `create`).
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { defineCommand } from "../../../host/index.js";
import sentropic from "../../../harness/parity/sentropic-adapter.mjs";
import { compare, formatDiffs } from "../../../harness/parity/compare.mjs";
import { runCase } from "../../../harness/parity/run.mjs";
import { loadCases } from "../../../harness/parity/validate.mjs";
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

/** An adapter on the case protocol of `harness/parity`: `cur`, or a feature build with `sh2`. */
export function adapter({ engine = "cur", kernel } = {}) {
  return {
    name: sentropic.name,
    version: sentropic.version,
    async create(init) {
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
          const r = await session.exec({ ...step, env: { ...step.env, SENTROPIC_INTERP: engine } });
          // A build that does not implement the construct ends the exec with the contract of 3.6.
          if (rejects({ exit: r.exitCode, err: r.stderr })) {
            throw Object.assign(new Error("unsupported"), { code: "UNSUPPORTED" });
          }
          return r;
        },
      };
    },
  };
}

/** What 3.7 compares of one case on one build: its streams and its side effects, or why it stopped. */
async function outcomeOf(ad, obj) {
  const r = await runCase(ad, obj);
  if (r.outcome === "ok") return { kind: "ok", result: r.result };
  if (r.outcome === "unsupported") return { kind: "unsupported" };
  return { kind: "defect", reason: `step ${r.defect.step}: ${r.defect.message}` };
}

/**
 * One case on one build against today's core: `same`, `divergent` (the build differs), `unsupported`
 * (the build rejects the construct with the contract of 3.6) or `defect` (both runs stop the same way,
 * which no build can change).
 */
function statusOf(ref, act) {
  if (ref.kind === "ok" && act.kind === "unsupported") return { status: "unsupported" };
  if (ref.kind !== act.kind) return { status: "divergent", reason: `${ref.kind} -> ${act.kind}${act.reason ? ` (${act.reason})` : ""}` };
  if (ref.kind === "defect") {
    if (ref.reason === act.reason) return { status: "defect", reason: ref.reason };
    return { status: "divergent", reason: `${ref.reason} -> ${act.reason}` };
  }
  const diffs = compare(ref.result, act.result);
  return diffs.length ? { status: "divergent", reason: formatDiffs(diffs) } : { status: "same" };
}

/**
 * Classifies the committed cases of `l2` to `l5`, or the given ids, on one build. The reference is
 * today's core on the default build, so a classification of `cur` reads as its own stability.
 * @returns {Promise<{id: string, status: string, reason?: string}[]>}
 */
export async function classify({ engine = "cur", kernel, ids, lots = LOTS } = {}) {
  const picked = ids ? new Set(ids) : null;
  const reference = adapter({});
  const build = adapter({ engine, kernel });
  const out = [];
  for (const entry of loadCases(CASES).cases) {
    if (picked ? !picked.has(entry.id) : !lots.includes(entry.lot)) continue;
    out.push({ id: entry.id, ...statusOf(await outcomeOf(reference, entry.obj), await outcomeOf(build, entry.obj)) });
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
