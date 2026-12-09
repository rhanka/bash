// Lazy half of the L7a filesystems (spec/lots/L7a.md §1): the asynchronous `InMemoryFs` methods, lazy
// file materialization, the read encodings and the `MountableFs` router. Imported only by `ext.js`.
import { concat, decodeUtf8, latin1FromBytes, utf8 } from "./bytes.js";
import { encodeContent, encodingOf, fsError, fsState, lazyKey, pathBytes, toMs, volumeOp, writeChunks } from "./fs.js";
import { kernelVolumeOf } from "./driver.js";
import { mountableState, route } from "./mountable-fs.js";
import { resolvePath } from "./paths.js";
import { serveExtension } from "./serve-custom.js";

const MIB = 1 << 20;

/** Text of `bytes` in one of the `BufferEncoding` names (spec 5.3). */
function decodeContent(bytes, encoding) {
  if (encoding === "latin1" || encoding === "binary") return latin1FromBytes(bytes);
  if (encoding === "hex") return Array.from(bytes, (b) => (b | 256).toString(16).slice(1)).join("");
  return encoding === "base64" ? btoa(latin1FromBytes(bytes)) : decodeUtf8(bytes);
}

/**
 * Runs the provider of a lazy stub and returns its bytes: null or undefined throw TypeError (no byte length),
 * another non-byte value fails the quota check (spec 5.4.3).
 */
async function provide(entry, syscall, path) {
  const data = await entry.load();
  if (data != null && typeof data !== "string" && !(data instanceof Uint8Array)) throw fsError("no-space", syscall, path);
  return encodeContent(data);
}

/** Publishes provider bytes at the path captured by the token fields `f`, with the stub's metadata. The
 * volume is attached: a stub token exists only after its registration ran on that instance. */
const publish = (st, f, entry, bytes) =>
  writeChunks(st, st.holder.instance, utf8(f[4]), bytes, { mode: entry.mode, mtime: Number(entry.mtimeMs) }, false, f[4]);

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
      const entry = st.holder.lazy?.get(lazyKey(e.raw.path));
      if (!entry) throw fsError("io", e.syscall, e.path);
      publish(st, f, entry, await provide(entry, e.syscall, e.path));
    }
  }
}

const FAILED = { tag: "failed", val: utf8("lazy file failed") };
const NO_SPACE = { tag: "failed", val: utf8("ENOSPC") };

/**
 * Serves the kernel's `lazy-file` request (spec 5.4.4). The token names the provider in the responding
 * Holder's registry: the shell's own store, or (with a leading mount id) a kernel volume behind a host
 * mount. The provider runs in an extension scope; its bytes stream to the fiber's body in chunks of at most
 * 1 MiB, or are published on that volume at the captured path. A value without a byte length fails the
 * quota check (`failed("ENOSPC")`, the kernel's `NoSpace`); null, undefined, a rejection or a missing
 * provider give `failed`.
 */
export function* serveLazyFile(x, epoch, token) {
  const f = decodeUtf8(token).split("\0");
  const vol = f.length > 5 ? kernelVolumeOf(x.B.mounts.get(Number(f.shift()))) : null;
  const st = vol && fsState(vol);
  const entry = (st ? st.holder : x.B.holder).lazy?.get(f[0] + "\0" + f[1]);
  const r = yield* serveExtension(x, () => provide(entry, "open", f[4])
    .then((bytes) => (st ? publish(st, f, entry, bytes) : bytes))
    .catch((e) => (e.code === "ENOSPC" ? NO_SPACE : FAILED)));
  const out = r.outcome;
  if (r.cancel || out?.tag) return r;
  for (let pos = 0; out && pos < out.length; pos += MIB) {
    const chunk = out.subarray(pos, pos + MIB);
    x.inst.call(() => x.fiber.pushCallData(epoch, "body", chunk));
  }
  return { outcome: { tag: "completed" } };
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

/**
 * Bytes the quota preflight charges for a write (spec 5.3): latin1 and binary count UTF-16 code units,
 * base64 three quarters of the original length less up to two trailing padding characters.
 */
function preflight(content, encoding, bytes) {
  if (typeof content !== "string") return bytes.length;
  if (encoding === "latin1" || encoding === "binary") return Math.max(content.length, bytes.length);
  if (encoding !== "base64") return bytes.length;
  // One backward pass over the trailing padding and whitespace (linear in the string length).
  let pad = 0;
  for (let i = content.length - 1; i >= 0 && pad < 2; i--) {
    if (content[i] === "=") pad++;
    else if (!/\s/.test(content[i])) break;
  }
  return Math.max(bytes.length, Math.floor(content.length * 3 / 4) - pad);
}

const write = (append) => (fs, path, content, options) => {
  const st = fsState(fs);
  const p = resolvePath("/", path);
  const path8 = pathBytes(st, p, "open");
  const encoding = encodingOf(options);
  const bytes = encodeContent(content, encoding);
  const reserve = preflight(content, encoding, bytes);
  return withLazy(st, (inst) => writeChunks(st, inst, path8, bytes, undefined, append, p, reserve));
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

// ------------------------------------------------------------------------------------ MountableFs router

/** Immediate child names of the mount points strictly beneath `norm`. */
function childMounts(st, norm) {
  const prefix = norm === "/" ? "/" : norm + "/";
  const out = [];
  for (const mp of st.mounts.keys()) if (mp.startsWith(prefix)) out.push(mp.slice(prefix.length).split("/")[0]);
  return out;
}

const coded = (errno, message) => Object.assign(new Error(`${errno}: ${message}`), { code: errno });
const join = (dir, name) => (dir === "/" ? "/" : dir + "/") + name;

/** Routes `path` and returns `[state, route, child mount names, is a mount point]`. */
function at(fs, path) {
  const st = mountableState(fs);
  const r = route(st, path);
  return [st, r, childMounts(st, r.norm), st.mounts.has(r.norm)];
}

/** Delegates to the owning filesystem with the path argument at `index` rewritten. */
const delegate = (name, index = 0) => (fs, ...args) => {
  const r = at(fs, args[index])[1];
  args[index] = r.rel;
  return r.fs[name](...args);
};

const statAt = (name) => async (fs, path) => {
  const [, r, kids, mount] = at(fs, path);
  try {
    return await r.fs[name](r.rel);
  } catch (e) {
    if (!mount && !kids.length) throw e;
    return { ...kinds("directory"), mode: 0o755, size: 0, mtime: new Date() };
  }
};

/** Copies one entry across filesystems with the cross-mount rules of spec 5.1 and 5.5. */
async function copyAcross(a, b, recursive, src) {
  const info = await a.fs.lstat(a.rel);
  if (info.isSymbolicLink) return b.fs.symlink(await a.fs.readlink(a.rel), b.rel);
  if (info.isDirectory) {
    if (!recursive) throw new Error(`cp: ${src} is a directory (not copied)`);
    await b.fs.mkdir(b.rel, { recursive: true });
    for (const name of await a.fs.readdir(a.rel)) {
      await copyAcross({ fs: a.fs, rel: join(a.rel, name) }, { fs: b.fs, rel: join(b.rel, name) }, true, src);
    }
    return;
  }
  const data = await a.fs.readFileBuffer(a.rel);
  // Entry replacement is literal: an existing link is replaced, never followed (strict case 020).
  if ((await b.fs.lstat(b.rel).catch(() => 0)).isSymbolicLink) await b.fs.rm(b.rel);
  await b.fs.writeFile(b.rel, data);
  await b.fs.chmod?.(b.rel, info.mode);
}

/** Routed `cp` and `mv`: the following source preflight, then same-volume delegation or a cross copy. */
const transfer = (move) => async (fs, src, dst, o) => {
  const s = await fs.stat(src);
  const [st, a] = at(fs, src);
  const b = route(st, dst);
  if (s.isDirectory && (b.norm + "/").startsWith(a.norm + "/")) throw coded("EINVAL", `invalid argument, ${move ? "rename" : "cp"} '${src}'`);
  if (move && st.mounts.has(a.norm)) throw coded("EBUSY", `mount point, cannot move '${src}'`);
  if (a.fs === b.fs) return move ? a.fs.mv(a.rel, b.rel) : a.fs.cp(a.rel, b.rel, o);
  if (!move) return copyAcross(a, b, !!o?.recursive, src);
  await fs.cp(src, dst, { recursive: true });
  await fs.rm(src, { recursive: true });
};

/** Bodies of the asynchronous `MountableFs` methods. */
export const router = {
  symlink: delegate("symlink", 1),
  exists(fs, path) {
    const [, r, kids, mount] = at(fs, path);
    return mount || kids.length > 0 || r.fs.exists(r.rel);
  },
  stat: statAt("stat"),
  lstat: statAt("lstat"),
  async readdir(fs, path) {
    const [, r, kids, mount] = at(fs, path);
    let names = [];
    try {
      names = await r.fs.readdir(r.rel);
    } catch (e) {
      if (e?.code !== "ENOENT" || !(kids.length || mount)) throw e;
    }
    return [...new Set([...names, ...kids])].sort();
  },
  async mkdir(fs, path, o) {
    const [, r, kids, mount] = at(fs, path);
    if (mount && !o?.recursive) throw coded("EEXIST", `directory already exists, mkdir '${path}'`);
    if (!mount && !(o?.recursive && kids.length)) return r.fs.mkdir(r.rel, o);
  },
  async createExclusive(fs, path, o) {
    const [st, r, , mount] = at(fs, path);
    const syscall = o?.directory ? "mkdir" : "open";
    if (mount) throw coded("EEXIST", `file already exists, ${syscall} '${path}'`);
    // A virtual mount parent missing on the owning filesystem is created first.
    const up = (p) => p.slice(0, p.lastIndexOf("/")) || "/";
    if (childMounts(st, up(r.norm)).length && !(await r.fs.exists(up(r.rel)))) await r.fs.mkdir(up(r.rel), { recursive: true });
    return r.fs.createExclusive(r.rel, o);
  },
  async rm(fs, path, o) {
    const [, r, kids, mount] = at(fs, path);
    if (mount || kids.length) throw coded("EBUSY", `${mount ? "mount point" : "contains mount points"}, cannot remove '${path}'`);
    return r.fs.rm(r.rel, o);
  },
  cp: transfer(false),
  mv: transfer(true),
  async link(fs, existing, path) {
    const [st, a] = at(fs, existing);
    const b = route(st, path);
    if (a.fs !== b.fs) throw coded("EXDEV", `cross-device link not permitted, link '${existing}' -> '${path}'`);
    return a.fs.link(a.rel, b.rel);
  },
  async realpath(fs, path) {
    const [, r, , mount] = at(fs, path);
    if (mount) return r.norm;
    const p = await r.fs.realpath(r.rel);
    return r.mp === undefined ? p : p === "/" ? r.mp : r.mp + p;
  },
};
for (const name of "readFile readFileBytes readFileBuffer writeFile appendFile readlink chmod utimes".split(" ")) router[name] = delegate(name);
