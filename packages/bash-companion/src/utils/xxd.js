// xxd - make a hexdump or do the reverse (vim xxd(1) semantics, clean-room).
import { bytesOutput, bytesToLatin1, latin1ToBytes } from "../shared/bytes.js";
import { err, out } from "../shared/opts.js";
import { errnoText, normalizePath } from "./paths.js";
import { cInclude, decodeDump, normalDump, plainDump, USAGE } from "./xxd-format.js";

const VERSION = "0.0.0";
const VAL_OPTS = new Set(["c", "s", "l", "n", "o", "g"]);
const FLAG_OPTS = new Set(["r", "u", "i", "p", "v", "h"]);

function parseArgs(args) {
  const opts = {};
  const flags = new Set();
  const operands = [];
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (arg === "--") { operands.push(...args.slice(i + 1)); break; }
    if (arg.length < 2 || arg[0] !== "-") { operands.push(...args.slice(i)); break; }
    if (arg === "-ps") { flags.add("p"); continue; }
    for (let j = 1; j < arg.length; j++) {
      const ch = arg[j];
      if (VAL_OPTS.has(ch)) {
        const val = j + 1 < arg.length ? arg.slice(j + 1) : args[++i];
        if (val === undefined) return { error: `option requires an argument -- '${ch}'` };
        opts[ch] = val;
        break;
      }
      if (FLAG_OPTS.has(ch)) flags.add(ch);
      else return { error: `invalid option -- '${ch}'` };
    }
  }
  return { opts, flags, operands };
}

function parseNum(raw) {
  if (typeof raw !== "string" || !/^[+-]?(?:0[xX][\da-fA-F]+|\d+)$/.test(raw)) return null;
  const n = Number(raw);
  return Number.isSafeInteger(n) ? n : null;
}

export async function execXxd(args, ctx) {
  const parsed = parseArgs(args);
  if (parsed.error) return out(USAGE, `xxd: ${parsed.error}\n`, 1);
  const { opts, flags, operands } = parsed;
  if (flags.has("h")) return out(USAGE);
  if (flags.has("v")) return out(`xxd (@sentropic/bash-companion) ${VERSION}\n`);
  if (operands.length > 2) return out(USAGE, "", 1);
  const reverse = flags.has("r"), plain = flags.has("p"), upper = flags.has("u"), include = flags.has("i");
  if (include && (plain || reverse)) return err("xxd", "cannot combine -i with -p or -r");

  const cols = opts.c !== undefined ? parseNum(opts.c) : null;
  if (opts.c !== undefined && (cols === null || cols < 0)) return err("xxd", `invalid columns: '${opts.c}'`);
  const group = opts.g !== undefined ? parseNum(opts.g) : null;
  if (opts.g !== undefined && (group === null || group < 0)) return err("xxd", `invalid group: '${opts.g}'`);
  const len = opts.l !== undefined ? parseNum(opts.l) : null;
  if (opts.l !== undefined && (len === null || len < 0)) return err("xxd", `invalid length: '${opts.l}'`);
  const off = opts.o !== undefined ? parseNum(opts.o) : 0;
  if (opts.o !== undefined && off === null) return err("xxd", `invalid offset: '${opts.o}'`);
  let seek = 0, seekFromEnd = false;
  if (opts.s !== undefined) {
    seekFromEnd = opts.s.startsWith("-");
    seek = parseNum(seekFromEnd || opts.s.startsWith("+") ? opts.s.slice(1) : opts.s);
    if (seek === null || seek < 0) return err("xxd", `invalid seek: '${opts.s}'`);
  }

  const inName = operands[0] ?? "-";
  let input;
  if (inName === "-") {
    input = latin1ToBytes(ctx.stdin);
  } else {
    const path = normalizePath(ctx.cwd, inName);
    const st = await ctx.fs.stat(path).catch((e) => ({ error: e }));
    if (st?.error) return err("xxd", `${inName}: ${errnoText(st.error)}`, 2);
    if (st.isDirectory) return err("xxd", `${inName}: Is a directory`, 2);
    input = await ctx.fs.readFileBuffer(path).catch((e) => ({ error: e }));
    if (input?.error) return err("xxd", `${inName}: ${errnoText(input.error)}`, 2);
  }

  if (reverse) {
    let data = decodeDump(bytesToLatin1(input), plain, seekFromEnd ? -seek : seek);
    if (!data) return err("xxd", "offset out of range", 2);
    if (len !== null) data = data.subarray(0, Math.min(len, data.length));
    const outName = operands[1];
    if (outName && outName !== "-") {
      const w = await ctx.fs.writeFile(normalizePath(ctx.cwd, outName), data).then(() => null, (e) => e);
      if (w) return err("xxd", `${outName}: ${errnoText(w)}`, 2);
      return out("");
    }
    return bytesOutput(data);
  }

  const start = seekFromEnd ? Math.max(input.length - seek, 0) : Math.min(seek, input.length);
  const end = len !== null ? Math.min(start + len, input.length) : input.length;
  const body = input.subarray(start, end);
  if (include) return out(cInclude(body, inName, opts.n, upper, cols || 12));
  if (body.length === 0) return out("");
  if (plain) return out(plainDump(body, cols === null ? 30 : cols, upper));
  return out(normalDump(body, start + off, cols || 16, group ?? 2, upper));
}
