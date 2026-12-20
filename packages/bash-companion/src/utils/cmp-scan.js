// cmp scanning and formatting helpers (GNU diffutils cmp(1) semantics, clean-room).
import { latin1ToBytes } from "../shared/bytes.js";
import { errnoText, normalizePath } from "./paths.js";

const SUFFIX = { "": 1, B: 1, kB: 1e3, k: 1024, K: 1024, KiB: 1024, MB: 1e6, M: 1048576, MiB: 1048576,
  GB: 1e9, G: 1073741824, GiB: 1073741824, TB: 1e12, T: 1099511627776, TiB: 1099511627776,
  PB: 1e15, P: 1125899906842624, PiB: 1125899906842624, EB: 1e18, E: 1152921504606846976,
  ZB: 1e21, Z: 1180591620717411303424, YB: 1e24, Y: 1208925819614629174706176 };

/** Parses a non-negative byte count with an optional multiplicative suffix. */
export function parseCount(raw) {
  if (typeof raw !== "string") return null;
  const m = /^(\d+)([A-Za-z]*)$/.exec(raw);
  if (!m || !(m[2] in SUFFIX)) return null;
  const value = Number(m[1]) * SUFFIX[m[2]];
  return Number.isSafeInteger(value) ? value : null;
}

export function parseSkip(raw) {
  const colon = raw.indexOf(":");
  if (colon === -1) {
    const v = parseCount(raw);
    return v === null ? null : [v, v];
  }
  if (raw.indexOf(":", colon + 1) !== -1) return null;
  const a = parseCount(raw.slice(0, colon));
  const b = parseCount(raw.slice(colon + 1));
  return a === null || b === null ? null : [a, b];
}

/** Renders one byte the GNU way: unpadded octal, then the char or ^X / M-X form. */
export function showByte(b) {
  const octal = b.toString(8);
  let rep;
  if (b >= 0x20 && b <= 0x7e) rep = String.fromCharCode(b);
  else if (b < 0x20) rep = "^" + String.fromCharCode(b + 0x40);
  else if (b === 0x7f) rep = "^?";
  else {
    const lo = b - 0x80;
    rep = "M-" + (lo < 0x20 ? "^" + String.fromCharCode(lo + 0x40) : lo === 0x7f ? "^?" : String.fromCharCode(lo));
  }
  return { octal, rep };
}

export async function readInput(ctx, name) {
  if (name === "-") return latin1ToBytes(ctx.stdin);
  if (name === "") return { error: "No such file or directory" };
  const path = normalizePath(ctx.cwd, name);
  const st = await ctx.fs.stat(path).catch((e) => ({ error: errnoText(e) }));
  if (st.error) return { error: st.error };
  if (st.isDirectory) return { error: "Is a directory" };
  return ctx.fs.readFileBuffer(path).catch((e) => ({ error: errnoText(e) }));
}

/** Formats a cmp diagnostic; GNU repeats the program name on the hint line. */
export function cmpErr(message, hint = false) {
  const suffix = hint ? `cmp: Try 'cmp --help' for more information.\n` : "";
  return { stdout: "", stderr: `cmp: ${message}\n${suffix}`, exitCode: 2 };
}

export function lineStarts(buf, n) {
  const starts = [0];
  for (let i = 0; i < n; i++) if (buf[i] === 0x0a) starts.push(i + 1);
  return starts;
}

export function lineOf(starts, pos) {
  let lo = 0;
  let hi = starts.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (starts[mid] <= pos) lo = mid;
    else hi = mid - 1;
  }
  return lo + 1;
}

export function formatRow(i, numWidth, ba, bb, printBytes) {
  const num = String(i + 1).padStart(numWidth);
  if (printBytes) return `${num} ${ba.octal.padStart(3)} ${ba.rep} ${bb.octal.padStart(3 + 4 - ba.rep.length)} ${bb.rep}\n`;
  return `${num} ${ba.octal.padStart(3)} ${bb.octal.padStart(3)}\n`;
}

export function formatDiffer(name1, name2, firstDiff, line, printBytes, ba, bb) {
  const word = printBytes ? "byte" : "char";
  let text = `${name1} ${name2} differ: ${word} ${firstDiff + 1}, line ${line}`;
  if (printBytes) text += ` is ${ba.octal.padStart(3)} ${ba.rep} ${bb.octal.padStart(3)} ${bb.rep}`;
  return text + "\n";
}

export function formatEof(name, consumed, verbose, endsMidLine, line) {
  let eof = `cmp: EOF on '${name}' `;
  if (consumed === 0) return eof + "which is empty\n";
  if (verbose) return eof + `after byte ${consumed}\n`;
  // GNU wording: "in line N" mid-line, "line N" at a line boundary.
  return eof + `after byte ${consumed}, ${endsMidLine ? "in " : ""}line ${line}\n`;
}
