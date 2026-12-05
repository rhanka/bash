// `MountableFs` (spec/lots/L7a.md §5.5): the synchronous mount surface. The asynchronous router
// methods live in the lazy chunk (`vfs-ext.js`, spec L7a §1).
import { forward, fsError } from "./fs.js";
import { resolvePath } from "./paths.js";

const STATE = new WeakMap();

/** Private state `{ base, mounts, gen }` of a branded `MountableFs`, or undefined. */
export const mountableState = (fs) => STATE.get(fs);

/** The owning filesystem of a guest path: `{ fs, rel, mp, norm }` (`mp` is undefined on the base). */
export function route(st, path) {
  if (String(path).includes("\0")) throw fsError("not-found", "access", path);
  const norm = resolvePath("/", path);
  for (const [mp, fs] of st.mounts) {
    if (norm === mp || norm.startsWith(mp + "/")) return { fs, rel: norm.slice(mp.length) || "/", mp, norm };
  }
  return { fs: st.base, rel: norm, norm };
}

/** A synchronous method routed to the owning filesystem, or ENOSYS when it has none. */
function routed(self, name, syscall, path, ...args) {
  const { fs, rel } = route(STATE.get(self), path);
  if (typeof fs[name] !== "function") throw fsError("unsupported", syscall, path);
  return fs[name](rel, ...args);
}

/** Builds the class over the facade's `InMemoryFs` (the default base). */
export function createMountableFs(InMemoryFs) {
  class MountableFs {
    constructor(options) {
      STATE.set(this, { base: options?.base ?? new InMemoryFs(), mounts: new Map(), gen: 0 });
      for (const m of options?.mounts ?? []) this.mount(m.mountPoint, m.filesystem);
    }

    mount(mountPoint, filesystem) {
      if (mountPoint.split("/").some((s) => s === "." || s === "..")) {
        throw new Error(`Invalid mount point '${mountPoint}': contains '.' or '..' segments`);
      }
      const norm = resolvePath("/", mountPoint);
      if (norm === "/") throw new Error("Cannot mount at root '/'");
      const st = STATE.get(this);
      for (const e of st.mounts.keys()) {
        if (norm.startsWith(e + "/")) throw new Error(`Cannot mount at '${norm}': inside existing mount '${e}'`);
        if (e.startsWith(norm + "/")) throw new Error(`Cannot mount at '${norm}': would contain existing mount '${e}'`);
      }
      st.mounts.set(norm, filesystem);
      st.gen++;
    }

    unmount(mountPoint) {
      const st = STATE.get(this);
      if (!st.mounts.delete(resolvePath("/", mountPoint))) throw new Error(`No filesystem mounted at '${mountPoint}'`);
      st.gen++;
    }

    getMounts() {
      return Array.from(STATE.get(this).mounts, ([mountPoint, filesystem]) => ({ mountPoint, filesystem }));
    }

    isMountPoint(path) {
      return STATE.get(this).mounts.has(resolvePath("/", path));
    }

    mkdirSync(path, options) {
      routed(this, "mkdirSync", "mkdir", path, options);
    }

    writeFileSync(path, content, options) {
      routed(this, "writeFileSync", "write", path, content, options);
    }

    resolvePath(base, path) {
      return resolvePath(base, path);
    }

    getAllPaths() {
      const { base, mounts } = STATE.get(this);
      const out = new Set(base.getAllPaths());
      for (const [mp, fs] of mounts) {
        for (let i = mp.indexOf("/", 1); i > 0; i = mp.indexOf("/", i + 1)) out.add(mp.slice(0, i));
        for (const p of fs.getAllPaths()) out.add(p === "/" ? mp : mp + p);
      }
      return [...out].sort();
    }
  }
  // The standalone router omits the optional `readdirWithFileTypes` (spec 5.5.1).
  return forward(MountableFs, "router", "readdirWithFileTypes");
}
