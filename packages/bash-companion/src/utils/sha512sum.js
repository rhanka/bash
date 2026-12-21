// sha512sum - compute and check SHA512 message digests (GNU coreutils semantics, clean-room).
import { latin1ToBytes } from "../shared/bytes.js";
import { err, out } from "../shared/opts.js";
import { errnoText, normalizePath } from "./paths.js";
import { sha512Hex } from "./sha512.js";

const NAME = "sha512sum";
const VERSION = "sha512sum (GNU coreutils) 0.0.0\n";
const HELP = "Usage: sha512sum [OPTION]... [FILE]...\nPrint or check SHA512 (512-bit) checksums.\n\n  -b, --binary          read in binary mode\n  -c, --check           read checksums from the FILEs and check them\n      --tag             create a BSD-style checksum\n  -t, --text            read in text mode (default)\n  -z, --zero            end each output line with NUL, not newline\n      --ignore-missing  don't fail or report status for missing files\n      --quiet           don't print OK for each successfully verified file\n      --status          don't output anything, status code shows success\n      --strict          exit non-zero for improperly formatted checksum lines\n  -w, --warn            warn about improperly formatted checksum lines\n      --help            display this help and exit\n      --version         output version information and exit\n";
const SHORT = { b: "binary", c: "check", t: "text", w: "warn", z: "zero" };
const LONG = new Set(["binary", "check", "tag", "text", "zero", "ignore-missing", "quiet", "status", "strict", "warn", "help", "version"]);
const STD_RE = /^(\\)?([0-9a-fA-F]{128}) ([ *])(.*)$/;
const TAG_RE = /^(\\)?SHA512 \((.+)\) = ([0-9a-fA-F]{128})$/;

function parseArgs(args) {
  const flags = { binary: false, text: false, check: false, tag: false, zero: false, "ignore-missing": false, quiet: false, status: false, strict: false, warn: false, help: false, version: false };
  const files = [];
  let afterDD = false;
  for (const arg of args) {
    if (afterDD || arg.length < 2 || arg[0] !== "-") { files.push(arg); continue; }
    if (arg === "--") { afterDD = true; continue; }
    if (arg[1] === "-") {
      const key = arg.slice(2);
      if (key.includes("=")) return { error: `option '--${key.slice(0, key.indexOf("="))}' doesn't allow an argument` };
      if (!LONG.has(key)) return { error: `unrecognized option '${arg}'` };
      flags[key] = true;
      continue;
    }
    for (let j = 1; j < arg.length; j++) {
      const key = SHORT[arg[j]];
      if (!key) return { error: `invalid option -- '${arg[j]}'` };
      flags[key] = true;
    }
  }
  return { flags, files };
}

const escapeName = (name) => name.replace(/\\/g, "\\\\").replace(/\n/g, "\\n").replace(/\r/g, "\\r");
const unescapeName = (name) => name.replace(/\\(.)/g, (_, c) => (c === "n" ? "\n" : c === "r" ? "\r" : c));
const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
const fmtErr = (m) => `${NAME}: ${m}\n`;

async function readTarget(ctx, name) {
  if (name === "-") return { bytes: latin1ToBytes(ctx.stdin ?? "") };
  const target = normalizePath(ctx.cwd, name);
  try {
    if (typeof ctx.fs.stat === "function" && (await ctx.fs.stat(target)).isDirectory) {
      return { code: "EISDIR", msg: "Is a directory" };
    }
    if (typeof ctx.fs.readFileBuffer === "function") return { bytes: await ctx.fs.readFileBuffer(target) };
    return { bytes: latin1ToBytes(await ctx.fs.readFile(target)) };
  } catch (e) {
    return { code: e?.code, msg: errnoText(e) };
  }
}

function parseCheckLine(raw) {
  const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
  let m = TAG_RE.exec(line);
  if (m) return { hash: m[3].toLowerCase(), file: m[1] ? unescapeName(m[2]) : m[2] };
  m = STD_RE.exec(line);
  if (m) return { hash: m[2].toLowerCase(), file: m[1] ? unescapeName(m[4]) : m[4] };
  return null;
}

async function runCheck(ctx, files, f) {
  let stdout = "", stderr = "", failed = false;
  for (const listName of files) {
    const label = listName === "-" ? "'standard input'" : listName;
    const src = await readTarget(ctx, listName);
    if (!src.bytes) { stderr += fmtErr(`${listName}: ${src.msg}`); failed = true; continue; }
    const lines = new TextDecoder().decode(src.bytes).split("\n");
    if (lines[lines.length - 1] === "") lines.pop();
    let valid = 0, bad = 0, unreadable = 0, mismatch = 0, verified = 0;
    for (let i = 0; i < lines.length; i++) {
      if (lines[i] === "" || lines[i].startsWith("#")) continue;
      const entry = parseCheckLine(lines[i]);
      if (!entry) {
        bad++;
        if (f.warn && !f.status) stderr += fmtErr(`${listName}: ${i + 1}: improperly formatted SHA512 checksum line`);
        continue;
      }
      valid++;
      const res = await readTarget(ctx, entry.file);
      if (!res.bytes) {
        if (f["ignore-missing"] && res.code === "ENOENT") continue;
        unreadable++;
        if (!f.status) { stderr += fmtErr(`${entry.file}: ${res.msg}`); stdout += `${entry.file}: FAILED open or read\n`; }
        continue;
      }
      verified++;
      if (sha512Hex(res.bytes) === entry.hash) {
        if (!f.quiet && !f.status) stdout += `${entry.file}: OK\n`;
      } else {
        mismatch++;
        if (!f.status) stdout += `${entry.file}: FAILED\n`;
      }
    }
    if (valid === 0) { stderr += fmtErr(`${label}: no properly formatted checksum lines found`); failed = true; continue; }
    if (f["ignore-missing"] && verified === 0 && unreadable === 0) {
      stderr += fmtErr(`${listName}: no file was verified`);
      failed = true;
      continue;
    }
    if (!f.status) {
      if (bad > 0) stderr += fmtErr(`WARNING: ${plural(bad, "line is", "lines are")} improperly formatted`);
      if (unreadable > 0) stderr += fmtErr(`WARNING: ${plural(unreadable, "listed file", "listed files")} could not be read`);
      if (mismatch > 0) stderr += fmtErr(`WARNING: ${plural(mismatch, "computed checksum", "computed checksums")} did NOT match`);
    }
    if (unreadable > 0 || mismatch > 0 || (f.strict && bad > 0)) failed = true;
  }
  return out(stdout, stderr, failed ? 1 : 0);
}

export async function execSha512sum(args, ctx) {
  const parsed = parseArgs(args);
  if (parsed.error) return err(NAME, parsed.error, 1, true);
  const f = parsed.flags;
  if (f.help) return out(HELP);
  if (f.version) return out(VERSION);
  if (f.tag && f.check) return err(NAME, "the --tag option is meaningless when verifying checksums", 1, true);
  if (f.tag && f.text) return err(NAME, "--tag does not support --text mode", 1, true);
  if (f.check && (f.binary || f.text)) return err(NAME, "the --binary and --text options are meaningless when verifying checksums", 1, true);
  if (!f.check) {
    for (const [opt, msg] of [["ignore-missing", "--ignore-missing"], ["quiet", "--quiet"], ["status", "--status"], ["strict", "--strict"], ["warn", "--warn"]]) {
      if (f[opt]) return err(NAME, `the ${msg} option is meaningful only when verifying checksums`, 1, true);
    }
  }
  const files = parsed.files.length > 0 ? parsed.files : ["-"];
  if (f.check) return runCheck(ctx, files, f);
  const eol = f.zero ? "\0" : "\n";
  let stdout = "", stderr = "", failed = false;
  for (const name of files) {
    const res = await readTarget(ctx, name);
    if (!res.bytes) { stderr += fmtErr(`${name}: ${res.msg}`); failed = true; continue; }
    const digest = sha512Hex(res.bytes);
    const needEsc = !f.zero && /[\\\n\r]/.test(name);
    const shown = needEsc ? escapeName(name) : name;
    const prefix = needEsc ? "\\" : "";
    stdout += f.tag
      ? `${prefix}SHA512 (${shown}) = ${digest}${eol}`
      : `${prefix}${digest} ${f.binary ? "*" : " "}${shown}${eol}`;
  }
  return out(stdout, stderr, failed ? 1 : 0);
}
