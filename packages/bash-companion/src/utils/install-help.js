// install helpers: mode parsing, directory creation, content comparison (clean-room).
import { dirname, displayPath, errnoText, normalizePath } from "./paths.js";

const WHO = { u: 0o700, g: 0o070, o: 0o007, a: 0o777 };
const PERM = { r: 0o444, w: 0o222, x: 0o111 };

/** Parses an octal or symbolic chmod-style mode; returns the mode bits or null. */
export function parseMode(raw, base = 0) {
  if (typeof raw !== "string" || raw.length === 0) return null;
  if (/^[0-7]+$/.test(raw)) {
    const value = parseInt(raw, 8);
    return value <= 0o7777 ? value : null;
  }
  let mode = base;
  for (const clause of raw.split(",")) {
    const m = /^([ugoa]*)([-+=])([rwxst]*)$/.exec(clause);
    if (!m || (m[1] === "" && m[3] === "")) return null;
    const who = m[1] === "" ? "a" : m[1];
    let mask = 0;
    for (const w of who) {
      if (!(w in WHO)) return null;
      mask |= WHO[w];
    }
    let bits = 0;
    let special = 0;
    for (const c of m[3]) {
      if (c in PERM) bits |= PERM[c] & mask;
      else if (c === "s") special |= (mask & 0o700 ? 0o4000 : 0) | (mask & 0o070 ? 0o2000 : 0);
      else if (c === "t") special |= mask & 0o007 ? 0o1000 : 0;
      else return null;
    }
    if (m[2] === "+") mode |= bits | special;
    else if (m[2] === "-") mode &= ~(bits | special);
    else mode = (mode & ~(mask | 0o7000)) | bits | special;
  }
  return mode & 0o7777;
}

export async function statOr(ctx, path) {
  return ctx.fs.stat(path).then((v) => v ?? { ok: true }, (e) => ({ error: e }));
}

export async function makeDirs(ctx, path, mode, verbose, log) {
  if (path === "") return { error: "cannot create directory '': No such file or directory" };
  // Creates missing components; applies `mode` only to the final directory (even if existing).
  const norm = normalizePath(ctx.cwd, path);
  const missing = [];
  let cur = norm;
  while (true) {
    const st = await statOr(ctx, cur);
    if (!st.error) {
      if (!st.isDirectory) return { error: `'${path}': Not a directory` };
      break;
    }
    if (cur === "/") break;
    missing.unshift(cur);
    cur = dirname(cur);
  }
  for (const dir of missing) {
    const r = await ctx.fs.mkdir(dir).then((v) => v ?? { ok: true }, (e) => ({ error: e }));
    if (r.error && r.error.code !== "EEXIST") return { error: `cannot create directory '${dir}': ${errnoText(r.error)}` };
    if (verbose) log.push(`install: creating directory '${displayPath(ctx, dir)}'\n`);
  }
  if (mode !== null) await ctx.fs.chmod(norm, mode).catch(() => {});
  return missing;
}

export function sameBytes(a, b) {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}
