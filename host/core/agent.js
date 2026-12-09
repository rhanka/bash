// The LA1 agent slice helpers: workspace sealing, the projected read, admission and the exec
// preflight. They ship only in the agent entry (owner decision 04/12), never in the default closure.
import { analyzeSites } from "./analysis.js";
import { decodeUtf8, utf8, utf8Length } from "./bytes.js";
import { cancelReason, cancelledResult, earlyEnv, fatalResult, limitResult } from "./driver.js";
import { KernelPoisonedError } from "./errors.js";
import { dirname, resolvePath } from "./paths.js";

const WORK_CHUNK = 256;
const pathError = () => new TypeError("invalid agent input path");
const limitError = (limit) => new RangeError(`agent workspace: ${limit} exceeded`);

// Count UTF-8 bytes incrementally so even a rejected string is scanned within the work budget.
function textSize(text, cap, limit, charge) {
  if (text.length > cap) throw limitError(limit);
  let bytes = 0;
  for (let i = 0; i < text.length;) {
    charge(1);
    const end = Math.min(i + WORK_CHUNK, text.length);
    while (i < end) {
      const point = text.codePointAt(i++);
      if (point > 0xffff) i++;
      bytes += point < 0x80 ? 1 : point < 0x800 ? 2 : point <= 0xffff ? 3 : 4;
    }
    if (bytes > cap) throw limitError(limit);
  }
  return bytes;
}

function workspaceWork(work) {
  return (units) => {
    work -= units;
    if (work < 0) throw limitError("maxWorkUnits");
  };
}

export function snapshotAgentFiles(files, limits, headroom) {
  if (!files || typeof files !== "object" || Array.isArray(files)) throw new TypeError("invalid agent option");
  const snapshot = new Map();
  const dirs = new Set(["/input"]);
  let remaining = limits.maxFileSystemBytes;
  const charge = workspaceWork(limits.maxWorkUnits);
  const reserve = (bytes) => {
    remaining -= bytes;
    if (remaining < 0) throw limitError("maxFileSystemBytes");
  };
  const addEntry = () => {
    if (snapshot.size + dirs.size > limits.maxTraversalEntries) throw limitError("maxTraversalEntries");
  };
  const pathCap = Math.min(limits.maxStringLength, Math.floor(headroom / 2));
  for (const path in files) {
    charge(1);
    if (!Object.hasOwn(files, path)) continue;
    const size = textSize(path, pathCap, "maxStringLength", charge);
    if (!path.startsWith("/input/") || !path.isWellFormed() || /\/\/|\/(?:\.{1,2})(?:\/|$)|\/$|\0/.test(path) ||
        dirs.has(path)) throw pathError();
    addEntry();
    reserve(size);
    if (limits.maxTraversalDepth < 1) throw limitError("maxTraversalDepth");
    let parent = path;
    let depth = 1;
    while (parent !== "/input") {
      charge(Math.ceil(parent.length / WORK_CHUNK));
      parent = dirname(parent);
      if (parent === "/input") break;
      if (++depth > limits.maxTraversalDepth) throw limitError("maxTraversalDepth");
      if (snapshot.has(parent)) throw pathError();
      if (!dirs.has(parent)) {
        // The file itself also occupies an entry when its copy is installed.
        if (snapshot.size + dirs.size >= limits.maxTraversalEntries) throw limitError("maxTraversalEntries");
        reserve(utf8Length(parent));
        dirs.add(parent);
      }
    }
    const value = files[path];
    const text = typeof value === "string";
    if (!text && !(value instanceof Uint8Array)) throw new TypeError("invalid agent option");
    const length = text ? textSize(value, remaining, "maxFileSystemBytes", charge) : value.byteLength;
    reserve(length);
    charge(Math.ceil(length / WORK_CHUNK));
    snapshot.set(path, text ? utf8(value) : new Uint8Array(value));
  }
  return snapshot;
}

const READ_METHODS = ["readFile", "readFileBytes", "readFileBuffer", "exists", "stat", "lstat", "readlink", "realpath"];
const MUTATIONS = ["writeFile", "appendFile", "mkdir", "createExclusive", "rm", "chmod", "utimes",
  "cp", "mv", "link", "symlink"];

export function sealAgentWorkspace(ram, ready, limits, headroom, readDir, fsError) {
  const fs = Object.create(null);
  const cap = Math.min(limits.maxStringLength, Math.floor(headroom / 2));
  const checkPath = (path, charge) => {
    if (typeof path !== "string") throw pathError();
    textSize(path, cap, "maxStringLength", charge);
    if (path.includes("\0") || !path.isWellFormed()) throw pathError();
  };
  const resolve = (base, path, charge = workspaceWork(limits.maxWorkUnits)) => {
    checkPath(path, charge);
    if (!path.startsWith("/")) checkPath(base, charge);
    return resolvePath(base, path);
  };
  const writable = (path) => path.startsWith("/scratch/");
  const statIfPresent = (path) => ram.stat(path).catch((error) => {
    if (error.code !== "ENOENT") throw error;
  });

  for (const name of READ_METHODS) {
    fs[name] = async (path, ...args) => {
      await ready;
      return ram[name](resolve("/input", path), ...args);
    };
  }
  fs.resolvePath = (base, path) => resolve(base, path);
  let initialized = false;
  ready.then(() => { initialized = true; }, () => {});
  fs.getAllPaths = () => {
    if (!initialized) throw new TypeError("agent workspace is not ready");
    return ram.getAllPaths();
  };
  fs.readdirWithFileTypes = async (path) => {
    await ready;
    return readDir(resolve("/input", path));
  };
  fs.readdir = async (path) => (await fs.readdirWithFileTypes(path)).map((entry) => entry.name);
  for (const name of MUTATIONS) {
    fs[name] = async (path, ...args) => {
      await ready;
      const charge = workspaceWork(limits.maxWorkUnits);
      const first = resolve("/input", path, charge);
      if (!writable(first)) {
        // An admitted opening write to an existing directory has a shell diagnostic.
        if (name === "writeFile" && (await statIfPresent(first))?.isDirectory) throw fsError("is-directory", "write", first);
        throw fsError("read-only", "write", first);
      }
      if (name === "mv" || name === "cp" || name === "link" || name === "symlink") {
        const second = resolve("/input", args[0], charge);
        if (!writable(second)) throw fsError("read-only", "write", second);
        if (name === "link" || name === "symlink") throw fsError("unsupported", name, second);
        args[0] = second;
      }
      if (name === "writeFile" || name === "appendFile") {
        const [value, encoding] = args;
        const text = typeof value === "string";
        if (!text && !(value instanceof Uint8Array)) throw new TypeError("file content must be a string or a Uint8Array");
        const size = name === "appendFile" ? (await statIfPresent(first))?.size ?? 0 : 0;
        const room = limits.maxFileSystemBytes - size;
        const binary = typeof encoding === "string" && /^(?:latin-?1|binary)$/i.test(encoding);
        const bytes = text && !binary ? textSize(value, room, "maxFileSystemBytes", charge)
          : text ? value.length : value.byteLength;
        if (bytes > room) throw limitError("maxFileSystemBytes");
        charge(Math.ceil(bytes / WORK_CHUNK));
      }
      return ram[name](first, ...args);
    };
  }
  return Object.freeze(fs);
}

const READ_BYTES = 256;

const operand = (word) => word !== null && !word.startsWith("-");
const printfFormat = /^(?:[^%\\]|%[s%]|\\n)*$/u;

export function admitAgentScript(report, charge) {
  if (!report.complete || !report.pilotSyntax) return "shape";
  const keys = new Set();
  let invalidRead = false;
  for (const { name, args, indeterminate } of report.sites) {
    if (!charge(1 + args.length)) return;
    if (indeterminate) return "shape";
    const first = args[0];
    switch (name) {
      case "pwd": if (args.length) return "shape"; break;
      case "ls": if (args.length > 1 || !args.every(operand)) return "shape"; break;
      case "cat": if (!args.every(operand)) return "shape"; break;
      case "grep":
        if (first !== "-n" || args.length < 2 || args.length > 3 ||
            !operand(args[1]) || (args.length === 3 && !operand(args[2]))) return "shape";
        break;
      case "printf":
        if (first !== undefined) {
          if (!operand(first)) return "shape";
          if (!charge(Math.ceil(first.length / 32))) return;
          if (!printfFormat.test(first)) return "shape";
        }
        break;
      case "mcp_read": {
        if (args.includes(null)) return "shape";
        if (!charge(8)) return;
        const decoded = decodeAgentRead(args);
        if (decoded) keys.add(decoded.key);
        else invalidRead = true;
        break;
      }
      default: return "shape";
    }
  }
  return invalidRead ? "read" : keys;
}

export function authorizeAgentRead(keys, { name, args }) {
  return name === "mcp_read" && args.length === 1 && args[0].length <= READ_BYTES &&
    keys?.has(decodeAgentRead([decodeUtf8(args[0])])?.key);
}

export function agentResult(result, durationMs, meter) {
  const { status, limitReason = null, stdoutBytes = 0, stderrBytes } = meter;
  Object.defineProperty(result, "metrics", { value: Object.freeze({
    durationMs, status, limitReason, stdoutBytes, stderrBytes,
    outputBytes: stdoutBytes + stderrBytes, truncated: limitReason === "maxOutputSize",
  }) });
  return result;
}

export function decodeAgentRead(argv) {
  if (argv.length !== 1) return null;
  const [text] = argv;
  if (typeof text !== "string" || text.length > READ_BYTES || utf8Length(text) > READ_BYTES) return null;
  let args;
  try {
    args = JSON.parse(text);
  } catch {
    return null;
  }
  if (!args || typeof args !== "object" || Array.isArray(args) ||
      !Object.hasOwn(args, "key") || Object.keys(args).length !== 1) return null;
  const { key } = args;
  if (typeof key !== "string" || key.length < 1 || key.length > 32 || /[^a-z0-9_-]/.test(key)) return null;
  return Object.freeze({ key });
}

function recordFits(key, value) {
  if (value.length > READ_BYTES) return false;
  let left = READ_BYTES - 1 - utf8Length(JSON.stringify({ key, value: "" }));
  for (const char of value) {
    left -= utf8Length(JSON.stringify(char)) - 2;
    if (left < 0) return false;
  }
  return true;
}

const readError = (message, exitCode = 1) => ({ stdout: "", stderr: `mcp_read: ${message}\n`, exitCode });

export function agentReadExecutor(read) {
  if (typeof read !== "function") throw new TypeError("invalid agent option");
  return async (argv, { signal }) => {
    const args = decodeAgentRead(argv);
    if (!args) return readError("invalid arguments", 2);
    signal.throwIfAborted();
    let value;
    try {
      value = await read(args, { signal, maxBytes: READ_BYTES });
    } catch {
      signal.throwIfAborted();
      return readError("read failed");
    }
    signal.throwIfAborted();
    if (value === null) return readError("not found");
    if (typeof value !== "string") return readError("read failed");
    if (!recordFits(args.key, value)) return readError("response too large");
    return { stdout: JSON.stringify({ key: args.key, value }) + "\n", stderr: "", exitCode: 0 };
  };
}

// A negative length means the byte cap was exceeded. Undefined means work stopped.
function* inputSize(text, cap, work, control) {
  if (text.length > cap) return -1;
  let size = 0;
  for (let pos = 0; pos < text.length;) {
    if (work.left-- <= 0 || cancelReason(control)) return;
    let end = Math.min(pos + 256, text.length);
    if (end < text.length && (text.charCodeAt(end - 1) & 0xfc00) === 0xd800 &&
        (text.charCodeAt(end) & 0xfc00) === 0xdc00) end++;
    size += utf8Length(text, pos, end);
    if (size > cap) return -1;
    pos = end;
    if (++work.steps % 64 === 0 && pos < text.length) yield { tick: true };
  }
  return size;
}

function admit(B, script, bytes, work, charge) {
  if (bytes > Math.min(16_384, B.limits.maxInputBytes)) return "shape";
  const copy = Math.ceil(bytes / 32);
  if (!charge(copy)) return;
  const remaining = work - copy;
  const analysisWork = Math.min(100_000, remaining);
  const meter = { work: 0 };
  // The agent entry runs after its workspace is ready, so the store is attached here.
  const report = analyzeSites(B.holder.attachNow(), B.limits, script, analysisWork, meter);
  if (report === undefined) return analysisWork < remaining ? "shape" : undefined;
  if (charge(meter.work)) return admitAgentScript(report, charge);
}

// The driver runs this before any fiber exists: bounded source and stdin transfers, then whole-script
// admission. It returns `{ result }` for an early result, or the admitted transfer state.
export function* preflight(B, script, o) {
  const L = B.limits;
  const early = (result) => ({ result });
  let reason = cancelReason(o);
  if (reason) return early(cancelledResult(B, reason, o));
  const work = { left: L.maxWorkUnits, steps: 0 };
  const workLimit = () => early(limitResult(B, "maxWorkUnits", o,
    `bash: execution: aggregate work limit exceeded (${L.maxWorkUnits})\n`));
  const bytes = yield* inputSize(script, L.maxSourceBytes, work, o);
  reason = cancelReason(o);
  if (reason) return early(cancelledResult(B, reason, o));
  if (bytes === undefined) return workLimit();
  if (bytes < 0) return early(limitResult(B, "maxSourceBytes", o,
    `bash: script input size limit exceeded (${L.maxSourceBytes} bytes)\n`));
  const cap = Math.min(L.maxInputBytes, L.maxStringLength);
  const inputBytes = yield* inputSize(o.stdin, cap, work, o);
  reason = cancelReason(o);
  if (reason) return early(cancelledResult(B, reason, o));
  if (inputBytes === undefined) return workLimit();
  if (inputBytes < 0) return early(limitResult(B, cap === L.maxInputBytes ? "maxInputBytes" : "maxStringLength", o,
    `bash: stdin size limit exceeded (${cap} bytes)\n`));
  if (bytes + inputBytes > L.maxLiveBytes) return early(limitResult(B, "maxLiveBytes", o));
  let authorizedReads;
  try {
    authorizedReads = admit(B, script, bytes, work.left, (units) => (work.left -= units) >= 0 && !cancelReason(o));
  } catch (error) {
    if (error instanceof KernelPoisonedError) return early(fatalResult(B, o.meter));
    throw error;
  }
  reason = cancelReason(o);
  if (reason) return early(cancelledResult(B, reason, o));
  if (authorizedReads === undefined) return workLimit();
  if (typeof authorizedReads === "string") {
    const invalidRead = authorizedReads === "read";
    const stderr = invalidRead ? "mcp_read: invalid arguments\n" : "bash: agent script refused\n";
    const env = earlyEnv(B, o.env);
    if (invalidRead) env["?"] = "2";
    Object.assign(o.meter, { status: "refused", stderrBytes: stderr.length });
    return early({ stdout: "", stderr, exitCode: invalidRead ? 2 : 126, env });
  }
  // Carry every transfer charge (source and stdin scans, preflight admission) into the fiber budget.
  return { bytes, authorizedReads, stdin: utf8(o.stdin), transferWork: BigInt(L.maxWorkUnits - Math.max(0, work.left)) };
}
