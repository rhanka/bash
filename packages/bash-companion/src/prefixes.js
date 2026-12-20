// Pass-through prefix commands: nice, nohup, ionice, setsid (trusted: false).
import { err, out, parseIntClamped, parseIntStrict, parsePrefixArgs } from "./shared/opts.js";
import { readProcInfo } from "./shared/proc.js";
import { runWrapped } from "./shared/wrap.js";

const VERSION = "0.0.0";
const versionText = (name) => `${name} (@sentropic/bash-companion) ${VERSION}\n`;

const HELP = {
  nice: "Usage: nice [OPTION] [COMMAND [ARG]...]\nRun COMMAND with an adjusted niceness.\n\n  -n, --adjustment=N   add integer N to the niceness (default 10)\n      --help           display this help and exit\n      --version        output version information and exit\n",
  nohup: "Usage: nohup COMMAND [ARG]...\nRun COMMAND, ignoring hangup signals.\n\n      --help     display this help and exit\n      --version  output version information and exit\n",
  ionice: "Usage: ionice [OPTION] -p PID | COMMAND [ARG]...\nSet or get process I/O scheduling class and priority.\n\n  -c, --class CLASS      0|none, 1|realtime, 2|best-effort, 3|idle\n  -n, --classdata PRIO   priority 0..7\n  -t, --ignore           ignore failure to set priority\n  -p PID                 query or modify process ID\n  -P PGID                query or modify process group ID\n  -u UID                 query or modify user ID\n      --help             display this help and exit\n      --version          output version information and exit\n",
  setsid: "Usage: setsid [OPTION] COMMAND [ARG]...\nRun COMMAND in a new session.\n\n  -c, --ctty     set the controlling terminal to the current one\n  -f, --fork     always fork\n  -w, --wait     wait for program to exit and return its status\n      --help     display this help and exit\n      --version  output version information and exit\n",
};

const IO_CLASSES = new Map([
  ["0", 0], ["none", 0],
  ["1", 1], ["realtime", 1],
  ["2", 2], ["best-effort", 2],
  ["3", 3], ["idle", 3],
]);

async function execNice(args, ctx) {
  const parsed = parsePrefixArgs(args, {
    short: { n: true },
    long: { adjustment: true, help: false, version: false },
  });
  if (parsed.error) return err("nice", parsed.error, 125, true);
  let adjusted = false;
  for (const [k, v] of parsed.opts) {
    if (k === "help") return out(HELP.nice);
    if (k === "version") return out(versionText("nice"));
    if (parseIntClamped(v, -20, 19) === null) return err("nice", `invalid adjustment '${v}'`, 125);
    adjusted = true;
  }
  if (parsed.operands.length === 0) {
    return adjusted ? err("nice", "a command must be given with an adjustment", 125, true) : out("0\n");
  }
  return runWrapped("nice", parsed.operands, ctx);
}

async function execNohup(args, ctx) {
  const parsed = parsePrefixArgs(args, {
    short: {},
    long: { help: false, version: false },
  });
  if (parsed.error) return err("nohup", parsed.error, 125, true);
  for (const [k] of parsed.opts) {
    if (k === "help") return out(HELP.nohup);
    if (k === "version") return out(versionText("nohup"));
  }
  if (parsed.operands.length === 0) return err("nohup", "missing operand", 125, true);
  // Sandbox stdio is never a tty, so GNU nohup passes streams through without creating nohup.out.
  return runWrapped("nohup", parsed.operands, ctx);
}

async function execIonice(args, ctx) {
  const parsed = parsePrefixArgs(args, {
    short: { c: true, n: true, t: false, p: true, P: true, u: true },
    long: { class: true, classdata: true, ignore: false, help: false, version: false },
  });
  if (parsed.error) return err("ionice", parsed.error, 1, true);
  let setRequested = false;
  let selector = null;
  for (const [k, v] of parsed.opts) {
    if (k === "help") return out(HELP.ionice);
    if (k === "version") return out(versionText("ionice"));
    if (k === "c" || k === "class") {
      if (!IO_CLASSES.has(v.toLowerCase())) return err("ionice", `invalid class '${v}'`, 1);
      setRequested = true;
    } else if (k === "n" || k === "classdata") {
      const prio = parseIntStrict(v);
      if (prio === null || prio < 0 || prio > 7) return err("ionice", `invalid class data '${v}'`, 1);
      setRequested = true;
    } else if (k === "p" || k === "P" || k === "u") {
      const id = parseIntStrict(v);
      if (id === null || id < 0) return err("ionice", `invalid ${k === "u" ? "UID" : "PID"} '${v}'`, 1);
      selector = [k, id];
    }
  }
  if (parsed.operands.length === 0) {
    if (selector) {
      const proc = await readProcInfo(ctx);
      const expected = selector[0] === "u" ? proc.uid : proc.pid;
      if (selector[1] !== expected) {
        const op = setRequested ? "ioprio_set" : "ioprio_get";
        return err("ionice", `${op} failed: No such process`, 1);
      }
      return out(setRequested ? "" : "best-effort: prio 4\n");
    }
    return setRequested ? err("ionice", "no command specified", 1, true) : out("best-effort: prio 4\n");
  }
  return runWrapped("ionice", parsed.operands, ctx);
}

async function execSetsid(args, ctx) {
  const parsed = parsePrefixArgs(args, {
    short: { c: false, f: false, w: false },
    long: { ctty: false, fork: false, wait: false, help: false, version: false },
  });
  if (parsed.error) return err("setsid", parsed.error, 1, true);
  for (const [k] of parsed.opts) {
    if (k === "help") return out(HELP.setsid);
    if (k === "version") return out(versionText("setsid"));
  }
  if (parsed.operands.length === 0) return err("setsid", "no command specified", 1, true);
  return runWrapped("setsid", parsed.operands, ctx);
}

const EXECUTORS = Object.freeze({
  nice: execNice,
  nohup: execNohup,
  ionice: execIonice,
  setsid: execSetsid,
});

export const PREFIX_COMMAND_NAMES = Object.freeze(Object.keys(EXECUTORS));

export function prefixCommands(options = {}) {
  const include = options.include ? new Set(options.include) : null;
  const exclude = options.exclude ? new Set(options.exclude) : null;
  const eager = options.eager === true;
  const result = [];
  for (const name of PREFIX_COMMAND_NAMES) {
    if (include && !include.has(name)) continue;
    if (exclude && exclude.has(name)) continue;
    const execute = EXECUTORS[name];
    result.push(
      eager
        ? { name, trusted: false, execute }
        : { name, trusted: false, load: async () => ({ name, trusted: false, execute }) },
    );
  }
  return result;
}
