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
  return Object.assign(new Error(`${errno}: ${text}, ${syscall} '${path}'`), { code: errno, syscall, path });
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
 * (a lazy stub reports its token there, spec 5.4). `reserve` announces the final size of a chunked
 * write on its first chunk; the binding then reports `{ result, visited }`.
 */
export function volumeOp(st, inst, req, syscall, path, reserve) {
  let r = inst.call(() => st.vfs.op(req, reserve, reserve));
  r = r.result ?? r;
  if (r.tag === "ok") return r.val.val;
  throw Object.assign(fsError(r.val.code, syscall, path), { raw: r.val });
}

/** The UTF-8 bytes of a guest path within the string limits of its volume. */
export function pathBytes(st, path, syscall) {
  st.holder.instance?.check();
  if (stringLimit([path], st.maxStringLength, st.headroom)) throw fsError("too-large", syscall, path);
  return utf8(path);
}

/**
 * Writes `bytes` in chunks of at most 1 MiB, as one whole write or one append. The first chunk reserves
 * `reserve` bytes in all, so a write that cannot fit the cap leaves the prior bytes (spec 5.2.2).
 */
export function writeChunks(st, inst, path8, bytes, meta, append, p, reserve = bytes.length) {
  let pos = 0;
  do {
    const data = bytes.subarray(pos, pos + MIB);
    volumeOp(st, inst, {
      tag: "write-file",
      val: { path: path8, data, offset: append ? undefined : BigInt(pos), truncate: !pos && !append, mode: meta?.mode, mtimeMs: toMs(meta?.mtime) ?? BigInt(Date.now()) },
    }, "open", p, pos ? undefined : BigInt(reserve));
    pos += data.length;
  } while (pos < bytes.length);
}

export const toMs = (v) => v instanceof Date ? BigInt(v.getTime()) : typeof v === "number" ? BigInt(Math.trunc(v)) : undefined;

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
/** The registry key of a lazy token: its origin volume and registration fields. */
export const lazyKey = (token) => decodeUtf8(token).split("\0", 2).join("\0");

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
     * @param {{ maxTotalBytes?: number }} [options] public options; the facade passes `[INTERNAL]`
     */
    constructor(initialFiles, options) {
      // Internal callers (the facade, the agent API, tests) pass their options under `[INTERNAL]`.
      const internal = options?.[INTERNAL];
      let cap;
      if (!internal) {
        // A null options value throws TypeError here; a value without the property takes the default.
        cap = (options === undefined ? {} : options).maxTotalBytes ?? 2 ** 30;
        if (!Number.isSafeInteger(cap) || cap < 0) throw new RangeError("InMemoryFs: invalid maxTotalBytes");
      }
      const hooks = internal?.hooks;
      const profile = internal?.profile ?? DEFAULT_PROFILE;
      const limits = profileLimits(profile);
      // A standalone volume sits on a normal-ceiling store so the default 1 GiB cap fits (spec 5.2.2).
      const ceiling = hooks?.ceilingBytes ?? PROFILES[internal ? profile : "normal"].ceiling;
      const maxBytes = internal?.maxFileSystemBytes ??
        (internal ? limits.maxFileSystemBytes : Math.min(ceiling - PROFILES.normal.headroom, cap + MIB));
      // A caller-provided holder co-locates this volume with an execution store
      // (L7c separate mode); otherwise the volume owns a fresh VFS-only store.
      // `deferVfs` (L2c restorable default) propagates to the holder so the first
      // attach skips the eager `configure`; the restore-first staged function owns
      // store creation instead. OD12 (a): the shipped kernel carries no snapshot, so
      // `createFacade` sets it only when the loaded core exports `__restore_default`.
      // `deferAttach` makes that holder deferred (owner decision: deferred instantiation):
      // `new Bash()` builds the layout queue here and instantiates nothing.
      const holder = internal?.holder ?? new Holder(loader, hooks, ceiling,
        { expectRestore: internal?.deferVfs === true, deferred: internal?.deferAttach === true });
      const st = {
        holder, vfs: null, owner: internal?.owner ?? null,
        maxStringLength: internal?.maxStringLength ?? limits.maxStringLength,
        headroom: PROFILES[profile].headroom,
      };
      STATE.set(this, st);
      // `create` also rebuilds the volume on a fresh store (`bash.compact()`, spec 5.6.3).
      st.create = (inst) => inst.call(() => inst.engine.Vfs.create(BigInt(maxBytes), internal ? undefined : BigInt(cap)));
      // A restorable shell defers volume creation to the restore-first staged function, which
      // populates `st.vfs` from the restored handles (or from ordinary setup on refusal).
      if (!internal?.deferVfs) holder.stage((inst) => { st.vfs = st.create(inst); });
      if (initialFiles !== undefined) addFiles(this, initialFiles);
    }

    /**
     * Runs `fn(instance)`. A lazy holder attaches here first, so a synchronous write lands before the call
     * returns and a later synchronous read of the same volume sees it; only a holder with no compiled module
     * yet stages `fn` ahead of compilation.
     */
    #sync(fn) {
      const holder = STATE.get(this).holder;
      const inst = holder.attachNow();
      if (!inst) return holder.stage(fn);
      inst.check();
      return fn(inst);
    }

    mkdirSync(path, options) {
      const st = STATE.get(this);
      const p = resolve("/", path);
      const val = { path: pathBytes(st, p, "mkdir"), recursive: !!options?.recursive, mode: options?.mode };
      this.#sync((inst) => volumeOp(st, inst, { tag: "mkdir", val }, "mkdir", p));
    }

    /** `options` is an encoding or `{ encoding, mode?, mtime? }`; `meta` gives `{ mode?, mtime? }`. */
    writeFileSync(path, content, options, meta) {
      const st = STATE.get(this);
      const p = resolve("/", path);
      const bytes = encodeContent(content, encodingOf(options));
      const path8 = pathBytes(st, p, "open");
      this.#sync((inst) => writeChunks(st, inst, path8, bytes, meta ?? options, false, p));
    }

    /** Installs a lazy file: `load` runs at the first read (spec 5.4). */
    writeFileLazy(path, load, options) {
      const st = STATE.get(this);
      const p = resolve("/", path);
      const val = { path: pathBytes(st, p, "open"), mode: options?.mode ?? 0o644, mtimeMs: toMs(options?.mtime) ?? BigInt(Date.now()) };
      this.#sync((inst) => {
        // The origin (volume, registration) names the provider for its whole lifetime.
        (st.holder.lazy ??= new Map()).set(lazyKey(volumeOp(st, inst, { tag: "write-lazy", val }, "open", p)), { ...val, load });
      });
    }

    resolvePath(base, path) {
      return resolve(base, path);
    }

    getAllPaths() {
      const st = STATE.get(this);
      const inst = st.holder.attachNow();
      if (!inst) throw new TypeError("the kernel module is not compiled yet: call `await Bash.precompile()` before synchronous reads");
      inst.check();
      return volumeOp(st, inst, { tag: "all-paths" }, "readdir", "/").map((p) => decodeUtf8(p));
    }
  }
  return forward(InMemoryFs, "memfs");
}
