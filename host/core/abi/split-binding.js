// Opt-in adapter for the split-loader core's private carrier.
import { instantiateEngine as instantiateBase, linkEngine as linkBase } from "./binding.js";
import { trap, unsigned32 } from "./codec.js";
import { functions } from "./layout.js";

const moduleExports = ["__take_module_mask", "__take_module_epoch", "__modules_installed"];

export function instantiateEngine(getCoreModule, instantiateCore, options, coreName) {
  return withModuleCarrier(
    (inspect) => instantiateBase(getCoreModule, instantiateCore, { ...options, inspect }, coreName),
    options, functions,
  );
}

export function linkEngine(link, options, bindings = functions) {
  return withModuleCarrier(
    (inspect) => linkBase(link, { ...options, inspect }, bindings),
    options, bindings,
  );
}

function withModuleCarrier(bind, { inspect, moduleBits } = {}, bindings) {
  let snapshot;
  const binding = bind(inspect ? (state) => { snapshot = state; } : undefined);
  const { guest } = binding._util;
  const carriers = guest((core) => {
    if (!moduleExports.some((name) => name in core)) return;
    const exports = moduleExports.map((name) => core[name]);
    if (!exports.every((entry) => typeof entry === "function")) {
      throw trap("incomplete split-loader export set");
    }
    if (moduleBits !== undefined && (!Number.isInteger(moduleBits) || moduleBits < 0 || moduleBits > 0xffffffff)) {
      throw trap("invalid module bitmask");
    }
    return exports;
  });
  inspect?.(snapshot);
  if (!carriers) return binding;

  const [takeModuleMask, takeModuleEpoch, installModules] = carriers;
  const fiber = binding.engine.Fiber.prototype;
  const { run, resume } = fiber;
  const resumeUnwrapped = bindings.find(({ name }) => name === "[method]fiber.resume")?.unwrap;

  function checkedModuleMask(mask) {
    if (!Number.isInteger(mask) || mask <= 0 || mask > (moduleBits ?? 0x7fffffff) ||
        (moduleBits !== undefined && (mask & ~moduleBits) !== 0)) {
      throw trap("invalid module mask");
    }
    return mask;
  }

  function takeModuleStep(step) {
    if (step.tag !== "out-of-fuel") return step;
    // The canonical call has finished post-return. Drain synchronously under the
    // store's guard before exposing the result or allowing another guest call.
    return guest(() => {
      const rawMask = takeModuleMask();
      const rawEpoch = takeModuleEpoch();
      if (rawMask === 0 && rawEpoch === 0n) return step;
      if (rawMask === 0 || rawEpoch === 0n) throw trap("incomplete module request");
      if (typeof rawEpoch !== "bigint" || BigInt.asIntN(64, rawEpoch) !== rawEpoch) {
        throw trap("invalid module epoch");
      }
      const mask = checkedModuleMask(moduleBits === undefined ? rawMask : unsigned32(rawMask));
      return { tag: "load-module", val: { epoch: BigInt.asUintN(64, rawEpoch), mask } };
    });
  }

  if (run) {
    fiber.run = function (...args) { return takeModuleStep(run.apply(this, args)); };
  }
  if (resume) {
    fiber.resume = function (...args) {
      const result = resume.apply(this, args);
      if (resumeUnwrapped) return takeModuleStep(result);
      if (result.tag === "ok") return { ...result, val: takeModuleStep(result.val) };
      return result;
    };
  }
  binding._util.modulesInstalled = (mask) => {
    guest(() => { installModules(checkedModuleMask(mask) | 0); });
  };
  return binding;
}
