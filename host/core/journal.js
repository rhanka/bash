// The host journal and `bash.compact()` (spec/lots/L7a.md §5.6): one checkpoint per journaled kernel volume,
// one per journaled shell, and the rebuild of a shell on a fresh store. Imported only by `ext.js`.
import { concat, decodeUtf8, utf8 } from "./bytes.js";
import { KernelPoisonedError } from "./errors.js";
import { bashState } from "./facade.js";
import { fsError, fsState, volumeOp, writeChunks } from "./fs.js";
import { Holder } from "./holder.js";
import { dirname } from "./paths.js";

/** The published checkpoint of each journaled volume, keyed by its stable `InMemoryFs` object. */
const VOLUMES = new WeakMap();

/** One `vfs.op` on a volume, throwing the POSIX-coded error. */
const run = (st, tag, val, path = "/") => volumeOp(st, st.holder.instance, val ? { tag, val } : { tag }, tag, path);
const order = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const STAGE = "/\u0001journal-stage";
const sorted = (list) => list.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
const paths = (st) => sorted(run(st, "all-paths").map((p) => decodeUtf8(p)));

/** The descriptor of one stored entry (bytes copied out of Wasm memory), or null when it is gone. A lazy
 * stub keeps its provider uncalled. */
function describe(st, path) {
  const path8 = utf8(path);
  let s;
  try {
    s = run(st, "lstat", path8, path);
  } catch (e) {
    const f = e.raw?.code === "unsupported" && decodeUtf8(e.raw.path).split("\0");
    const entry = f && st.holder.lazy?.get(f[0] + "\0" + f[1]);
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
  B.seeded = null;
  try { checkpoint(B); } catch { /* the first exec retries */ }
}

// ------------------------------------------------------------------------------------------- compaction

/** Records a lazy stub's provider under the origin its fresh volume assigned. */
function register(st, token, val, load) {
  const f = decodeUtf8(token).split("\0");
  (st.holder.lazy ??= new Map()).set(f[0] + "\0" + f[1], { ...val, load });
}

/**
 * Installs `tree` on a volume over its seeded layout: layout entries absent from the tree or of another
 * kind go first, then entries in path order (hard links by equal ino, lazy stubs uncalled, an entry under a
 * link staged and renamed so it keeps its literal path), then directory times children first.
 */
function replay(st, inst, tree) {
  for (const p of run(st, "all-paths", undefined, "/").map((p) => decodeUtf8(p)).sort(order).reverse()) {
    const want = tree.get(p)?.kind;
    const is = p === "/" ? "directory" : run(st, "lstat", utf8(p), p).kind;
    if (want !== is && !(want === "lazy" && is === "file")) run(st, "remove", { path: utf8(p), recursive: true, force: true }, p);
  }
  const links = new Map();
  const dirs = [];
  for (const [p, d] of [...tree].sort(([a], [b]) => order(a, b))) {
    const path8 = utf8(p);
    if (d.kind === "directory") {
      if (p !== "/") run(st, "mkdir", { path: path8, recursive: true }, p);
      run(st, "chmod", { path: path8, mode: d.mode }, p);
      dirs.push([path8, d.mtimeMs, p]);
    } else if (d.kind === "symlink") {
      run(st, "symlink", { source: d.target, target: path8, recursive: false }, p);
    } else if (links.has(d.ino)) {
      run(st, "hard-link", { source: links.get(d.ino), target: path8, recursive: false }, p);
    } else {
      const at = tree.get(dirname(p))?.kind === "symlink" ? STAGE : p;
      const at8 = utf8(at);
      if (d.kind === "lazy") {
        const val = { path: at8, mode: d.mode, mtimeMs: d.mtimeMs };
        register(st, run(st, "write-lazy", val, at), val, d.lazyLoad);
      } else {
        writeChunks(st, inst, at8, d.data, { mode: d.mode, mtime: Number(d.mtimeMs) }, false, at);
        links.set(d.ino, path8);
      }
      if (at !== p) run(st, "rename", { source: at8, target: path8, recursive: false }, p);
    }
  }
  for (const [path8, mtimeMs, p] of dirs.reverse()) run(st, "utimes", { path: path8, atimeMs: mtimeMs, mtimeMs }, p);
}

/** The whole tree of a healthy volume, as the journal would publish it. */
function snapshot(vol) {
  const st = fsState(vol);
  const inst = st.holder.instance;
  const tree = new Map();
  for (const p of run(st, "all-paths", undefined, "/").map((p) => decodeUtf8(p))) tree.set(p, describe(st, p));
  return tree;
}

/** A fresh store with the same module, hooks and ceiling. */
async function freshStore(old) {
  const h = new Holder(old.loader, old.hooks, old.ceiling);
  await h.ensure();
  return h;
}

/** Creates the shell of `S` on `vfs`, with its saved working directory and environment. */
function rebind(S, holder, vfs, saved) {
  const inst = holder.instance;
  S.holder = holder;
  S.shell = inst.call(() => inst.engine.Shell.create(vfs, { ...S.config(), cwd: saved.cwd, env: saved.env }));
}

/** Rebuilds a volume on a fresh store from `tree`, creating the given shells on it before the replay. */
async function restore(vol, tree, shells) {
  const st = fsState(vol);
  const holder = await freshStore(st.holder);
  const inst = holder.instance;
  st.holder = holder;
  st.vfs = st.create(inst);
  for (const [S, saved] of shells) rebind(S, holder, st.vfs, saved);
  replay(st, inst, tree);
  // The replay dirt is consumed through the checkpoint, whose identities now follow the fresh volume.
  if (VOLUMES.has(vol)) checkpointVolume(vol, true);
  else inst.call(() => st.vfs.takeDirty());
}

/** Rebuilds the execution store of a shell whose volume is a host mount at `/` (separate or host fs). */
async function rebuildExec(B, saved) {
  const st = fsState(B.rootFs);
  const holder = await freshStore(B.holder);
  st.holder = holder;
  st.vfs = st.create(holder.instance);
  holder.instance.call(() => st.vfs.mountHost(utf8("/"), 1));
  rebind(B, holder, st.vfs, saved);
}

const live = (S) => {
  const inst = S.holder.instance;
  return { cwd: inst.call(() => S.shell.cwd()), env: inst.call(() => S.shell.env()) };
};

/**
 * `bash.compact()` (spec 5.6.3). A healthy shell is rebuilt on a fresh store from its live state, with every
 * shell sharing that store. After a trap, a journaled shell is rebuilt from the checkpoints with zero calls
 * into the poisoned instance; a volume already restored by another shell, or a healthy separate volume, is
 * reused.
 */
export async function compact(bash) {
  const B = bashState(bash);
  if (B.seeded) await B.seeded;
  if (!B.holder.instance && !B.volumeHolder?.instance) return;
  const vol = volumeOf(B);
  const vst = vol && fsState(vol);
  // The volume lives on the shell's own store (default and shared isolation).
  const onStore = vol && !B.volumeHolder;
  const sick = (h) => h?.instance?.poisoned === true;
  if (sick(B.holder) || sick(vst?.holder)) {
    const cp = vol && VOLUMES.get(vol);
    if (!B.journal || !B.saved || (vol && !cp?.published)) throw new KernelPoisonedError();
    if (sick(vst?.holder)) await restore(vol, cp.map, onStore ? [[B, B.saved]] : []);
    else if (onStore) rebind(B, vst.holder, vst.vfs, B.saved);
    if (!onStore && sick(B.holder)) await rebuildExec(B, B.saved);
  } else if (onStore) {
    if (B.journal) checkpoint(B);
    const shells = [...(vst.shells ?? [])].map((w) => w.deref()).filter((S) => S && S !== B && S.holder === B.holder);
    const states = [B, ...shells].map((S) => [S, live(S)]);
    await restore(vol, B.journal ? VOLUMES.get(vol).map : snapshot(vol), states);
  } else {
    if (B.journal) checkpoint(B);
    await rebuildExec(B, live(B));
  }
  if (vol && B.volumeHolder) B.volumeHolder = vst.holder;
}
