// The map reader of spec 5.2: the coverage map that an instrumented module filled, keyed by function
// name and leader ordinal, and the counting-mode counter `W` of 4.5. The harness reads both between two
// export calls, so nothing is reset; the union of several runs is one map, and a leader that ran in any
// of them is in it (5.2 steps 2 and 4, the one chain map of BC-8b). Node built-ins only.
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const byName = ([a], [b]) => (a < b ? -1 : a > b ? 1 : 0);
const rows = (map) => Object.fromEntries([...map].sort(byName).map(([n, o]) => [n, o.sort((x, y) => x - y)]));

/** The leaders that ran: `{ name: [ordinal, ...] }`, one row per reached function, both sorted. */
export function readMap(image, table) {
  const map = new Map();
  for (const l of table) if (image[l.id] !== 0) map.set(l.name, [...(map.get(l.name) ?? []), l.ordinal]);
  return rows(map);
}

/** The union of two maps; neither input is changed. */
export function unionMap(a, b) {
  const map = new Map();
  for (const [n, o] of [...Object.entries(a), ...Object.entries(b)]) map.set(n, [...new Set([...(map.get(n) ?? []), ...o])]);
  return rows(map);
}

/** The coverage image of an instrumented module, as `readMap` takes it. */
export function coverageImage(instance, meta) {
  return new Uint8Array(instance.exports[meta.mapExport].buffer);
}

/** The counting-mode counter of an instrumented module, read between two export calls (4.5). */
export function readWork(instance, meta) {
  return instance.exports[meta.workExport].value;
}

function main(argv) {
  const arg = (flag) => argv[argv.indexOf(flag) + 1];
  const [table, image, out] = [arg("--table"), arg("--mem"), arg("--out")];
  if (!table || !image || !out) return console.error("usage: coverage.mjs --table <json> --mem <bin> --out <json>"), 1;
  const map = readMap(readFileSync(image), JSON.parse(readFileSync(table, "utf8")).leaders ?? []);
  writeFileSync(out, JSON.stringify(map));
  console.log(`${Object.values(map).reduce((n, o) => n + o.length, 0)} leaders in ${Object.keys(map).length} functions`);
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) process.exit(main(process.argv.slice(2)));
