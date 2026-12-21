// patch - apply unified diffs to sandbox files (GNU patch(1) semantics, clean-room).
import { bytesToLatin1, latin1ToBytes } from "../shared/bytes.js";
import { out, parseIntStrict } from "../shared/opts.js";
import { applyFilePatch, formatSummary } from "./patch-apply.js";
import { formatReject, isDangerousPath, parsePatch, reverseFilePatch, stripPath } from "./patch-parse.js";
import { dirname, errnoText, normalizePath } from "./paths.js";

const VERSION = "GNU patch 2.8 (companion 0.0.0)\n";
const HELP = "Usage: patch [OPTION]... [ORIGFILE [PATCHFILE]]\nApply unified diffs.\n  -p NUM, --strip=NUM        strip NUM leading components\n  -F N, --fuzz=N             fuzz factor (default 2)\n  -i FILE, --input=FILE      read patch from FILE\n  -o FILE, --output=FILE     write output to FILE\n  -r FILE, --reject-file=F   write rejects to F ('-' disables)\n  -d DIR, --directory=DIR    change directory to DIR first\n  -R, --reverse              reverse the patch\n  -N, --forward              ignore reversed/applied patches\n  -f, --force                assume unreversed, skip prompts\n  -t, --batch                skip prompts, assume reversed\n  -s, --silent, --quiet      suppress non-error output\n  -u, --unified              unified diff mode\n  --dry-run                  check without modifying files\n  -v, --version              output version info\n  --help                     display this help\n";
const SHORT_VAL = { p: "strip", F: "fuzz", i: "input", o: "output", r: "reject", d: "dir" };
const SHORT_FLAG = { R: "reverse", N: "forward", f: "force", t: "batch", s: "silent", u: "unified", v: "version" };
const LONG_VAL = { strip: "strip", fuzz: "fuzz", input: "input", output: "output", "reject-file": "reject", directory: "dir" };
const LONG_FLAG = { reverse: "reverse", forward: "forward", force: "force", batch: "batch", silent: "silent", quiet: "silent", unified: "unified", "dry-run": "dryRun", version: "version", help: "help" };

const fatal = (msg) => out("", `patch: **** ${msg}\n`, 2);
const badOpt = (msg) => out("", `patch: ${msg}\npatch: Try 'patch --help' for more information.\n`, 2);

function parseOpts(args) {
  const o = { strip: null, maxFuzz: 2, input: null, output: null, reject: null, dir: null, reverse: false, forward: false, force: false, batch: false, silent: false, unified: false, dryRun: false, version: false, help: false };
  const pos = [];
  const setNum = (key, raw) => {
    const n = parseIntStrict(raw);
    if (n === null) return `${key === "strip" ? "strip count" : "fuzz factor"} ${raw} is not a number`;
    if (n < 0) return `${key === "strip" ? "strip count" : "fuzz factor"} ${raw} is negative`;
    o[key === "strip" ? "strip" : "maxFuzz"] = n;
    return null;
  };
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (a === "--") { pos.push(...args.slice(i + 1)); break; }
    if (a.length < 2 || a[0] !== "-") { pos.push(a); continue; }
    if (a[1] === "-") {
      const eq = a.indexOf("="), k = eq < 0 ? a.slice(2) : a.slice(2, eq);
      if (k in LONG_FLAG) { o[LONG_FLAG[k]] = true; continue; }
      if (!(k in LONG_VAL)) return { error: badOpt(`unrecognized option '${a}'`) };
      const val = eq >= 0 ? a.slice(eq + 1) : args[++i];
      if (val === undefined) return { error: badOpt(`option '--${k}' requires an argument`) };
      const dest = LONG_VAL[k];
      if (dest === "strip" || dest === "fuzz") { const e = setNum(dest, val); if (e) return { error: fatal(e) }; }
      else o[dest] = val;
      continue;
    }
    for (let j = 1; j < a.length; j++) {
      const c = a[j];
      if (c in SHORT_FLAG) { o[SHORT_FLAG[c]] = true; continue; }
      if (!(c in SHORT_VAL)) return { error: badOpt(`invalid option -- '${c}'`) };
      const val = j + 1 < a.length ? a.slice(j + 1) : args[++i];
      if (val === undefined) return { error: badOpt(`option requires an argument -- '${c}'`) };
      const dest = SHORT_VAL[c];
      if (dest === "strip" || dest === "fuzz") { const e = setNum(dest, val); if (e) return { error: fatal(e) }; }
      else o[dest] = val;
      break;
    }
  }
  return { opts: o, origFile: pos[0] ?? null, patchFile: pos[1] ?? null };
}

const inside = (base, p) => p === base || p.startsWith(base === "/" ? "/" : `${base}/`);
const badPath = (base, p) => isDangerousPath(p) || !inside(base, normalizePath(base, p));
const readOpt = async (fs, p) => fs.readFileBuffer(p).then((b) => ({ ok: true, text: bytesToLatin1(b) }), (e) => ({ ok: false, error: e }));
const ensureParent = async (fs, p) => { const d = dirname(p); if (d !== "/") await fs.mkdir(d, { recursive: true }).catch(() => {}); };

async function escapesViaSymlink(fs, base, absPath) {
  if (!inside(base, absPath)) return true;
  const rel = absPath === base ? "" : absPath.slice(base === "/" ? 1 : base.length + 1);
  if (!rel) return false;
  const realBase = await fs.realpath(base).catch(() => base);
  let cur = base;
  for (const part of rel.split("/")) {
    cur = cur === "/" ? `/${part}` : `${cur}/${part}`;
    const lst = await fs.lstat(cur).catch(() => null);
    if (!lst) break;
    if (lst.isSymbolicLink) {
      const link = await fs.readlink(cur).catch(() => null);
      if (link === null || !inside(base, normalizePath(dirname(cur), link))) return true;
      const rp = await fs.realpath(cur).catch(() => null);
      if (rp !== null && !inside(realBase, rp)) return true;
    }
  }
  return false;
}

async function checkParent(fs, baseDir, absPath, display) {
  if (display.endsWith("/")) return fatal(`Can't create file ${display} : Is a directory`);
  const dir = dirname(absPath);
  if (dir === baseDir || dir === "/") return null;
  let cur = baseDir;
  for (const part of dir.slice(baseDir === "/" ? 1 : baseDir.length + 1).split("/")) {
    cur = cur === "/" ? `/${part}` : `${cur}/${part}`;
    const st = await fs.stat(cur).catch(() => null);
    if (!st) return fatal(`Can't create file ${display} : No such file or directory`);
    if (!st.isDirectory) return fatal(`Can't create file ${display} : Too many levels of symbolic links`);
  }
  return null;
}

async function checkWriteTarget(fs, baseDir, absPath, display, unlinkLeaf, needParent = false) {
  if (badPath(baseDir, display) || (await escapesViaSymlink(fs, baseDir, dirname(absPath)))) {
    return fatal(`Can't create file ${display} : Invalid cross-device link`);
  }
  if (needParent) { const pe = await checkParent(fs, baseDir, absPath, display); if (pe) return pe; }
  const st = await fs.lstat(absPath).catch(() => null);
  if (st?.isDirectory) return fatal(`Can't create file ${display} : Is a directory`);
  if (st?.isSymbolicLink) {
    if (!unlinkLeaf) return fatal(`Can't create file ${display} : Too many levels of symbolic links`);
    await fs.rm(absPath);
  }
  return null;
}

function modeMsg(kind, target, opts) {
  const rev = opts.reverse;
  const pre = `The next patch${rev ? ", when reversed," : ""} would ${kind === "create" ? `create the file ${target},\nwhich already exists!` : `delete the file ${target},\nwhich does not exist!`}  `;
  if (opts.batch) return { act: "rev", msg: `${pre}${rev ? "Ignoring -R." : "Assuming -R."}\n` };
  if (opts.force) return { act: "apply", msg: opts.silent ? "" : `${pre}Applying it anyway.\n` };
  if (opts.forward) return { act: "skip", msg: `${pre}Skipping patch.\n` };
  return { act: "skip", msg: `${pre}${rev ? "Ignore -R?" : "Assume -R?"} [n] \nApply anyway? [n] \n${opts.silent ? "" : "Skipping patch.\n"}` };
}

function missingMsg(fp, strip, target, opts) {
  const hint = strip === null ? "Perhaps you should have used the -p or --strip option?" : "Perhaps you used the wrong -p or --strip option?";
  const skip = opts.force || opts.batch ? "No file to patch.  Skipping patch.\n" : "File to patch: \nSkip this patch? [y] \nSkipping patch.\n";
  return `can't find file to patch at input line ${fp.headerLineNo}\n${hint}\nThe text leading up to this was:\n--------------------------\n|${fp.oldLine}\n|${fp.newLine}\n--------------------------\n${skip}${formatSummary(fp.hunks.length, fp.hunks.length, true, null)}`;
}

async function resolveTarget(fs, baseDir, fp, opts) {
  const oldS = stripPath(fp.oldName, opts.strip), newS = stripPath(fp.newName, opts.strip);
  const isCreate = oldS === null && newS !== null, isDelete = newS === null && oldS !== null;
  if (opts.origFile !== null) return { target: opts.origFile, isCreate, isDelete, dangerous: badPath(baseDir, opts.origFile) };
  if (isCreate) return { target: newS, isCreate, isDelete, dangerous: isDangerousPath(newS) };
  if (isDelete) return { target: oldS, isCreate, isDelete, dangerous: isDangerousPath(oldS) };
  if (oldS && !isDangerousPath(oldS) && (await fs.lstat(normalizePath(baseDir, oldS)).catch(() => null))) return { target: oldS, isCreate, isDelete, dangerous: false };
  if (newS && !isDangerousPath(newS) && (await fs.lstat(normalizePath(baseDir, newS)).catch(() => null))) return { target: newS, isCreate, isDelete, dangerous: false };
  const pick = oldS ?? newS ?? "";
  return { target: pick, isCreate, isDelete, dangerous: isDangerousPath(pick) };
}

export async function execPatch(args, ctx) {
  const parsed = parseOpts(args);
  if (parsed.error) return parsed.error;
  const { opts, origFile, patchFile } = parsed;
  if (opts.help) return out(HELP);
  if (opts.version) return out(VERSION);
  opts.origFile = origFile;
  const baseDir = opts.dir === null ? ctx.cwd : normalizePath(ctx.cwd, opts.dir);
  if (opts.dir !== null) {
    if (badPath(ctx.cwd, opts.dir) || (await escapesViaSymlink(ctx.fs, ctx.cwd, baseDir))) {
      return fatal(`Can't change to directory ${opts.dir} : Permission denied`);
    }
    const st = await ctx.fs.stat(baseDir).catch((e) => ({ error: e }));
    if (st.error || !st.isDirectory) return fatal(`Can't change to directory ${opts.dir} : ${st.error ? errnoText(st.error) : "Not a directory"}`);
  }
  if (opts.output !== null) {
    const absOut0 = normalizePath(baseDir, opts.output);
    if (badPath(baseDir, opts.output) || (await escapesViaSymlink(ctx.fs, baseDir, absOut0))) return fatal(`Can't create file ${opts.output} : Invalid cross-device link`);
    const oe = await checkParent(ctx.fs, baseDir, absOut0, opts.output);
    if (oe) return oe;
    if ((await ctx.fs.lstat(absOut0).catch(() => null))?.isDirectory) return fatal(`Can't create file ${opts.output} : Is a directory`);
  }
  if (opts.reject !== null && opts.reject !== "-" && (badPath(baseDir, opts.reject) || (await escapesViaSymlink(ctx.fs, baseDir, dirname(normalizePath(baseDir, opts.reject)))))) {
    return fatal(`Can't create file ${opts.reject} : Invalid cross-device link`);
  }
  const inFile = opts.input ?? patchFile;
  let patchText = ctx.stdin;
  if (inFile !== null && inFile !== "-") {
    const absIn = normalizePath(baseDir, inFile);
    if (badPath(baseDir, inFile) || (await escapesViaSymlink(ctx.fs, baseDir, absIn))) {
      return fatal(`Can't open patch file ${inFile} : Permission denied`);
    }
    const r = await readOpt(ctx.fs, absIn);
    if (!r.ok) return fatal(`Can't open patch file ${inFile} : ${errnoText(r.error)}`);
    patchText = r.text;
  }
  const doc = parsePatch(patchText);
  if (doc.empty) return out("");
  if (doc.files.length === 0) return fatal("Only garbage was found in the patch input.");

  let stdout = "", exitCode = 0;
  for (const rawFp of doc.files) {
    if (rawFp.malformed?.fatal) return out(stdout, `patch: **** ${rawFp.malformed.fatal}\n`, 2);
    const fp = opts.reverse ? reverseFilePatch(rawFp) : rawFp;
    const { target, isCreate, isDelete, dangerous } = await resolveTarget(ctx.fs, baseDir, fp, opts);
    const absTarget = normalizePath(baseDir, target);
    const outName = opts.output ?? target;
    const absOut = normalizePath(baseDir, outName);
    if (fp.malformed) {
      if (!opts.silent) stdout += `${opts.dryRun ? "checking" : "patching"} file ${outName}${opts.output ? ` (read from ${target})` : ""}\n`;
      return out(stdout, `patch: **** ${fp.malformed.msg ?? "malformed patch"} at line ${fp.malformed.lineNo}: ${fp.malformed.text}\n\n`, 2);
    }
    if (dangerous || !inside(baseDir, absTarget) || (await escapesViaSymlink(ctx.fs, baseDir, absTarget))) {
      stdout += `${target ? `Ignoring potentially dangerous file name ${target}\n` : ""}${missingMsg(fp, opts.strip, target, opts)}`;
      exitCode = Math.max(exitCode, 1); continue;
    }
    const lst = await ctx.fs.lstat(absTarget).catch(() => null);
    if (lst && !lst.isFile) {
      const saveRej = !opts.dryRun && opts.reject !== "-";
      const rejDisplay = saveRej ? (opts.reject ?? `${outName}.rej`) : null;
      stdout += `File ${target} is not a regular file -- refusing to patch\n${formatSummary(fp.hunks.length, fp.hunks.length, true, rejDisplay)}`;
      if (!opts.dryRun) {
        if (saveRej) {
          const rejAbs = normalizePath(baseDir, rejDisplay);
          const rejErr = await checkWriteTarget(ctx.fs, baseDir, rejAbs, rejDisplay, opts.reject === null, opts.reject !== null);
          if (rejErr) return out(stdout, rejErr.stderr, rejErr.exitCode);
          const rejOld = opts.origFile !== null ? (stripPath(fp.oldName, opts.strip) ?? "/dev/null") : (isCreate ? "/dev/null" : target);
          const rejNew = opts.origFile !== null ? (stripPath(fp.newName, opts.strip) ?? "/dev/null") : (isDelete ? "/dev/null" : target);
          if (opts.reject === null) await ensureParent(ctx.fs, rejAbs);
          await ctx.fs.writeFile(rejAbs, latin1ToBytes(formatReject(target, fp.hunks, rejOld, rejNew)));
        }
        if (opts.output) await ctx.fs.writeFile(absOut, latin1ToBytes(""));
      }
      exitCode = Math.max(exitCode, 1); continue;
    }
    const cur = await readOpt(ctx.fs, absTarget);
    let curFp = fp, curCreate = isCreate, curDelete = isDelete, extra = "", forcedRev = false;
    if (!isCreate && !cur.ok) {
      if (!isDelete) { stdout += missingMsg(fp, opts.strip, target, opts); exitCode = Math.max(exitCode, 1); continue; }
      const d = modeMsg("delete", target, opts);
      if (d.act === "skip") { stdout += `${d.msg}${formatSummary(fp.hunks.length, fp.hunks.length, true, null)}`; exitCode = Math.max(exitCode, 1); continue; }
      extra = d.msg;
      if (d.act === "rev") { curFp = reverseFilePatch(fp); curCreate = true; curDelete = false; forcedRev = true; }
    } else if (isCreate && cur.ok && cur.text.length > 0) {
      const d = modeMsg("create", target, opts);
      if (d.act === "skip") { stdout += `${d.msg}${formatSummary(fp.hunks.length, fp.hunks.length, true, null)}`; exitCode = Math.max(exitCode, 1); continue; }
      extra = d.msg;
      if (d.act === "rev") { curFp = reverseFilePatch(fp); curCreate = false; curDelete = true; forcedRev = true; }
    }
    const headerOut = opts.silent ? extra : `${extra}${opts.dryRun ? "checking" : "patching"} file ${outName}${opts.output ? ` (read from ${target})` : ""}\n`;
    const res = applyFilePatch(cur.ok ? cur.text : "", curFp, { ...opts, isCreate: curCreate, force: opts.force || forcedRev, reversed: opts.reverse, headerOut });
    stdout += res.stdout;
    if (curDelete && !opts.output && res.content.length > 0 && (forcedRev || (!res.ignored && res.failed.length === 0))) {
      if (!opts.silent) stdout += `Not deleting file ${target} as content differs from patch\n`;
      exitCode = Math.max(exitCode, 1);
    }
    const saveRej = res.failed.length > 0 && !opts.dryRun && opts.reject !== "-";
    const rejDisplay = saveRej ? (opts.reject ?? `${outName}.rej`) : null;
    if (!opts.dryRun) {
      if (res.hadMismatch && !opts.output && (cur.ok || curDelete)) {
        const origErr = await checkWriteTarget(ctx.fs, baseDir, `${absTarget}.orig`, `${target}.orig`, false);
        if (origErr) return out(stdout, origErr.stderr, origErr.exitCode);
        await ctx.fs.writeFile(`${absTarget}.orig`, latin1ToBytes(cur.ok ? cur.text : ""));
      }
      if (curDelete && res.failed.length === 0 && !opts.output) {
        if (res.content.length === 0) await ctx.fs.rm(absTarget);
        else await ctx.fs.writeFile(absOut, latin1ToBytes(res.content));
      } else if ((!res.ignored && !(curDelete && !cur.ok)) || opts.output) {
        if (!opts.output) await ensureParent(ctx.fs, absOut);
        await ctx.fs.writeFile(absOut, latin1ToBytes(res.content));
      }
    }
    if (res.failed.length > 0) {
      stdout += formatSummary(res.failed.length, curFp.hunks.length, res.ignored, rejDisplay);
      exitCode = Math.max(exitCode, 1);
      if (saveRej) {
        const rejAbs = normalizePath(baseDir, rejDisplay);
        const rejErr = await checkWriteTarget(ctx.fs, baseDir, rejAbs, rejDisplay, opts.reject === null, opts.reject !== null);
        if (rejErr) return out(stdout, rejErr.stderr, rejErr.exitCode);
        if (opts.reject === null) await ensureParent(ctx.fs, rejAbs);
        await ctx.fs.writeFile(rejAbs, latin1ToBytes(formatReject(target, res.failed, curCreate ? "/dev/null" : target, curDelete ? "/dev/null" : target)));
      }
    }
  }
  return out(stdout, "", exitCode);
}
