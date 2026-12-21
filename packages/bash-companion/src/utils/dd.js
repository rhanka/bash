// dd - convert and copy a file (GNU coreutils dd(1) semantics, clean-room).
import { bytesOutput, latin1ToBytes, parseSize } from "../shared/bytes.js";
import { err, out } from "../shared/opts.js";
import { errnoText, normalizePath } from "./paths.js";

const VERSION = "0.0.0";
const HELP = `Usage: dd [OPERAND]...
Copy a file, converting and formatting according to the operands.
  if=FILE         read from FILE instead of stdin
  of=FILE         write to FILE instead of stdout
  bs=BYTES        read and write up to BYTES bytes at a time
  ibs=BYTES       read up to BYTES bytes at a time (default: 512)
  obs=BYTES       write BYTES bytes at a time (default: 512)
  count=N         copy only N input blocks
  skip=N          skip N ibs-sized blocks at start of input
  seek=N          skip N obs-sized blocks at start of output
  conv=CONVS      comma-separated: notrunc, ucase, lcase, sync, noerror
  status=LEVEL    none, noxfer, or progress
      --help      display this help and exit
      --version   output version information and exit
`;

const CONV_WORDS = new Set(["notrunc", "ucase", "lcase", "sync", "noerror"]);
const STATUS_WORDS = new Set(["none", "noxfer", "progress"]);

function humanRate(bps) {
  if (!Number.isFinite(bps) || bps <= 0) return "0.0 B/s";
  if (bps >= 1e6) return `${(bps / 1e6).toFixed(1)} MB/s`;
  if (bps >= 1e3) return `${(bps / 1e3).toFixed(1)} kB/s`;
  return `${bps.toFixed(1)} B/s`;
}

function humanBytes(n) {
  const si = n >= 1e6 ? `${(n / 1e6).toFixed(1)} MB` : n >= 1e3 ? `${Math.round(n / 1e3)} kB` : `${n} B`;
  const iec = n >= 1048576 ? `${(n / 1048576).toFixed(1)} MiB` : n >= 1024 ? `${(n / 1024).toFixed(1)} KiB` : `${n} B`;
  return `${si}, ${iec}`;
}

function summary(fullIn, partIn, fullOut, partOut, bytes, status) {
  let text = `${fullIn}+${partIn} records in\n${fullOut}+${partOut} records out\n`;
  if (status === "noxfer") return text;
  const word = bytes === 1 ? "byte" : "bytes";
  const human = bytes >= 10000 ? ` (${humanBytes(bytes)})` : "";
  // Deterministic elapsed time and rate so repeated runs produce identical stderr.
  return text + `${bytes} ${word}${human} copied, 0 s, ${humanRate(bytes > 0 ? bytes / 1e-6 : 0)}\n`;
}

export async function execDd(args, ctx) {
  if (args.length === 1 && args[0] === "--help") return out(HELP);
  if (args.length === 1 && args[0] === "--version") return out(`dd (@sentropic/bash-companion) ${VERSION}\n`);

  let ifName = null, ofName = null, ibs = 512, obs = 512, count = Infinity, skip = 0, seek = 0, status = "full";
  const conv = new Set();

  for (const arg of args) {
    const eq = arg.indexOf("=");
    if (eq === -1) return err("dd", `unrecognized operand '${arg}'`);
    const key = arg.slice(0, eq);
    const val = arg.slice(eq + 1);
    if (key === "if") ifName = val;
    else if (key === "of") ofName = val;
    else if (key === "bs" || key === "ibs" || key === "obs" || key === "count" || key === "skip" || key === "seek") {
      const n = parseSize(val);
      if (n === null) return err("dd", `invalid number: '${val}'`);
      if (key === "bs") { ibs = n; obs = n; }
      else if (key === "ibs") ibs = n;
      else if (key === "obs") obs = n;
      else if (key === "count") count = n;
      else if (key === "skip") skip = n;
      else seek = n;
    } else if (key === "conv") {
      if (val === "") return err("dd", "invalid conversion: ''");
      for (const word of val.split(",")) {
        if (!CONV_WORDS.has(word)) return err("dd", `invalid conversion: '${word}'`);
        conv.add(word);
      }
    } else if (key === "status") {
      if (!STATUS_WORDS.has(val)) return err("dd", `invalid status level: '${val}'`);
      status = val;
    } else {
      return err("dd", `unrecognized operand '${arg}'`);
    }
  }
  if (conv.has("ucase") && conv.has("lcase")) return err("dd", "cannot combine lcase and ucase conversions");
  if (ibs <= 0 || obs <= 0) return err("dd", "invalid number: '0'");

  let input;
  if (ifName === null) {
    input = latin1ToBytes(ctx.stdin);
  } else if (ifName === "/dev/null") {
    input = new Uint8Array(0);
  } else {
    const path = normalizePath(ctx.cwd, ifName);
    const st = await ctx.fs.stat(path).catch((e) => ({ error: e }));
    if (st?.error) return err("dd", `failed to open '${ifName}': ${errnoText(st.error)}`);
    if (st.isDirectory) return err("dd", `failed to open '${ifName}': Is a directory`);
    input = await ctx.fs.readFileBuffer(path).catch((e) => ({ error: e }));
    if (input?.error) return err("dd", `failed to read '${ifName}': ${errnoText(input.error)}`);
  }

  const start = Math.min(skip * ibs, input.length);
  const maxBytes = count === Infinity ? Infinity : count * ibs;
  const body = input.subarray(start, Math.min(start + maxBytes, input.length));
  const fullIn = Math.floor(body.length / ibs);
  const partIn = body.length % ibs === 0 ? 0 : 1;

  let data = body;
  if (conv.has("ucase") || conv.has("lcase")) {
    const ucase = conv.has("ucase");
    data = new Uint8Array(body.length);
    for (let i = 0; i < body.length; i++) {
      const b = body[i];
      data[i] = ucase && b >= 0x61 && b <= 0x7a ? b - 0x20 : !ucase && b >= 0x41 && b <= 0x5a ? b + 0x20 : b;
    }
  }
  if (conv.has("sync") && partIn === 1) {
    const padded = new Uint8Array((fullIn + 1) * ibs);
    padded.set(data);
    data = padded;
  }

  const fullOut = Math.floor(data.length / obs);
  const partOut = data.length % obs === 0 ? 0 : 1;
  const stderr = status === "none" ? "" : summary(fullIn, partIn, fullOut, partOut, data.length, status);
  const seekBytes = seek * obs;

  if (ofName === null) {
    if (seekBytes === 0) return bytesOutput(data, stderr, 0);
    const combined = new Uint8Array(seekBytes + data.length);
    combined.set(data, seekBytes);
    return bytesOutput(combined, stderr, 0);
  }
  if (ofName === "/dev/null") return out("", stderr, 0);

  const outPath = normalizePath(ctx.cwd, ofName);
  const outStat = await ctx.fs.stat(outPath).catch((e) => ({ error: e }));
  if (!outStat?.error && outStat.isDirectory) return err("dd", `failed to open '${ofName}': Is a directory`);
  const notrunc = conv.has("notrunc");
  const existing = (notrunc || seekBytes > 0) && !outStat?.error && outStat.isFile
    ? await ctx.fs.readFileBuffer(outPath).catch(() => null)
    : null;
  const end = seekBytes + data.length;
  const size = notrunc && existing ? Math.max(existing.length, end) : end;
  const finalBytes = new Uint8Array(size);
  if (existing) {
    finalBytes.set(notrunc ? existing : existing.subarray(0, Math.min(existing.length, seekBytes)));
  }
  finalBytes.set(data, seekBytes);
  const w = await ctx.fs.writeFile(outPath, finalBytes).then(() => null, (e) => e);
  if (w) return err("dd", `failed to open '${ofName}': ${errnoText(w)}`);
  return out("", stderr, 0);
}
