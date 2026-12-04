// The agent entry's factory and analysis (owner decision 04/12): `@sentropic/bash/agent` binds them to
// the default entry's classes through the facade's private state; the default closure never imports
// this module.
import { sealAgentWorkspace, snapshotAgentFiles } from "./agent.js";
import { decodeUtf8, utf8 } from "./bytes.js";
import { FsLimit } from "./driver.js";
import { seedVolumeLayout } from "./facade.js";
import { fsError, fsState } from "./fs.js";
import { DEFAULT_PROFILE, PROFILES, resolveLimits } from "./limits.js";
import { dirname } from "./paths.js";

/** Binds the pilot factory to one entry's `Bash` and `InMemoryFs` classes (spec LA1 5.1-5.3). */
export function agentApi(Bash, InMemoryFs) {
  function createAgentWorkspace(files, profile = DEFAULT_PROFILE, overrides) {
    const limits = resolveLimits(profile, overrides, PROFILES[profile]?.ceiling);
    const { headroom } = PROFILES[profile];
    const snapshot = snapshotAgentFiles(files, limits, headroom);
    const ram = new InMemoryFs(undefined, {
      profile, maxFileSystemBytes: limits.maxFileSystemBytes, maxStringLength: limits.maxStringLength,
    });
    const state = fsState(ram);
    const ready = (async () => {
      const inst = await state.holder.ensure();
      const commandNames = ["cat", "grep", "ls", "printf", "pwd", "mcp_read"];
      seedVolumeLayout(state.vfs, inst, { cwd: "/input", commandNames });
      ram.mkdirSync("/scratch");
      let operations = 0;
      for (const [path, bytes] of snapshot) {
        ram.mkdirSync(dirname(path), { recursive: true });
        const encoded = utf8(path);
        let offset = 0;
        do {
          if (++operations % 64 === 0) await new Promise((resolve) => setTimeout(resolve, 0));
          const data = bytes.subarray(offset, offset + 65_536);
          const r = inst.call(() => state.vfs.op({ tag: "write-file", val: {
            path: encoded, data, offset: BigInt(offset), truncate: offset === 0, mode: 0o644, mtimeMs: 0n,
          } }));
          if (r.tag === "err") throw fsError(r.val.code, "write", path);
          offset += data.length;
        } while (offset < bytes.length);
        snapshot.delete(path);
      }
    })().catch((error) => {
      state.holder.instance?.poison();
      throw error;
    }).finally(() => snapshot.clear());
    ready.catch(() => {});
    const readDir = (path) => {
      const inst = state.holder.instance;
      const { result, visited } = inst.call(() => state.vfs.op({ tag: "read-dir", val: utf8(path) },
        BigInt(limits.maxTraversalWork), BigInt(limits.maxTraversalEntries)));
      if (visited < 0n || (result.tag === "err" && result.val.code === "too-large")) {
        throw new FsLimit(visited < 0n ? "maxTraversalEntries" : "maxTraversalWork");
      }
      if (result.tag === "err") throw fsError(result.val.code, "readdir", path);
      return result.val.val.map(({ name, kind }) => ({
        name: decodeUtf8(name), isFile: kind === "file", isDirectory: kind === "directory", isSymbolicLink: kind === "symlink",
      }));
    };
    return { fs: sealAgentWorkspace(ram, ready, limits, headroom, readDir, fsError), ready };
  }

  return { createAgentWorkspace };
}
