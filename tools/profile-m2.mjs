// TEMPORARY (PR #94, removed before merge): CPU profile of `new Bash()` for the M2 pass.
// Usage: node tools/profile-m2.mjs <package root> <label>. Prints the top self-time frames.
import { readdirSync, readFileSync, rmSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";

const [root = ".", label = "pr"] = process.argv.slice(2);
const dir = resolve("tmp", `prof-${label}`);
rmSync(dir, { recursive: true, force: true });
mkdirSync(dir, { recursive: true });
const entry = pathToFileURL(resolve(root, "dist", "js", "index.js")).href;
const src = `const { Bash } = await import(${JSON.stringify(entry)});
for (let i = 0; i < 300; i++) new Bash();
const t = performance.now(); for (let i = 0; i < 4000; i++) new Bash();
console.log("${label}: new Bash() mean", ((performance.now() - t) / 4000).toFixed(4), "ms");`;
const r = spawnSync(process.execPath, ["--cpu-prof", "--cpu-prof-dir", dir, "--cpu-prof-interval", "20", "--input-type=module", "-e", src], { stdio: ["ignore", "inherit", "inherit"] });
if (r.status !== 0) process.exit(r.status ?? 1);
const prof = JSON.parse(readFileSync(join(dir, readdirSync(dir).find((f) => f.endsWith(".cpuprofile"))), "utf8"));
const byId = new Map(prof.nodes.map((n) => [n.id, n]));
const self = new Map();
const dt = prof.timeDeltas;
prof.samples.forEach((id, i) => {
  const n = byId.get(id);
  const key = `${n.callFrame.functionName || "(anon)"} ${n.callFrame.url.split("/").slice(-2).join("/")}`;
  self.set(key, (self.get(key) ?? 0) + (dt[i] ?? 0));
});
const total = [...self.values()].reduce((a, b) => a + b, 0);
console.log(`${label}: top self time (of ${(total / 1000).toFixed(0)} ms)`);
for (const [k, v] of [...self].sort((a, b) => b[1] - a[1]).slice(0, 40)) console.log(`${(100 * v / total).toFixed(1).padStart(5)}%  ${k}`);
