import { COMMAND_NAMES } from "../../dist/js/kernel/commands.js";
// The facade: `Bash`, `defineCommand` and the name helpers (spec 7.1-7.3), bound to a loader.
import { decodeUtf8, unsafeBytesFromLatin1, utf8 } from "./bytes.js";
import { now } from "./clock.js";
import { cancelReason, cancelledResult, envToObject, execLoop, loadExt, markKernelVolume,
  nullObject, runAsync, runSync } from "./driver.js";
import { AsyncCapabilityError, NotSupportedError } from "./errors.js";
import { addFiles, createInMemoryFs, fsError, fsState } from "./fs.js";
import { Holder } from "./holder.js";
import { createMountableFs } from "./mountable-fs.js";
import { DEFAULT_PROFILE, PROFILE_NAMES, PROFILES, resolveLimits, stringLimit } from "./limits.js";
import { dirname, resolvePath } from "./paths.js";
import { INTERNAL } from "./instance.js";
import { PREDICATE_OPTIONS, SNAPSHOT_CEILING } from "./snapshot.js";
import { SPLIT_LOADER } from "./split-support.js";

const OPTION_NAMES = new Set([
  ...PREDICATE_OPTIONS, "executionLimits", "executionLimitProfile", "maxCallDepth", "maxCommandCount", "maxLoopIterations", "logger",
]);

function fail(message) {
  return new TypeError(message);
}

// Private facade state of every shell, read by the agent entry (owner decision 04/12).
const STATE = new WeakMap();
export const bashState = (bash) => STATE.get(bash);

export function deadlineFor(B, timeoutMs, start) {
  if (timeoutMs !== undefined && (!Number.isSafeInteger(timeoutMs) || timeoutMs < 0)) {
    throw fail("timeoutMs must be a nonnegative safe integer");
  }
  const ceiling = B.limits.maxExecutionTimeMs;
  return start + Math.min(timeoutMs ?? ceiling, ceiling);
}

/** Runs `f(ext)` once the shell's setup and the lazy chunk are ready; execs and file calls wait on it. */
const later = (B, f) => (B.seeded = Promise.all([B.seeded, loadExt()]).then(([, { ext }]) => f(ext)));

export async function setupReason(B, control, ready) {
  // A deferred holder with nothing to await attaches here, synchronously when its module is compiled, so
  // the cold path stays off `ext.js`; with no compiled module it falls through to the awaited setup.
  if (!ready && !B.seeded && !B.volumeHolder && !B.holder.instance && B.holder.deferred && !cancelReason(control)) {
    B.holder.attachNow();
  }
  if (ready || B.seeded || !B.holder.instance || (B.volumeHolder && !B.volumeHolder.instance)) {
    const early = cancelReason(control);
    if (early) return early;
    const setup = (async () => {
      if (ready) await ready;
      if (B.seeded) await B.seeded;
      if (B.volumeHolder) await B.volumeHolder.ensure();
      await B.holder.ensure();
    })();
    setup.catch(() => {});
    const { ext } = await loadExt();
    const result = await ext.raceExec(control, setup);
    if (result.kind === "err") throw result.error;
    if (result.kind === "abort") return "aborted";
    if (result.kind === "deadline") return "deadline";
  }
  return cancelReason(control);
}

export function isObject(v) {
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
export function checkCommand(c) {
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

export const getCommandNames = () => [...COMMAND_NAMES];
export const getNetworkCommandNames = () => ["curl"];
export const getPythonCommandNames = () => ["python3", "python"];
export const getJavaScriptCommandNames = () => ["js-exec", "node"];

const SYS_DIRS = "/bin /usr /usr/bin /dev /dev/fd /proc /proc/self /proc/self/fd".split(" ");
const DEV_NAMES = "null zero stdin stdout stderr".split(" ");
const isValidStub = (name) => name !== "" && !name.includes("/") && name !== "." && name !== "..";
const stubText = (name) => `#!/bin/bash\n# Built-in command: ${name}\n`;

function seedCoreEntries(mkdir, write, defaultLayout, processInfo, host) {
  if (defaultLayout) {
    mkdir("/home/user");
    mkdir("/tmp");
  }
  if (host) {
    mkdir("/dev");
    mkdir("/dev/fd");
  }
  for (const name of DEV_NAMES) write(`/dev/${name}`, "");
  if (host) mkdir("/proc/self/fd");
  const { pid = 1, ppid = 0, uid = 1000, gid = 1000 } = processInfo ?? {};
  for (const [path, contents] of [
    ["/proc/version", "Linux version 5.15.0-generic (just-bash) #1 SMP PREEMPT\n"],
    ["/proc/self/exe", "/bin/bash"],
    ["/proc/self/cmdline", "bash\0"],
    ["/proc/self/comm", "bash\n"],
    ["/proc/self/status", `Name:\tbash\nState:\tR (running)\nPid:\t${pid}\nPPid:\t${ppid}\nUid:\t${uid}\t${uid}\t${uid}\t${uid}\nGid:\t${gid}\t${gid}\t${gid}\t${gid}\n`],
    ...["stdin", "stdout", "stderr"].map((name, fd) => [`/proc/self/fd/${fd}`, `/dev/${name}`]),
  ]) write(path, contents);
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
  seedCoreEntries(mkdir, write, defaultLayout, processInfo, true);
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
  if (!isObject(files)) throw fail("initial files must be an object");
  const entries = Object.entries(files).map(([path, value]) => {
    if (typeof value === "function") throw fail("files: lazy content is not supported on a host fs");
    const content = isObject(value) && !(value instanceof Uint8Array) ? value.content : value;
    if (typeof content !== "string" && !(content instanceof Uint8Array)) throw fail(`files: the content of ${path} must be a string or bytes`);
    return [resolvePath(base, path), content];
  });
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
 * `/bin` and `/usr/bin` with custom commands first. Runs synchronously on a ready
 * store, or staged on the volume's single ordered queue before compilation.
 */
function volWrite(vfs, inst, path, contents) {
  return inst.call(() => vfs.op({
    tag: "write-file",
    val: { path: utf8(path), data: utf8(contents), offset: 0n, truncate: true, mode: 0o644, mtimeMs: 0n },
  }));
}

export function seedVolumeLayout(vfs, inst, { defaultLayout, cwd, processInfo, commandNames }) {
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
  seedCoreEntries(mkdir, write, defaultLayout, processInfo);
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
 * The one-call default setup: the kernel's `__restore_default` builds the volume and the shell with
 * the values it holds for a default `new Bash()` and registers both handles (spec L2c 4.4-4.6).
 * Every core exports it, so eligibility is the provenance check plus the default-config predicate in the constructor.
 * A loader that cannot vouch for its core being the package's own only takes the ordinary path.
 */

/**
 * Builds the facade classes for one loader.
 * @param {{ syncModule(): any, asyncModule(): Promise<any>, precompile(source?: unknown): Promise<void> }} loader
 */
export function createFacade(loader, { browser = false } = {}, network) {
  const InMemoryFs = createInMemoryFs(loader);

  class Bash {
    constructor(options = {}) {
      const must = (ok, msg) => { if (!ok) throw fail(msg); };
      must(isObject(options), "options must be an object");
      for (const k of Object.keys(options)) must(OPTION_NAMES.has(k), `unknown option ${k}`);
      const hooks = options[INTERNAL];
      // Single-read snapshot of every classified option: a hostile getter observes one read
      // per property. Every later use reads `v`, never `options`, so the predicate classifies
      // exactly the validated configuration (spec L2c 4.5).
      const v = Object.create(null);
      for (const k of OPTION_NAMES) {
        if ((k === "fetch" || k === "network") && !Object.hasOwn(options, k)) continue;
        v[k] = options[k];
      }
      const profile = v.executionLimitProfile ?? DEFAULT_PROFILE;
      must(PROFILE_NAMES.includes(profile), `executionLimitProfile: unknown profile ${String(profile)}`);
      must(v.cwd === undefined || typeof v.cwd === "string", "cwd must be a string");
      const userEnv = v.env === undefined ? [] : stringRecord(v.env, "env");
      for (const k of "files executionLimits network processInfo fs".split(" ")) must(v[k] === undefined || isObject(v[k]), `${k} must be an object`);
      const overrides = Object.assign(nullObject(), v.executionLimits ?? {});
      for (const a of "maxCallDepth maxCommandCount maxLoopIterations".split(" ")) {
        if (v[a] !== undefined) {
          must(typeof v[a] === "number", `${a} must be a number`);
          overrides[a] = v[a];
        }
      }
      for (const n of ["fetch", "sleep", "trace", "journal"]) {
        const t = n === "journal" ? "boolean" : "function";
        must(v[n] === undefined || typeof v[n] === t, `${n} must be a ${t}`);
      }
      // Only the Node entry may supply a policy factory. Never fall back to ambient fetch.
      const adapter = browser || v.network === undefined ? undefined : network?.(v.network);
      const fetch = v.fetch;
      // Keep the public SecureFetch interface separate from the driver's byte lists.
      const fetchHandler = fetch ? async ({ url, method, headers, body, followRedirects, timeoutMs, maxRedirects }, signal) => {
        const r = await fetch(url, {
          method, followRedirects, timeoutMs: timeoutMs || 30000, maxRedirects, signal,
          headers: Object.fromEntries(headers.map(h => [h.name, decodeUtf8(h.value)])),
          body: body.length ? body : undefined,
        });
        return {
          status: r.status, statusText: r.statusText, url: r.url, redirectChain: [],
          body: typeof r.body === "string" ? utf8(r.body) : r.body,
          headers: Object.entries(r.headers).map(([name, value]) => ({ name, value: utf8(value) })),
        };
      } : adapter;
      must(v.commands === undefined || (Array.isArray(v.commands) && !v.commands.some((c) => typeof c !== "string")), "commands must be an array of strings");
      must(v.logger === undefined || (isObject(v.logger) && typeof v.logger.info === "function" && typeof v.logger.debug === "function"), "logger needs info and debug functions");
      must(v.coverage === undefined || (isObject(v.coverage) && typeof v.coverage.hit === "function"), "coverage needs a hit function");
      must(v.customCommands === undefined || Array.isArray(v.customCommands), "customCommands must be an array");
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

      // Provenance and predicate for the one-call default setup (spec L2c 4.5-4.6): only the
      // default binding with the package's own production loader core may restore, and only for a
      // validated ordinary `contain` default. Any `fs`, explicit `isolation` or host mount takes
      // the ordinary path. Eligibility is decided before any heavy work; the restorable path
      // defers the shellConfig encoding to the fallback.
      const bindingRestore = loader.defaultBinding === true && loader.customized !== true;
      // Only behavior-changing internal overrides disqualify; passive observers do not
      // (the snapshot capture tool forces ordinary setup explicitly). A validated host-only
      // logger may be present, so `v.logger` never disqualifies.
      const restorable = bindingRestore && given === undefined &&
        !(hooks !== undefined && (hooks.kernel !== undefined ||
          hooks.moduleProvider !== undefined || hooks.ceilingBytes !== undefined ||
          hooks.snapshotCapture === true || (SPLIT_LOADER && (hooks.installer !== undefined ||
            hooks.splitLoader !== undefined || hooks.moduleBits !== undefined)))) &&
        effective === SNAPSHOT_CEILING && profile === "contain" &&
        !Object.keys(overrides).length &&
        !PREDICATE_OPTIONS.some((name) => v[name] !== undefined);
      // A supplied volume keeps its contents: `files` only affects the default
      // cwd/layout choice. A separate shell gets a fresh execution holder and a
      // local root mounted over the volume; a shared shell joins the volume's holder.
      let holder;
      let rootFs;
      let volumeFs = null;
      if (separate) {
        volumeFs = branded;
        holder = new Holder(loader, hooks, hooks?.ceilingBytes ?? PROFILES[profile].ceiling);
        rootFs = new InMemoryFs(undefined, { [INTERNAL]: {
          hooks, profile, maxFileSystemBytes: limits.maxFileSystemBytes, maxStringLength: limits.maxStringLength, holder, deferVfs: false,
        } });
      } else if (branded) {
        volumeFs = branded;
        holder = volumeHolder;
        rootFs = branded;
      } else {
        rootFs = new InMemoryFs(undefined, { [INTERNAL]: { hooks, profile, maxFileSystemBytes: limits.maxFileSystemBytes, maxStringLength: limits.maxStringLength, deferVfs: restorable, deferAttach: restorable } });
        holder = fsState(rootFs).holder;
      }
      if (hooks?.ceilingBytes === undefined && isolation === "shared") volumeHolder?.raiseCeiling(effective);
      const names = fetchHandler ? [...COMMAND_NAMES, "curl"].sort() : COMMAND_NAMES;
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
        commandNames: v.commands === undefined ? names : names.filter((name) => v.commands.includes(name)),
        sleep: v.sleep,
        fetch,
        fetchHandler,
        network: v.network,
        trace: v.trace,
        coverage: v.coverage,
        logger: v.logger,
        browser: Boolean(browser),
        hooks,
        shell: null,
        initialEnv: nullObject(envEntries),
        initialCwd,
        runChild: (command, o, combine, scope, parent) => this.#runChild(B, command, o, combine, scope, parent),
      };
      STATE.set(this, B);
      // Shells on a volume are locked, waited for and rebound together when it is compacted (spec 5.6.3).
      if (branded) (fsState(branded).shells ??= new Set()).add(new WeakRef(B));
      if (hasFiles && !branded && userFs === null) addFiles(rootFs, v.files, B.initialCwd);
      // Skip the registry copy on default shells. A supplied custom command
      // may have an observable name getter, so keep its reads in order.
      if (userFs !== null || v.customCommands !== undefined) {
        seedHostLayout(userFs, defaultLayout, B.initialCwd, v.processInfo, [...B.commandNames, ...customs.map((c) => c.name)]);
      }
      // A host mount at `/` shadows the kernel volume: `v.files` belong
      // in the host `fs`, never in the shadowed `rootFs`.
      B.seeded = hasFiles && userFs !== null ? seedUserFiles(userFs, v.files, B.initialCwd) : null;
      // A journaled shell checkpoints from the lazy chunk (spec 5.6.2); until it loads, `execSync` is refused.
      if (v.journal) later(B, (ext) => ext.journal(B));
      for (const c of customs) this.#register(B, c, false);
      // The encoded shell configuration, built lazily from the single-read values: only the
      // `0n` fallback of a restorable shell and the ordinary path pay this cost; the restore
      // path discards it.
      const buildShellConfig = () => ({
        limits: { profile, overrides: Object.entries(overrides).map(([name, value]) => ({ name, value: BigInt(value) })) },
        grants: { network: !!fetchHandler, customCommands: true, realSleep: typeof v.sleep === "function", hostFs: userFs !== null || Boolean(separate) },
        commands: v.commands?.slice(),
        customCommands: [...B.commands.keys()],
        env: envEntries.map(([n, e]) => ({ name: utf8(n), value: utf8(e), exported: exported.has(n) })),
        cwd: utf8(B.initialCwd),
        processInfo: v.processInfo ? { pid: v.processInfo.pid ?? 1, ppid: v.processInfo.ppid ?? 0, uid: v.processInfo.uid ?? 1000, gid: v.processInfo.gid ?? 1000 } : undefined,
        defaultLayout,
        trace: typeof v.trace === "function",
        coverage: !!v.coverage,
      });
      B.config = buildShellConfig;
      if (branded) {
        const st = fsState(branded);
        const layout = {
          defaultLayout, cwd: B.initialCwd, processInfo: v.processInfo,
          commandNames: [...customs.map((c) => c.name), ...B.commandNames],
        };
        st.holder.stage((volInst) => seedVolumeLayout(st.vfs, volInst, layout));
      }
      if (restorable) {
        // One restore call replaces configure, Vfs.create and Shell.create. A `0n` refusal is a
        // normal return and falls back to the ordinary setup in the same staged step, which is
        // also what a core without the entry takes (the binding installs no util for it).
        // Restorable implies no branded volume, no separate store and no host mount, so the
        // fallback needs no volume layout and no mountHost.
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
        // A non-default shell is eager even when it shares the volume of an unused default shell: the
        // borrowed store attaches first, so this shell's construction errors stay in its constructor
        // and never discard the other shell's store. attachNow() only attaches a deferred holder.
        B.volumeHolder?.attachNow();
        B.holder.attachNow();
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
      // A deferred holder attaches here: registering a command is a synchronous requirement of the
      // kernel, so the attach happens at this call and the new name reaches the shell it just created.
      B.holder.attachNow()?.check();
      this.#register(B, command, true);
    }

    getCommandNames() {
      return [...STATE.get(this).commandNames];
    }

    getCwd() {
      const B = STATE.get(this);
      const inst = B.holder.attachNow();
      if (!inst) return B.initialCwd;
      inst.check();
      return decodeUtf8(inst.call(() => B.shell.cwd()));
    }

    getEnv() {
      const B = STATE.get(this);
      const inst = B.holder.attachNow();
      if (!inst) return nullObject(Object.entries(B.initialEnv));
      inst.check();
      return envToObject(inst.call(() => B.shell.env()));
    }

    readFile(path) {
      return this.#file("readFile", path);
    }

    writeFile(path, content) {
      return this.#file("writeFile", path, content);
    }

    async #file(method, path, ...rest) {
      const B = STATE.get(this);
      // A lazy holder attaches before the await: a caller's write must be visible to a later synchronous
      // read of the same shell, exactly as it is on an eager one.
      B.holder.attachNow()?.check();
      if (B.agentExec) return B.userFs[method](path, ...rest);
      if (B.seeded) await B.seeded;
      return this.fs[method](resolvePath(B.initialCwd, path), ...rest);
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

    #runLogged(B, command, o, sync, earlyReason) {
      const lg = Boolean(B.logger) && !o.bypass && command.trim() !== "";
      // A journaled shell checkpoints before the fiber starts and after each non-fatal return (spec 5.6.2).
      B.jc?.(B);
      if (lg) B.logger.info("exec", { command });
      const end = (r) => {
        B.jc?.(B, r);
        if (lg) {
          if (r.stdout !== "") B.logger.debug("stdout", { output: r.stdout });
          if (r.stderr !== "") B.logger.info("stderr", { output: r.stderr });
          B.logger.info("exit", { exitCode: r.exitCode });
        }
        return r;
      };
      if (earlyReason) return end(cancelledResult(B, earlyReason, o));
      const gen = execLoop(B, command, o);
      if (sync) return end(runSync(gen));
      // `compact()` waits until no async exec of the shell is in flight (`B.w` wakes it).
      B.n = -~B.n;
      return runAsync(gen).then(end).finally(() => --B.n || B.w?.());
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
      if (SPLIT_LOADER && loader.isSplitReady?.() === false) {
        throw new AsyncCapabilityError("execSync needs all split modules: call `await Bash.precompile()` first");
      }
      if (typeof commandLine !== "string") throw fail("the command line must be a string");
      const inst = B.holder.attachNow();
      inst?.check();
      if (B.seeded || B.userFs || B.fetch || B.sleep || B.commands.size > 0 || B.network !== undefined) throw new AsyncCapabilityError();
      if (!inst || (B.volumeHolder && !B.volumeHolder.instance)) {
        throw new AsyncCapabilityError("execSync needs the kernel module: call `await Bash.precompile()` first");
      }
      const o = this.#normalize(B, options, true);
      return this.#runLogged(B, commandLine, o, true);
    }

    async #runChild(B, command, options, combine, scope, parent) {
      const start = now();
      if (typeof command !== "string") throw fail("the command line must be a string");
      const o = this.#normalize(B, options ?? {}, false);
      o.signal = combine(scope.signal, o.signal);
      o.parent = parent;
      o.deadline = Math.min(parent.deadline, deadlineFor(B, options?.timeoutMs, start));
      const { stdout, stderr, exitCode, stdoutKind } = await this.#runLogged(B, command, o, false);
      return stdoutKind === "bytes" ? { stdout, stderr, exitCode, stdoutKind } : { stdout, stderr, exitCode };
    }

    /** Rebuilds the instance from its live state, or from the journal after a trap (spec 5.6.3). */
    compact() {
      return later(STATE.get(this), (ext) => ext.compact(this));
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
  }

  return { Bash, InMemoryFs, MountableFs: createMountableFs(InMemoryFs) };
}

