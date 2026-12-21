// Virtual system inspection commands: pgrep, ps, df, uptime, id, nproc, pkill, free (trusted: false).
import { err, out, parseIntStrict, parsePrefixArgs } from "./shared/opts.js";
import { readLimit, readProcInfo } from "./shared/proc.js";

const VERSION = "0.0.0";
const versionText = (name) => `${name} (@sentropic/bash-companion) ${VERSION}\n`;
const DEFAULT_FS_BYTES = 128 * 1024 * 1024;
const DEFAULT_MEM_BYTES = 64 * 1024 * 1024;
const pad2 = (n) => String(n).padStart(2, "0");

const HELP = {
  id: "Usage: id [OPTION]... [USER]\nPrint sandbox user and group information.\n\n  -g   print only the effective group ID\n  -n   print a name instead of a number, for -ug\n  -u   print only the effective user ID\n      --help     display this help and exit\n      --version  output version information and exit\n",
  nproc: "Usage: nproc [OPTION]...\nPrint the number of virtual processing units.\n\n      --all       print the number of installed processors\n      --ignore=N  exclude N processing units if possible\n      --help      display this help and exit\n      --version   output version information and exit\n",
  uptime: "Usage: uptime [OPTION]\nTell how long the sandbox has been running.\n\n  -p, --pretty   show uptime in pretty format\n      --help     display this help and exit\n      --version  output version information and exit\n",
};

function normalizeConfig(raw) {
  const vs = raw?.virtualSystem ?? {};
  const posInt = (v, fb) => (typeof v === "number" && Number.isSafeInteger(v) && v >= 0 ? v : fb);
  return {
    nproc: Math.max(1, posInt(vs.nproc, 1)),
    memTotalBytes: typeof vs.memTotalBytes === "number" && Number.isSafeInteger(vs.memTotalBytes) && vs.memTotalBytes >= 0 ? vs.memTotalBytes : null,
    uptimeSec: posInt(vs.uptimeSec, 0),
    user: typeof vs.user === "string" && vs.user.length > 0 ? vs.user : null,
    group: typeof vs.group === "string" && vs.group.length > 0 ? vs.group : null,
  };
}

async function readVirtualProc(ctx, cfg) {
  const p = await readProcInfo(ctx);
  const user = cfg.user ?? (p.uid === 0 ? "root" : "user");
  const group = cfg.group ?? user;
  return { ...p, user, group, comm: "bash", args: "bash" };
}

function fmtHuman(bytes, iec = false) {
  const units = iec ? ["B", "Ki", "Mi", "Gi", "Ti"] : ["", "K", "M", "G", "T"];
  if (bytes <= 0) return iec ? "0B" : "0";
  let v = bytes;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u++;
  }
  if (u === 0) return `${Math.floor(v)}${units[0]}`;
  return `${v < 10 ? v.toFixed(1) : Math.round(v)}${units[u]}`;
}

async function execId(args, ctx, cfg) {
  const parsed = parsePrefixArgs(args, { short: { u: false, g: false, n: false }, long: { help: false, version: false } });
  if (parsed.error) return err("id", parsed.error, 1, true);
  let wantU = false;
  let wantG = false;
  let wantN = false;
  for (const [k] of parsed.opts) {
    if (k === "help") return out(HELP.id);
    if (k === "version") return out(versionText("id"));
    if (k === "u") wantU = true;
    else if (k === "g") wantG = true;
    else if (k === "n") wantN = true;
  }
  if (wantU && wantG) return err("id", 'cannot print "only" of more than one choice', 1);
  if (wantN && !wantU && !wantG) return err("id", "cannot print only names or real IDs in default format", 1);
  if (parsed.operands.length > 1) return err("id", `extra operand '${parsed.operands[1]}'`, 1, true);
  const p = await readVirtualProc(ctx, cfg);
  if (parsed.operands.length === 1) {
    const target = parsed.operands[0];
    if (target !== p.user && target !== String(p.uid)) return err("id", `'${target}': no such user`, 1);
  }
  if (wantU) return out(`${wantN ? p.user : p.uid}\n`);
  if (wantG) return out(`${wantN ? p.group : p.gid}\n`);
  return out(`uid=${p.uid}(${p.user}) gid=${p.gid}(${p.group}) groups=${p.gid}(${p.group})\n`);
}

async function execNproc(args, _ctx, cfg) {
  const parsed = parsePrefixArgs(args, { short: {}, long: { all: false, ignore: true, help: false, version: false } });
  if (parsed.error) return err("nproc", parsed.error, 1, true);
  let ignore = 0;
  for (const [k, v] of parsed.opts) {
    if (k === "help") return out(HELP.nproc);
    if (k === "version") return out(versionText("nproc"));
    if (k === "ignore") {
      const n = parseIntStrict(v);
      if (n === null || n < 0) return err("nproc", `invalid number: '${v}'`, 1);
      ignore = n;
    }
  }
  if (parsed.operands.length > 0) return err("nproc", `extra operand '${parsed.operands[0]}'`, 1, true);
  return out(`${Math.max(1, cfg.nproc - ignore)}\n`);
}

async function execUptime(args, _ctx, cfg) {
  const parsed = parsePrefixArgs(args, { short: { p: false }, long: { pretty: false, help: false, version: false } });
  if (parsed.error) return err("uptime", parsed.error, 1, true);
  let pretty = false;
  for (const [k] of parsed.opts) {
    if (k === "help") return out(HELP.uptime);
    if (k === "version") return out(versionText("uptime"));
    if (k === "p" || k === "pretty") pretty = true;
  }
  if (parsed.operands.length > 0) return err("uptime", `extra operand '${parsed.operands[0]}'`, 1, true);
  const totalMin = Math.floor(cfg.uptimeSec / 60);
  const days = Math.floor(totalMin / 1440);
  const hours = Math.floor((totalMin % 1440) / 60);
  const mins = totalMin % 60;
  if (pretty) {
    const parts = [];
    if (days > 0) parts.push(`${days} day${days === 1 ? "" : "s"}`);
    if (hours > 0) parts.push(`${hours} hour${hours === 1 ? "" : "s"}`);
    if (mins > 0 || parts.length === 0) parts.push(`${mins} minute${mins === 1 ? "" : "s"}`);
    return out(`up ${parts.join(", ")}\n`);
  }
  const daySec = cfg.uptimeSec % 86400;
  const clock = `${pad2(Math.floor(daySec / 3600))}:${pad2(Math.floor((daySec % 3600) / 60))}:${pad2(daySec % 60)}`;
  const up = days > 0
    ? `${days} day${days === 1 ? "" : "s"}, ${pad2(hours)}:${pad2(mins)}`
    : hours > 0 ? `${hours}:${pad2(mins)}` : `${mins} min`;
  return out(` ${clock} up ${up},  1 user,  load average: 0.00, 0.00, 0.00\n`);
}

const EXECUTORS = Object.freeze({
  id: execId,
  nproc: execNproc,
  uptime: execUptime,
});

export const SYS_COMMAND_NAMES = Object.freeze(Object.keys(EXECUTORS));

export function sysCommands(options = {}) {
  const cfg = normalizeConfig(options);
  const include = options.include ? new Set(options.include) : null;
  const exclude = options.exclude ? new Set(options.exclude) : null;
  const eager = options.eager === true;
  return SYS_COMMAND_NAMES
    .filter((name) => (!include || include.has(name)) && (!exclude || !exclude.has(name)))
    .map((name) => {
      const execute = (args, ctx) => EXECUTORS[name](args, ctx, cfg);
      return eager
        ? { name, trusted: false, execute }
        : { name, trusted: false, load: async () => ({ name, trusted: false, execute }) };
    });
}
