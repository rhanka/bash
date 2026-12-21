// Option parser, Info-ZIP glob matcher, and Zip Slip/symlink guards for unzip.
import { errnoText, normalizePath } from "./paths.js";
import { statOr } from "./install-help.js";

export const fail = (message, exitCode = 2) => Object.assign(new Error(message), { exitCode });

export function parseUnzipArgs(args) {
  const o = { list: false, test: false, pipe: false, quiet: false, overwrite: false, never: false, junk: false, dest: null, files: [], include: [], exclude: [] };
  let inExcl = false, endOpts = false;
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (!endOpts && a === "--help") return { help: true };
    if (!endOpts && a === "--version") return { version: true };
    if (!endOpts && a === "--") { endOpts = true; continue; }
    if (!endOpts && a.startsWith("-") && a.length > 1) {
      if (a === "-x") {
        if (!o.files.length) {
          if (i + 1 >= args.length) return { usage: true, exitCode: 10 };
          o.files.push(args[++i]);
        } else inExcl = true;
        continue;
      }
      for (let j = 1; j < a.length; j++) {
        const c = a[j];
        if (c === "d") {
          const v = j + 1 < a.length ? a.slice(j + 1) : args[++i];
          if (v === undefined) return { rawErr: "error:  must specify directory to which to extract with -d option\n" };
          o.dest = v; inExcl = false; break;
        }
        if (c === "l") o.list = true;
        else if (c === "t") o.test = true;
        else if (c === "p") o.pipe = true;
        else if (c === "q") o.quiet = true;
        else if (c === "o") { o.overwrite = true; o.never = false; }
        else if (c === "n") { o.never = true; o.overwrite = false; }
        else if (c === "j") o.junk = true;
        else return { error: `invalid option -- '${c}'` };
      }
      continue;
    }
    if (!o.files.length) o.files.push(a);
    else if (inExcl) o.exclude.push(a);
    else o.include.push(a);
  }
  return o.files.length ? o : { usage: true };
}

export function globToRe(pat) {
  let re = "^";
  for (let i = 0; i < pat.length; i++) {
    const c = pat[i];
    if (c === "*") re += "[\\s\\S]*";
    else if (c === "?") re += "[\\s\\S]";
    else if (c === "[") {
      const neg = pat[i + 1] === "!" ? 1 : 0;
      const start = i + 1 + neg;
      const end = pat.indexOf("]", pat[start] === "]" ? start + 1 : start);
      if (end < 0) re += "\\[";
      else {
        const body = pat.slice(start, end).replace(/\\/g, "\\\\").replace(/\]/g, "\\]");
        re += `[${neg ? "^" : ""}${body}]`;
        i = end;
      }
    } else re += c.replace(/[.+^${}()|\\]/g, "\\$&");
  }
  return new RegExp(re + "$");
}

/** Validates an archive entry path against Zip Slip and returns safe path segments. */
export function safeParts(rawName, junk) {
  if (!rawName || rawName.includes("\0") || rawName.includes("\\") || rawName.startsWith("/") || /^[A-Za-z]:/.test(rawName)) {
    throw fail(`unsafe archive path rejected: '${rawName}'`, 2);
  }
  const parts = [];
  for (const seg of rawName.split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === "..") throw fail(`unsafe archive path rejected: '${rawName}'`, 2);
    parts.push(seg);
  }
  if (junk) return parts.length ? [parts[parts.length - 1]] : [];
  return parts;
}

export const lstatOr = (ctx, path) => ctx.fs.lstat(path).then((v) => v ?? null, (e) => ({ error: e }));
export const joinAbs = (root, parts) => `${root === "/" ? "" : root}/${parts.join("/")}`;

/** Walks `parts` below `root`, creating missing dirs while refusing symlinks. */
export async function ensureDir(ctx, root, parts, createLog, fmt) {
  let cur = root;
  for (const seg of parts) {
    cur = `${cur === "/" ? "" : cur}/${seg}`;
    const st = await lstatOr(ctx, cur);
    if (st && !st.error) {
      if (st.isSymbolicLink) throw fail(`refusing to extract through symlink '${cur}'`, 2);
      if (!st.isDirectory) throw fail(`cannot create directory '${cur}': Not a directory`, 2);
      continue;
    }
    const r = await ctx.fs.mkdir(cur).then(() => null, (e) => e);
    if (r && r.code !== "EEXIST") throw fail(`cannot create directory '${cur}': ${errnoText(r)}`, 2);
    if (!r && createLog) createLog.push(`   creating: ${fmt(cur)}/\n`);
  }
}

/** Opens archive (trying .zip/.ZIP fallback) and enforces compressed size cap. */
export async function openArchive(ctx, rawPath, maxComp) {
  for (const cand of [rawPath, `${rawPath}.zip`, `${rawPath}.ZIP`]) {
    const norm = normalizePath(ctx.cwd, cand);
    if (!norm) continue;
    const st = await statOr(ctx, norm);
    if (st.error || st.isDirectory) continue;
    if (st.size > maxComp) throw fail(`zip bomb limit exceeded: archive size ${st.size} exceeds cap ${maxComp}`, 50);
    return { name: cand, raw: rawPath, bytes: await ctx.fs.readFileBuffer(norm) };
  }
  throw Object.assign(fail(`cannot find or open ${rawPath}, ${rawPath}.zip or ${rawPath}.ZIP.`, 9), {
    rawErr: `unzip:  cannot find or open ${rawPath}, ${rawPath}.zip or ${rawPath}.ZIP.\n`,
  });
}
