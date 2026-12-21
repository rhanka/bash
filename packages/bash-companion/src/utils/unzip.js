// unzip - list, test, and extract ZIP archives (Info-ZIP unzip(1) semantics, clean-room).
import { bytesOutput } from "../shared/bytes.js";
import { err, out } from "../shared/opts.js";
import { readLimit } from "../shared/proc.js";
import { displayPath, normalizePath } from "./paths.js";
import { ensureDir, fail, globToRe, joinAbs, lstatOr, openArchive, parseUnzipArgs, safeParts } from "./unzip-fs.js";
import { formatDosDate, parseZip, readEntryData } from "./unzip-zip.js";

const VERSION = "0.0.0";
const HELP = "Usage: unzip [-l|-t|-p] [-qonj] [-d DIR] file[.zip] [list...] [-x xlist...]\n  -l  list archive files\n  -t  test compressed archive data\n  -p  extract files to stdout, no messages\n  -q  quiet mode\n  -o  overwrite existing files\n  -n  never overwrite existing files\n  -j  junk paths (do not make directories)\n  -d  extract files into DIR\n  -x  exclude files matching patterns\n      --help     display this help and exit\n      --version  output version information and exit\n";
const DEF_MAX_ENTRIES = 1000, DEF_MAX_BYTES = 64 * 1024 * 1024, DEF_MAX_ENTRY = 16 * 1024 * 1024, DEF_MAX_COMP = 16 * 1024 * 1024;

function listEntries(arch, sel, quiet) {
  const lines = quiet ? [] : [`Archive:  ${arch.name}\n`];
  lines.push("  Length      Date    Time    Name\n---------  ---------- -----   ----\n");
  let total = 0;
  for (const e of sel) {
    total += e.uncompSize;
    lines.push(`${String(e.uncompSize).padStart(9)}  ${formatDosDate(e.dosDate, e.dosTime)}   ${e.name}\n`);
  }
  lines.push(`---------                     -------\n${String(total).padStart(9)}                     ${sel.length} ${sel.length === 1 ? "file" : "files"}\n`);
  return out(lines.join(""), "", sel.length ? 0 : 11);
}

async function testEntries(arch, sel, caps, quiet) {
  const lines = quiet ? [] : [`Archive:  ${arch.name}\n`];
  let used = 0;
  for (const e of sel) {
    if (e.isSymlink) throw fail(`refusing symlink entry '${e.name}'`, 2);
    if (e.isDir) continue;
    const data = await readEntryData(arch.bytes, e, { ...caps, maxRemaining: caps.maxBytes - used });
    used += data.length;
    if (!quiet) lines.push(`    testing: ${e.name.padEnd(24)} OK\n`);
  }
  if (!quiet) lines.push(`No errors detected in compressed data of ${arch.name}.\n`);
  return out(lines.join(""), "", 0);
}

async function pipeEntries(arch, sel, caps) {
  const chunks = [];
  let used = 0;
  for (const e of sel) {
    if (e.isSymlink) throw fail(`refusing symlink entry '${e.name}'`, 2);
    if (e.isDir) continue;
    const data = await readEntryData(arch.bytes, e, { ...caps, maxRemaining: caps.maxBytes - used });
    used += data.length;
    chunks.push(data);
  }
  const joined = new Uint8Array(used);
  let off = 0;
  for (const c of chunks) { joined.set(c, off); off += c.byteLength; }
  return bytesOutput(joined, "", 0);
}

async function extractEntries(ctx, arch, sel, o, caps) {
  const destRoot = normalizePath(ctx.cwd, o.dest ?? ".");
  if (!destRoot) return err("unzip", "invalid destination directory", 10);
  const fmt = (p) => displayPath(ctx, p);
  const logs = o.quiet ? [] : [`Archive:  ${arch.name}\n`];
  const errs = [];
  const rootLst = await lstatOr(ctx, destRoot);
  if (rootLst && !rootLst.error && rootLst.isSymbolicLink) throw fail(`refusing to extract into symlink '${destRoot}'`, 2);
  if (!rootLst || rootLst.error) await ensureDir(ctx, "/", destRoot.slice(1).split("/").filter(Boolean), null, fmt);
  else if (!rootLst.isDirectory) throw fail(`'${destRoot}': Not a directory`, 2);
  let used = 0, warned = false;
  for (const e of sel) {
    if (e.isSymlink) throw fail(`refusing symlink entry '${e.name}'`, 2);
    const parts = safeParts(e.name, o.junk);
    if (!parts.length) continue;
    if (e.isDir) { if (!o.junk) await ensureDir(ctx, destRoot, parts, o.quiet ? null : logs, fmt); continue; }
    await ensureDir(ctx, destRoot, parts.slice(0, -1), o.quiet ? null : logs, fmt);
    const target = joinAbs(destRoot, parts);
    const tLst = await lstatOr(ctx, target);
    if (tLst && !tLst.error) {
      if (tLst.isSymbolicLink) throw fail(`refusing to extract through symlink '${target}'`, 2);
      if (tLst.isDirectory) throw fail(`cannot overwrite directory '${target}'`, 2);
      if (o.never) continue;
      if (!o.overwrite) { warned = true; errs.push(`unzip: '${e.name}' exists; use -o to overwrite or -n to skip\n`); continue; }
    }
    const data = await readEntryData(arch.bytes, e, { ...caps, maxRemaining: caps.maxBytes - used });
    used += data.length;
    await ctx.fs.writeFile(target, data);
    if (e.mode) await ctx.fs.chmod(target, e.mode).catch(() => {});
    if (!o.quiet) logs.push(`${e.method === 8 ? "  inflating" : " extracting"}: ${fmt(target)}  \n`);
  }
  return out(logs.join(""), errs.join(""), warned ? 1 : 0);
}

export async function execUnzip(args, ctx) {
  const o = parseUnzipArgs(args);
  if (o.help) return out(HELP);
  if (o.version) return out(`unzip (companion) ${VERSION}\n`);
  if (o.usage) return out(HELP, "", 0);
  if (o.error) return err("unzip", o.error, 10, true);
  const caps = {
    maxEntries: readLimit(ctx, "maxArchiveEntries", DEF_MAX_ENTRIES),
    maxBytes: readLimit(ctx, "maxArchiveBytes", DEF_MAX_BYTES),
    maxEntryBytes: readLimit(ctx, "maxArchiveEntryBytes", DEF_MAX_ENTRY),
    maxComp: readLimit(ctx, "maxArchiveCompressedBytes", DEF_MAX_COMP),
  };
  try {
    const arch = await openArchive(ctx, o.files[0], caps.maxComp);
    const incRes = o.include.map(globToRe), excRes = o.exclude.map(globToRe);
    const sel = parseZip(arch.bytes, caps.maxEntries)
      .filter((e) => (!incRes.length || incRes.some((r) => r.test(e.name))) && !excRes.some((r) => r.test(e.name)));
    if (o.list) return listEntries(arch, sel, o.quiet);
    if (!sel.length) return err("unzip", "filename not matched", 11);
    if (o.test) return await testEntries(arch, sel, caps, o.quiet);
    if (o.pipe) return await pipeEntries(arch, sel, caps);
    return await extractEntries(ctx, arch, sel, o, caps);
  } catch (e) {
    return err("unzip", e?.message ?? "extraction failed", e?.exitCode ?? 2);
  }
}
