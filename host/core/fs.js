// `InMemoryFs`: the IFileSystem of EVOL Annex D.3 over the kernel's `vfs.op` (EVOL D5).
import { decodeUtf8, unsafeBytesFromLatin1, utf8 } from "./bytes.js";
import { Holder } from "./holder.js";
import { INTERNAL } from "./instance.js";
import { DEFAULT_PROFILE, PROFILES, profileLimits, stringLimit } from "./limits.js";
import { resolvePath as resolve, dirname } from "./paths.js";

const MIB = 1 << 20;

export const ERRNO = Object.fromEntries(
  "not-found:ENOENT:no such file or directory|exists:EEXIST:file already exists|not-directory:ENOTDIR:not a directory|is-directory:EISDIR:illegal operation on a directory|not-empty:ENOTEMPTY:directory not empty|permission:EPERM:operation not permitted|invalid:EINVAL:invalid argument|link-loop:ELOOP:too many symbolic links encountered|too-large:EFBIG:file too large|no-space:ENOSPC:no space left on device|busy:EBUSY:resource busy or locked|cross-device:EXDEV:cross-device link not permitted|read-only:EROFS:read-only file system|unsupported:ENOSYS:function not implemented|io:EIO:i/o error"
    .split("|").map((s) => { const [k, c, m] = s.split(":"); return [k, [c, m]]; }),
);

/** An Error whose message starts with the POSIX code (Annex D.3). */
export function fsError(code, syscall, path) {
  const [errno, text] = ERRNO[code] ?? ERRNO.io;
  const e = new Error(`${errno}: ${text}, ${syscall} '${path}'`);
  e.code = errno;
  e.syscall = syscall;
  e.path = path;
  return e;
}

/** Bytes of written content in one of the `BufferEncoding` names, matched case-sensitively (spec 5.3). */
export function encodeContent(content, encoding) {
  if (content instanceof Uint8Array) return content;
  if (typeof content !== "string") throw new TypeError("file content must be a string or a Uint8Array");
  if (encoding === "latin1" || encoding === "binary") {
    return content.length > 65536 ? unsafeBytesFromLatin1(content) : Uint8Array.from(Array.from(content), (c) => c.charCodeAt(0));
  }
  if (encoding === "base64") {
    const s = content.replace(/[^A-Za-z0-9+/]/g, "");
    return unsafeBytesFromLatin1(atob(s.slice(0, s.length - (s.length % 4 === 1))));
  }
  if (encoding === "hex") return Uint8Array.from({ length: content.length >> 1 }, (_, i) => parseInt(content.substr(2 * i, 2), 16));
  return utf8(content);
}

export const encodingOf = (o) => typeof o === "string" ? o : o?.encoding;

/**
 * One `vfs.op` on a volume. A failure throws the POSIX-coded error carrying the raw `fs-error`
 * (a lazy stub reports its token there, spec 5.4).
 */
export function volumeOp(st, inst, req, syscall, path) {
  const r = inst.call(() => st.vfs.op(req));
  if (r.tag === "ok") return r.val.val;
  throw Object.assign(fsError(r.val.code, syscall, path), { raw: r.val });
}

/** The UTF-8 bytes of a guest path within the string limits of its volume. */
export function pathBytes(st, path, syscall) {
  st.holder.instance?.check();
  if (stringLimit([path], st.maxStringLength, st.headroom)) throw fsError("too-large", syscall, path);
  return utf8(path);
}

/** Writes `bytes` in chunks of at most 1 MiB, as one whole write or one append. */
export function writeChunks(st, inst, path8, bytes, meta, append, p) {
  let pos = 0;
  do {
    const data = bytes.subarray(pos, pos + MIB);
    volumeOp(st, inst, {
      tag: "write-file",
      val: { path: path8, data, offset: append ? undefined : BigInt(pos), truncate: !pos && !append, mode: meta?.mode, mtimeMs: toMs(meta?.mtime) ?? BigInt(Date.now()) },
    }, "open", p);
    pos += data.length;
  } while (pos < bytes.length);
}

export function toMs(v) {
  if (v === undefined) return undefined;
  if (v instanceof Date) return BigInt(v.getTime());
  if (typeof v === "number") return BigInt(Math.trunc(v));
  return undefined;
}

/**
 * Writes the `files` option into a filesystem: a path maps to a string, bytes, a `{content, mode, mtime}`
 * object or a function (a lazy file). Missing parent directories are created.
 */
export function addFiles(fs, files, base = "/") {
  if (files === null || typeof files !== "object" || Array.isArray(files)) throw new TypeError("initial files must be an object");
  for (const [path, value] of Object.entries(files)) {
    const p = resolve(base, path);
    const dir = dirname(p);
    if (dir !== "/") fs.mkdirSync(dir, { recursive: true });
    if (typeof value === "function") {
      fs.writeFileLazy(p, value);
      continue;
    }
    let content = value;
    let options;
    if (value !== null && typeof value === "object" && !(value instanceof Uint8Array)) {
      content = value.content;
      // An omitted mtime seeds virtual time (the epoch), never the host clock,
      // so identical initial files compare equal across runs.
      options = { mode: value.mode, mtime: value.mtime ?? new Date(0) };
    } else {
      options = { mtime: new Date(0) };
    }
    if (typeof content !== "string" && !(content instanceof Uint8Array)) throw new TypeError(`files: the content of ${path} must be a string or bytes`);
    fs.writeFileSync(p, content, options);
  }
}

/** Private state of an InMemoryFs. */
const STATE = new WeakMap();

/** Returns the internal state of an InMemoryFs, or undefined for any other object. */
export function fsState(fs) {
  return STATE.get(fs);
}

/** The asynchronous IFileSystem methods (Annex D.3). */
export const ASYNC_FS = "readFile readFileBytes readFileBuffer writeFile appendFile exists stat lstat mkdir createExclusive readdir readdirWithFileTypes rm cp mv chmod symlink link readlink realpath utimes".split(" ");

/**
 * Defines the asynchronous IFileSystem methods of `cls` (all but `skip`); their bodies live in the
 * lazy chunk under `ext[key]` (`vfs-ext.js`, spec L7a §1) and receive `(this, ...args)`.
 */
export function forward(cls, key, skip) {
  for (const name of ASYNC_FS) {
    if (name !== skip) {
      // Named, non-enumerable methods, like class methods.
      const value = { async [name](...args) {
        return (await import("./ext.js")).ext[key][name](this, ...args);
      } }[name];
      Object.defineProperty(cls.prototype, name, { value, writable: true, configurable: true });
    }
  }
  return cls;
}

/**
 * Builds the InMemoryFs class bound to a loader (Node or browser).
 * @param {{ syncModule(): any, asyncModule(): Promise<any> }} loader
 */
export function createInMemoryFs(loader) {
  class InMemoryFs {
    /**
     * @param {Record<string, unknown>} [initialFiles]
     */
    constructor(initialFiles, internal) {
      const hooks = internal?.hooks;
      const profile = internal?.profile ?? DEFAULT_PROFILE;
      const limits = profileLimits(profile);
      const maxBytes = internal?.maxFileSystemBytes ?? limits.maxFileSystemBytes;
      const ceiling = hooks?.ceilingBytes ?? PROFILES[profile].ceiling;
      // A caller-provided holder co-locates this volume with an execution store
      // (L7c separate mode); otherwise the volume owns a fresh VFS-only store.
      // `deferVfs` (L2c restorable default) propagates to the holder so the first
      // attach skips the eager `configure`; the restore-first staged function owns
      // store creation instead.
      const holder = internal?.holder ?? new Holder(loader, hooks, ceiling, { expectRestore: internal?.deferVfs === true });
      const st = {
        holder, vfs: null, lazy: new Set(), owner: internal?.owner ?? null,
        maxStringLength: internal?.maxStringLength ?? limits.maxStringLength,
        headroom: PROFILES[profile].headroom,
      };
      STATE.set(this, st);
      // A restorable shell defers volume creation to the restore-first staged function, which
      // populates `st.vfs` from the restored handles (or from ordinary setup on refusal).
      if (!internal?.deferVfs) {
        holder.stage((inst) => {
          st.vfs = inst.call(() => inst.engine.Vfs.create(BigInt(maxBytes)));
        });
      }
      if (initialFiles !== undefined) addFiles(this, initialFiles);
    }

    #state() {
      const st = STATE.get(this);
      return st;
    }

    #instance() {
      const inst = this.#state().holder.instance;
      if (!inst) throw new TypeError("the kernel module is not compiled yet: call `await Bash.precompile()` before synchronous reads");
      inst.check();
      return inst;
    }

    /** Runs one vfs operation; the result is `{tag: "ok" | "err", val}`. */
    #op(inst, req) {
      const st = this.#state();
      return inst.call(() => st.vfs.op(req));
    }

    #unwrap(inst, req, syscall, path) {
      const r = this.#op(inst, req);
      if (r.tag === "err") throw fsError(r.val.code, syscall, path);
      return r.val.val;
    }

    async #ready() {
      const inst = await this.#state().holder.ensure();
      inst.check();
      return inst;
    }

    #encodePath(path, syscall) {
      const { holder, maxStringLength, headroom } = this.#state();
      holder.instance?.check();
      if (stringLimit([path], maxStringLength, headroom)) throw fsError("too-large", syscall, path);
      return utf8(path);
    }

    #writeSync(path, bytes, opts = {}, append = false) {
      const encoded = this.#encodePath(path, "open");
      const holder = this.#state().holder;
      const run = (inst) => {
        let pos = 0;
        do {
          const chunk = bytes.subarray(pos, pos + CHUNK);
          const first = pos === 0;
          this.#unwrap(
            inst,
            {
              tag: "write-file",
              val: {
                path: encoded,
                data: chunk,
                offset: append ? undefined : BigInt(pos),
                truncate: first && !append,
                mode: opts.mode,
                mtimeMs: toMs(opts.mtime) ?? BigInt(Date.now()),
              },
            },
            "open",
            path,
          );
          pos += chunk.length;
        } while (pos < bytes.length);
        this.#state().lazy.delete(path);
      };
      if (holder.instance) {
        holder.instance.check();
        run(holder.instance);
      } else holder.stage(run);
    }

    // ---- synchronous additions ----

    mkdirSync(path, options) {
      const p = resolve("/", path);
      const recursive = !!options?.recursive;
      const encoded = this.#encodePath(p, "mkdir");
      const run = (inst) => this.#unwrap(inst, { tag: "mkdir", val: { path: encoded, recursive, mode: options?.mode } }, "mkdir", p);
      const holder = this.#state().holder;
      if (holder.instance) {
        holder.instance.check();
        run(holder.instance);
      } else holder.stage(run);
    }

    writeFileSync(path, content, options) {
      let encoding;
      let extra;
      if (options === undefined || options === null || typeof options === "string") encoding = options ?? undefined;
      else if (typeof options === "object") ({ encoding, ...extra } = options);
      else throw new TypeError("write options must be an encoding string or an object");
      this.#writeSync(resolve("/", path), encodeContent(content, encodingOf(encoding)), extra);
    }

    /** Stores a lazy file; reading it rejects with NotSupportedError in this version. */
    writeFileLazy(path, load, options) {
      if (typeof load !== "function") throw new TypeError("a lazy file needs a function");
      const p = resolve("/", path);
      this.#writeSync(p, new Uint8Array(0), { mode: options?.mode, mtime: options?.mtime });
      this.#state().lazy.add(p);
    }

    // ---- IFileSystem ----

    async readFile(path, options) {
      const bytes = await this.#readBytes(resolve("/", path));
      return encodingOf(options) === "latin1" || encodingOf(options) === "binary" ? latin1FromBytes(bytes) : decodeUtf8(bytes);
    }

    async readFileBytes(path) {
      return latin1FromBytes(await this.#readBytes(resolve("/", path)));
    }

    async readFileBuffer(path) {
      return this.#readBytes(resolve("/", path));
    }

    async #readBytes(p) {
      const encoded = this.#encodePath(p, "open");
      const inst = await this.#ready();
      if (this.#state().lazy.has(p)) throw new NotSupportedError(`lazy file ${p}: lazy files are not supported yet`);
      const chunks = [];
      let offset = 0n;
      for (;;) {
        const d = this.#unwrap(inst, { tag: "read-file", val: { path: encoded, offset, len: CHUNK } }, "open", p);
        chunks.push(d);
        offset += BigInt(d.length);
        if (d.length < CHUNK) break;
      }
      return chunks.length === 1 ? chunks[0] : concat(chunks);
    }

    async #at(path, syscall, req) {
      const inst = await this.#ready();
      const p = resolve("/", path);
      return this.#unwrap(inst, req(this.#encodePath(p, syscall)), syscall, p);
    }

    async writeFile(path, content, encoding) {
      const p = resolve("/", path);
      await this.#ready();
      this.#writeSync(p, encodeContent(content, encodingOf(encoding)));
    }

    async appendFile(path, content, encoding) {
      const p = resolve("/", path);
      await this.#ready();
      this.#writeSync(p, encodeContent(content, encodingOf(encoding)), {}, true);
    }

    exists(path) {
      return this.#at(path, "access", (val) => ({ tag: "exists", val }));
    }

    async stat(path) {
      return statOut(await this.#at(path, "stat", (val) => ({ tag: "stat", val })));
    }

    async lstat(path) {
      return statOut(await this.#at(path, "lstat", (val) => ({ tag: "lstat", val })));
    }

    async mkdir(path, options) {
      await this.#at(path, "mkdir", (val) => ({ tag: "mkdir", val: { path: val, recursive: !!options?.recursive, mode: undefined } }));
    }

    async readdir(path) {
      return (await this.#at(path, "scandir", (val) => ({ tag: "read-dir", val }))).map((e) => decodeUtf8(e.name));
    }

    async readdirWithFileTypes(path) {
      return (await this.#at(path, "scandir", (val) => ({ tag: "read-dir", val }))).map((e) => ({
        name: decodeUtf8(e.name),
        isFile: e.kind === "file",
        isDirectory: e.kind === "directory",
        isSymbolicLink: e.kind === "symlink",
      }));
    }

    async rm(path, options) {
      await this.#at(path, "rm", (val) => ({ tag: "remove", val: { path: val, recursive: !!options?.recursive, force: !!options?.force } }));
    }

    resolvePath(base, path) {
      return resolve(base, path);
    }

    getAllPaths() {
      const inst = this.#instance();
      return this.#unwrap(inst, { tag: "all-paths" }, "readdir", "/").map((p) => decodeUtf8(p));
    }

    // Not backed yet: later lots (EVOL L7a).
    async createExclusive(path) { throw enosys("open", path); }
    async cp(src) { throw enosys("cp", src); }
    async mv(src) { throw enosys("rename", src); }
    async chmod(path) { throw enosys("chmod", path); }
    async symlink(_target, path) { throw enosys("symlink", path); }
    async link(_existing, path) { throw enosys("link", path); }
    async readlink(path) { throw enosys("readlink", path); }
    async realpath(path) { throw enosys("realpath", path); }
    async utimes(path) { throw enosys("utimes", path); }
  }
  return InMemoryFs;
}
