// Child process of the host-disk test: wraps node:fs before importing the package, then runs a scenario.
import fs, { writeFileSync } from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { dirname, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const sentinel = process.argv[2];
writeFileSync(sentinel, "secret");
const calls = [];
let recording = false;
let depth = 0;
// The ESM loader reading the package's own JavaScript (its lazy chunk) is code loading, not guest disk
// access, whichever fs calls the Node version makes for it. Only `.js` files inside this package's own
// `dist/js/` directory are exempt, compared as absolute real paths; the kernel module read and every other
// host path still count.
const ownJs = fs.realpathSync(dirname(fileURLToPath(import.meta.resolve("@sentropic/bash")))) + sep;
const ownFds = new Set();
function hostPath(arg) {
  if (arg instanceof URL) return arg.protocol === "file:" ? fileURLToPath(arg) : null;
  const text = typeof arg === "string" ? arg : Buffer.isBuffer(arg) ? arg.toString() : null;
  if (text === null) return null;
  if (!text.startsWith("file:")) return resolve(text);
  try {
    return fileURLToPath(text);
  } catch {
    return null;
  }
}
function isOwnCode(arg) {
  if (typeof arg === "number") return ownFds.has(arg);
  const path = hostPath(arg);
  return path !== null && path.startsWith(ownJs) && path.endsWith(".js");
}
for (const name of Object.keys(fs)) {
  const f = fs[name];
  if (typeof f !== "function" || /^[A-Z]/.test(name)) continue;
  fs[name] = function (...args) {
    // Calls that node makes on its own behalf inside one public call (readFileSync opens, reads, closes) do not count.
    const own = recording && depth === 0 && isOwnCode(args[0]);
    if (recording && depth === 0 && !own) calls.push([name, String(args[0])]);
    depth++;
    try {
      const out = f.apply(this, args);
      if (own && name === "openSync") ownFds.add(out);
      return out;
    } finally {
      if (own && name === "closeSync") ownFds.delete(args[0]);
      depth--;
    }
  };
}
syncBuiltinESMExports();
const { Bash } = await import("@sentropic/bash");
recording = true;
const b = new Bash();
const exists = await b.fs.exists(sentinel);
const read = await b.readFile(sentinel).then(() => "read", () => "rejected");
const r = await b.exec(`__cat ${sentinel}`).catch(() => ({ exitCode: -1 }));
recording = false;
process.stdout.write(JSON.stringify({ exists, read, exit: r.exitCode, calls }));
