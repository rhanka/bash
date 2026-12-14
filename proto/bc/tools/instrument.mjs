// The coverage and counting instrumenter of spec 5.2 step 1: it decodes every function body of the named
// build `Kn` and inserts a one-byte store into a coverage map at each leader of `wasm-body.mjs`. The map is
// a second memory, so nothing is imported, no function index moves and no byte of memory 0 changes (PT2).
// Counting mode adds one 64-bit counter, the native work `W`: one per executed leader, plus the length
// divided by 256 of every `memory.copy` and `memory.fill` (4.5, 4.8), read through one scratch i32 global
// because the length is an operand. Both modes append their reads to the export section (`bc_map`,
// `bc_work`) and leave the type, import and function sections, the tables and memory 0 alone. Built-ins only.
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { parseWasm } from "../../../tools/wasm-sections.mjs";
import { exprStart, scanExpr } from "./wasm-body.mjs";

export const MAP_EXPORT = "bc_map";
export const WORK_EXPORT = "bc_work";
export const MODES = ["coverage", "count", "both"];
const PAGE = 65536;

const u = (n) => {
  const out = [];
  do out.push((n > 127 ? 0x80 : 0) | (n % 128)), (n = Math.floor(n / 128));
  while (n);
  return out;
};
const ulebAt = (b, p) => {
  let r = 0;
  for (let sh = 0; ; sh += 7) {
    const x = b[p++];
    r += (x & 0x7f) * 2 ** sh;
    if (!(x & 0x80)) return { value: r, next: p };
  }
};
const bytes = (arr) => Uint8Array.from(arr);
const concat = (parts) => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
};
const name = (s) => [...u(Buffer.byteLength(s, "utf8")), ...Buffer.from(s, "utf8")];
/** The payload of one section, its entries, without its id and length. */
const payload = (buf, sec) => buf.subarray(sec.body, sec.end);

/** The sections of a module, in file order, with their payload range. */
function sections(buf) {
  const out = [];
  for (let p = 8; p < buf.length; ) {
    const id = buf[p++];
    const size = ulebAt(buf, p);
    out.push({ id, body: size.next, end: size.next + size.value });
    p = size.next + size.value;
  }
  return out;
}

/** The end of a limits encoding: min, then max when the flags say it is there. */
function limits(b, p) {
  const end = ulebAt(b, p + 1);
  return b[p] & 1 ? ulebAt(b, end.next).next : end.next;
}

/** The memories and globals the import section brings in; the appended ones take the next indices. */
function importCounts(b, sec) {
  const count = ulebAt(b, sec.body);
  let p = count.next;
  const out = { memories: 0, globals: 0 };
  for (let k = 0; k < count.value; k++) {
    for (let i = 0; i < 2; i++) {
      const len = ulebAt(b, p); // the module name, then the field name
      p = len.next + len.value;
    }
    const kind = b[p++];
    if (kind === 0) p = ulebAt(b, p).next;
    else if (kind === 1) p = limits(b, p + 1);
    else if (kind === 2) out.memories++, (p = limits(b, p));
    else if (kind === 3) out.globals++, (p += 2);
    else if (kind === 4) p = ulebAt(b, p + 1).next;
    else throw new Error(`unknown import kind ${kind}`);
  }
  return out;
}

/** A vec payload with `entries` appended to those of `orig`, which may be absent. */
function appended(orig, entries) {
  const count = orig ? ulebAt(orig, 0) : { value: 0, next: 0 };
  return concat([bytes(u(count.value + entries.length)), orig ? orig.subarray(count.next) : new Uint8Array(0), ...entries]);
}

const store = (id, memory) => bytes([0x41, ...u(id), 0x41, 0x01, 0x3a, 0x40, ...u(memory), 0x00]);
