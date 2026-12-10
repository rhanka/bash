// Section sizes of the kernel core modules, so a change is attributed to a section and not guessed.
// Usage: node tools/spike-b1-sections.mjs <core.wasm> [<core.wasm>...]
import { readFileSync } from "node:fs";

const NAMES = { 0: "custom", 1: "type", 2: "import", 3: "func", 4: "table", 5: "memory", 6: "global", 7: "export", 8: "start", 9: "elem", 10: "code", 11: "data", 12: "datacount" };

export function sections(path) {
  const b = readFileSync(path);
  let o = 8;
  const out = [];
  while (o < b.length) {
    const id = b[o++];
    let n = 0;
    let shift = 0;
    let byte;
    do {
      byte = b[o++];
      n |= (byte & 0x7f) << shift;
      shift += 7;
    } while (byte & 0x80);
    out.push([NAMES[id] ?? `section${id}`, n]);
    o += n;
  }
  return { size: b.length, out };
}

for (const path of process.argv.slice(2)) {
  const { size, out } = sections(path);
  console.log(`${path} ${size}`);
  for (const [name, n] of out) console.log(`  ${name} ${n}`);
}
