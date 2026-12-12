// The replay set of spec 3.7: the 120 ids frozen by spike C0 (committed by lot BC-0), replayed on
// `cur` and on a feature build of 4.2 through an adapter of the case protocol of `harness/parity`.
// Two gaps of the parity suites are mirrored here so that a reading is not polluted by them (see
// `engineOf` and `create`).
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { defineCommand } from "../../../host/index.js";
import sentropic from "../../../harness/parity/sentropic-adapter.mjs";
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
