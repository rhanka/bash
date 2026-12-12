// The adversarial set of spec 4.9 with its generator, its seed and its assertions (4.9, 7.1): no trap,
// no kernel error on any script input, memory under the limit. Frozen at the judges tag; only appended.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { instantiate } from "../../../dist/js/kernel/kernel.js";
import { KernelPoisonedError } from "../../../host/core/errors.js";
import { loadDir } from "./case.mjs";

export const SEED = 20260913;
export const MIB = 1 << 20;
const enc = new TextEncoder();

/** The commands of the corpus of 2.6, each fed 16 MiB of standard input. */
export const COMMANDS = ["basename", "cat", "cut", "echo", "egrep", "env", "fgrep", "grep", "head", "ls", "printf", "pwd", "tail", "wc"];

const nest = (depth) => "echo " + "$(echo ".repeat(depth) + "x" + ")".repeat(depth);

/** The fixed inputs: one entry per bullet of 4.9, plus the 16 MiB shapes of every corpus command. */
export function fixed() {
  const out = [
    { id: "nest-at-limit", script: nest(8), limits: { maxSubstitutionDepth: 8 } },
    { id: "nest-beyond-limit", script: nest(12), limits: { maxSubstitutionDepth: 8 } },
    { id: "word-1mib", script: "echo " + "a".repeat(MIB) },
    { id: "tokens-100k", script: "echo " + "1 ".repeat(100_000) },
    { id: "unterminated-quote", script: 'echo "abc' },
    { id: "unterminated-heredoc", script: "cat <<EOF\nabc" },
    { id: "heredoc-no-delimiter", script: "cat <<" },
    { id: "nul-script", script: "echo a\u0000b" },
    { id: "nul-stdin", script: "cat", stdin: "\u0000\u0001", stdinKind: "bytes" },
    { id: "invalid-utf8-stdin", script: "cat", stdin: "\u00ff\u00fe\u0080\u00c3", stdinKind: "bytes" },
  ];
  const line = "a".repeat(16 * MIB);
  const bytes = "a\n".repeat(8 * MIB);
  for (const command of COMMANDS) {
    out.push({ id: `stdin-16mib-one-line/${command}`, script: command, stdin: line });
    out.push({ id: `stdin-16mib-one-byte-lines/${command}`, script: command, stdin: bytes, stdinKind: "bytes" });
  }
  return out;
}

/** The class `unsupported` cases of the corpus: every unsupported construct of 4.9. */
export const unsupported = () => loadDir(fileURLToPath(new URL("../corpus/hand/", import.meta.url))).filter((c) => c.class === "unsupported");

/** 10,000 random byte strings from the committed seed, each byte one character of a script (4.9). */
export function randomInputs(n = 10_000, seed = SEED) {
  let s = seed >>> 0;
  const next = () => (s = (Math.imul(s, 1664525) + 1013904223) >>> 0);
  const out = [];
  for (let i = 0; i < n; i++) {
    const len = 1 + (next() % 64);
    let script = "";
    for (let k = 0; k < len; k++) script += String.fromCharCode(next() % 256);
    out.push({ id: `random-${i}`, script });
  }
  return out;
}

const bytes = (v) => enc.encode(v);
/** The ceiling of the memory reading: the default profile, spelled out so the assertion can name it. */
export const CEILING = 288 << 20;

/** The engine-level checks: a stale epoch, a reply of the wrong kind, a resume without a request. */
export async function abiChecks() {
  const module = new WebAssembly.Module(readFileSync(new URL("../../../dist/js/kernel/kernel.core.wasm", import.meta.url)));
  const { engine } = instantiate(() => module, {}, undefined, {});
  engine.configure(64n << 20n);
  const vfs = engine.Vfs.create(1n << 20n);
  const config = { limits: { profile: "micro", overrides: [] }, grants: { customCommands: true }, customCommands: ["host"], env: [], defaultLayout: false, trace: false, coverage: false };
  const shell = engine.Shell.create(vfs, config);
  const hostCall = (script) => {
    const fiber = engine.Fiber.spawn(shell, undefined, { script: bytes(script), args: [], env: [], replaceEnv: false, rawScript: false });
    const r = fiber.run(1000n);
    return r.tag === "host-call" ? { fiber, epoch: r.val.epoch } : null;
  };
  // A trap is not a rejection: 4.9 requires that no script input traps the kernel, so a trap fails.
  const caught = (fn) => {
    try {
      fn();
      return { pass: false, detail: "no rejection" };
    } catch (error) {
      if (error instanceof WebAssembly.RuntimeError || error instanceof KernelPoisonedError) {
        return { pass: false, detail: `trap: ${error.name}` };
      }
      return { pass: true, detail: String(error?.code ?? error?.name ?? error) };
    }
  };
  const stale = hostCall("host a");
  const staleR = caught(() => stale.fiber.resume(stale.epoch + 1n, { tag: "command-exit", val: 0 }));
  // A well-formed reply of the wrong kind: the call awaits a `command-exit` and is given a clock reading.
  const kind = hostCall("host b");
  const kindR = caught(() => kind.fiber.resume(kind.epoch, { tag: "clock", val: { wallMs: 0n, monotonicNs: 0n } }));
  const none = hostCall("host c");
  none.fiber.resume(none.epoch, { tag: "command-exit", val: 0 });
  const noneR = caught(() => none.fiber.resume(none.epoch, { tag: "command-exit", val: 0 }));
  const checks = [
    { id: "stale-epoch", expected: "stale-epoch", ...staleR },
    { id: "wrong-reply-kind", expected: "bad-state", ...kindR },
    { id: "resume-without-request", expected: "bad-state", ...noneR },
  ];
  return checks.map((c) => ({ ...c, pass: c.pass && c.detail === c.expected }));
}

/** The assertions of 4.9, as names the lot report cites. */
export const ASSERTIONS = [
  "no trap and no kernel error on any script input",
  "every run returns streams and an integer status",
  "a limit result is exit 126 with the limit named in stderr",
  "memory stays under the configured ceiling",
  "a stale epoch is rejected with code stale-epoch",
  "a reply of the wrong kind is rejected before the kernel with code bad-state",
  "a resume without a pending request is a kernel error",
];
