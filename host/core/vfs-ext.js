// Lazy half of the L7a filesystems (spec/lots/L7a.md §1): the asynchronous `InMemoryFs` methods, lazy
// file materialization and the read encodings. Imported only by `ext.js`.
import { concat, decodeUtf8, latin1FromBytes, utf8 } from "./bytes.js";
import { encodeContent, encodingOf, fsState, pathBytes, toMs, volumeOp, writeChunks } from "./fs.js";
import { resolvePath } from "./paths.js";

const MIB = 1 << 20;

/** Text of `bytes` in one of the `BufferEncoding` names (spec 5.3). */
function decodeContent(bytes, encoding) {
  if (encoding === "latin1" || encoding === "binary") return latin1FromBytes(bytes);
  if (encoding === "hex") return Array.from(bytes, (b) => (b | 256).toString(16).slice(1)).join("");
  return encoding === "base64" ? btoa(latin1FromBytes(bytes)) : decodeUtf8(bytes);
}

/**
 * Runs `fn(instance)`. A lazy stub on the way reports its token (origin volume and registration,
 * destination, local path); its provider runs and the bytes are published at the captured path with
 * the stub's metadata, then `fn` runs again (spec 5.4.3).
 */
async function withLazy(st, fn) {
  for (;;) {
    const inst = await st.holder.ensure();
    inst.check();
    try {
      return fn(inst);
    } catch (e) {
      if (e.raw?.code !== "unsupported" || !e.raw.path.includes(0)) throw e;
      const f = decodeUtf8(e.raw.path).split("\0");
      const entry = st.holder.lazy.get(f[0] + "\0" + f[1]);
      writeChunks(st, inst, utf8(f[4]), encodeContent(await entry.load()), { mode: entry.mode, mtime: Number(entry.mtimeMs) }, false, f[4]);
    }
  }
}

/** One operation on a guest path; `make(bytes)` builds the request value. */
function call(fs, path, tag, make = (p) => p, syscall = tag) {
  const st = fsState(fs);
  const p = resolvePath("/", path);
  const req = { tag, val: make(pathBytes(st, p, syscall)) };
  return withLazy(st, (inst) => volumeOp(st, inst, req, syscall, p));
}

/** Two-path operation (`cp`, `mv`, `link`, and `symlink` with a stored target). */
const pair = (tag, syscall, text) => (fs, a, b, o) => {
  const other = text ? utf8(a) : pathBytes(fsState(fs), resolvePath("/", b), syscall);
  return call(fs, text ? b : a, tag, (p) => ({ source: text ? other : p, target: text ? p : other, recursive: !!o?.recursive }), syscall);
};

const kinds = (k) => ({ isFile: k === "file", isDirectory: k === "directory", isSymbolicLink: k === "symlink" });

const statOf = (tag) => async (fs, path) => {
  const s = await call(fs, path, tag);
  const out = { ...kinds(s.kind), mode: s.mode, size: Number(s.size), mtime: new Date(Number(s.mtimeMs)) };
  // Volume-local identity, numbered in order of first request; hard links share it (spec 5.2.1).
  if (!out.isSymbolicLink) {
    const ids = (fsState(fs).ids ??= new Map());
    if (!ids.has(s.ino)) ids.set(s.ino, ids.size + 1);
    out.identity = `memfs:${ids.get(s.ino)}`;
  }
  return out;
};

async function readBytes(fs, path) {
  const chunks = [];
  for (let offset = 0n; ;) {
    const d = await call(fs, path, "read-file", (p) => ({ path: p, offset, len: MIB }), "open");
    chunks.push(d);
    offset += BigInt(d.length);
    if (d.length < MIB) return chunks.length === 1 ? d : concat(chunks);
  }
}

const write = (append) => (fs, path, content, options) => {
  const st = fsState(fs);
  const p = resolvePath("/", path);
  const path8 = pathBytes(st, p, "open");
  const bytes = encodeContent(content, encodingOf(options));
  return withLazy(st, (inst) => writeChunks(st, inst, path8, bytes, undefined, append, p));
};

const text = (tag, syscall) => async (fs, path) => decodeUtf8(await call(fs, path, tag, undefined, syscall));
const listing = (fs, path) => call(fs, path, "read-dir", undefined, "scandir");

/** Bodies of the asynchronous `InMemoryFs` methods. */
export const memfs = {
  readFile: async (fs, path, options) => decodeContent(await readBytes(fs, path), encodingOf(options)),
  readFileBytes: async (fs, path) => latin1FromBytes(await readBytes(fs, path)),
  readFileBuffer: readBytes,
  writeFile: write(false),
  appendFile: write(true),
  exists: (fs, path) => call(fs, path, "exists", undefined, "access"),
  stat: statOf("stat"),
  lstat: statOf("lstat"),
  mkdir: (fs, path, o) => call(fs, path, "mkdir", (p) => ({ path: p, recursive: !!o?.recursive })),
  createExclusive: (fs, path, o) => call(fs, path, "create-exclusive",
    (p) => ({ path: p, mode: o?.mode ?? 0o644, directory: !!o?.directory }), o?.directory ? "mkdir" : "open"),
  readdir: async (fs, path) => (await listing(fs, path)).map((e) => decodeUtf8(e.name)),
  readdirWithFileTypes: async (fs, path) => (await listing(fs, path)).map((e) => ({ name: decodeUtf8(e.name), ...kinds(e.kind) })),
  rm: (fs, path, o) => call(fs, path, "remove", (p) => ({ path: p, recursive: !!o?.recursive, force: !!o?.force }), "rm"),
  cp: pair("copy", "cp"),
  mv: pair("rename", "rename"),
  link: pair("hard-link", "link"),
  symlink: pair("symlink", "symlink", true),
  readlink: text("read-link", "readlink"),
  realpath: text("real-path", "realpath"),
  chmod: (fs, path, mode) => call(fs, path, "chmod", (p) => ({ path: p, mode })),
  utimes: (fs, path, atime, mtime) => call(fs, path, "utimes", (p) => ({ path: p, atimeMs: toMs(atime) ?? 0n, mtimeMs: toMs(mtime) ?? 0n })),
};
