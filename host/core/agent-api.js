// The agent entry's factory and analysis (owner decision 04/12): `@sentropic/bash/agent` binds them to
// the default entry's classes through the facade's private state; the default closure never imports
// this module.
import { agentReadExecutor, agentResult, authorizeAgentRead, preflight, sealAgentWorkspace,
  snapshotAgentFiles } from "./agent.js";
import { analysisRefusal, analyzeSites } from "./analysis.js";
import { decodeUtf8, utf8, utf8Length } from "./bytes.js";
import { now } from "./clock.js";
import { cancelledResult, execLoop, FsLimit, runAsync } from "./driver.js";
import { bashState, deadlineFor, defineCommand, isObject, seedVolumeLayout, setupReason } from "./facade.js";
import { fsError, fsState } from "./fs.js";
import { DEFAULT_PROFILE, PROFILES, resolveLimits } from "./limits.js";
import { INTERNAL } from "./instance.js";
import { dirname } from "./paths.js";

const fail = (message) => new TypeError(message);

// Only the trusted host supplies the option records. Copy own fields once after validating their names.
function agentOptions(options, allowed) {
  if (!isObject(options)) throw fail("invalid agent option");
  const values = Object.create(null);
  for (const name of Reflect.ownKeys(options)) {
    if (!allowed.includes(name)) throw fail("invalid agent option");
    values[name] = options[name];
  }
  return values;
}

function isAbortSignal(value) {
  try {
    Object.getOwnPropertyDescriptor(AbortSignal.prototype, "aborted").get.call(value);
    return true;
  } catch {
    return false;
  }
}

/** `analyze(bash, script)`: the bounded command-site report for any shell of this package (spec LA1 5.4). */
export async function analyze(bash, script) {
  if (typeof script !== "string") throw fail("the command line must be a string");
  const B = bashState(bash);
  if (!B) throw fail("analyze needs a Bash instance");
  const limits = B.limits;
  const sourceLimit = Math.min(16_384, limits.maxSourceBytes, limits.maxInputBytes);
  // Charge each bounded UTF-16 scan and UTF-8 copy before running it.
  const afterScan = Math.min(100_000, limits.maxWorkUnits) - Math.ceil(script.length / 32);
  if (script.length > sourceLimit || afterScan <= 0) return analysisRefusal("limit");
  const bytes = utf8Length(script);
  const workLimit = afterScan - Math.ceil(bytes / 32);
  if (bytes > sourceLimit || workLimit <= 0) return analysisRefusal("limit");
  const inst = await B.holder.ensure();
  inst.check();
  return analyzeSites(inst, limits, script, workLimit);
}

/** Binds the pilot factory to one entry's `Bash` and `InMemoryFs` classes (spec LA1 5.1-5.3). */
export function agentApi(Bash, InMemoryFs) {
  function createAgentWorkspace(files, profile = DEFAULT_PROFILE, overrides) {
    const limits = resolveLimits(profile, overrides, PROFILES[profile]?.ceiling);
    const { headroom } = PROFILES[profile];
    const snapshot = snapshotAgentFiles(files, limits, headroom);
    const ram = new InMemoryFs(undefined, { [INTERNAL]: {
      profile, maxFileSystemBytes: limits.maxFileSystemBytes, maxStringLength: limits.maxStringLength,
    } });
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
      const inst = state.holder.attachNow();
      if (!inst) throw new TypeError("the kernel module is not compiled yet: call `await Bash.precompile()` first");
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

  function forAgent(options) {
    const { files, read, executionLimitProfile, executionLimits } =
      agentOptions(options, ["files", "read", "executionLimitProfile", "executionLimits"]);
    const command = defineCommand("mcp_read", agentReadExecutor(read), { trusted: false });
    const { fs, ready } = createAgentWorkspace(files, executionLimitProfile, executionLimits);
    const bash = new Bash({ fs, cwd: "/input", commands: ["cat", "grep", "ls", "printf", "pwd"],
      customCommands: [command], executionLimitProfile, executionLimits });
    const B = bashState(bash);
    B.authorizeAgentRead = authorizeAgentRead;
    B.agentExec = async (script, options = {}, started = now()) => {
      const { stdin = "", signal, timeoutMs, stdinKind, rawScript } =
        agentOptions(options, ["stdin", "stdinKind", "rawScript", "signal", "timeoutMs"]);
      if (typeof stdin !== "string" || (signal !== undefined && !isAbortSignal(signal)) ||
          (stdinKind !== undefined && stdinKind !== "text") || (rawScript !== undefined && rawScript !== true)) {
        throw fail("invalid agent option");
      }
      const deadline = deadlineFor(B, timeoutMs, started);
      if (typeof script !== "string") throw fail("the command line must be a string");
      const meter = {};
      const o = { env: [], args: [], rawScript: true, stdin, signal, deadline, meter, preflight };
      const reason = await setupReason(B, o, ready);
      const result = reason ? cancelledResult(B, reason, o) : await runAsync(execLoop(B, script, o));
      return agentResult(result, now() - started, meter);
    };
    return bash;
  }

  return { forAgent, createAgentWorkspace };
}
