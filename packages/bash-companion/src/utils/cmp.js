// cmp - compare two files byte by byte (GNU diffutils cmp(1) semantics, clean-room).
import { out, parsePrefixArgs } from "../shared/opts.js";
import { cmpErr, formatDiffer, formatEof, formatRow, lineOf, lineStarts, parseCount, parseSkip, readInput, showByte } from "./cmp-scan.js";

const VERSION = "0.0.0";
const HELP = "Usage: cmp [OPTION]... FILE1 [FILE2 [SKIP1 [SKIP2]]]\nCompare two files byte by byte.\n\n  -b, --print-bytes          print differing bytes\n  -i, --ignore-initial=SKIP  skip first SKIP bytes of both inputs (or SKIP1:SKIP2)\n  -l, --verbose              output byte numbers and differing byte values\n  -n, --bytes=LIMIT          compare at most LIMIT bytes\n  -s, --quiet, --silent      suppress all normal output\n      --help                 display this help and exit\n  -v, --version              output version information and exit\n";

export async function execCmp(args, ctx) {
  const parsed = parsePrefixArgs(args, {
    short: { b: false, l: false, s: false, i: true, n: true, v: false },
    long: { "print-bytes": false, verbose: false, quiet: false, silent: false,
      "ignore-initial": true, bytes: true, help: false, version: false },
  });
  if (parsed.error) return cmpErr(parsed.error, true);
  let printBytes = false;
  let verbose = false;
  let silent = false;
  let skip = [0, 0];
  let limit = Infinity;
  for (const [k, v] of parsed.opts) {
    if (k === "help") return out(HELP);
    if (k === "version" || k === "v") return out(`cmp (GNU diffutils) ${VERSION}\n`);
    if (k === "b" || k === "print-bytes") printBytes = true;
    else if (k === "l" || k === "verbose") verbose = true;
    else if (k === "s" || k === "quiet" || k === "silent") silent = true;
    else if (k === "i" || k === "ignore-initial") {
      const s = parseSkip(v);
      if (!s) {
        // GNU reports the remainder after the first colon when the first count is valid.
        const colon = v.indexOf(":");
        const bad = colon !== -1 && parseCount(v.slice(0, colon)) !== null ? v.slice(colon + 1) : v;
        return cmpErr(`invalid --ignore-initial value '${bad}'`, true);
      }
      skip = s;
    } else if (k === "n" || k === "bytes") {
      const n = parseCount(v);
      if (n === null) return cmpErr(`invalid --bytes value '${v}'`, true);
      limit = n;
    }
  }
  if (silent && verbose) return cmpErr("options -l and -s are incompatible", true);
  const ops = parsed.operands;
  if (ops.length === 0) return cmpErr("missing operand after 'cmp'", true);
  if (ops.length > 4) return cmpErr(`extra operand '${ops[4]}'`, true);
  const name1 = ops[0];
  const name2 = ops.length > 1 ? ops[1] : "-";
  for (let i = 2; i < ops.length; i++) {
    const s = parseCount(ops[i]);
    if (s === null) return cmpErr(`invalid --ignore-initial value '${ops[i]}'`, true);
    skip[i - 2] = s;
  }
  const [buf1, buf2] = await Promise.all([readInput(ctx, name1), readInput(ctx, name2)]);
  for (const [name, buf] of [[name1, buf1], [name2, buf2]]) {
    // -s suppresses open diagnostics, but not the "Is a directory" trouble report.
    if (buf.error) {
      if (silent && buf.error !== "Is a directory") return out("", "", 2);
      return cmpErr(`${name === "" ? "''" : name}: ${buf.error}`);
    }
  }
  const a = buf1.subarray(Math.min(skip[0], buf1.length));
  const b = buf2.subarray(Math.min(skip[1], buf2.length));
  const n = Math.min(a.length, b.length, limit);
  const startsA = lineStarts(a, n);
  const startsB = lineStarts(b, n);
  let firstDiff = -1;
  const rows = [];
  // GNU cmp pads the byte number to the width of the largest compared position and each
  // octal byte value to 3 digits (the width of the largest possible value, 377).
  const numWidth = String(n).length;
  for (let i = 0; i < n; i++) {
    if (a[i] === b[i]) continue;
    if (firstDiff === -1) firstDiff = i;
    if (!verbose) break;
    rows.push(formatRow(i, numWidth, showByte(a[i]), showByte(b[i]), printBytes));
  }
  const aShort = a.length < b.length && a.length < limit;
  const bShort = b.length < a.length && b.length < limit;
  if (firstDiff === -1 && !aShort && !bShort) return out("", "", 0);
  if (silent) return out("", "", 1);
  if (firstDiff !== -1) {
    if (!verbose) {
      const ba = showByte(a[firstDiff]);
      const bb = showByte(b[firstDiff]);
      return out(formatDiffer(name1, name2, firstDiff, lineOf(startsA, firstDiff), printBytes, ba, bb), "", 1);
    }
    // In -l mode an input that ends before the other still reports its EOF on stderr.
    if (aShort || bShort) {
      const shortSide = aShort ? [name1, a] : [name2, b];
      const eof = formatEof(shortSide[0], shortSide[1].length, true, false, 0);
      return out(rows.join(""), eof, 1);
    }
    return out(rows.join(""), "", 1);
  }
  const short = aShort ? [name1, a, startsA] : [name2, b, startsB];
  const consumed = short[1].length;
  const endsMidLine = consumed > 0 && short[1][consumed - 1] !== 0x0a;
  const eof = formatEof(short[0], consumed, verbose, endsMidLine, lineOf(short[2], consumed - 1));
  if (verbose) return out(rows.join(""), eof, 1);
  return out("", eof, 1);
}
