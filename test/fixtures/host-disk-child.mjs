// Child process of the host-disk test: wraps node:fs before importing the package, then runs a scenario.
import fs, { writeFileSync } from "node:fs";
import { syncBuiltinESMExports } from "node:module";

const sentinel = process.argv[2];
writeFileSync(sentinel, "secret");
const calls = [];
let recording = false;
let depth = 0;
// The ESM loader reading the package's lazy chunk (dist/js/core/ext.js) is code loading, not guest disk access.
const ownCode = new Set();
const isOwnCode = (name, arg) => name === "openSync" ? /\/dist\/js\/core\/ext\.js$/.test(String(arg)) : ownCode.has(arg);
for (const name of Object.keys(fs)) {
  const f = fs[name];
  if (typeof f !== "function" || /^[A-Z]/.test(name)) continue;
  fs[name] = function (...args) {
    // Calls that node makes on its own behalf inside one public call (readFileSync opens, reads, closes) do not count.
    const own = recording && depth === 0 && isOwnCode(name, args[0]);
    if (recording && depth === 0 && !own) calls.push([name, String(args[0])]);
    depth++;
    try {
      const out = f.apply(this, args);
      if (own && name === "openSync") ownCode.add(out);
      return out;
    } finally {
      if (own && name === "closeSync") ownCode.delete(args[0]);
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
