// install - copy files and set attributes (GNU coreutils install(1) semantics, clean-room).
import { err, out, parsePrefixArgs } from "../shared/opts.js";
import { basename, dirname, displayPath, errnoText, normalizePath } from "./paths.js";
import { makeDirs, parseMode, sameBytes, statOr } from "./install-help.js";

const VERSION = "0.0.0";
const HELP = "Usage: install [OPTION]... SOURCE DEST\n  or:  install [OPTION]... SOURCE... DIRECTORY\n  or:  install -d [OPTION]... DIRECTORY...\nCopy files and set permission modes and owner/group.\n\n  -d, --directory          treat all arguments as directory names\n  -D                       create all leading components of DEST\n  -m, --mode=MODE          set permission mode (as in chmod), instead of rwxr-xr-x\n  -t, --target-directory=DIR  copy all SOURCE arguments into DIR\n  -T, --no-target-directory   treat DEST as a normal file\n  -C, --compare            compare content and skip identical destinations\n  -v, --verbose            explain what is being done\n  -o, --owner=OWNER        ignored in the sandbox (virtual ownership)\n  -g, --group=GROUP        ignored in the sandbox (virtual ownership)\n  -p, --preserve-timestamps  preserve access/modification times\n      --help               display this help and exit\n      --version            output version information and exit\n";

export async function execInstall(args, ctx) {
  const parsed = parsePrefixArgs(args, {
    short: { d: false, D: false, m: true, t: true, T: false, C: false, v: false, o: true, g: true, p: false },
    long: { directory: false, mode: true, "target-directory": true, "no-target-directory": false,
      compare: false, verbose: false, owner: true, group: true, "preserve-timestamps": false,
      help: false, version: false },
  });
  if (parsed.error) return err("install", parsed.error, 1, true);
  let asDirs = false;
  let createLeading = false;
  let mode = null;
  let targetDir = null;
  let noTarget = false;
  let compare = false;
  let verbose = false;
  let preserve = false;
  for (const [k, v] of parsed.opts) {
    if (k === "help") return out(HELP);
    if (k === "version") return out(`install (GNU coreutils) ${VERSION}\n`);
    if (k === "d" || k === "directory") asDirs = true;
    else if (k === "D") createLeading = true;
    else if (k === "m" || k === "mode") {
      mode = parseMode(v);
      if (mode === null) return err("install", `invalid mode '${v}'`, 1);
    } else if (k === "t" || k === "target-directory") targetDir = v;
    else if (k === "T" || k === "no-target-directory") noTarget = true;
    else if (k === "C" || k === "compare") compare = true;
    else if (k === "v" || k === "verbose") verbose = true;
    else if (k === "p" || k === "preserve-timestamps") preserve = true;
    // -o/-g are accepted and ignored: ownership is virtual in the sandbox.
  }
  const ops = parsed.operands;
  const log = [];
  if (asDirs) {
    if (ops.length === 0) return err("install", "missing file operand", 1, true);
    for (const op of ops) {
      const r = await makeDirs(ctx, op, mode, verbose, log);
      if (r?.error) return out(log.join(""), err("install", r.error, 1).stderr, 1);
    }
    return out(log.join(""), "", 0);
  }
  if (targetDir !== null && noTarget) {
    return err("install", "cannot combine --target-directory (-t) and --no-target-directory (-T)", 1);
  }
  if (ops.length === 0) return err("install", "missing file operand", 1, true);
  let sources;
  let dest;
  if (targetDir !== null) {
    sources = ops;
    dest = targetDir;
  } else {
    if (ops.length < 2) {
      return err("install", ops.length === 1
        ? `missing destination file operand after '${ops[0]}'`
        : "missing file operand", 1, true);
    }
    sources = ops.slice(0, -1);
    dest = ops[ops.length - 1];
  }
  const destNorm = normalizePath(ctx.cwd, dest);
  if (dest === "") {
    return err("install", targetDir !== null
      ? "failed to access '': No such file or directory"
      : "cannot create regular file '': No such file or directory", 1);
  }
  const destStat = await statOr(ctx, destNorm);
  const destIsDir = !destStat.error && destStat.isDirectory;
  if (noTarget && destIsDir) {
    return err("install", `cannot overwrite directory '${dest}' with non-directory`, 1);
  }
  const multi = sources.length > 1 || targetDir !== null;
  if (multi && !destIsDir) {
    if (targetDir !== null && !destStat.error) {
      return err("install", `failed to access '${dest}': Not a directory`, 1);
    } else if (targetDir !== null && createLeading) {
      const r = await makeDirs(ctx, destNorm, null, verbose, log);
      if (r?.error) return out(log.join(""), err("install", r.error, 1).stderr, 1);
    } else if (targetDir !== null) {
      return err("install", `failed to access '${dest}': ${errnoText(destStat.error)}`, 1);
    } else {
      return err("install", `target directory '${dest}' is not a directory`, 1);
    }
  }
  const targets = multi || destIsDir
    ? sources.map((s) => `${destNorm === "/" ? "" : destNorm}/${basename(normalizePath(ctx.cwd, s))}`)
    : [destNorm];
  for (let i = 0; i < sources.length; i++) {
    const src = sources[i];
    if (src === "") return out(log.join(""), err("install", "cannot stat '': No such file or directory", 1).stderr, 1);
    const srcNorm = normalizePath(ctx.cwd, src);
    const target = targets[i];
    const st = await statOr(ctx, srcNorm);
    if (st?.error) return out(log.join(""), err("install", `cannot stat '${src}': ${errnoText(st.error)}`, 1).stderr, 1);
    if (st.isDirectory) return out(log.join(""), err("install", `omitting directory '${src}'`, 1).stderr, 1);
    if (srcNorm === target) return out(log.join(""), err("install", `'${src}' and '${target}' are the same file`, 1).stderr, 1);
    const data = await ctx.fs.readFileBuffer(srcNorm).then((v) => v ?? { ok: true }, (e) => ({ error: e }));
    if (data?.error) return out(log.join(""), err("install", `cannot read '${src}': ${errnoText(data.error)}`, 1).stderr, 1);
    if (createLeading) {
      const r = await makeDirs(ctx, dirname(target), null, verbose, log);
      if (r?.error) return out(log.join(""), err("install", r.error, 1).stderr, 1);
    } else {
      const ps = await statOr(ctx, dirname(target));
      if (ps.error || !ps.isDirectory) {
        return out(log.join(""), err("install", `cannot create regular file '${displayPath(ctx, target)}': ${ps.error ? errnoText(ps.error) : "Not a directory"}`, 1).stderr, 1);
      }
    }
    const tStat = await statOr(ctx, target);
    if (!tStat.error && tStat.isDirectory) {
      return out(log.join(""), err("install", `cannot overwrite directory '${target}' with non-directory`, 1).stderr, 1);
    }
    const want = mode ?? 0o755;
    if (compare && !tStat.error && tStat.isFile) {
      const existing = await ctx.fs.readFileBuffer(target).catch(() => null);
      if (existing && sameBytes(existing, data) && (tStat.mode & 0o7777) === want) continue;
    }
    if (verbose && !tStat.error) log.push(`removed '${displayPath(ctx, target)}'\n`);
    const w = await ctx.fs.writeFile(target, data).then((v) => v ?? { ok: true }, (e) => ({ error: e }));
    if (w?.error) return out(log.join(""), err("install", `cannot create regular file '${target}': ${errnoText(w.error)}`, 1).stderr, 1);
    await ctx.fs.chmod(target, want).catch(() => {});
    if (preserve) {
      const srcStat = await statOr(ctx, srcNorm);
      if (!srcStat.error && srcStat.mtime) {
        const ms = new Date(srcStat.mtime).getTime();
        await ctx.fs.utimes(target, ms, ms).catch(() => {});
      }
    }
    if (verbose) log.push(`'${src}' -> '${displayPath(ctx, target)}'\n`);
  }
  return out(log.join(""), "", 0);
}
