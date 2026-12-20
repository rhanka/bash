// realpath - print the resolved path (GNU coreutils realpath(1) semantics, clean-room).
import { err, out, parsePrefixArgs } from "../shared/opts.js";
import { basename, dirname, errnoText, normalizePath } from "./paths.js";

const VERSION = "0.0.0";
const HELP = "Usage: realpath [OPTION]... FILE...\nPrint the resolved path.\n\n  -e, --canonicalize-existing  all components must exist\n  -m, --canonicalize-missing   no components need exist\n  -E, --canonicalize           all but the last component must exist (default)\n  -s, --strip                  don't expand symlinks\n  -L, --logical                resolve '..' before symlinks\n  -P, --physical               resolve symlinks as encountered (default)\n  -q, --quiet                  suppress most error messages\n  -z, --zero                   separate output filenames with NUL\n      --relative-to=DIR        print the resolved path relative to DIR\n      --relative-base=DIR      print absolute paths unless below DIR\n      --help                   display this help and exit\n      --version                output version information and exit\n";

/** Lexical relative path from `base` to `target` (both normalized absolute). */
function relativePath(base, target) {
  if (base === target) return ".";
  const b = base === "/" ? [] : base.slice(1).split("/");
  const t = target === "/" ? [] : target.slice(1).split("/");
  let i = 0;
  while (i < b.length && i < t.length && b[i] === t[i]) i++;
  const ups = b.length - i;
  const rest = t.slice(i);
  if (ups === 0) return rest.join("/") || ".";
  return [...Array(ups).fill(".."), ...rest].join("/");
}

const ELOOP = { error: "Too many levels of symbolic links" };
const statOf = (ctx, path, fn = "stat") => ctx.fs[fn](path).then((v) => v ?? { ok: true }, (e) => ({ error: e }));

/**
 * Resolves one operand. mode: "e" (all exist), "m" (none needed), "E" (all but last).
 * strip: lexical only. Returns the absolute resolved path or { error }.
 */
async function resolveOne(ctx, operand, mode, strip, depth = 0) {
  if (depth > 40) return { ...ELOOP, op: operand };
  const norm = normalizePath(ctx.cwd, operand);
  if (strip) {
    if (mode !== "m") {
      const st = await statOf(ctx, mode === "e" ? norm : dirname(norm));
      if (st?.error) return { error: errnoText(st.error), op: operand };
    }
    return norm;
  }
  if (mode === "m") {
    // Resolve the deepest existing ancestor, then append the lexical remainder.
    let cur = norm;
    const tail = [];
    for (let i = 0; i <= 40; i++) {
      const st = await statOf(ctx, cur, "lstat");
      if (!st?.error) {
        if (st.isSymbolicLink) {
          const target = await ctx.fs.readlink(cur).then((v) => v ?? "", () => null);
          if (target === null) return { ...ELOOP, op: operand };
          const rest = [target, ...tail].join("/");
          return resolveOne(ctx, rest.startsWith("/") ? rest : `${dirname(cur)}/${rest}`, mode, strip, depth + 1);
        }
        const base = await ctx.fs.realpath(cur).then((v) => v ?? "", (e) => ({ error: e }));
        if (base?.error) return { error: errnoText(base.error), op: operand };
        return tail.length === 0 ? base : `${base === "/" ? "" : base}/${tail.join("/")}`;
      }
      if (cur === "/") break;
      tail.unshift(basename(cur));
      cur = dirname(cur);
    }
    return { ...ELOOP, op: operand };
  }
  // mode "e" or "E": the VFS realpath resolves every symlink and requires existence.
  const st = await statOf(ctx, mode === "e" ? norm : dirname(norm));
  if (st?.error) return { error: errnoText(st.error), op: operand };
  const resolved = await ctx.fs.realpath(norm).then((v) => v ?? "", (e) => ({ error: e }));
  if (resolved?.error) {
    // Default -E tolerates a missing final component inside an existing directory.
    if (mode === "E" && resolved.error.code === "ENOENT") {
      const dir = await ctx.fs.realpath(dirname(norm)).then((v) => v ?? "", (e) => ({ error: e }));
      if (!dir?.error) return `${dir === "/" ? "" : dir}/${basename(norm)}`;
    }
    return { error: errnoText(resolved.error), op: operand };
  }
  return resolved;
}

export async function execRealpath(args, ctx) {
  const parsed = parsePrefixArgs(args, {
    short: { e: false, m: false, E: false, s: false, L: false, P: false, q: false, z: false },
    long: { "canonicalize-existing": false, "canonicalize-missing": false, canonicalize: false,
      strip: false, logical: false, physical: false, quiet: false, zero: false,
      "relative-to": true, "relative-base": true, help: false, version: false },
  });
  if (parsed.error) return err("realpath", parsed.error, 1, true);
  let mode = "E";
  let strip = false;
  let quiet = false;
  let zero = false;
  let relativeTo = null;
  let relativeBase = null;
  for (const [k, v] of parsed.opts) {
    if (k === "help") return out(HELP);
    if (k === "version") return out(`realpath (GNU coreutils) ${VERSION}\n`);
    if (k === "e" || k === "canonicalize-existing") mode = "e";
    else if (k === "m" || k === "canonicalize-missing") mode = "m";
    else if (k === "E" || k === "canonicalize") mode = "E";
    else if (k === "s" || k === "strip") strip = true;
    else if (k === "q" || k === "quiet") quiet = true;
    else if (k === "z" || k === "zero") zero = true;
    else if (k === "relative-to") relativeTo = v;
    else if (k === "relative-base") relativeBase = v;
    // -L/-P: the sandbox VFS resolves '..' lexically before symlinks in both modes.
  }
  if (parsed.operands.length === 0) return err("realpath", "missing operand", 1, true);
  let baseDir = null;
  if (relativeTo !== null) {
    const r = await resolveOne(ctx, relativeTo, "m", false);
    if (r?.error) return quiet ? out("", "", 1) : err("realpath", `${relativeTo}: ${r.error}`, 1);
    baseDir = r;
  }
  const baseBase = relativeBase !== null ? normalizePath(ctx.cwd, relativeBase) : null;
  const sep = zero ? "\0" : "\n";
  const lines = [];
  let failed = false;
  for (const op of parsed.operands) {
    const r = await resolveOne(ctx, op, mode, strip);
    if (r?.error) {
      failed = true;
      if (!quiet) lines.push({ err: `realpath: ${op}: ${r.error}\n` });
      continue;
    }
    let text = r;
    if (baseDir !== null) {
      text = relativePath(baseDir, r);
      if (baseBase !== null && !r.startsWith(baseBase === "/" ? "/" : baseBase + "/") && r !== baseBase) {
        text = r;
      }
    }
    lines.push({ out: text + sep });
  }
  const stdout = lines.filter((l) => l.out).map((l) => l.out).join("");
  const stderr = lines.filter((l) => l.err).map((l) => l.err).join("");
  return out(stdout, stderr, failed ? 1 : 0);
}
