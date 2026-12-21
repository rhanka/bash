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
  df: "Usage: df [OPTION]... [FILE]...\nShow virtual filesystem space usage.\n\n  -h   print sizes in powers of 1024 (e.g., 1023M)\n  -k   like --block-size=1K\n  -P   use the POSIX output format\n      --help     display this help and exit\n      --version  output version information and exit\n",
  free: "Usage: free [OPTION]\nDisplay amount of virtual free and used memory.\n\n  -b   show output in bytes\n  -h   show human-readable output\n  -k   show output in kibibytes (default)\n  -m   show output in mebibytes\n      --help     display this help and exit\n      --version  output version information and exit\n",
  ps: "Usage: ps [OPTION] | aux\nReport a snapshot of the virtual sandbox process.\n\n  -e      select all processes\n  -f      full-format listing\n  -o FMT  user-defined format (pid,ppid,user,uid,gid,stat,time,comm,args)\n  aux     BSD-style listing\n      --help     display this help and exit\n      --version  output version information and exit\n",
  pgrep: "Usage: pgrep [OPTION]... [PATTERN]\nLook up the virtual sandbox process.\n\n  -f        match against full command line\n  -l        list PID and process name\n  -x        match exactly with the command name\n  -u USER   match effective user ID or name (comma-separated)\n      --help     display this help and exit\n      --version  output version information and exit\n",
  pkill: "Usage: pkill [OPTION]... [PATTERN]\nSignal the virtual sandbox process (no-op; never kills the sandbox).\n\n  -f        match against full command line\n  -x        match exactly with the command name\n  -u USER   match effective user ID or name (comma-separated)\n      --help     display this help and exit\n      --version  output version information and exit\n",
};

const PS_FIELDS = {
  pid: ["PID", true], ppid: ["PPID", true], user: ["USER", false], uid: ["UID", true],
  gid: ["GID", true], stat: ["STAT", false], time: ["TIME", false],
  comm: ["COMMAND", false], args: ["COMMAND", false], cmd: ["COMMAND", false], command: ["COMMAND", false],
};
const MAX_PATTERN_LEN = 256;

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

async function computeVfsUsed(ctx) {
  if (typeof ctx.fs?.getAllPaths !== "function" || typeof ctx.fs?.stat !== "function") return 0;
  let used = 0;
  for (const path of ctx.fs.getAllPaths()) {
    try {
      const st = await ctx.fs.stat(path);
      if (st?.isFile && Number.isFinite(st.size) && st.size > 0) used += st.size;
    } catch {
      // Ignore unreadable or transient entries inside the virtual filesystem.
    }
  }
  return used;
}

async function execDf(args, ctx) {
  const parsed = parsePrefixArgs(args, { short: { h: false, k: false, P: false }, long: { help: false, version: false } });
  if (parsed.error) return err("df", parsed.error, 1, true);
  let human = false;
  let posix = false;
  for (const [k] of parsed.opts) {
    if (k === "help") return out(HELP.df);
    if (k === "version") return out(versionText("df"));
    if (k === "h") human = true;
    else if (k === "k") human = false;
    else if (k === "P") posix = true;
  }
  const total = readLimit(ctx, "maxFileSystemBytes", DEFAULT_FS_BYTES);
  const used = Math.min(await computeVfsUsed(ctx), total);
  const avail = Math.max(0, total - used);
  const pct = total === 0 ? 0 : Math.ceil((used * 100) / total);
  const fmt = (n) => (human ? fmtHuman(n, false) : String(Math.ceil(n / 1024)));
  const hdr = human
    ? "Filesystem      Size  Used Avail Use% Mounted on"
    : posix
      ? "Filesystem     1024-blocks      Used Available Capacity Mounted on"
      : "Filesystem     1K-blocks      Used Available Use% Mounted on";
  const rows = [];
  let stderr = "";
  let exitCode = 0;
  const targets = parsed.operands.length > 0 ? parsed.operands : ["/"];
  for (const raw of targets) {
    if (parsed.operands.length > 0) {
      if (raw.length === 0) {
        stderr += "df: '': No such file or directory\n";
        exitCode = 1;
        continue;
      }
      const abs = typeof ctx.fs?.resolvePath === "function" ? ctx.fs.resolvePath(ctx.cwd, raw) : raw;
      try {
        await ctx.fs.stat(abs);
      } catch {
        stderr += `df: ${raw}: No such file or directory\n`;
        exitCode = 1;
        continue;
      }
    }
    const line = human
      ? `${"sentropic-vfs".padEnd(14)} ${fmt(total).padStart(5)} ${fmt(used).padStart(5)} ${fmt(avail).padStart(5)} ${`${pct}%`.padStart(4)} /`
      : `${"sentropic-vfs".padEnd(14)} ${fmt(total).padStart(11)} ${fmt(used).padStart(9)} ${fmt(avail).padStart(9)} ${`${pct}%`.padStart(posix ? 8 : 4)} /`;
    rows.push(line);
  }
  return out(rows.length > 0 ? `${hdr}\n${rows.join("\n")}\n` : "", stderr, exitCode);
}

async function execFree(args, ctx, cfg) {
  const parsed = parsePrefixArgs(args, { short: { h: false, m: false, b: false, k: false }, long: { help: false, version: false } });
  if (parsed.error) return err("free", parsed.error, 1, true);
  let unit = "k";
  for (const [k] of parsed.opts) {
    if (k === "help") return out(HELP.free);
    if (k === "version") return out(versionText("free"));
    if (k === "h" || k === "m" || k === "b" || k === "k") unit = k;
  }
  if (parsed.operands.length > 0) return err("free", `extra operand '${parsed.operands[0]}'`, 1, true);
  const total = cfg.memTotalBytes ?? readLimit(ctx, "maxLiveBytes", DEFAULT_MEM_BYTES);
  const fmt = (n) => {
    if (unit === "h") return fmtHuman(n, true);
    if (unit === "b") return String(Math.floor(n));
    if (unit === "m") return String(Math.floor(n / (1024 * 1024)));
    return String(Math.floor(n / 1024));
  };
  const cols = (...vals) => vals.map((v) => fmt(v).padStart(11)).join(" ");
  const hdr = "               total        used        free      shared  buff/cache   available";
  return out(`${hdr}\nMem:    ${cols(total, 0, total, 0, 0, total)}\nSwap:   ${cols(0, 0, 0)}\n`);
}

async function execPs(args, ctx, cfg) {
  const parsed = parsePrefixArgs(args, { short: { e: false, f: false, o: true }, long: { help: false, version: false } });
  if (parsed.error) return err("ps", parsed.error, 1, true);
  let full = false;
  let fmtSpec = null;
  for (const [k, v] of parsed.opts) {
    if (k === "help") return out(HELP.ps);
    if (k === "version") return out(versionText("ps"));
    if (k === "f") full = true;
    else if (k === "o") fmtSpec = v;
  }
  const bsdAux = parsed.operands.length === 1 && parsed.operands[0] === "aux";
  if (parsed.operands.length > 0 && !bsdAux) return err("ps", `unsupported option '${parsed.operands[0]}'`, 1, true);
  const p = await readVirtualProc(ctx, cfg);
  const row = {
    pid: String(p.pid), ppid: String(p.ppid), user: p.user, uid: String(p.uid),
    gid: String(p.gid), stat: "R", time: "00:00:00", comm: p.comm, args: p.args, cmd: p.args, command: p.args,
  };
  if (fmtSpec !== null) {
    const items = fmtSpec.split(/[\s,]+/).filter(Boolean);
    if (items.length === 0) return err("ps", "format specification cannot be empty", 1);
    const cols = [];
    for (const item of items) {
      const eq = item.indexOf("=");
      const key = (eq === -1 ? item : item.slice(0, eq)).toLowerCase();
      if (!(key in PS_FIELDS)) return err("ps", `unknown user-defined format specifier '${key}'`, 1);
      const [defHdr, right] = PS_FIELDS[key];
      const hdr = eq === -1 ? defHdr : item.slice(eq + 1);
      cols.push({ hdr, val: row[key], right, width: Math.max(hdr.length, row[key].length) });
    }
    const pad = (text, c, last) => (last && !c.right ? text : c.right ? text.padStart(c.width) : text.padEnd(c.width));
    const lines = [];
    if (cols.some((c) => c.hdr.length > 0)) lines.push(cols.map((c, i) => pad(c.hdr, c, i === cols.length - 1)).join(" "));
    lines.push(cols.map((c, i) => pad(c.val, c, i === cols.length - 1)).join(" "));
    return out(`${lines.join("\n")}\n`);
  }
  if (bsdAux) {
    const hdr = "USER       PID %CPU %MEM    VSZ   RSS TTY      STAT START   TIME COMMAND";
    return out(`${hdr}\n${p.user.padEnd(10)} ${row.pid.padStart(3)}  0.0  0.0      0     0 ?        R    00:00   0:00 ${p.args}\n`);
  }
  if (full) {
    const hdr = "UID          PID    PPID  C STIME TTY          TIME CMD";
    return out(`${hdr}\n${p.user.padEnd(8)} ${row.pid.padStart(7)} ${row.ppid.padStart(7)}  0 00:00 ?        00:00:00 ${p.args}\n`);
  }
  return out(`    PID TTY          TIME CMD\n${row.pid.padStart(7)} ?        00:00:00 ${p.comm}\n`);
}

async function execMatch(name, args, ctx, cfg) {
  const isPgrep = name === "pgrep";
  const short = isPgrep ? { f: false, l: false, x: false, u: true } : { f: false, x: false, u: true };
  const parsed = parsePrefixArgs(args, { short, long: { help: false, version: false } });
  if (parsed.error) return err(name, parsed.error, 2, true);
  let full = false;
  let list = false;
  let exact = false;
  let users = null;
  for (const [k, v] of parsed.opts) {
    if (k === "help") return out(HELP[name]);
    if (k === "version") return out(versionText(name));
    if (k === "f") full = true;
    else if (k === "l") list = true;
    else if (k === "x") exact = true;
    else if (k === "u") {
      const parts = v.split(",").map((s) => s.trim()).filter(Boolean);
      if (parts.length === 0) return err(name, `invalid user name: '${v}'`, 2);
      users = parts;
    }
  }
  if (parsed.operands.length > 1) return err(name, "only one pattern can be provided", 2, true);
  const pattern = parsed.operands[0] ?? null;
  if (pattern === null && users === null) return err(name, "no matching criteria specified", 2, true);
  let re = null;
  if (pattern !== null) {
    if (pattern.length > MAX_PATTERN_LEN) return err(name, "pattern too long", 2);
    try {
      re = new RegExp(exact ? `^(?:${pattern})$` : pattern);
    } catch (e) {
      return err(name, `invalid regular expression: ${e.message}`, 2);
    }
  }
  const p = await readVirtualProc(ctx, cfg);
  if (users !== null && !users.some((u) => u === p.user || u === String(p.uid))) return out("", "", 1);
  const target = full ? p.args : p.comm;
  if (re !== null && !re.test(target)) return out("", "", 1);
  return isPgrep ? out(list ? `${p.pid} ${target}\n` : `${p.pid}\n`) : out("");
}

const EXECUTORS = Object.freeze({
  pgrep: (args, ctx, cfg) => execMatch("pgrep", args, ctx, cfg),
  ps: execPs,
  df: execDf,
  uptime: execUptime,
  id: execId,
  nproc: execNproc,
  pkill: (args, ctx, cfg) => execMatch("pkill", args, ctx, cfg),
  free: execFree,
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
