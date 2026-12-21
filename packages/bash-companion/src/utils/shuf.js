// shuf - generate random permutations (GNU coreutils shuf(1) semantics, clean-room).
// Uses a fixed-seed xorshift64* PRNG so output is deterministic across runs and
// platforms (no Math.random, no host entropy). --random-source is rejected.
import { bytesOutput, bytesToLatin1, latin1ToBytes } from "../shared/bytes.js";
import { err, out } from "../shared/opts.js";
import { errnoText, normalizePath } from "./paths.js";

const VERSION = "0.0.0";
const HELP = `Usage: shuf [OPTION]... [FILE] | -e [ARG]... | -i LO-HI
Write a deterministic permutation of the input lines to standard output.
  -e, --echo                treat each ARG as an input line
  -i, --input-range=LO-HI   treat each integer LO through HI as an input line
  -n, --head-count=COUNT    output at most COUNT lines
  -o, --output=FILE         write result to FILE instead of standard output
  -r, --repeat              output lines can be repeated (capped without -n)
  -z, --zero-terminated     line delimiter is NUL, not newline
      --help                display this help and exit
      --version             output version information and exit
`;

const SEED = 0x9e3779b97f4a7c15n;
const MASK = (1n << 64n) - 1n;

/** Fixed-seed xorshift64* PRNG returning floats in [0, 1). */
function makeRandom() {
  let s = SEED;
  return () => {
    s = (s ^ (s >> 12n)) & MASK;
    s = (s ^ (s << 25n)) & MASK;
    s = (s ^ (s >> 27n)) & MASK;
    const p = (s * 0x2545f4914f6cdd1dn) & MASK;
    return Number(p >> 11n) / 2 ** 53;
  };
}

function shuffled(items, rand) {
  const a = [...items];
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.floor(rand() * (i + 1));
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
}

function parseArgs(args) {
  const opts = { echo: false, repeat: false, zero: false, range: null, counts: [], outFile: null };
  const operands = [];
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (arg === "--") { operands.push(...args.slice(i + 1)); break; }
    if (arg.length < 2 || arg[0] !== "-") { operands.push(arg); continue; }
    if (arg.startsWith("--")) {
      const eq = arg.indexOf("=");
      const key = eq === -1 ? arg.slice(2) : arg.slice(2, eq);
      const val = eq === -1 ? undefined : arg.slice(eq + 1);
      if (key === "help" || key === "version") return { [key]: true };
      if (key === "echo" || key === "repeat" || key === "zero-terminated") opts[key === "zero-terminated" ? "zero" : key] = true;
      else if (key === "random-source") return { error: "option '--random-source' is not supported: the generator is deterministic" };
      else if (key === "input-range" || key === "head-count" || key === "output") {
        const v = val ?? args[++i];
        if (v === undefined) return { error: `option '--${key}' requires an argument` };
        if (key === "input-range") opts.range = v;
        else if (key === "head-count") opts.counts.push(v);
        else opts.outFile = v;
      } else return { error: `unrecognized option '--${key}'` };
      continue;
    }
    for (let j = 1; j < arg.length; j++) {
      const ch = arg[j];
      if (ch === "e" || ch === "r" || ch === "z") opts[ch === "e" ? "echo" : ch === "r" ? "repeat" : "zero"] = true;
      else if (ch === "i" || ch === "n" || ch === "o") {
        const v = j + 1 < arg.length ? arg.slice(j + 1) : args[++i];
        if (v === undefined) return { error: `option requires an argument -- '${ch}'` };
        if (ch === "i") opts.range = v;
        else if (ch === "n") opts.counts.push(v);
        else opts.outFile = v;
        break;
      } else return { error: `invalid option -- '${ch}'` };
    }
  }
  return { opts, operands };
}

export async function execShuf(args, ctx) {
  const parsed = parseArgs(args);
  if (parsed.help) return out(HELP);
  if (parsed.version) return out(`shuf (@sentropic/bash-companion) ${VERSION}\n`);
  if (parsed.error) return err("shuf", parsed.error, 1, true);
  const { opts, operands } = parsed;
  if (opts.echo && opts.range !== null) return err("shuf", "options -e and -i are mutually exclusive", 1, true);

  let count = null;
  for (const raw of opts.counts) {
    if (!/^\d+$/.test(raw) || !Number.isSafeInteger(Number(raw))) return err("shuf", `invalid line count: '${raw}'`, 1, true);
    const n = Number(raw);
    count = count === null ? n : Math.min(count, n);
  }

  const delim = opts.zero ? "\0" : "\n";
  let lines;
  if (opts.echo) {
    lines = operands;
  } else if (opts.range !== null) {
    if (operands.length > 0) return err("shuf", `extra operand '${operands[0]}'`, 1, true);
    const m = /^(\d+)-(\d+)$/.exec(opts.range);
    if (!m) return err("shuf", `invalid input range: '${opts.range}'`, 1, true);
    const lo = Number(m[1]), hi = Number(m[2]);
    if (!Number.isSafeInteger(lo) || !Number.isSafeInteger(hi)) return err("shuf", `invalid input range: '${opts.range}'`, 1, true);
    if (lo > hi) return err("shuf", `invalid input range: '${opts.range}': start exceeds end`, 1, true);
    if (hi - lo > 1e6) return err("shuf", `input range too large: '${opts.range}'`, 1, true);
    lines = Array.from({ length: hi - lo + 1 }, (_, k) => String(lo + k));
  } else {
    if (operands.length > 1) return err("shuf", `extra operand '${operands[1]}'`, 1, true);
    const name = operands[0] ?? "-";
    let text;
    if (name === "-") {
      text = ctx.stdin;
    } else {
      const path = normalizePath(ctx.cwd, name);
      const st = await ctx.fs.stat(path).catch((e) => ({ error: e }));
      if (st?.error) return err("shuf", `${name}: ${errnoText(st.error)}`);
      if (st.isDirectory) return err("shuf", `${name}: Is a directory`);
      const buf = await ctx.fs.readFileBuffer(path).catch((e) => ({ error: e }));
      if (buf?.error) return err("shuf", `${name}: ${errnoText(buf.error)}`);
      text = bytesToLatin1(buf);
    }
    lines = text.split(delim);
    if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
  }

  const rand = makeRandom();
  let selected;
  if (opts.repeat) {
    if (lines.length === 0 && (count === null || count > 0)) return err("shuf", "no lines to repeat");
    const limit = count ?? lines.length;
    selected = Array.from({ length: limit }, () => lines[Math.floor(rand() * lines.length)]);
  } else {
    selected = shuffled(lines, rand);
    if (count !== null) selected = selected.slice(0, count);
  }

  const bytes = latin1ToBytes(selected.length === 0 ? "" : selected.join(delim) + delim);
  if (opts.outFile !== null && opts.outFile !== "-") {
    const w = await ctx.fs.writeFile(normalizePath(ctx.cwd, opts.outFile), bytes).then(() => null, (e) => e);
    if (w) return err("shuf", `${opts.outFile}: ${errnoText(w)}`);
    return out("");
  }
  return bytesOutput(bytes);
}
