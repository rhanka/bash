// L7a declarative VFS parity adapter (spec/lots/L7a.md section 6.2). A case is replayed step by step on a
// filesystem object and every result is normalized to the recorded shape. Part 1 drives the kernel volume
// directly (`kernelFs`); the public InMemoryFs, MountableFs and Bash targets come with the host part.
import { readFileSync } from "node:fs";
const te = new TextEncoder();
const td = new TextDecoder();
const b64 = (bytes) => btoa(Array.from(bytes, (b) => String.fromCharCode(b)).join(""));
const unb64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

/** The recorded cases, one per line, in file order. */
export function loadCases(url = new URL("../../test/snapshots/l7a/cases.jsonl", import.meta.url)) {
  return readFileSync(url, "utf8").trim().split("\n").map((line) => JSON.parse(line));
}

const ERRNO = {
  "not-found": "ENOENT", exists: "EEXIST", "not-directory": "ENOTDIR", "is-directory": "EISDIR",
  "not-empty": "ENOTEMPTY", permission: "EPERM", invalid: "EINVAL", "link-loop": "ELOOP", "no-space": "ENOSPC",
  busy: "EBUSY", "cross-device": "EXDEV", unsupported: "ENOSYS",
};

function fsError(code, op, path) {
  const errno = ERRNO[code] ?? "EIO";
  return Object.assign(new Error(`${errno}: ${code}, ${op} '${path}'`), { code: errno });
}

/** Bytes of a written value: `{ base64 }`, bytes, or a UTF-8 string. */
function bytesOf(content) {
  if (content instanceof Uint8Array) return content;
  if (content && typeof content === "object" && "base64" in content) return unb64(content.base64);
  return te.encode(String(content));
}

/** A filesystem over one kernel volume: `engine.Vfs.create` plus the lazy-provider registry of a test. */
export async function kernelFs(engine, init = {}) {
  const vfs = engine.Vfs.create(1n << 26n);
  const providers = new Map();
  const calls = new Map();
  const p = (path) => te.encode(path);
  async function materialize(token) {
    const fields = td.decode(token).split("\0");
    const entry = providers.get(`${fields[0]}\0${fields[1]}`);
    if (!entry) throw new Error("unknown lazy origin");
    calls.set(entry.path, (calls.get(entry.path) ?? 0) + 1);
    const data = bytesOf(await entry.load());
    const r = vfs.op({ tag: "write-file", val: { path: te.encode(fields[4]), data, offset: 0n, truncate: true, mode: entry.mode, mtimeMs: entry.mtimeMs } });
    if (r.tag === "err") throw fsError(r.val.code, "open", fields[4]);
  }

  async function op(req, name, path) {
    for (;;) {
      const r = vfs.op(req);
      if (r.tag === "ok") return r.val.val;
      if (r.val.code === "unsupported" && r.val.path.includes(0)) await materialize(r.val.path);
      else throw fsError(r.val.code, name, path);
    }
  }

  async function writeLazy(path, spec) {
    const token = await op({ tag: "write-lazy", val: { path: p(path), mode: 0o644, mtimeMs: 0n } }, "open", path);
    const fields = td.decode(token).split("\0");
    const load = spec.async ? async () => spec.lazy : () => spec.lazy;
    providers.set(`${fields[0]}\0${fields[1]}`, { load, path, mode: 0o644, mtimeMs: 0n });
  }

  const write = (path, content, append) => op({
    tag: "write-file",
    val: { path: p(path), data: bytesOf(content), offset: append ? undefined : 0n, truncate: !append, mode: undefined, mtimeMs: 0n },
  }, "open", path);
  const stat = async (path, tag = "stat") => {
    const s = await op({ tag, val: p(path) }, tag, path);
    return { isFile: s.kind === "file", isDirectory: s.kind === "directory", isSymbolicLink: s.kind === "symlink", mode: s.mode, size: Number(s.size), mtimeMs: Number(s.mtimeMs), identity: s.kind === "symlink" ? undefined : `${s.dev}:${s.ino}` };
  };
  const read = async (path) => {
    const chunks = [];
    for (let offset = 0n; ; ) {
      const d = await op({ tag: "read-file", val: { path: p(path), offset, len: 1 << 20 } }, "open", path);
      chunks.push(d);
      offset += BigInt(d.length);
      if (d.length < 1 << 20) break;
    }
    return chunks.length === 1 ? chunks[0] : Uint8Array.from(chunks.flatMap((c) => Array.from(c)));
  };
  const fs = {
    writeFile: (path, content) => write(path, content, false),
    appendFile: (path, content) => write(path, content, true),
    readFile: async (path) => td.decode(await read(path)),
    readFileBuffer: read,
    exists: (path) => op({ tag: "exists", val: p(path) }, "access", path),
    stat: (path) => stat(path),
    lstat: (path) => stat(path, "lstat"),
    mkdir: (path, o) => op({ tag: "mkdir", val: { path: p(path), recursive: !!o?.recursive, mode: undefined } }, "mkdir", path),
    createExclusive: (path, o) => op({ tag: "create-exclusive", val: { path: p(path), mode: o.mode, directory: !!o.directory } }, "open", path),
    readdir: async (path) => (await op({ tag: "read-dir", val: p(path) }, "scandir", path)).map((e) => td.decode(e.name)),
    readdirWithFileTypes: async (path) => (await op({ tag: "read-dir", val: p(path) }, "scandir", path)).map((e) => ({
      name: td.decode(e.name), isFile: e.kind === "file", isDirectory: e.kind === "directory", isSymbolicLink: e.kind === "symlink",
    })),
    rm: (path, o) => op({ tag: "remove", val: { path: p(path), recursive: !!o?.recursive, force: !!o?.force } }, "rm", path),
    cp: (src, dst, o) => op({ tag: "copy", val: { source: p(src), target: p(dst), recursive: !!o?.recursive } }, "cp", src),
    mv: (src, dst) => op({ tag: "rename", val: { source: p(src), target: p(dst), recursive: false } }, "rename", src),
    symlink: (target, path) => op({ tag: "symlink", val: { source: te.encode(target), target: p(path), recursive: false } }, "symlink", path),
    link: (existing, path) => op({ tag: "hard-link", val: { source: p(existing), target: p(path), recursive: false } }, "link", existing),
    readlink: async (path) => td.decode(await op({ tag: "read-link", val: p(path) }, "readlink", path)),
    realpath: async (path) => td.decode(await op({ tag: "real-path", val: p(path) }, "realpath", path)),
    chmod: (path, mode) => op({ tag: "chmod", val: { path: p(path), mode } }, "chmod", path),
    utimes: (path, atime, mtime) => op({ tag: "utimes", val: { path: p(path), atimeMs: BigInt(atime), mtimeMs: BigInt(mtime) } }, "utimes", path),
    writeFileLazy: writeLazy,
    getAllPaths: async () => (await op({ tag: "all-paths" }, "readdir", "/")).map((x) => td.decode(x)),
    calls: (path) => calls.get(path) ?? 0,
    sameIdentity: async (a, b) => (await stat(a)).identity === (await stat(b)).identity,
    mtimeMs: async (path) => (await stat(path)).mtimeMs,
  };
  for (const [path, value] of Object.entries(init.files ?? {})) {
    if (value && typeof value === "object" && "lazy" in value) await writeLazy(path, value);
    else await write(path, value && typeof value === "object" && "content" in value ? value.content : value, false);
  }
  return fs;
}

function normalize(value) {
  if (value === undefined || value === null) return undefined;
  if (value instanceof Uint8Array) return { base64: b64(value) };
  if (typeof value === "object" && "isFile" in value && "mode" in value) {
    const { isFile, isDirectory, isSymbolicLink, mode, size } = value;
    return { isFile, isDirectory, isSymbolicLink, mode, size, hasIdentity: value.identity !== undefined };
  }
  return value;
}

/** Replays a case on `fs`; the result has the recorded `{ steps, allPaths }` shape. */
export async function runCase(c, fs) {
  const steps = [];
  for (const { op, args } of c.ops) {
    const fn = fs[op];
    if (typeof fn !== "function") throw new Error(`l7a adapter: op ${op} is not covered by this target`);
    try {
      const value = normalize(await fn(...args));
      steps.push(value === undefined ? { ok: true } : { ok: true, value });
    } catch (e) {
      const errno = /^([A-Z]+):/.exec(e.message)?.[1];
      steps.push(errno ? { ok: false, errno } : { ok: false, messageIncludes: e.message });
    }
  }
  return { steps, allPaths: (await fs.getAllPaths()).sort() };
}

/** The expected record: `modelB` for an owner-approved divergence, `expected` otherwise. */
export function expectedOf(c) {
  return c.divergence ? c.modelB : c.expected;
}
