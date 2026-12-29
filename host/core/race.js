export const now = () => (typeof performance !== "undefined" ? performance.now() : Date.now());

function observe(promise, deliver) {
  Promise.resolve(promise).then(
    (value) => deliver?.({ kind: "ok", value }),
    (error) => deliver?.({ kind: "err", error }),
  ).catch(() => {});
  return () => { deliver = undefined; };
}

/** Race a detachable wait against store poison, caller abort, and the earlier clock limit. */
export async function raceExec(promise, { inst, signal, deadline = Infinity, timeoutMs } = {}) {
  const timeout = timeoutMs === undefined ? Infinity : now() + timeoutMs;
  const end = Math.min(deadline, timeout);
  let timer;
  let offPoison;
  let detach;
  let wake;
  const interrupted = () => {
    try { inst?.check?.(); } catch { return { kind: "poison" }; }
    if (inst?.poisoned) return { kind: "poison" };
    if (signal?.aborted) return { kind: "abort" };
    if (now() >= end) return { kind: deadline <= timeout ? "deadline" : "timeout" };
  };
  const interrupt = () => wake(interrupted());
  const poison = () => wake({ kind: "poison" });
  const tick = () => {
    const result = interrupted();
    if (result) wake(result);
    else timer = setTimeout(tick, Math.min(2 ** 31 - 1, Math.max(1, Math.ceil(end - now()))));
  };

  try {
    const result = await new Promise((resolve) => {
      wake = resolve;
      detach = observe(promise, resolve);
      const early = interrupted();
      if (early) return resolve(early);
      signal?.addEventListener("abort", interrupt, { once: true });
      offPoison = inst?.onPoison(poison);
      if (end < Infinity) tick();
    });
    const cancellation = interrupted();
    return result.kind === "poison" ? result : cancellation ?? result;
  } finally {
    detach?.();
    clearTimeout(timer);
    signal?.removeEventListener("abort", interrupt);
    offPoison?.();
  }
}
