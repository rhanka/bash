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

/**
 * Instruments `buf`. Returns the new module, its leader table (function, name, ordinal, offset and
 * coverage id) and the exports the harness reads, as 5.2 step 2 and 4.5 need them.
 */
export function instrument(buf, options = {}) {
  const mode = options.mode ?? "coverage";
  if (!MODES.includes(mode)) throw new Error(`mode must be one of ${MODES.join(", ")}`);
  const cover = mode !== "count";
  const count = mode !== "coverage";
  const secs = sections(buf);
  const byId = new Map(secs.map((s) => [s.id, s]));
  const info = parseWasm(buf);
  const imported = byId.has(2) ? importCounts(buf, byId.get(2)) : { memories: 0, globals: 0 };
  const mapMemory = imported.memories + (byId.has(5) ? ulebAt(buf, byId.get(5).body).value : 0);
  const workGlobal = imported.globals + (byId.has(6) ? ulebAt(buf, byId.get(6).body).value : 0);
  const scratch = workGlobal + 1;

  let id = 0;
  const plans = info.functions.map((f) => {
    const from = exprStart(buf, f.bodyStart, f.bodyEnd);
    const scan = scanExpr(buf, from, f.bodyEnd);
    return { f, from, scan, leaders: scan.leaders.map((l) => ({ function: f.index, name: f.name, ordinal: l.ordinal, offset: l.offset, id: id++ })) };
  });
  const table = plans.flatMap((p) => p.leaders);

  // 5.2 step 1: a map store and a tick per leader, and the bulk length around a `memory.copy` or
  // `memory.fill`, which pops the length first, charges it and pushes it back before the instruction.
  const tick = bytes([0x23, ...u(workGlobal), 0x42, 0x01, 0x7c, 0x24, ...u(workGlobal)]);
  const bulk = bytes([0x24, ...u(scratch), 0x23, ...u(workGlobal), 0x23, ...u(scratch), 0xad, 0x42, 0x08, 0x88, 0x7c, 0x24, ...u(workGlobal), 0x23, ...u(scratch)]);
  const bodies = new Map(
    plans.map((plan) => {
      const ins = [];
      for (const l of plan.leaders) {
        if (cover) ins.push([l.offset, store(l.id, mapMemory)]);
        if (count) ins.push([l.offset, tick]);
      }
      if (count) for (const at of plan.scan.bulk) ins.push([at, bulk]);
      ins.sort((x, y) => x[0] - y[0]);
      const parts = [buf.subarray(plan.f.bodyStart, plan.from)];
      let p = plan.from;
      for (const [at, extra] of ins) {
        parts.push(buf.subarray(p, at), extra);
        p = at;
      }
      parts.push(buf.subarray(p, plan.f.bodyEnd));
      return [plan.f.index, concat(parts)];
    }),
  );

  const exports = [];
  if (cover) exports.push(bytes([...name(MAP_EXPORT), 0x02, ...u(mapMemory)]));
  if (count) exports.push(bytes([...name(WORK_EXPORT), 0x03, ...u(workGlobal)]));
  const globals = count ? [bytes([0x7e, 0x01, 0x42, 0x00, 0x0b]), bytes([0x7f, 0x01, 0x41, 0x00, 0x0b])] : [];
  const replacement = new Map([
    [5, appended(byId.has(5) ? payload(buf, byId.get(5)) : undefined, [bytes([0x00, ...u(Math.max(1, Math.ceil(table.length / PAGE)))])])],
    [6, appended(byId.has(6) ? payload(buf, byId.get(6)) : undefined, globals)],
    [7, appended(byId.has(7) ? payload(buf, byId.get(7)) : undefined, exports)],
    [10, concat([bytes(u(info.functions.length)), ...info.functions.map((f) => concat([bytes(u(bodies.get(f.index).length)), bodies.get(f.index)]))])],
  ]);

  // The module is rebuilt in section order, with the custom sections kept behind the known ones, as the
  // format allows; a section that is absent is created at its place when it carries an insertion.
  const ids = [...new Set([...byId.keys(), ...replacement.keys()])].filter((sid) => sid !== 0).sort((a, b) => a - b);
  const parts = [buf.subarray(0, 8)];
  for (const sid of ids) {
    const body = replacement.get(sid) ?? payload(buf, byId.get(sid));
    parts.push(bytes([sid]), bytes(u(body.length)), body);
  }
  for (const s of secs) if (s.id === 0) parts.push(bytes([0]), bytes(u(s.end - s.body)), buf.subarray(s.body, s.end));

  return {
    bytes: concat(parts),
    table,
    meta: {
      mode,
      leaders: table.length,
      mapExport: cover ? MAP_EXPORT : null,
      mapMemory: cover ? mapMemory : null,
      workExport: count ? WORK_EXPORT : null,
      workGlobal: count ? workGlobal : null,
    },
  };
}

function main(argv) {
  const arg = (flag) => argv[argv.indexOf(flag) + 1];
  const input = arg("--in");
  const out = arg("--out");
  if (!input || !out) {
    console.error("usage: instrument.mjs --in <wasm> --out <wasm> [--mode coverage|count|both] [--table <json>]");
    return 1;
  }
  const result = instrument(readFileSync(input), { mode: arg("--mode") });
  writeFileSync(out, result.bytes);
  if (arg("--table")) writeFileSync(arg("--table"), JSON.stringify({ meta: result.meta, leaders: result.table }));
  console.log(`${input}: ${result.meta.leaders} leaders, mode ${result.meta.mode}, ${result.bytes.length} B -> ${out}`);
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) process.exit(main(process.argv.slice(2)));
