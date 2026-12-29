// The holder of one kernel instance. A deferred holder (owner decision) starts empty, like the browser
// one; operations issued before the instance exists are staged in order (EVOL D15).
import { Instance } from "./instance.js";
import { SPLIT_LOADER } from "./split-support.js";

export class Holder {
  /**
   * @param {{ syncModule(): WebAssembly.Module | null, asyncModule(): Promise<WebAssembly.Module>, createHooks?(hooks: object | undefined): object }} loader
   * @param {object | undefined} hooks internal options
   * @param {number} ceiling memory ceiling in bytes
   * @param {{ expectRestore?: boolean, deferred?: boolean }} [options] `expectRestore`: the first attach
   *   skips the eager `configure`, because a restore-first staged function owns store creation (spec L2c
   *   4.4-4.6); `deferred`: no attach at construction (`attachNow()` or `ensure()` attach later).
   */
  constructor(loader, hooks, ceiling, options) {
    this.loader = loader;
    this.hooks = hooks;
    this.ceiling = ceiling;
    this.expectRestore = options?.expectRestore === true;
    this.deferred = options?.deferred === true;
    this.instance = null;
    this.queue = [];
    this.pending = null;
    // `hooks.kernel.module` is a module chosen by a test (the `kernel-test` component).
    if (!this.deferred) this.attachNow(true);
  }

  /** The instance, attached synchronously for a deferred holder (or `now`) with a compiled module. */
  attachNow(now) {
    if (this.instance) return this.instance;
    if (this.failed) throw this.failed[0];
    // Only a deferred holder attaches on demand; an eager or browser holder keeps its own timing.
    if (!this.deferred && !now) return this.instance;
    const mod = this.hooks?.moduleProvider ? null : (this.hooks?.kernel?.module ?? this.loader.syncModule());
    if (mod) this.attach(mod);
    return this.instance;
  }

  attach(mod) {
    let inst = null;
    // A restore-first queue installs the validated default (or its ordinary setup on refusal)
    // instead of the eager `configure`: the first staged function owns store creation.
    // The fresh store commits to `this.instance` only after the whole queue succeeds; a
    // failure discards it as one unit and leaves no stopped store behind.
    const restoreFirst = this.expectRestore || this.queue[0]?.restoreFirst === true;
    this.expectRestore = false;
    const queue = this.queue;
    this.queue = [];
    try {
      const hooks = SPLIT_LOADER ? this.loader.createHooks?.(this.hooks) ?? this.hooks : this.hooks;
      inst = new Instance(mod, hooks);
      if (!restoreFirst) {
        inst.call(() => inst.engine.configure(BigInt(this.ceiling)));
      }
      for (const fn of queue) fn(inst);
    } catch (error) {
      // A failed construction discards its fresh store as one unit.
      try {
        inst?.util?.stop?.();
      } catch {
        // The store is already stopped or poisoned; the original error decides.
      }
      // The staged queue is consumed: the holder keeps the failure (boxed, so a falsy thrown value still
      // counts), and every later need rethrows it instead of attaching a store that never got its shell.
      this.failed = [error];
      throw error;
    }
    this.instance = inst;
    return inst;
  }

  /** Raises the ceiling when a shell attached later needs more. */
  raiseCeiling(bytes) {
    if (bytes <= this.ceiling) return;
    this.ceiling = bytes;
    this.stage((inst) => inst.call(() => inst.engine.raiseCeiling(BigInt(bytes))));
  }

  /** Runs `fn(instance)` now when the instance exists, else at instantiation, in order. */
  stage(fn) {
    if (this.instance) fn(this.instance);
    else this.queue.push(fn);
  }

  /** Resolves with the instance, creating it (and replaying the staged operations) if needed. */
  ensure() {
    if (this.instance) return Promise.resolve(this.instance);
    // A deferred holder attaches in the same turn on a compiled module; other holders keep their timing.
    try {
      if (this.attachNow()) return Promise.resolve(this.instance);
    } catch (error) {
      return Promise.reject(error);
    }
    this.pending ??= Promise.resolve().then(
      () => this.hooks?.moduleProvider ? this.hooks.moduleProvider() : this.loader.asyncModule(),
    ).then((mod) => {
      if (this.failed) throw this.failed[0];
      if (!this.instance) this.attach(mod);
      return this.instance;
    }, (error) => {
      this.pending = null;
      throw error;
    });
    return this.pending;
  }
}
