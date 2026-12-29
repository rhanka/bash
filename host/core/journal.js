// The host journal and `bash.compact()` (spec/lots/L7a.md §5.6): one checkpoint per journaled kernel volume,
// one per journaled shell, and the rebuild of a shell on a fresh store. Imported only by `ext.js`.
import { concat, decodeUtf8, utf8 } from "./bytes.js";
import { KernelPoisonedError } from "./errors.js";
import { bashState } from "./facade.js";
import { fsError, fsState, lazyKey, volumeOp, writeChunks } from "./fs.js";
import { Holder } from "./holder.js";
import { dirname } from "./paths.js";

/** The published checkpoint of each journaled volume, keyed by its stable `InMemoryFs` object. */
const VOLUMES = new WeakMap();

/** One `vfs.op` on a volume, throwing the POSIX-coded error. */
const run = (st, tag, val, path = "/") => volumeOp(st, st.holder.instance, val ? { tag, val } : { tag }, tag, path);
// The default sort orders strings by UTF-16 code units, like `<`.
const paths = (st) => run(st, "all-paths").map((p) => decodeUtf8(p)).sort();

/** The descriptor of one stored entry (bytes copied out of Wasm memory), or null when it is gone. A lazy
 * stub keeps its provider uncalled. */
function describe(st, path) {
  const path8 = utf8(path);
  let s;
  try {
    s = run(st, "lstat", path8, path);
  } catch (e) {
    const entry = e.raw?.code === "unsupported" && st.holder.lazy?.get(lazyKey(e.raw.path));
    if (entry) return { kind: "lazy", lazyLoad: entry.load, mode: entry.mode, mtimeMs: entry.mtimeMs };
    if (e.code === "ENOENT") return null;
    throw e;
  }
  const d = { kind: s.kind, mode: s.mode, mtimeMs: s.mtimeMs, ino: s.ino };
  if (s.kind === "symlink") d.target = run(st, "read-link", path8, path);
  if (s.kind === "file") {
    const parts = [];
    for (let offset = 0n, n = 1 << 20; n === 1 << 20; offset += BigInt(n)) {
      parts.push(run(st, "read-file", { path: path8, offset, len: 1 << 20 }, path));
      n = parts.at(-1).length;
    }
    d.data = concat(parts);
  }
  return d;
}

/**
 * Publishes the pending changes of a journaled volume (spec 5.6.2). The first attachment (or `fresh`)
 * snapshots the whole tree. Drained paths stay pending on the host until every descriptor is read, then the
 * map is updated in one step; an empty drain keeps the published map. The reserved empty-path record is the
 * kernel's refusal (spec 4.2).
 */
function checkpointVolume(vol, fresh) {
  const st = fsState(vol);
  // An unattached (lazy) volume has nothing to checkpoint yet; it is never attached from here.
  const inst = st.holder.instance;
  if (!inst) return;
  let cp = VOLUMES.get(vol);
  if (!cp) VOLUMES.set(vol, cp = { map: new Map(), pending: new Map() });
  const list = inst.call(() => st.vfs.takeDirty());
  if (list.length === 1 && !list[0].path.length) throw fsError("no-space", "checkpoint", "/");
  for (const c of list) cp.pending.set(decodeUtf8(c.path), c.removed);
  if (!cp.published || fresh) for (const p of paths(st)) cp.pending.set(p, false);
  const next = [...cp.pending].map(([p, removed]) => [p, removed ? null : describe(st, p)]);
  const map = fresh ? new Map() : cp.map;
  for (const [p, d] of next) d ? map.set(p, d) : map.delete(p);
  cp.map = map;
  cp.pending.clear();
  cp.published = true;
}

const volumeOf = (B) => (B.userFs ? null : B.volumeFs ?? B.rootFs);
/** The live working directory and environment (with exported flags) of a shell. */
const state = (S) => {
  const inst = S.holder.instance;
  return { cwd: inst.call(() => S.shell.cwd()), env: inst.call(() => S.shell.env()) };
};

/** The checkpoint of a journaled shell: its volume, then its own working directory and environment. */
function checkpoint(B) {
  const vol = volumeOf(B);
  if (vol) checkpointVolume(vol);
  // A lazy shell that was never used has no live state to keep and is not instantiated for a checkpoint.
  B.holder.attachNow();
  if (B.holder.instance) B.saved = state(B);
}

/** Turns journaling on once the lazy chunk is loaded: the facade calls `B.jc` around every exec. */
export function journal(B) {
  B.journal = true;
  // Before an entry a failed checkpoint aborts it; after a non-fatal return it is retried at the next entry.
  B.jc = (S, r) => {
    if (!r) return checkpoint(S);
    if (!r.fatal) try { checkpoint(S); } catch { /* retried */ }
  };
  // A compaction that already holds the shell's lock releases it.
  if (!B.lock) B.seeded = null;
  try { checkpoint(B); } catch { /* the first exec retries */ }
}

// ------------------------------------------------------------------------------------------- compaction

/**
 * Installs `tree` on a volume over its seeded layout: layout entries absent from the tree or of another
 * kind go first, then entries in path order (hard links by equal ino, lazy stubs uncalled and registered
 * under their fresh origin, an entry under a link staged and renamed so it keeps its literal path), then
 * directory times children first.
 */
function replay(st, tree) {
  for (const p of paths(st).reverse()) {
    const want = tree.get(p)?.kind;
    const is = run(st, "lstat", utf8(p), p).kind;
    if (want !== is && !(want === "lazy" && is === "file")) run(st, "remove", { path: utf8(p), recursive: true, force: true }, p);
  }
  const links = new Map();
  const dirs = [];
  // The staging name is outside the tree, so it never clobbers a guest entry.
  let stage = "/\u0001journal-stage";
  while (tree.has(stage)) stage += "\u0001";
  for (const p of [...tree.keys()].sort()) {
    const d = tree.get(p);
    const path8 = utf8(p);
    const pair = (tag, source) => run(st, tag, { source, target: path8, recursive: false }, p);
    if (d.kind === "directory") {
      run(st, "mkdir", { path: path8, recursive: true }, p);
      run(st, "chmod", { path: path8, mode: d.mode }, p);
      dirs.unshift({ path: path8, atimeMs: d.mtimeMs, mtimeMs: d.mtimeMs });
    } else if (d.kind === "symlink") pair("symlink", d.target);
    else if (links.has(d.ino)) pair("hard-link", links.get(d.ino));
    else {
      const at = tree.get(dirname(p))?.kind === "symlink" ? stage : p;
      const val = { path: utf8(at), mode: d.mode, mtimeMs: d.mtimeMs };
      if (d.data) {
        writeChunks(st, st.holder.instance, val.path, d.data, { mode: d.mode, mtime: Number(d.mtimeMs) }, false, at);
        links.set(d.ino, path8);
      } else {
        (st.holder.lazy ??= new Map()).set(lazyKey(run(st, "write-lazy", val, at)), { ...val, load: d.lazyLoad });
      }
      if (at !== p) pair("rename", val.path);
    }
  }
  for (const val of dirs) run(st, "utimes", val);
}

/** A fresh store with the loader, base hooks and ceiling of `st`. Holder.attach creates a new
 * installer with an empty ready mask. The loader may reuse verified compiled modules. */
async function fresh(st) {
  const holder = new Holder(st.holder.loader, st.holder.hooks, st.holder.ceiling);
  await holder.ensure();
  return holder;
}

/** Moves a volume onto `holder` with an empty Vfs. */
function swap(st, holder) {
  st.holder = holder;
  st.vfs = st.create(holder.instance);
}

/** Creates the shell of `S` on the volume of `st`, with a saved working directory and environment. */
function rebind(S, st, saved) {
  const inst = (S.holder = st.holder).instance;
  S.shell = inst.call(() => inst.engine.Shell.create(st.vfs, { ...S.config(), ...saved }));
}

/** Rebuilds a volume on `holder` from `tree`, creating the given shells on it before the replay. */
function restore(vol, tree, shells, holder) {
  const st = fsState(vol);
  swap(st, holder);
  for (const [S, saved] of shells) rebind(S, st, saved);
  replay(st, tree);
  // The replay dirt is consumed through the checkpoint, whose identities now follow the fresh volume.
  if (VOLUMES.has(vol)) checkpointVolume(vol, true);
  else st.holder.instance.call(() => st.vfs.takeDirty());
}

/** The live shells registered on the volume of `B` (dead references are purged), `B` first. */
function peers(B, vs) {
  const set = vs.shells ?? new Set();
  const out = [B];
  for (const w of set) {
    const S = w.deref();
    if (!S) set.delete(w);
    else if (S !== B) out.push(S);
  }
  return out;
}

/** Resolves once none of `shells` has an async exec in flight; their new execs wait on the lock. */
async function idle(shells) {
  for (let S; (S = shells.find((s) => s.n));) await new Promise((wake) => { S.w = wake; });
}

/**
 * `bash.compact()` (spec 5.6.3), under the volume lock. The facade runs it after the shell's own setup. It
 * locks every shell on the volume at once, so their new `exec`, `readFile` and `writeFile` wait and
 * `execSync` is refused until it ends; compactions on one volume run one after the other.
 */
export async function compact(bash) {
  const B = bashState(bash);
  // A deferred default shell that was never used has no store to compact and none to rebuild: nothing
  // is instantiated for it. Every other holder, an eager or browser one included, keeps today's path.
  // A failed deferred attach is reported, never skipped as an unused shell.
  if (B.holder.failed) throw B.holder.failed[0];
  if (B.holder.deferred && !B.holder.instance && !B.volumeHolder?.instance) return;
  const vs = fsState(B.volumeFs ?? B.rootFs);
  const shells = peers(B, vs);
  let open;
  const lock = new Promise((resolve) => { open = resolve; });
  // The volume keeps its last lock; compactions on it run one after the other.
  const prev = vs.compacting;
  vs.compacting = lock;
  for (const S of shells) {
    S.seeded = S === B ? lock : Promise.all([S.seeded, lock]).catch(() => {});
    S.lock = lock;
  }
  try {
    await prev;
    await rebuild(B, shells);
  } finally {
    for (const S of shells) if (S.lock === lock) S.seeded = S.lock = null;
    open();
  }
}

/**
 * A healthy shell is rebuilt on a fresh store from its live state, with every shell sharing that store, once
 * their in-flight execs return: nothing awaits between that point and the swap. After a trap, a journaled
 * shell is rebuilt from the checkpoints with zero calls into the poisoned instance; a volume already restored
 * by another shell, or a healthy separate volume, is reused. A shell whose volume is a host mount at `/`
 * (separate or host fs) rebuilds its execution store.
 */
async function rebuild(B, shells) {
  if (!B.holder.instance && !B.volumeHolder?.instance) return;
  const vol = volumeOf(B);
  const vst = vol && fsState(vol);
  // The volume lives on the shell's own store (default and shared isolation).
  const onStore = vol && !B.volumeHolder;
  const sick = (h) => h?.instance?.poisoned;
  const st = onStore ? vst : fsState(B.rootFs);
  let saved = B.saved;
  let holder;
  if (sick(B.holder) || sick(vst?.holder)) {
    const cp = vol && VOLUMES.get(vol);
    if (!B.journal || !saved || (vol && !cp?.published)) throw new KernelPoisonedError();
    if (sick(vst?.holder)) {
      const old = vst.holder;
      restore(vol, cp.map, onStore ? [[B, saved]] : [], await fresh(vst));
      for (const S of shells) if (S.volumeHolder === old) S.volumeHolder = vst.holder;
    } else if (onStore) rebind(B, vst, saved);
    if (onStore || !sick(B.holder)) return;
    holder = await fresh(st);
  } else {
    holder = await fresh(st);
    const same = onStore ? shells.filter((S) => S.holder === B.holder) : [B];
    await idle(same);
    if (B.journal) checkpoint(B);
    if (onStore) {
      const tree = B.journal ? VOLUMES.get(vol).map : new Map(paths(vst).map((p) => [p, describe(vst, p)]));
      return restore(vol, tree, same.map((S) => [S, state(S)]), holder);
    }
    saved = state(B);
  }
  swap(st, holder);
  st.holder.instance.call(() => st.vfs.mountHost(utf8("/"), 1));
  rebind(B, st, saved);
}
