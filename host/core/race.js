import { now } from "./clock.js";

/** Race a detachable wait against store poison, caller abort, and the deadline. */
export async function raceExec({ inst, signal, deadline }, promise) {
  let wake;
  const fulfilled = (value) => wake?.({ kind: "ok", value });
  const rejected = (error) => wake?.({ kind: "err", error });

  // Keep the controls in a separate scope so late settlement retains only wake.
  {
    const store = inst;
    const abortSignal = signal;
    const end = deadline;
    let timer;
    let offPoison;
    const outcome = (fallback) => store?.poisoned ? { kind: "poison" }
      : abortSignal?.aborted ? { kind: "abort" }
      : now() >= end ? { kind: "deadline" } : fallback;
    // Listener callbacks only check interruption. The initial check and timer may rearm it.
    const interrupt = (schedule) => {
      const result = outcome();
      if (result) wake(result);
      else if (schedule === true && end < Infinity) {
        timer = setTimeout(
          interrupt, Math.min(2 ** 31 - 1, Math.max(1, Math.ceil(end - now()))), true,
        );
      }
    };

    try {
      // Recheck priority when the wait resumes.
      return outcome(await new Promise((resolve) => {
        wake = resolve;
        Promise.resolve(promise).then(fulfilled, rejected);
        abortSignal?.addEventListener("abort", interrupt);
        offPoison = store?.onPoison(interrupt);
        interrupt(true);
      }));
    } finally {
      wake = undefined;
      clearTimeout(timer);
      abortSignal?.removeEventListener("abort", interrupt);
      offPoison?.();
    }
  }
}
