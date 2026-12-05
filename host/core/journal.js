// The host journal and `bash.compact()` (spec/lots/L7a.md §5.6): one checkpoint per journaled kernel volume,
// one per journaled shell, and the rebuild of a shell on a fresh store. Imported only by `ext.js`.
import { concat, decodeUtf8, utf8 } from "./bytes.js";
import { fsState, volumeOp } from "./fs.js";

const MIB = 1 << 20;
/** The published checkpoint of each journaled volume, keyed by its stable `InMemoryFs` object. */
const VOLUMES = new WeakMap();

const run = (st, inst, tag, val, path) => volumeOp(st, inst, val === undefined ? { tag } : { tag, val }, tag, path);

function readAll(st, inst, path8, path) {
  const parts = [];
  for (let offset = 0n; ;) {
    const d = run(st, inst, "read-file", { path: path8, offset, len: MIB }, path);
    parts.push(d);
    offset += BigInt(d.length);
    if (d.length < MIB) return concat(parts);
  }
}

/** The descriptor of one stored entry (bytes copied out of Wasm memory), or null when it is gone. A lazy
 * stub keeps its provider uncalled. */
function describe(st, inst, path) {
  const path8 = utf8(path);
  let s;
  try {
    s = run(st, inst, "lstat", path8, path);
  } catch (e) {
    if (e.code === "ENOENT") return null;
    const f = e.raw?.code === "unsupported" && decodeUtf8(e.raw.path).split("\0");
    const entry = f?.length === 5 && st.holder.lazy?.get(f[0] + "\0" + f[1]);
    if (!entry) throw e;
    return { kind: "lazy", lazyLoad: entry.load, mode: entry.mode, mtimeMs: entry.mtimeMs };
  }
  const d = { kind: s.kind, mode: s.mode, mtimeMs: s.mtimeMs, ino: s.ino };
  if (s.kind === "symlink") d.target = run(st, inst, "read-link", path8, path);
  if (s.kind === "file") d.data = readAll(st, inst, path8, path);
  return d;
}

/** Drains the volume's dirty set; the reserved empty-path record is the kernel's refusal (spec 4.2). */
function drain(st, inst, pending) {
  const list = inst.call(() => st.vfs.takeDirty());
  if (list.length === 1 && !list[0].path.length) {
    throw Object.assign(new Error("ENOSPC: no space left on device, checkpoint"), { code: "ENOSPC" });
  }
  for (const c of list) pending.set(decodeUtf8(c.path), c.removed);
}

/**
 * Publishes the pending changes of a journaled volume (spec 5.6.2). The first attachment snapshots the
 * whole tree. Drained paths stay pending on the host until every descriptor is read, then the map is
 * updated in one step; an empty drain keeps the published map.
 */
export function checkpointVolume(vol, fresh) {
  const st = fsState(vol);
  const inst = st.holder.instance;
  if (!inst) return;
  let cp = VOLUMES.get(vol);
  if (!cp) VOLUMES.set(vol, cp = { map: new Map(), pending: new Map() });
  drain(st, inst, cp.pending);
  if (!cp.published || fresh) {
    for (const p of run(st, inst, "all-paths", undefined, "/")) cp.pending.set(decodeUtf8(p), false);
  }
  const next = [];
  for (const [p, removed] of cp.pending) next.push([p, removed ? null : describe(st, inst, p)]);
  const map = fresh ? new Map() : cp.map;
  for (const [p, d] of next) d ? map.set(p, d) : map.delete(p);
  cp.map = map;
  cp.pending.clear();
  cp.published = true;
}

const volumeOf = (B) => (B.userFs ? null : B.volumeFs ?? B.rootFs);

/** The checkpoint of a journaled shell: its volume, then its own working directory and environment. */
function checkpoint(B) {
  const vol = volumeOf(B);
  if (vol) checkpointVolume(vol);
  const inst = B.holder.instance;
  if (inst) B.saved = { cwd: inst.call(() => B.shell.cwd()), env: inst.call(() => B.shell.env()) };
}

/** Turns journaling on once the lazy chunk is loaded: the facade calls `B.jc` around every exec. */
export function journal(B) {
  B.journal = true;
  // After a non-fatal return a failed checkpoint is retried at the next entry; before an entry it aborts it.
  B.jc = (S, r) => {
    if (!r) return checkpoint(S);
    if (!r.fatal) try { checkpoint(S); } catch { /* retried before the next entry */ }
  };
  B.seeded = null;
  try {
    checkpoint(B);
  } catch {
    /* the first exec retries */
  }
}
