import { now } from "./clock.js";

function observe(promise, wake) {
  Promise.resolve(promise).then(
    (value) => wake?.({ kind: "ok", value }),
    (error) => wake?.({ kind: "err", error }),
  );
  return () => { wake = undefined; };
}

/** Race a detachable wait against store poison, caller abort, and the deadline. */
export async function raceExec({ inst, signal, deadline }, promise) {
  let timer;
  let offPoison;
  let detach;
  let wake;
  const interrupted = () => {
    // Instance.check() uses this same poison state.
    if (inst?.poisoned) return { kind: "poison" };
    if (signal?.aborted) return { kind: "abort" };
    if (now() >= deadline) return { kind: "deadline" };
  };
  const interrupt = () => {
    const result = interrupted();
    if (result) wake(result);
    return result;
  };
  const tick = () => {
    if (!interrupt() && deadline < Infinity) timer = setTimeout(tick, Math.min(2 ** 31 - 1, Math.max(1, Math.ceil(deadline - now()))));
  };

  try {
    const result = await new Promise((resolve) => {
      wake = resolve;
      detach = observe(promise, resolve);
      signal?.addEventListener("abort", interrupt);
      offPoison = inst?.onPoison(interrupt);
      tick();
    });
    return interrupted() ?? result;
  } finally {
    detach?.();
    clearTimeout(timer);
    signal?.removeEventListener("abort", interrupt);
    offPoison?.();
  }
}
