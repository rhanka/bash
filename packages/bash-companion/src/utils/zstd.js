// zstd, unzstd, zstdcat - RFC 8878 decompressor CLI (PR 10a: raw/RLE/skippable).
import { bytesOutput, latin1ToBytes } from "../shared/bytes.js";
import { err, out } from "../shared/opts.js";
import { errnoText, normalizePath } from "./paths.js";
import { DEFAULT_MAX_OUTPUT, DEFAULT_MAX_WINDOW, decodeZstd } from "./zstd-frame.js";

const VERSION = "zstd command line interface 0.0.0 (decoder PR 10a)\n";
const helpText = (n) =>
  `Usage: ${n} [OPTIONS...] [INPUT... | -] [-o OUTPUT]\n` +
  "Decompress zstd streams (compression is not supported in this build).\n" +
  "  -d, --decompress  decompress (default for unzstd/zstdcat)\n" +
  "  -c, --stdout      write to stdout and keep input files\n" +
  "  -o FILE           write output to FILE\n" +
  "  -f, --force       overwrite existing output files\n" +
  "  -k, --keep        preserve input files (default)\n" +
  "      --rm          remove input files after successful decompression\n" +
  "  -q, --quiet       suppress warnings\n" +
  "  -t, --test        test compressed file integrity\n" +
  "  -h, -H, --help    display this help and exit\n" +
  "  -V, --version     output version information and exit\n";

const SHORT = { d: "decompress", c: "stdout", f: "force", k: "keep", q: "quiet", t: "test", h: "help", H: "help", V: "version" };
const LONG = { decompress: "decompress", stdout: "stdout", force: "force", keep: "keep", rm: "rm", quiet: "quiet", test: "test", help: "help", version: "version" };

function parseArgs(args, defDecomp, defStdout) {
  const f = { decompress: defDecomp, explicitDecomp: false, stdout: defStdout, force: false, rm: false, quiet: false, test: false, help: false, version: false, outFile: null, sawComp: false };
  const files = [];
  let dd = false;
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (dd || a.length < 2 || a[0] !== "-") { files.push(a); continue; }
    if (a === "--") { dd = true; continue; }
    if (a[1] === "-") {
      const k = a.slice(2);
      if (k === "fast" || k === "ultra") { f.sawComp = true; continue; }
      const fl = LONG[k];
      if (!fl) return { error: `Incorrect parameter: ${a}` };
      if (fl === "rm") f.rm = true;
      else if (fl === "keep") f.rm = false;
      else if (fl === "decompress") { f.decompress = true; f.explicitDecomp = true; }
      else f[fl] = true;
      continue;
    }
    for (let j = 1; j < a.length; j++) {
      const ch = a[j];
      if (ch === "o") {
        if (j + 1 < a.length) f.outFile = a.slice(j + 1);
        else if (i + 1 < args.length) f.outFile = args[++i];
        else return { error: "Option '-o' requires an argument" };
        break;
      }
      if (ch >= "1" && ch <= "9") {
        while (j + 1 < a.length && a[j + 1] >= "0" && a[j + 1] <= "9") j++;
        f.sawComp = true;
        continue;
      }
      const fl = SHORT[ch];
      if (!fl) return { error: `Incorrect parameter: -${ch}` };
      if (fl === "keep") f.rm = false;
      else if (fl === "decompress") { f.decompress = true; f.explicitDecomp = true; }
      else f[fl] = true;
    }
  }
  return { f, files };
}

function outputLimit(ctx, toStdout) {
  const lim = ctx.limits ?? {};
  let cap = DEFAULT_MAX_OUTPUT;
  for (const v of [lim.maxArchiveBytes, lim.maxArchiveEntryBytes, toStdout ? lim.maxOutputSize : lim.maxFileSystemBytes]) {
    if (typeof v === "number" && v > 0 && v < cap) cap = v;
  }
  return cap;
}

const readBytes = async (ctx, p) =>
  typeof ctx.fs.readFileBuffer === "function" ? ctx.fs.readFileBuffer(p) : latin1ToBytes(await ctx.fs.readFile(p));
const exists = async (ctx, p) => { try { await ctx.fs.stat(p); return true; } catch { return false; } };
const merge = (chunks) => {
  const total = chunks.reduce((n, c) => n + c.length, 0);
  const res = new Uint8Array(total);
  let off = 0;
  for (const c of chunks) { res.set(c, off); off += c.length; }
  return res;
};

async function runZstd(name, defDecomp, defStdout, args, ctx) {
  const { f, files, error } = parseArgs(args, defDecomp, defStdout);
  if (error) return err(name, error, 1);
  if (f.help) return out(helpText(name));
  if (f.version) return out(VERSION);
  if ((!f.decompress && !f.test) || (f.sawComp && !f.explicitDecomp && !f.test)) {
    return err(name, "compression is not supported in this build", 1);
  }
  const inputs = files.length > 0 ? files : ["-"];
  const toStdout = !f.test && f.outFile === null && (f.stdout || (inputs.length === 1 && inputs[0] === "-"));
  const maxOutput = outputLimit(ctx, toStdout);
  const maxWindow = ctx.limits?.maxZstdWindowBytes ?? DEFAULT_MAX_WINDOW;
  const combined = [];
  const rmAfter = [];
  let stderr = "", exitCode = 0, totalOut = 0;
  const fail = (msg) => { stderr += `${name}: ${msg}\n`; exitCode = 1; };

  for (const input of inputs) {
    const isStdin = input === "-";
    const srcPath = isStdin ? null : normalizePath(ctx.cwd, input);
    let dstPath = null;
    if (!f.test && !toStdout && f.outFile === null) {
      if (isStdin) { fail("missing output file"); continue; }
      if (!input.endsWith(".zst")) { fail(`${input}: unknown suffix (.zst expected). Ignoring.`); continue; }
      dstPath = normalizePath(ctx.cwd, input.slice(0, -4));
    }
    let data, decoded;
    try { data = isStdin ? latin1ToBytes(ctx.stdin ?? "") : await readBytes(ctx, srcPath); }
    catch (e) { fail(`can't stat ${input} : ${errnoText(e)}`); continue; }
    try { decoded = decodeZstd(data, { maxOutput: maxOutput - totalOut, maxWindow }); }
    catch (e) { fail(`${isStdin ? "/*stdin*\\" : input}: ${e.message}`); continue; }
    if (f.test) continue;
    if (toStdout || f.outFile !== null) {
      combined.push(decoded);
      totalOut += decoded.length;
      if (f.outFile !== null && f.rm && !isStdin) rmAfter.push([input, srcPath]);
      continue;
    }
    if (!f.force && await exists(ctx, dstPath)) { fail(`${input.slice(0, -4)}: already exists; not overwritten`); continue; }
    try { await ctx.fs.writeFile(dstPath, decoded); }
    catch (e) { fail(`${dstPath}: ${errnoText(e)}`); continue; }
    if (f.rm && !isStdin && dstPath !== srcPath) {
      try { await ctx.fs.rm(srcPath); } catch (e) { if (!f.quiet) fail(`${input}: ${errnoText(e)}`); else exitCode = 1; }
    }
  }
  if (!f.test && f.outFile !== null && combined.length > 0) {
    const dst = normalizePath(ctx.cwd, f.outFile);
    if (!f.force && await exists(ctx, dst)) fail(`${f.outFile}: already exists; not overwritten`);
    else {
      try {
        await ctx.fs.writeFile(dst, merge(combined));
        for (const [inp, p] of rmAfter) if (p !== dst) {
          try { await ctx.fs.rm(p); } catch (e) { if (!f.quiet) fail(`${inp}: ${errnoText(e)}`); else exitCode = 1; }
        }
      } catch (e) { fail(`${dst}: ${errnoText(e)}`); }
    }
  }
  return toStdout ? bytesOutput(merge(combined), stderr, exitCode) : out("", stderr, exitCode);
}

export const execZstd = (args, ctx) => runZstd("zstd", false, false, args, ctx);
export const execUnzstd = (args, ctx) => runZstd("unzstd", true, false, args, ctx);
export const execZstdcat = (args, ctx) => runZstd("zstdcat", true, true, args, ctx);
