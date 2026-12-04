import { COMMAND_NAMES } from "../../dist/js/kernel/commands.js";
// The facade: `Bash`, `defineCommand` and the name helpers (spec 7.1-7.3), bound to a loader.
import { admitAgentScript, agentReadExecutor, agentResult, authorizeAgentRead,
  sealAgentWorkspace, snapshotAgentFiles } from "./agent.js";
import { analysisRefusal } from "./analysis.js";
import { decodeUtf8, unsafeBytesFromLatin1, utf8, utf8Length } from "./bytes.js";
import { anySignal, cancelReason, cancelledResult, envToObject, execLoop, FsLimit, markKernelVolume, now,
  nullObject, raceExec, runAsync, runSync } from "./driver.js";
import { AsyncCapabilityError, NotSupportedError } from "./errors.js";
import { addFiles, createInMemoryFs, fsError, fsState } from "./fs.js";
import { Holder } from "./holder.js";
import { DEFAULT_PROFILE, PROFILE_NAMES, PROFILES, resolveLimits, stringLimit } from "./limits.js";
import { dirname, resolvePath } from "./paths.js";
import { INTERNAL } from "./instance.js";
import { PREDICATE_OPTIONS, isDefaultSnapshotConfig } from "./snapshot.js";

const OPTION_NAMES = new Set([
  "files", "env", "cwd", "fs", "isolation", "executionLimits", "executionLimitProfile", "maxCallDepth", "maxCommandCount", "maxLoopIterations",
  "fetch", "network", "python", "javascript", "commands", "sleep", "customCommands", "logger", "trace", "coverage", "defenseInDepth", "processInfo",
]);

function fail(message) {
  return new TypeError(message);
}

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

function analyzeSites(inst, limits, script, work, meter) {
  if (!inst.util?.analyzeSites) return analysisRefusal("opaque");
  return inst.call(() => inst.util.analyzeSites(utf8(script), work,
    Math.min(0xffffffff, limits.maxLiveBytes), Math.min(16_384, limits.maxHeredocSize), meter));
}

function deadlineFor(B, timeoutMs, start) {
  if (timeoutMs !== undefined && (!Number.isSafeInteger(timeoutMs) || timeoutMs < 0)) {
    throw fail("timeoutMs must be a nonnegative safe integer");
  }
  const ceiling = B.limits.maxExecutionTimeMs;
  return start + Math.min(timeoutMs ?? ceiling, ceiling);
}

async function setupReason(B, control, ready) {
  if (ready || B.seeded || !B.holder.instance || (B.volumeHolder && !B.volumeHolder.instance)) {
    const setup = (async () => {
      if (ready) await ready;
      if (B.seeded) await B.seeded;
      if (B.volumeHolder) await B.volumeHolder.ensure();
      await B.holder.ensure();
    })();
    const result = await raceExec(control, setup);
    if (result.kind === "err") throw result.error;
    if (result.kind === "abort") return "aborted";
    if (result.kind === "deadline") return "deadline";
  }
  return cancelReason(control);
}

function isObject(v) {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}

function stringRecord(v, what) {
  if (!isObject(v)) throw fail(`${what} must be an object of strings`);
  const out = [];
  for (const [k, val] of Object.entries(v)) {
    if (typeof val !== "string") throw fail(`${what}.${k} must be a string`);
    out.push([k, val]);
  }
  return out;
}

/** Initial environment in the order of spec 7.2. */
function initialEnvEntries(cwd, home, userEnv) {
  return [...new Map([
    ["HOME", home],
    ["PATH", "/usr/bin:/bin"],
    ["IFS", " \t\n"],
    ["OSTYPE", "linux-gnu"],
    ["MACHTYPE", "x86_64-pc-linux-gnu"],
    ["HOSTTYPE", "x86_64"],
    ["HOSTNAME", "localhost"],
    ["PWD", cwd],
    ["OLDPWD", cwd],
    ["OPTIND", "1"],
    ...userEnv.filter(([key]) => key !== "SHELLOPTS" && key !== "BASHOPTS"),
    ["SHELLOPTS", "braceexpand:hashall:interactive-comments"],
    ["BASHOPTS", "globskipdots"],
  ])];
}

/** Validates a command (Command or LazyCommand). */
function checkCommand(c) {
  if (!isObject(c)) throw fail("a custom command must be an object");
  if (typeof c.name !== "string" || c.name === "" || /[\s/]/.test(c.name)) throw fail("a custom command needs a name without spaces or slashes");
  if (typeof c.execute !== "function" && typeof c.load !== "function") throw fail(`custom command ${c.name} needs an execute or a load function`);
  if (c.trusted !== undefined && typeof c.trusted !== "boolean") throw fail(`custom command ${c.name}: trusted must be a boolean`);
}

/** Creates `defineCommand` result objects. */
export function defineCommand(name, execute, options) {
  const c = { name, execute, trusted: options?.trusted };
  checkCommand(c);
  return c;
}

export function createAgentRead(read) {
  return defineCommand("mcp_read", agentReadExecutor(read), { trusted: false });
}

export const getCommandNames = () => [...COMMAND_NAMES];
export const getNetworkCommandNames = () => ["curl"];
export const getPythonCommandNames = () => ["python3", "python"];
export const getJavaScriptCommandNames = () => ["js-exec", "node"];

const SYS_DIRS = ["/bin", "/usr", "/usr/bin", "/dev", "/dev/fd", "/proc", "/proc/self", "/proc/self/fd"];
const DEV_NAMES = ["null", "zero", "stdin", "stdout", "stderr"];
const isValidStub = (name) => name !== "" && !name.includes("/") && name !== "." && name !== "..";
const stubText = (name) => `#!/bin/bash\n# Built-in command: ${name}\n`;

function procEntries(processInfo) {
  const { pid = 1, ppid = 0, uid = 1000, gid = 1000 } = processInfo ?? {};
  return [
    ["/proc/version", "Linux version 5.15.0-generic (just-bash) #1 SMP PREEMPT\n"],
    ["/proc/self/exe", "/bin/bash"],
    ["/proc/self/cmdline", "bash\0"],
    ["/proc/self/comm", "bash\n"],
    ["/proc/self/status", `Name:\tbash\nState:\tR (running)\nPid:\t${pid}\nPPid:\t${ppid}\nUid:\t${uid}\t${uid}\t${uid}\t${uid}\nGid:\t${gid}\t${gid}\t${gid}\t${gid}\n`],
    ...["stdin", "stdout", "stderr"].map((name, fd) => [`/proc/self/fd/${fd}`, `/dev/${name}`]),
  ];
}

function ignoreUnimplemented(operation) {
  try {
    operation();
  } catch (error) {
    if (!String(error?.message).startsWith("ENOSYS")) throw error;
  }
}

function seedHostLayout(fs, defaultLayout, cwd, processInfo, commands) {
  if (typeof fs?.mkdirSync !== "function" || typeof fs.writeFileSync !== "function") return;
  const mkdir = (path) => ignoreUnimplemented(() => fs.mkdirSync(path, { recursive: true }));
  const write = (path, contents) => ignoreUnimplemented(() => fs.writeFileSync(path, contents));
  mkdir("/bin");
  mkdir("/usr/bin");
  if (defaultLayout) {
    mkdir("/home/user");
    mkdir("/tmp");
  }
  mkdir("/dev");
  mkdir("/dev/fd");
  for (const name of DEV_NAMES) write(`/dev/${name}`, "");
  mkdir("/proc/self/fd");
  for (const [path, contents] of procEntries(processInfo)) write(path, contents);
  if (cwd !== "/" && (!defaultLayout || cwd !== "/home/user")) mkdir(cwd);
  for (const name of commands) seedHostCommand(fs, name);
}

/**
 * Seeds `options.files` into a host-backed `fs`, which the kernel mount at `/`
 * would otherwise shadow. Entries are validated now (throwing in the
 * constructor like `addFiles`); adapters with synchronous methods seed
 * immediately, others seed in the background while `exec`/`readFile`/`writeFile`
 * wait for the returned promise.
 */
function seedUserFiles(fs, files, base) {
  if (!isObject(files)) throw new TypeError("initial files must be an object");
  const entries = [];
  for (const [path, value] of Object.entries(files)) {
    if (typeof value === "function") throw new TypeError("files: lazy content is not supported on a host fs");
    const content = value !== null && typeof value === "object" && !(value instanceof Uint8Array) ? value.content : value;
    if (typeof content !== "string" && !(content instanceof Uint8Array)) throw new TypeError(`files: the content of ${path} must be a string or bytes`);
    entries.push([resolvePath(base, path), content]);
  }
  if (typeof fs?.mkdirSync === "function" && typeof fs?.writeFileSync === "function") {
    for (const [p, content] of entries) {
      const dir = dirname(p);
      if (dir !== "/") fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(p, content);
    }
    return null;
  }
  const pending = (async () => {
    for (const [p, content] of entries) {
      const dir = dirname(p);
      if (dir !== "/") await fs.mkdir(dir, { recursive: true });
      await fs.writeFile(p, content);
    }
  })();
  pending.catch(() => {});
  return pending;
}

function seedHostCommand(fs, name) {
  if (typeof fs?.mkdirSync !== "function" || typeof fs.writeFileSync !== "function" || name.startsWith("__") || !isValidStub(name)) return;
  const content = stubText(name);
  for (const dir of ["/bin", "/usr/bin"]) ignoreUnimplemented(() => fs.writeFileSync(`${dir}/${name}`, content));
}

/**
 * Issues the L2 section 5.2 layout against a branded volume through the owning
 * Vfs's internal `vfs.op`, bypassing the public FS methods (overrides included).
 * Same bytes and order as `Shell::create`: system directories, default home/tmp,
 * device and proc entries, the working directory, then command stubs in both
 * `/bin` and `/usr/bin`. Runs synchronously on a ready store, or staged on the
 * volume's single ordered queue before compilation.
 */
function volWrite(vfs, inst, path, contents) {
  return inst.call(() => vfs.op({
    tag: "write-file",
    val: { path: utf8(path), data: utf8(contents), offset: 0n, truncate: true, mode: 0o644, mtimeMs: 0n },
  }));
}

function seedVolumeLayout(vfs, inst, { defaultLayout, cwd, processInfo, commandNames }) {
  const mkdir = (path) => {
    const r = inst.call(() => vfs.op({ tag: "mkdir", val: { path: utf8(path), recursive: true, mode: 0o755 } }));
    if (r.tag === "err") throw fsError(r.val.code, "mkdir", path);
  };
  const write = (path, contents) => {
    const r = volWrite(vfs, inst, path, contents);
    if (r.tag === "err") throw fsError(r.val.code, "open", path);
  };
  // Atomicity: stat every system directory before creating any, mirroring
  // `Shell::layout` — a file collision fails before earlier directories exist.
  for (const dir of SYS_DIRS) {
    const s = inst.call(() => vfs.op({ tag: "stat", val: utf8(dir) }));
    if (s.tag === "ok" && s.val.val.kind === "file") throw fsError("exists", "mkdir", dir);
  }
  for (const dir of SYS_DIRS) mkdir(dir);
  if (defaultLayout) {
    mkdir("/home/user");
    mkdir("/tmp");
  }
  for (const name of DEV_NAMES) write(`/dev/${name}`, "");
  for (const [path, contents] of procEntries(processInfo)) write(path, contents);
  try {
    mkdir(cwd);
  } catch {
    /* the working directory is best-effort, as in `Shell::create` */
  }
  seedVolumeStubs(vfs, inst, commandNames);
}

/** Writes one registering command's stubs to a branded volume (best-effort). */
function seedVolumeStubs(vfs, inst, names) {
  for (const name of names) {
    if (!isValidStub(name)) continue;
    try {
      const text = stubText(name);
      for (const dir of ["/bin", "/usr/bin"]) volWrite(vfs, inst, `${dir}/${name}`, text);
    } catch {
      /* stub writes are best-effort, as in `Shell::create` */
    }
  }
}

/**
 * Builds the facade classes for one loader.
 * @param {{ syncModule(): any, asyncModule(): Promise<any>, precompile(source?: unknown): Promise<void> }} loader
 */
export function createFacade(loader, { browser = false } = {}) {
  const InMemoryFs = createInMemoryFs(loader);
  const STATE = new WeakMap();

  class Bash {
    constructor(options = {}) {
      if (!isObject(options)) throw fail("options must be an object");
      for (const k of Object.keys(options)) if (!OPTION_NAMES.has(k)) throw fail(`unknown option ${k}`);
      const hooks = options[INTERNAL];
      // Single-read snapshot of every classified option: a hostile getter observes one read
      // per property. Every later use reads `v`, never `options`, so the predicate classifies
      // exactly the validated configuration (spec L2c 4.5).
      const v = Object.create(null);
      for (const k of OPTION_NAMES) v[k] = options[k];
      const profile = v.executionLimitProfile ?? DEFAULT_PROFILE;
      if (!PROFILE_NAMES.includes(profile)) throw fail(`executionLimitProfile: unknown profile ${String(profile)}`);
      if (v.cwd !== undefined && typeof v.cwd !== "string") throw fail("cwd must be a string");
      const userEnv = v.env === undefined ? [] : stringRecord(v.env, "env");
      for (const k of ["files", "executionLimits", "network", "processInfo", "fs"]) {
        if (v[k] !== undefined && !isObject(v[k])) throw fail(`${k} must be an object`);
      }
      const overrides = Object.assign(nullObject(), v.executionLimits ?? {});
      for (const alias of ["maxCallDepth", "maxCommandCount", "maxLoopIterations"]) {
        if (v[alias] !== undefined) {
          if (typeof v[alias] !== "number") throw fail(`${alias} must be a number`);
          overrides[alias] = v[alias];
        }
      }
      for (const name of ["fetch", "sleep", "trace"]) {
        if (v[name] !== undefined && typeof v[name] !== "function") throw fail(`${name} must be a function`);
      }
      if (v.commands !== undefined && (!Array.isArray(v.commands) || v.commands.some((c) => typeof c !== "string"))) throw fail("commands must be an array of strings");
      if (v.logger !== undefined && (!isObject(v.logger) || typeof v.logger.info !== "function" || typeof v.logger.debug !== "function")) throw fail("logger needs info and debug functions");
      if (v.coverage !== undefined && (!isObject(v.coverage) || typeof v.coverage.hit !== "function")) throw fail("coverage needs a hit function");
      if (v.customCommands !== undefined && !Array.isArray(v.customCommands)) throw fail("customCommands must be an array");
      const customs = v.customCommands ?? [];
      customs.forEach(checkCommand);

      // The filesystem and its instance. A branded volume is an `InMemoryFs` with
      // facade-private state; a prototype or a lookalike gives no synchronous
      // kernel capability and stays on the host-adapter path. Every read below uses
      // the single-read snapshot `v`, never `options`, so a hostile getter observes
      // one read per property and the predicate classifies the validated config.
      const given = v.fs;
      const branded = given instanceof InMemoryFs && fsState(given) ? given : null;
      const userFs = branded ? null : (given ?? null);
      // Omitted/undefined means "separate"; any other value (including null) throws.
      const isolation = v.isolation === undefined ? "separate" : v.isolation;
      if (isolation !== "separate" && isolation !== "shared") throw fail('isolation must be "separate" or "shared"');
      if (isolation === "shared" && given !== undefined && !branded) throw fail('isolation "shared" needs a kernel-backed InMemoryFs');
      const separate = branded && isolation === "separate";
      const volumeHolder = branded ? fsState(branded).holder : null;
      const effective = hooks?.ceilingBytes ?? Math.max(isolation === "shared" && volumeHolder ? volumeHolder.ceiling : 0, PROFILES[profile].ceiling);
      const limits = resolveLimits(profile, overrides, effective);
      const hasFiles = v.files !== undefined;
      const defaultLayout = !v.cwd && !v.files;
      const home = defaultLayout ? "/home/user" : "/";
      const cwd = v.cwd || home;
      const initialCwd = resolvePath("/", cwd);
      const envEntries = initialEnvEntries(initialCwd, home, userEnv);
      const commands = [...(v.commands ?? []), ...customs.map((c) => c.name)];
      const exported = new Set(["HOME", "PATH", "PWD", "OLDPWD", ...userEnv.map(([key]) => key)]);
      if (hasFiles && !branded) {
        const paths = new Set(Object.keys(v.files).map((path) => resolvePath(initialCwd, path)));
        const conflict = SYS_DIRS.find((path) => paths.has(path));
        if (conflict) throw new Error("EEXIST: file already exists, mkdir '" + conflict + "'");
      }
      const headroom = PROFILES[profile].headroom;
      const limit = stringLimit([...userEnv.flat(), ...commands, v.cwd === undefined ? "" : initialCwd], limits.maxStringLength, headroom) ??
        stringLimit([...envEntries.flat(), ...commands, initialCwd, ...Object.keys(overrides)], Infinity, headroom,
          envEntries.length * 20 + commands.length * 8 + Object.keys(overrides).length * 16);
      if (limit) throw new RangeError(`shell configuration: ${limit} exceeded`);

      // Provenance and predicate for the Wasm-owned default snapshot (spec L2c 4.5-4.6): only
      // the default binding with the package's own production loader core may restore, and only
      // for a validated ordinary `contain` default. Any `fs`, explicit `isolation`, or host
      // mount takes the ordinary path. Eligibility is decided before any heavy work; the
      // restorable path defers the shellConfig encoding to the fallback.
      const bindingRestore = loader.defaultBinding === true && loader.customized !== true;
      const restorable = bindingRestore && given === undefined && userFs === null && !separate && !branded && isDefaultSnapshotConfig({
        profile,
        overridesEmpty: Object.keys(overrides).length === 0,
        ceiling: effective,
        // Only behavior-changing internal overrides disqualify; passive observers do not.
        // The snapshot capture tool forces ordinary setup explicitly.
        hasHooks: hooks !== undefined && (hooks.kernel !== undefined ||
          hooks.moduleProvider !== undefined || hooks.ceilingBytes !== undefined ||
          hooks.snapshotCapture === true),
        present: Object.fromEntries(PREDICATE_OPTIONS.map((name) => [name, v[name] !== undefined])),
        loggerPresent: v.logger !== undefined,
      });
      // A supplied volume keeps its contents: `files` only affects the default
      // cwd/layout choice. A separate shell gets a fresh execution holder and a
      // local root mounted over the volume; a shared shell joins the volume's holder.
      let holder;
      let rootFs;
      let volumeFs = null;
      if (separate) {
        volumeFs = branded;
        holder = new Holder(loader, hooks, hooks?.ceilingBytes ?? PROFILES[profile].ceiling);
        rootFs = new InMemoryFs(undefined, {
          hooks, profile, maxFileSystemBytes: limits.maxFileSystemBytes, maxStringLength: limits.maxStringLength, holder, deferVfs: false,
        });
      } else if (branded) {
        volumeFs = branded;
        holder = volumeHolder;
        rootFs = branded;
      } else {
        rootFs = new InMemoryFs(undefined, { hooks, profile, maxFileSystemBytes: limits.maxFileSystemBytes, maxStringLength: limits.maxStringLength, deferVfs: restorable });
        holder = fsState(rootFs).holder;
      }
      if (hooks?.ceilingBytes === undefined && isolation === "shared") volumeHolder?.raiseCeiling(effective);
      const B = {
        holder,
        rootFs,
        volumeFs,
        volumeHolder: separate ? volumeHolder : null,
        userFs,
        mounts: new Map(userFs === null ? (separate ? [[1, markKernelVolume(branded)]] : []) : [[1, userFs]]),
        limits,
        headroom,
        profile,
        commands: new Map(),
        commandNames: v.commands === undefined ? COMMAND_NAMES : COMMAND_NAMES.filter((name) => v.commands.includes(name)),
        sleep: v.sleep,
        fetch: v.fetch,
        network: v.network,
        trace: v.trace,
        coverage: v.coverage,
        logger: v.logger,
        browser: Boolean(browser),
        hooks,
        shell: null,
        initialEnv: nullObject(envEntries),
        initialCwd,
        resolveCommand: async (entry) => {
          if (entry.cmd) return entry.cmd;
          if (typeof entry.src.execute === "function") entry.cmd = entry.src;
          else {
            const loaded = await entry.src.load();
            checkCommand(loaded);
            entry.cmd = loaded;
          }
          return entry.cmd;
        },
        runChild: null,
      };
      B.runChild = (command, o, scope, parent) => this.#runChild(B, command, o, scope, parent);
      STATE.set(this, B);
      if (hasFiles && !branded && userFs === null) addFiles(rootFs, v.files, B.initialCwd);
      seedHostLayout(userFs, defaultLayout, B.initialCwd, v.processInfo, [...B.commandNames, ...customs.map((c) => c.name)]);
      // A host mount at `/` shadows the kernel volume: `v.files` belong
      // in the host `fs`, never in the shadowed `rootFs`.
      B.seeded = hasFiles && userFs !== null ? seedUserFiles(userFs, v.files, B.initialCwd) : null;
      for (const c of customs) this.#register(B, c, false);
      // The encoded shell configuration, built lazily from the single-read values: only the
      // `0n` fallback of a restorable shell and the ordinary path pay this cost; the restore
      // path discards it.
      const buildShellConfig = () => ({
        limits: { profile, overrides: Object.entries(overrides).map(([name, value]) => ({ name, value: BigInt(value) })) },
        grants: { customCommands: true, realSleep: typeof v.sleep === "function", hostFs: userFs !== null || Boolean(separate) },
        commands: v.commands?.slice(),
        customCommands: [...B.commands.keys()],
        env: envEntries.map(([n, e]) => ({ name: utf8(n), value: utf8(e), exported: exported.has(n) })),
        cwd: utf8(B.initialCwd),
        processInfo: v.processInfo ? { pid: v.processInfo.pid ?? 1, ppid: v.processInfo.ppid ?? 0, uid: v.processInfo.uid ?? 1000, gid: v.processInfo.gid ?? 1000 } : undefined,
        defaultLayout,
        trace: typeof v.trace === "function",
        coverage: !!v.coverage,
      });
      if (branded) {
        const st = fsState(branded);
        const layout = {
          defaultLayout, cwd: B.initialCwd, processInfo: v.processInfo,
          commandNames: [...B.commandNames, ...customs.map((c) => c.name)],
        };
        st.holder.stage((volInst) => seedVolumeLayout(st.vfs, volInst, layout));
      }
      if (restorable) {
        // One restore call replaces configure, Vfs.create and Shell.create. A `0n` refusal is
        // a normal return and falls back to the ordinary setup in the same staged step.
        // Restorable implies no branded volume, no separate store, and no host mount,
        // so the fallback needs no volume layout and no mountHost.
        const restoreFirst = (inst) => {
          const restored = inst.util.restoreDefault?.();
          if (restored) {
            fsState(rootFs).vfs = restored.vfs;
            B.shell = restored.shell;
            return;
          }
          const shellConfig = buildShellConfig();
          inst.call(() => inst.engine.configure(BigInt(effective)));
          fsState(rootFs).vfs = inst.call(() => inst.engine.Vfs.create(BigInt(limits.maxFileSystemBytes)));
          B.shell = inst.call(() => inst.engine.Shell.create(fsState(rootFs).vfs, shellConfig));
        };
        restoreFirst.restoreFirst = true;
        B.holder.stage(restoreFirst);
      } else {
        const shellConfig = buildShellConfig();
        B.holder.stage((inst) => {
          const { vfs } = fsState(rootFs);
          if (userFs !== null || separate) inst.call(() => vfs.mountHost(utf8("/"), 1));
          B.shell = inst.call(() => inst.engine.Shell.create(vfs, shellConfig));
        });
      }
    }

    #register(B, c, stage) {
      checkCommand(c);
      if (stage) {
        const limit = stringLimit([c.name], B.limits.maxStringLength, B.headroom);
        if (limit) throw new RangeError(`command name: ${limit} exceeded`);
        seedHostCommand(B.userFs, c.name);
        if (B.volumeFs) {
          const st = fsState(B.volumeFs);
          st.holder.stage((volInst) => seedVolumeStubs(st.vfs, volInst, [c.name]));
        }
        B.holder.stage((inst) => {
          inst.call(() => B.shell.registerCommand(c.name));
        });
      }
      B.commands.set(c.name, { src: c, cmd: null, trusted: c.trusted });
    }

    get fs() {
      const B = STATE.get(this);
      return B.userFs ?? B.volumeFs ?? B.rootFs;
    }

    registerCommand(command) {
      const B = STATE.get(this);
      if (B.agentExec) throw fail("invalid agent option");
      B.holder.instance?.check();
      this.#register(B, command, true);
    }

    getCommandNames() {
      return [...STATE.get(this).commandNames];
    }

    getCwd() {
      const B = STATE.get(this);
      const inst = B.holder.instance;
      if (!inst) return B.initialCwd;
      inst.check();
      return decodeUtf8(inst.call(() => B.shell.cwd()));
    }

    getEnv() {
      const B = STATE.get(this);
      const inst = B.holder.instance;
      if (!inst) return nullObject(Object.entries(B.initialEnv));
      inst.check();
      return envToObject(inst.call(() => B.shell.env()));
    }

    async readFile(path) {
      const B = STATE.get(this);
      B.holder.instance?.check();
      if (B.agentExec) return B.userFs.readFile(path);
      if (B.seeded) await B.seeded;
      return this.fs.readFile(resolvePath(B.initialCwd, path));
    }

    async writeFile(path, content) {
      const B = STATE.get(this);
      B.holder.instance?.check();
      if (B.agentExec) return B.userFs.writeFile(path, content);
      if (B.seeded) await B.seeded;
      return this.fs.writeFile(resolvePath(B.initialCwd, path), content);
    }

    #normalize(B, options, forSync) {
      if (options === undefined) options = {};
      if (!isObject(options)) throw fail("exec options must be an object");
      const env = options.env === undefined ? [] : stringRecord(options.env, "env");
      for (const k of ["cwd", "stdin"]) if (options[k] !== undefined && typeof options[k] !== "string") throw fail(`${k} must be a string`);
      if (options.stdinKind !== undefined && options.stdinKind !== "text" && options.stdinKind !== "bytes") throw fail('stdinKind must be "text" or "bytes"');
      if (options.args !== undefined && (!Array.isArray(options.args) || options.args.some((a) => typeof a !== "string"))) throw fail("args must be an array of strings");
      if (options.signal !== undefined && !(isObject(options.signal) && typeof options.signal.aborted === "boolean")) throw fail("signal must be an AbortSignal");
      for (const k of ["replaceEnv", "rawScript"]) if (options[k] !== undefined && typeof options[k] !== "boolean") throw fail(`${k} must be a boolean`);
      void forSync;
      let stdin = new Uint8Array(0);
      if (options.stdin) stdin = options.stdinKind === "bytes" ? unsafeBytesFromLatin1(options.stdin) : utf8(options.stdin);
      return {
        env,
        replaceEnv: options.replaceEnv,
        cwd: options.cwd || undefined,
        envGiven: options.env !== undefined,
        rawScript: options.rawScript,
        stdin,
        args: options.args ?? [],
        signal: options.signal,
        bypass: options.bypass,
        parent: options.parent,
      };
    }

    async analyze(script) {
      if (typeof script !== "string") throw fail("the command line must be a string");
      const B = STATE.get(this);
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

    #runLogged(B, command, o, sync, earlyReason) {
      const lg = Boolean(B.logger) && !o.bypass && command.trim() !== "";
      if (lg) B.logger.info("exec", { command });
      const end = (r) => {
        if (lg) {
          if (r.stdout !== "") B.logger.debug("stdout", { output: r.stdout });
          if (r.stderr !== "") B.logger.info("stderr", { output: r.stderr });
          B.logger.info("exit", { exitCode: r.exitCode });
        }
        return r;
      };
      if (earlyReason) return end(cancelledResult(B, earlyReason, o));
      const gen = execLoop(B, command, o);
      return sync ? end(runSync(gen)) : runAsync(gen).then(end);
    }

    async exec(commandLine, options) {
      const start = now();
      const B = STATE.get(this);
      if (B.agentExec) return B.agentExec(commandLine, options, start);
      const deadline = deadlineFor(B, options?.timeoutMs, start);
      if (typeof commandLine !== "string") throw fail("the command line must be a string");
      const o = this.#normalize(B, options, false);
      o.deadline = deadline;
      const reason = await setupReason(B, o);
      return this.#runLogged(B, commandLine, o, false, B.holder.instance ? undefined : reason);
    }

    execSync(commandLine, options) {
      const B = STATE.get(this);
      if (typeof commandLine !== "string") throw fail("the command line must be a string");
      B.holder.instance?.check();
      if (B.userFs || B.fetch || B.sleep || B.commands.size > 0 || B.network !== undefined) throw new AsyncCapabilityError();
      if (!B.holder.instance || (B.volumeHolder && !B.volumeHolder.instance)) {
        throw new AsyncCapabilityError("execSync needs the kernel module: call `await Bash.precompile()` first");
      }
      const o = this.#normalize(B, options, true);
      B.holder.instance.check();
      return this.#runLogged(B, commandLine, o, true);
    }

    async #runChild(B, command, options, scope, parent) {
      const start = now();
      if (typeof command !== "string") throw fail("the command line must be a string");
      const o = this.#normalize(B, options ?? {}, false);
      o.signal = anySignal(scope.signal, o.signal);
      o.parent = parent;
      o.deadline = Math.min(parent.deadline, deadlineFor(B, options?.timeoutMs, start));
      const { stdout, stderr, exitCode, stdoutKind } = await this.#runLogged(B, command, o, false);
      return stdoutKind === "bytes" ? { stdout, stderr, exitCode, stdoutKind } : { stdout, stderr, exitCode };
    }

    transform() {
      throw new NotSupportedError("transform() is not supported");
    }

    registerTransformPlugin() {
      throw new NotSupportedError("registerTransformPlugin() is not supported");
    }

    static precompile(source) {
      return loader.precompile(source);
    }

    static forAgent(options) {
      return createAgentShell(agentOptions(options, ["files", "read", "executionLimitProfile", "executionLimits"]), true).bash;
    }
  }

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

  function createAgentShell({ files, read, executionLimitProfile, executionLimits }, pilot = false) {
    const command = createAgentRead(read);
    const { fs, ready } = createAgentWorkspace(files, executionLimitProfile, executionLimits);
    const bash = new Bash({ fs, cwd: "/input", commands: ["cat", "grep", "ls", "printf", "pwd"],
      customCommands: [command], executionLimitProfile, executionLimits });
    const B = STATE.get(bash);
    if (pilot) {
      B.admitAgent = (script, bytes, work, charge) => {
        if (bytes > Math.min(16_384, B.limits.maxInputBytes)) return "shape";
        const copy = Math.ceil(bytes / 32);
        if (!charge(copy)) return;
        const remaining = work - copy;
        const analysisWork = Math.min(100_000, remaining);
        const meter = { work: 0 };
        const report = analyzeSites(B.holder.instance, B.limits, script, analysisWork, meter);
        if (report === undefined) return analysisWork < remaining ? "shape" : undefined;
        if (charge(meter.work)) return admitAgentScript(report, charge);
      };
      B.authorizeAgentRead = authorizeAgentRead;
    }
    const exec = async (script, options = {}, started = now()) => {
      if (pilot) options = agentOptions(options, ["stdin", "stdinKind", "rawScript", "signal", "timeoutMs"]);
      const { stdin = "", signal, timeoutMs, stdinKind, rawScript } = options;
      if (pilot && (typeof stdin !== "string" || (signal !== undefined && !isAbortSignal(signal)) ||
          (stdinKind !== undefined && stdinKind !== "text") || (rawScript !== undefined && rawScript !== true))) {
        throw fail("invalid agent option");
      }
      const deadline = deadlineFor(B, timeoutMs, started);
      if (typeof script !== "string") throw fail("the command line must be a string");
      if (typeof stdin !== "string") throw fail("stdin must be a string");
      const meter = {};
      const o = { env: [], args: [], rawScript: true, stdin, signal, deadline, meter };
      const reason = await setupReason(B, o, ready);
      const result = reason ? cancelledResult(B, reason, o) : await runAsync(execLoop(B, script, o));
      return agentResult(result, now() - started, meter);
    };
    if (pilot) B.agentExec = exec;
    return { bash, exec };
  }

  return { Bash, InMemoryFs, createAgentWorkspace, createAgentShell };
}

