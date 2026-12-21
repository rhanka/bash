// unzip - list, test, and extract ZIP archives (Info-ZIP unzip(1) semantics, clean-room).
import { bytesOutput } from "../shared/bytes.js";
import { err, out } from "../shared/opts.js";
import { readLimit } from "../shared/proc.js";
import { displayPath, normalizePath } from "./paths.js";
import { ensureDest, ensureDir, fail, globToRe, joinAbs, lstatOr, openArchive, parseUnzipArgs, safeParts } from "./unzip-fs.js";
import { formatDosDate, parseZip, readEntryData } from "./unzip-zip.js";

const VERSION = "0.0.0";
const HELP = "Usage: unzip [-l|-t|-p|-z] [-qonj] [-d DIR] file[.zip] [list...] [-x xlist...]\n  -l  list archive files\n  -t  test compressed archive data\n  -p  extract files to stdout, no messages\n  -z  display archive comment only\n  -q  quiet mode\n  -o  overwrite existing files\n  -n  never overwrite existing files\n  -j  junk paths (do not make directories)\n  -d  extract files into DIR\n  -x  exclude files matching patterns\n      --help     display this help and exit\n      --version  output version information and exit\n";
const DEF_MAX_ENTRIES = 1000, DEF_MAX_BYTES = 64 * 1024 * 1024, DEF_MAX_ENTRY = 16 * 1024 * 1024, DEF_MAX_COMP = 16 * 1024 * 1024;

function listEntries(arch, sel, hdr) {
  const lines = hdr ? [hdr] : [];
  lines.push("  Length      Date    Time    Name\n---------  ---------- -----   ----\n");
  let total = 0;
  for (const e of sel) {
    total += e.uncompSize;
    lines.push(`${String(e.uncompSize).padStart(9)}  ${formatDosDate(e.dosDate, e.dosTime)}   ${e.name}\n`);
  }
  lines.push(`---------                     -------\n${String(total).padStart(9)}                     ${sel.length} ${sel.length === 1 ? "file" : "files"}\n`);
  return out(lines.join(""), "", sel.length ? 0 : 11);
}

const EOCD_MSG = "  End-of-central-directory signature not found.  Either this file is not\n  a zipfile, or it constitutes one disk of a multi-part archive.  In the\n  latter case the central directory and zipfile comment will be found on\n  the last disk(s) of this archive.\n";

function eocdError(arch, o) {
  const dirMsg = o.pipe ? "" : `unzip:  cannot find zipfile directory in one of ${arch.raw} or\n        ${arch.raw}.zip, and cannot find ${arch.raw}.ZIP, period.\n`;
  if (o.test) return out(`Archive:  ${arch.name}\n${EOCD_MSG}${dirMsg}`, "", 9);
  if (o.quiet || o.pipe) return out("", `[${arch.name}]\n${EOCD_MSG}${dirMsg}`, 9);
  return out(`Archive:  ${arch.name}\n`, `${EOCD_MSG}${dirMsg}`, 9);
}

function cautionLines(unmatched) {
  return unmatched.map((p) => `caution: filename not matched:  ${p}\n`).join("");
}

async function testEntries(arch, sel, caps, o, unmatched, hdr) {
  const lines = hdr ? [hdr] : [];
  let tested = 0, used = 0;
  for (const e of sel) {
    if (e.isSymlink) throw fail(`refusing symlink entry '${e.name}'`, 2);
    if (!e.isDir) {
      const data = await readEntryData(arch.bytes, e, { ...caps, maxRemaining: caps.maxBytes - used });
      used += data.length;
    }
    tested++;
    if (!o.quiet) lines.push(`    testing: ${e.name.padEnd(22)}   OK\n`);
  }
  const hasFilter = o.include.length > 0 || o.exclude.length > 0;
  if (unmatched.length) {
    lines.push(cautionLines(unmatched), `At least one error was detected in ${arch.name}.\n`);
    return out(lines.join(""), "", 11);
  }
  if (!tested) return out(lines.join("") + `Caution:  zero files tested in ${arch.name}.\n`, "", 11);
  lines.push(hasFilter
    ? `No errors detected in ${arch.name} for the ${tested} ${tested === 1 ? "file" : "files"} tested.\n`
    : `No errors detected in compressed data of ${arch.name}.\n`);
  return out(lines.join(""), "", 0);
}

async function pipeEntries(arch, sel, caps, unmatched) {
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
  return bytesOutput(joined, cautionLines(unmatched), unmatched.length ? 11 : 0);
}

async function extractEntries(ctx, arch, sel, o, caps, unmatched, hdr) {
  const destRoot = normalizePath(ctx.cwd, o.dest ?? ".");
  if (!destRoot) return err("unzip", "invalid destination directory", 10);
  const fmt = (p) => displayPath(ctx, p);
  const logs = hdr ? [hdr] : [];
  const errs = [];
  const destErr = await ensureDest(ctx, destRoot, (o.dest ?? ".").replace(/\/+$/, "") || "/");
  if (destErr) return out(logs.join(""), destErr, 2);
  let used = 0, warned = false, dirErr = false;
  for (const e of sel) {
    if (e.isSymlink) throw fail(`refusing symlink entry '${e.name}'`, 2);
    const parts = safeParts(e.name, o.junk);
    if (!parts.length) continue;
    if (e.isDir) { if (!o.junk) await ensureDir(ctx, destRoot, parts, o.quiet ? null : logs, fmt); continue; }
    await ensureDir(ctx, destRoot, parts.slice(0, -1), null, fmt);
    const target = joinAbs(destRoot, parts);
    const tLst = await lstatOr(ctx, target);
    if (tLst && !tLst.error) {
      if (tLst.isSymbolicLink) throw fail(`refusing to extract through symlink '${target}'`, 2);
      if (o.never) continue;
      if (!o.overwrite) { warned = true; errs.push(`unzip: '${e.name}' exists; use -o to overwrite or -n to skip\n`); continue; }
      if (tLst.isDirectory) { dirErr = true; errs.push(`error:  cannot delete old ${fmt(target)}\n        Is a directory\n`); continue; }
    }
    const data = await readEntryData(arch.bytes, e, { ...caps, maxRemaining: caps.maxBytes - used });
    used += data.length;
    await ctx.fs.writeFile(target, data);
    if (e.mode) await ctx.fs.chmod(target, e.mode).catch(() => {});
    if (!o.quiet) logs.push(`${e.method === 8 ? "  inflating" : " extracting"}: ${fmt(target).padEnd(22)}  \n`);
  }
  if (unmatched.length) errs.push(cautionLines(unmatched));
  const code = dirErr ? 50 : unmatched.length ? 11 : warned ? 1 : !sel.length ? 11 : 0;
  return out(logs.join(""), errs.join(""), code);
}

export async function execUnzip(args, ctx) {
  const o = parseUnzipArgs(args);
  if (o.help) return out(HELP);
  if (o.version) return out(`unzip (companion) ${VERSION}\n`);
  if (o.usage) return out(o.exitCode ? "" : HELP, o.exitCode ? HELP : "", o.exitCode ?? 0);
  if (o.rawErr) return out("", o.rawErr, 10);
  if (o.error) return err("unzip", o.error, 10, true);
  const caps = {
    maxEntries: readLimit(ctx, "maxArchiveEntries", DEF_MAX_ENTRIES),
    maxBytes: readLimit(ctx, "maxArchiveBytes", DEF_MAX_BYTES),
    maxEntryBytes: readLimit(ctx, "maxArchiveEntryBytes", DEF_MAX_ENTRY),
    maxComp: readLimit(ctx, "maxArchiveCompressedBytes", DEF_MAX_COMP),
  };
  let arch;
  try {
    arch = await openArchive(ctx, o.files[0], caps.maxComp);
    const incRes = o.include.map(globToRe), excRes = o.exclude.map(globToRe);
    const { entries, comment } = parseZip(arch.bytes, caps.maxEntries);
    const hdr = o.quiet || o.pipe ? "" : `Archive:  ${arch.name}\n${comment}`;
    if (o.comment) return out((o.quiet || o.pipe ? "" : `Archive:  ${arch.name}\n`) + comment, "", 0);
    if (!entries.length) {
      const warn = `warning [${arch.name}]:  zipfile is empty\n`;
      return o.test ? out(hdr + warn, "", 1) : out(hdr, warn, 1);
    }
    const sel = entries.filter((e) => (!incRes.length || incRes.some((r) => r.test(e.name))) && !excRes.some((r) => r.test(e.name)));
    const unmatched = o.include.filter((_, i) => !entries.some((e) => incRes[i].test(e.name)));
    if (o.list) return listEntries(arch, sel, hdr);
    if (o.test) return await testEntries(arch, sel, caps, o, unmatched, hdr);
    if (o.pipe) return await pipeEntries(arch, sel, caps, unmatched);
    return await extractEntries(ctx, arch, sel, o, caps, unmatched, hdr);
  } catch (e) {
    if (e?.eocdMissing && arch) return eocdError(arch, o);
    if (e?.rawErr) return o.pipe ? out("", "", e.exitCode ?? 9) : o.test ? out(e.rawErr, "", e.exitCode ?? 9) : out("", e.rawErr, e.exitCode ?? 9);
    return err("unzip", e?.message ?? "extraction failed", e?.exitCode ?? 2);
  }
}
