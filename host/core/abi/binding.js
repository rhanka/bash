// One synchronous engine store with canonical resource intrinsics and post-return handling.
import { KernelPoisonedError } from "../errors.js";
import { Codec, LOWER_BUDGET, MAX_ONESHOT_BYTES, trap, unsigned32 } from "./codec.js";
import { camelCase, functions, namespace, resourceKinds } from "./layout.js";
import { SNAPSHOT_CEILING } from "../snapshot.js";

export function instantiateEngine(getCoreModule, instantiateCore, options, coreName) {
  const wasm = options?.shim?.globals?.WebAssembly ?? globalThis.WebAssembly;
  const instantiate = instantiateCore ?? ((module, imports) => new wasm.Instance(module, imports));
  return linkEngine((imports) => instantiate(getCoreModule(coreName), imports).exports, {
    onTrap: options?.onTrap,
    inspect: options?.inspect,
    moduleBits: options?.moduleBits,
  });
}

/** Links core exports. The linker and registry are injectable for deterministic ABI fixtures. */
export function linkEngine(link, { onTrap, Registry = FinalizationRegistry, inspect, moduleBits } = {}, bindings = functions) {
  const table = new Map();
  // Call log for the offline snapshot capture and its tests (spec L2c exit gates 1-3): which
  // entry ran, in order. Allocated only when `inspect` is set; production passes none.
  const calls = inspect ? [] : null;
  const wrappers = new WeakMap();
  const resources = new Map();
  const engine = {};
  const intrinsics = Object.create(null);
  const registry = new Registry(finalize);
  let nextHandle = 1;
  let busy = false;
  let inGuest = false;
  let stopped = false;
  let ceiling;
  let core;
  let restoreExport;
  let takeModuleMask;
  let takeModuleEpoch;
  let installModules;

  function stop() {
    if (stopped) return;
    stopped = true;
    core = undefined;
    codec = null;
    restoreExport = undefined;
    takeModuleMask = takeModuleEpoch = installModules = undefined;
    for (const entry of table.values()) registry.unregister(entry);
    table.clear();
    for (const { reps } of resources.values()) reps.clear();
  }

  function fail(cause) {
    const error = cause instanceof WebAssembly.RuntimeError ? cause : trap(cause?.message ?? "guest call failed");
    if (!stopped) {
      stop();
      try { onTrap?.(error); } catch { /* Preserve the original trap. */ }
    }
    return error;
  }

  function checkEntry() {
    if (stopped) throw new KernelPoisonedError();
    if (busy) throw new TypeError("busy");
  }

  function guestNew(kind, rep) {
    if (!inGuest || stopped) throw trap("resource creation outside guest");
    const bits = unsigned32(rep);
    const { reps } = resources.get(kind);
    const id = nextHandle;
    // The generated Rust Resource uses u32::MAX as its taken-handle sentinel.
    if (id >= 0xffffffff || table.has(id) || reps.has(bits)) throw trap("resource handle collision");
    nextHandle++;
    reps.add(bits);
    table.set(id, { id, kind, rep: bits, hostOwned: false, borrows: 0 });
    return id;
  }

  function destroy(entry) {
    const { dtor, reps } = resources.get(entry.kind);
    table.delete(entry.id);
    reps.delete(entry.rep);
    registry.unregister(entry);
    core[dtor](entry.rep);
  }

  function guestDrop(kind, handle) {
    if (!inGuest || stopped) throw trap("resource drop outside the live guest");
    const entry = table.get(unsigned32(handle));
    if (!entry || entry.kind !== kind || entry.hostOwned || entry.borrows) {
      throw trap("invalid guest-owned " + kind + " drop");
    }
    destroy(entry);
  }

  function liftOwner(kind, handle) {
    const entry = table.get(handle);
    if (!entry || entry.kind !== kind || entry.hostOwned || entry.borrows) {
      throw trap("invalid owned " + kind + " handle");
    }
    const wrapper = Object.create(resources.get(kind).prototype);
    entry.hostOwned = true;
    wrappers.set(wrapper, entry);
    registry.register(wrapper, entry, entry);
    return wrapper;
  }

  function runGuest(run) {
    checkEntry();
    busy = inGuest = true;
    try { return run(); } catch (error) { throw fail(error); } finally { inGuest = busy = false; }
  }

  function checkedModuleMask(mask) {
    if (!Number.isInteger(mask) || mask <= 0 || mask > (moduleBits ?? 0x7fffffff) ||
        (moduleBits !== undefined && (mask & ~moduleBits) !== 0)) {
      throw trap("invalid module mask");
    }
    return mask;
  }

  // Only run/resume publish, and only when returning this sentinel. Consume the pair
  // in the same guarded call, before any further guest work or return to the caller.
  function takeModuleStep(step) {
    const rawMask = takeModuleMask();
    const rawEpoch = takeModuleEpoch();
    if (rawMask === 0 && rawEpoch === 0n) return step;
    if (rawMask === 0 || rawEpoch === 0n) throw trap("incomplete module request");
    if (typeof rawEpoch !== "bigint" || BigInt.asIntN(64, rawEpoch) !== rawEpoch) {
      throw trap("invalid module epoch");
    }
    const mask = checkedModuleMask(moduleBits === undefined ? rawMask : unsigned32(rawMask));
    return { tag: "load-module", val: { epoch: BigInt.asUintN(64, rawEpoch), mask } };
  }

  function destroyOwner(entry) {
    runGuest(() => destroy(entry));
  }

  function finalize(entry) {
    if (stopped || table.get(entry.id) !== entry || !entry.hostOwned) return;
    if (busy) {
      queueMicrotask(() => finalize(entry));
      return;
    }
    try { destroyOwner(entry); } catch { /* fail already notified the host. */ }
  }

  for (const kind of resourceKinds) {
    const name = kind[0].toUpperCase() + kind.slice(1);
    const reps = new Set();
    const dtor = namespace + "#[dtor]" + kind;
    const Resource = class {
      constructor() {
        throw new TypeError(name + " no ctor");
      }

      [Symbol.dispose]() {
        const entry = wrappers.get(this);
        if (!entry || entry.kind !== kind) throw new TypeError("bad " + kind + " dispose");
        if (stopped || table.get(entry.id) !== entry) return;
        checkEntry();
        destroyOwner(entry);
      }
    };
    Object.defineProperty(Resource, "name", { value: name });
    engine[name] = Resource;
    resources.set(kind, { Resource, prototype: Resource.prototype, reps, dtor });
    intrinsics["[resource-new]" + kind] = (rep) => guestNew(kind, rep);
    intrinsics["[resource-drop]" + kind] = (handle) => guestDrop(kind, handle);
  }

  // One Codec per store, reused across calls (the store allows a single live call):
  // avoids per-call allocation and keeps the DataView/bit scratch hot.
  let codec = null;
  for (const fn of bindings) {
    const receiver = /^\[(method|static)\]([^.]+)\.(.+)$/.exec(fn.name);
    const resource = receiver && resources.get(receiver[2]);
    const method = receiver?.[1] === "method";
    const target = resource ? (method ? resource.prototype : resource.Resource) : engine;
    target[camelCase(receiver ? receiver[3] : fn.name)] = function (...args) {
      checkEntry();
      if (calls) calls.push(fn.name);
      busy = true;

      // Entries track the dynamic borrows. The wrappers stay strongly reachable through post-return.
      const borrowed = [];
      const borrow = (kind, wrapper, path) => {
        const entry = wrappers.get(wrapper);
        if (!entry || entry.kind !== kind || !entry.hostOwned || table.get(entry.id) !== entry) {
          throw new TypeError(path + ":"+kind);
        }
        borrowed.push(wrapper);
        entry.borrows++;
        return entry.rep;
      };

      try {
        const oneshotBytes = fn.name === "exec-oneshot" ? fn.params.size : undefined;
        if (codec === null) codec = new Codec({ core, borrow, own: liftOwner, liftBudget: ceiling, oneshotBytes });
        else Object.assign(codec, {
          core, borrow, own: liftOwner, oneshotBytes, liftBudget: ceiling,
          lowerBudget: oneshotBytes === undefined ? LOWER_BUDGET : MAX_ONESHOT_BYTES - oneshotBytes,
        });
        const receiverArg = method ? { value: this } : undefined;
        let staged;
        try {
          staged = codec.stageParams(fn.params, args, fn.name, receiverArg);
        } catch (error) {
          // An exception from a caller getter is a host failure, even if it resembles a Wasm trap.
          if (error instanceof WebAssembly.RuntimeError) throw new TypeError("input failed", { cause: error });
          throw error;
        }
        if (oneshotBytes !== undefined) codec.liftBudget = codec.lowerBudget;
        const streamLimit = fn.streamStride && Math.min(1 << 20, staged.at(-1) * fn.streamStride);
        let result;
        inGuest = true;
        try {
          const slots = [];
          if (fn.indirectParams) {
            const ptr = codec.allocate(fn.params.size, fn.params.align);
            codec.write(fn.params, staged, ptr);
            // Ownership of the whole parameter tuple passes to the guest on entry.
            slots.push(ptr);
          } else {
            codec.flatten(fn.params, staged, slots);
          }
          const scan = fn.name === "[method]vfs.op" && args[1] !== undefined;
          if (scan) core.__vfs_read_dir_work(args[1], args[2]);
          const hostWork = fn.name === "[static]fiber.spawn" ? args[3] :
            fn.name === "[method]fiber.resume" ? args[2] : undefined;
          if (hostWork) core.__fiber_fs_work(hostWork);
          if (fn.name === "[static]vfs.create" && args[1] !== undefined) core.__vfs_content_cap(args[1]);
          const raw = core[fn.exportName](...slots);
          result = fn.indirectResult ? codec.read(fn.result, unsigned32(raw), streamLimit) : codec.liftFlat(fn.result, [raw]);
          if (fn.postName) core[fn.postName](raw);
          if (takeModuleMask) {
            if (fn.name === "[method]fiber.run" && result.tag === "out-of-fuel") {
              result = takeModuleStep(result);
            } else if (fn.name === "[method]fiber.resume" && result.tag === "ok" && result.val.tag === "out-of-fuel") {
              result = { ...result, val: takeModuleStep(result.val) };
            }
          }
          if (scan) result = { result, visited: core.__vfs_read_dir_work(-1n, -1n) };
          const step = fn.name === "[method]fiber.resume" ? result.val : result;
          if (step?.tag === "host-call" && step.val.req.tag === "fs-batch") {
            const remaining = core.__fiber_fs_work(0n);
            if (remaining !== -1n) Object.defineProperty(step.val, "workRemaining", { value: remaining });
          }
        } catch (error) {
          throw fail(error);
        }
        if (!fn.unwrap) return result;
        if (result.tag === "err") throw result.val;
        if (fn.name === "configure" || fn.name === "raise-ceiling") {
          // Cap aggregate copies at the accepted ceiling, within the wasm32 address space.
          ceiling = Math.min(Number(staged[0]), 2 ** 32);
        }
        return result.val;
      } finally {
        for (const wrapper of borrowed) wrappers.get(wrapper).borrows--;
        inGuest = false;
        busy = false;
      }
    };
  }

  core = link({ ["[export]" + namespace]: intrinsics });
  const moduleExports = ["__take_module_mask", "__take_module_epoch", "__modules_installed"];
  if (moduleExports.some((name) => name in core)) {
    const carriers = moduleExports.map((name) => core[name]);
    if (!carriers.every((entry) => typeof entry === "function")) {
      throw fail(trap("incomplete split-loader export set"));
    }
    if (moduleBits !== undefined && (!Number.isInteger(moduleBits) || moduleBits < 0 || moduleBits > 0xffffffff)) {
      throw fail(trap("invalid module bitmask"));
    }
    [takeModuleMask, takeModuleEpoch, installModules] = carriers;
  }
  restoreExport = typeof core["__restore_default"] === "function" ? core["__restore_default"] : null;

  function restoreDefault() {
    return runGuest(() => {
      if (calls) calls.push("__restore_default");
      const packed = restoreExport();
      if (typeof packed !== "bigint") throw trap("restore returned a non-i64 value");
      if (packed === 0n) return 0n;
      const vfsId = Number(packed & 0xffffffffn), shellId = Number((packed >> 32n) & 0xffffffffn);
      // -1 (a failure after configure) packs two equal handles and traps here: never a fallback.
      if (!vfsId || !shellId || vfsId === shellId) throw trap("restore returned invalid handles");
      const vfs = liftOwner("vfs", vfsId), shell = liftOwner("shell", shellId);
      ceiling = SNAPSHOT_CEILING;
      return { vfs, shell };
    });
  }

  function publishModules(mask) {
    installModules(checkedModuleMask(mask) | 0);
  }

  /** Private guarded entry for command-site analysis and split-module linking. */
  const guest = (run) => runGuest(() => {
    if (!installModules) return run(core, calls);
    // The installer must publish inside this guard. Calling the public utility here would re-enter it.
    let active = true;
    try {
      return run(core, calls, (mask) => {
        if (!active || stopped) throw new KernelPoisonedError();
        publishModules(mask);
      });
    } finally {
      active = false;
    }
  });

  // Passive observation for the offline snapshot capture tool (and ABI fixtures). Production
  // passes no `inspect`, so this changes nothing observable there.
  if (inspect) {
    inspect({
      exports: core,
      handles: () => [...table.values()].map(({ id, kind, rep, hostOwned, borrows }) =>
        ({ id, kind, rep, hostOwned, borrows })),
      calls,
    });
  }
  const types = {};
  return {
    types,
    "sentropic:bash/types@0.1.0-draft": types,
    engine,
    [namespace]: engine,
    _util: {
      stop() {
        if (stopped) return;
        checkEntry();
        stop();
      },
      async whenIdle() {},
      ...(restoreExport ? { restoreDefault } : null),
      ...(installModules ? {
        modulesInstalled(mask) {
          runGuest(() => publishModules(mask));
        },
      } : null),
      guest,
    },
  };
}

