// Filesystem operations are performed in a single revocable extension turn.
import { decodeUtf8, utf8 } from "./bytes.js";
import { CHUNK, FsLimit, cancelReason } from "./driver.js";
import { ERRNO as VOLUME_ERRNO } from "./fs.js";
import { FS_METHODS } from "./membrane.js";
import { dirname, resolvePath } from "./paths.js";
import { limitExceeded } from "./serve-custom.js";

const YIELD_EVERY = 128;
// Host errno -> fs-error code: the reverse of the volume table, plus host-only spellings.
const ERRNO = new Map([
  ...Object.entries(VOLUME_ERRNO).map(([code, [errno]]) => [errno, code]),
  ["ERR_FS_EISDIR", "is-directory"], ["EACCES", "permission"], ["ENAMETOOLONG", "invalid"], ["ENOTSUP", "unsupported"],
]);

const ROOT = utf8("/");
const EMPTY = new Uint8Array(0);
const failure = (code, path) => ({ tag: "err", val: { code, path } });
const ok = (tag, val) => ({ tag: "ok", val: tag === "none" ? { tag } : { tag, val } });
const kind = (info) => info.isDirectory ? "directory" : info.isSymbolicLink ? "symlink" : "file";
const errnoOf = (error) => error?.code ?? /^([A-Z_0-9]+):/.exec(String(error?.message))?.[1];
const missing = (error) => errnoOf(error) === "ENOENT";

function stat(info) {
  return {
    kind: kind(info), size: BigInt(info.size), mode: info.mode, mtimeMs: BigInt(info.mtime.getTime()),
    dev: BigInt(info.dev ?? 0), ino: BigInt(info.ino ?? 0),
  };
}

function consume(budget, bytes) {
  if (bytes > budget.remaining) return false;
  budget.remaining -= bytes;
  return true;
}

function letTimersRun() {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

// A listing is fetched once. Metadata is fetched only when the response needs it.
async function list(g, path) {
  if (g.readdirWithFileTypes) return g.readdirWithFileTypes(path);
  return (await g.readdir(path)).map((name) => ({ name }));
}

async function walk(g, scope, root, depth, count, work, budget) {
  const entries = [];
  if (!depth || !count || !work) return entries;
  const dirs = [{ path: root, depth: 0 }];
  for (let i = 0; i < dirs.length; i++) {
    const parent = dirs[i];
    for (const entry of await list(g, parent.path)) {
      if (work-- <= 0 || entries.length >= count) return entries;
      if (work % YIELD_EVERY === 0) {
        await letTimersRun();
        scope.check();
      }
      const path = resolvePath(parent.path, entry.name);
      const bytes = utf8(path);
      // A walk entry lowers as `{ path, info }`: 56 bytes of ABI per record.
      if (bytes.length > CHUNK || (entries.length + 1) * 56 > CHUNK || !consume(budget, 56 + bytes.length)) return entries;
      let info;
      try {
        info = await lstat(g, path);
      } catch (error) {
        if (missing(error)) continue;
        throw error;
      }
      entries.push({ path: bytes, info: stat(info) });
      if (info.isDirectory && parent.depth + 1 < depth) dirs.push({ path, depth: parent.depth + 1 });
    }
    if (work === 0 || entries.length >= count) break;
  }
  return entries;
}

async function directory(g, scope, path, plus, limits, budget) {
  const result = [];
  let work = limits.maxTraversalWork;
  for (const entry of await list(g, path)) {
    const limit = result.length >= limits.maxTraversalEntries ? "maxTraversalEntries"
      : work <= 0 ? "maxTraversalWork" : null;
    if (limit) {
      if (plus) break;
      throw new FsLimit(limit);
    }
    work--;
    if (work % YIELD_EVERY === 0) {
      await letTimersRun();
      scope.check();
    }
    const bytes = utf8(plus ? resolvePath(path, entry.name) : entry.name);
    const fixed = plus ? 56 : 12;
    if (bytes.length > CHUNK || (result.length + 1) * fixed > CHUNK || !consume(budget, bytes.length + fixed)) {
      if (plus) break;
      throw new FsLimit("headroom");
    }
    let info = entry;
    if (plus || entry.isDirectory === undefined) {
      try {
        info = await lstat(g, resolvePath(path, entry.name));
      } catch (error) {
        if (missing(error)) continue;
        throw error;
      }
    }
    result.push(plus ? { path: bytes, info: stat(info) } : { name: bytes, kind: kind(info) });
  }
  return result;
}

async function writeFile(g, path, { data, offset, truncate, mode, mtimeMs }, limits) {
  if (data.length > limits.maxFileSystemBytes) throw new Error("EFBIG:");
  if (offset === undefined && !truncate) await g.appendFile(path, data);
  else if ((offset ?? 0n) === 0n && truncate) await g.writeFile(path, data);
  else {
    if (offset > BigInt(limits.maxFileSystemBytes - data.length)) throw new Error("EFBIG:");
    let prior;
    try {
      prior = await g.readFileBuffer(path);
    } catch (error) {
      if (!missing(error)) throw error;
      prior = new Uint8Array(0);
    }
    const pos = Number(offset);
    const size = truncate ? pos + data.length : Math.max(pos + data.length, prior.length);
    if (size > limits.maxFileSystemBytes) throw new Error("EFBIG:");
    const patched = new Uint8Array(size);
    patched.set(prior.subarray(0, truncate ? pos : size));
    patched.set(data, pos);
    await g.writeFile(path, patched);
  }
  if (mode !== undefined) await g.chmod(path, mode);
  if (mtimeMs !== undefined) {
    const when = new Date(Number(mtimeMs));
    await g.utimes(path, when, when);
  }
}

async function createExclusive(g, path, mode, directory) {
  if (g.createExclusive) return g.createExclusive(path, { mode, directory });
  if (await g.exists(path)) throw new Error("EEXIST:");
  if (!(await g.stat(dirname(resolvePath("/", path)))).isDirectory) throw new Error("ENOTDIR:");
  if (directory) await g.mkdir(path, { recursive: false });
  else await g.writeFile(path, new Uint8Array(0));
  await g.chmod(path, mode);
}

function fileRange(bytes, { offset, len }, budget, exact = false) {
  const start = Number(offset < BigInt(bytes.length) ? offset : bytes.length);
  const length = Math.min(len, bytes.length - start, CHUNK);
  if (exact && length > budget.remaining) throw new FsLimit("headroom");
  const take = Math.min(length, budget.remaining);
  consume(budget, take);
  return ok("data", Uint8Array.from(bytes.subarray(start, start + take)));
}

async function snapshot(g, scope, path, info, cap) {
  if (info.kind === "directory") throw new Error("EISDIR:");
  if (info.size > BigInt(cap)) throw new FsLimit("maxLiveBytes");
  const bytes = await g.readFileBuffer(path);
  scope.check();
  if (bytes.length > cap) throw new FsLimit("maxLiveBytes");
  return Uint8Array.from(bytes);
}

// A mounted fs without lstat cannot hold symlinks, so its stat is the no-follow view.
const lstat = (g, path) => (g.lstat ? g.lstat(path) : g.stat(path));

async function runOp(g, scope, { tag, val }, path, limits, budget) {
  switch (tag) {
    case "stat": return ok("info", stat(await g.stat(path)));
    case "lstat": return ok("info", stat(await lstat(g, path)));
    case "exists": return ok("flag", await g.exists(path));
    case "read-link":
    case "real-path": {
      const value = await (tag === "read-link" ? g.readlink(path) : g.realpath(path));
      const bytes = utf8(value);
      if (bytes.length > CHUNK || !consume(budget, bytes.length)) throw new Error("EFBIG:");
      return ok("path", bytes);
    }
    case "read-dir": return ok("entries", await directory(g, scope, path, false, limits, budget));
    case "read-dir-plus": return ok("entries-plus", await directory(g, scope, path, true, limits, budget));
    case "walk": return ok("entries-plus", await walk(g, scope, path, Math.min(val.maxDepth, limits.maxTraversalDepth),
      Math.min(val.maxEntries, limits.maxTraversalEntries), limits.maxTraversalWork, budget));
    case "all-paths": {
      const paths = [];
      for (const path of g.getAllPaths()) {
        const bytes = utf8(path);
        if (bytes.length > CHUNK || (paths.length + 1) * 8 > CHUNK || !consume(budget, bytes.length + 8)) break;
        paths.push(bytes);
      }
      return ok("paths", paths);
    }
    case "read-file": return fileRange(await g.readFileBuffer(path), val, budget);
    case "write-file": await writeFile(g, path, val, limits); break;
    case "write-lazy": throw new Error("ENOSYS:");
    case "create-exclusive": await createExclusive(g, path, val.mode, val.directory); break;
    case "mkdir":
      await g.mkdir(path, { recursive: val.recursive });
      if (val.mode !== undefined) await g.chmod(path, val.mode);
      break;
    case "remove": await g.rm(path, { recursive: val.recursive, force: val.force }); break;
    case "copy": await g.cp(path, decodeUtf8(val.target), { recursive: val.recursive }); break;
    case "rename": await g.mv(path, decodeUtf8(val.target)); break;
    case "symlink": await g.symlink(decodeUtf8(val.source), path); break;
    case "hard-link": await g.link(path, decodeUtf8(val.target)); break;
    case "chmod": await g.chmod(path, val.mode); break;
    case "utimes": await g.utimes(path, new Date(Number(val.atimeMs)), new Date(Number(val.mtimeMs))); break;
    default: throw new Error("ENOSYS:");
  }
  return ok("none");
}

export function* serveFsBatch(x, batch, serveExtension) {
  const { B } = x;
  const fs = B.mounts.get(batch.mountId);
  if (!fs) return { outcome: { tag: "denied" } };
  const paths = batch.ops.map(({ tag, val }) =>
    tag === "symlink" ? val.target : val instanceof Uint8Array ? val : val?.path ?? val?.root ?? val?.source ?? ROOT);
  const fixed = paths.length * 64;
  const budget = { remaining: Math.floor(B.headroom / 2) - fixed };
  if (fixed > CHUNK || paths.some((path) => path.length > CHUNK || !consume(budget, path.length))) {
    return { outcome: limitExceeded("headroom") };
  }
  const prior = x.fsReadSnapshot;
  x.fsReadSnapshot = undefined;
  const readIndex = batch.ops.length - 1;
  const read = batch.ops[readIndex];
  // The first range is paired with stat by cat and grep. Reuse its bytes only
  // for contiguous ranges on this fiber, and release them at EOF.
  const start = readIndex === 1 && batch.ops[0].tag === "stat" && read.tag === "read-file" &&
    read.val.offset === 0n && decodeUtf8(paths[0]) === decodeUtf8(paths[1]);
  const continued = prior && readIndex === 0 && read.tag === "read-file" &&
    prior.mountId === batch.mountId && prior.offset === read.val.offset && prior.path === decodeUtf8(paths[0]) ? prior : null;
  const served = yield* serveExtension(x, async (scope) => {
    const g = scope.wrap(fs, FS_METHODS);
    const results = [];
    for (let i = 0; i < batch.ops.length; i++) {
      if (i && i % YIELD_EVERY === 0) await letTimersRun();
      scope.check();
      const path = paths[i];
      try {
        const name = decodeUtf8(path);
        if (i !== readIndex || (!start && !continued)) {
          results.push(await runOp(g, scope, batch.ops[i], name, B.limits, budget));
          continue;
        }
        if (start && results[0].tag === "err") {
          results.push(failure(results[0].val.code, path));
          continue;
        }
        const bytes = continued?.bytes ?? await snapshot(g, scope, name, results[0].val.val, B.limits.maxLiveBytes);
        const range = fileRange(bytes, read.val, budget, true);
        const length = range.val.val.length;
        if (length > 0 && length === read.val.len) {
          const offset = read.val.offset + BigInt(length);
          x.fsReadSnapshot = { mountId: batch.mountId, path: name, offset,
            bytes: offset === BigInt(bytes.length) ? EMPTY : bytes };
        }
        results.push(range);
      } catch (error) {
        scope.check();
        if (error instanceof FsLimit) return limitExceeded(error.message);
        const code = errnoOf(error);
        results.push(failure(ERRNO.get(code) ?? "io", path));
      }
    }
    return { tag: "fs", val: results };
  }, { tag: "failed", val: utf8("fs-batch failed") });
  // Only a host adapter reports read-only (a kernel volume never does). An uncancelled empty truncating
  // redirect onto a read-only file throws EROFS, after the driver's own cancellation check.
  const op = batch.ops.length === 1 && served.outcome?.tag === "fs" && !cancelReason(x) ? batch.ops[0] : null;
  const res = op && served.outcome.val[0];
  if (op?.tag === "write-file" && op.val.truncate && op.val.offset === undefined && !op.val.data.length && res?.tag === "err" && res.val.code === "read-only") {
    throw new Error("EROFS: read-only file system, write '" + decodeUtf8(op.val.path) + "'");
  }
  return served;
}
