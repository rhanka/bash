// The holder of one kernel instance. In Node the instance usually exists at construction; a `lazy` holder
// (owner decision: deferred instantiation) starts empty, like the browser one, so `new Bash()` costs no
// instantiation and no `Instance` to collect. In both cases operations issued before the instance exists
// are staged in order (EVOL D15) and replayed by the first attach or `attachNow()`.
import { Instance } from "./instance.js";

export class Holder {
  /**
   * @param {{ syncModule(): WebAssembly.Module | null, asyncModule(): Promise<WebAssembly.Module> }} loader
   * @param {object | undefined} hooks internal options
   * @param {number} ceiling memory ceiling in bytes
   * @param {{ expectRestore?: boolean, deferred?: boolean }} [options] `expectRestore`: the first attach
   *   skips the eager `configure`, because a restore-first staged function owns store creation (spec L2c
   *   4.4-4.6); `deferred`: no attach at construction (the first synchronous need calls `attachNow()` and
   *   the first asynchronous need goes through `ensure()`). The field is `deferred`, never `lazy`, which
   *   already names the lazy-file registry of the same object.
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
    if (this.deferred) return;
    const mod = hooks?.moduleProvider ? null : (hooks?.kernel?.module ?? loader.syncModule());
    if (mod) this.attach(mod);
  }

  /**
   * The instance, attaching it synchronously when this holder has none and the loader has a compiled
   * module. The staged queue replays in order with the same failure semantics as an eager attach: a throw
   * leaves `instance` unset and is kept, so every later call rethrows it.
   */
  attachNow() {
    if (this.instance) return this.instance;
    if (this.failure) throw this.failure.error;
    // Only a deferred holder attaches on demand; an eager or browser holder keeps its own timing.
    if (!this.deferred) return this.instance;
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
      inst = new Instance(mod, this.hooks);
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
      this.failure = { error };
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

  /**
   * Resolves with the instance, creating it (and replaying the staged operations) if needed. A compiled
   * module is used without yielding first: from inside an exec that module is already ready, so the staged
   * work replays in the same turn and the caller observes the instance it would have had eagerly.
   */
  ensure() {
    if (this.instance) return Promise.resolve(this.instance);
    if (this.failure) return Promise.reject(this.failure.error);
    // A deferred holder attaches in the same turn on a compiled module; other holders keep their timing.
    const ready = this.deferred && !this.hooks?.moduleProvider ? this.loader.syncModule() : null;
    if (ready) {
      try {
        return Promise.resolve(this.attach(ready));
      } catch (error) {
        return Promise.reject(error);
      }
    }
    this.pending ??= Promise.resolve().then(
      () => this.hooks?.moduleProvider ? this.hooks.moduleProvider() : this.loader.asyncModule(),
    ).then((mod) => {
      if (this.failure) throw this.failure.error;
      if (!this.instance) this.attach(mod);
      return this.instance;
    }, (error) => {
      this.pending = null;
      throw error;
    });
    return this.pending;
  }
}
